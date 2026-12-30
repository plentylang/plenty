//! Contiguous byte storage behind `std.bytes`: one byte per element, with every
//! buffer acquisition fallible. `std.bytes` validates ranges and reports them as
//! values; a violated precondition here is a library bug and stops the process.
//! A view borrows the packed rows; growth may relocate only after that loan ends.
use super::{OwnedValue, Type, byte_scan, wrap};
use crate::memory::{self, AllocError, Header};
use crate::strings;
use crate::text_io;
use std::io::{Read, Write};

mod buffer;
use crate::allocator::Allocator;
pub(super) use buffer::{Storage, create_in};

unsafe extern "C" fn destroy(pointer: *mut Header) {
    // SAFETY: the last owner has gone; the buffer is released exactly once.
    unsafe {
        std::ptr::drop_in_place(pointer.cast::<Storage>());
        memory::free::<Storage, u8>(pointer.cast(), 0);
    }
}

/// The buffer is reserved before the owner, so failure leaves nothing live.
pub(super) fn create(capacity: usize) -> Result<*mut Storage, AllocError> {
    let mut bytes = Vec::new();
    memory::try_reserve(&mut bytes, capacity)?;
    let owner = memory::try_allocate::<Storage, u8>(0)?;
    // SAFETY: fresh, exclusively owned storage of the right layout.
    unsafe {
        owner.write(Storage::ordinary(destroy, bytes));
    }
    Ok(owner)
}

pub(super) fn from_slice(source: &[u8]) -> Result<u128, AllocError> {
    let owner = create(source.len())?;
    // SAFETY: `create` reserved the full length for its sole owner.
    unsafe { (*owner).extend_reserved(source) };
    Ok(owner as u128)
}

/// `__bytes_to_static`: a copy in the layout of a `bytes` literal, which no
/// owner releases. Values that outlive every actor cannot sit in an actor's
/// heap, so the block comes from the system even when a handler is running.
///
/// It is never freed: a `bytes` value copies as an address and keeps no count,
/// so nothing can tell when the last one has gone.
fn to_static(source: &[u8]) -> Result<u128, AllocError> {
    let layout = memory::object_layout::<strings::Text, u8>(source.len())?;
    // SAFETY: the header gives the layout a nonzero size.
    let allocate = || unsafe { std::alloc::GlobalAlloc::alloc(&std::alloc::System, layout) };
    #[cfg(feature = "allocation-checks")]
    let block = crate::accounting::process_alloc(allocate);
    #[cfg(not(feature = "allocation-checks"))]
    let block = allocate();
    #[cfg(plenty_profile)]
    crate::application_profile::allocation(block, layout.size());
    if block.is_null() {
        return Err(AllocError::OutOfMemory);
    }
    // SAFETY: a fresh block of the header followed by `source.len()` bytes.
    unsafe { strings::write_literal(block.cast(), source) };
    Ok(block as u128)
}

/// Content equality, so `==` on a `Bytes` never compares owner addresses.
pub(super) unsafe fn equal(a: u128, b: u128) -> bool {
    // SAFETY: both operands are live storage owners.
    unsafe { (*(a as *const Storage)).as_slice() == (*(b as *const Storage)).as_slice() }
}

/// The byte-literal spelling of a buffer; see `render_slice`.
pub(super) unsafe fn render(value: u128, out: &mut crate::render_buffer::Buffer) {
    // SAFETY: the operand is a live storage owner.
    render_slice(unsafe { (*(value as *const Storage)).as_slice() }, out);
}

/// The spelling `Bytes`, `bytes`, and `&[u8]` values share, Python's: a
/// valid byte literal that reads back as the same bytes. Printable ASCII is
/// literal; `\\`, `\"`, LF, CR, and TAB use their escapes; every other byte
/// is `\xhh`.
pub(super) fn render_slice(bytes: &[u8], out: &mut crate::render_buffer::Buffer) {
    render_bytes(bytes.iter().copied(), out);
}

/// Print `bytes` as a byte literal, reading them where they are stored: the
/// only allocation is the output buffer's own, which is checked.
pub(super) fn render_bytes(
    bytes: impl Iterator<Item = u8>,
    out: &mut crate::render_buffer::Buffer,
) {
    out.extend_from_slice(b"b\"");
    for byte in bytes {
        match byte {
            b'\\' | b'"' => out.extend_from_slice(&[b'\\', byte]),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            0x20..=0x7e => out.push(byte),
            _ => {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                out.extend_from_slice(&[
                    b'\\',
                    b'x',
                    HEX[(byte >> 4) as usize],
                    HEX[(byte & 15) as usize],
                ]);
            }
        }
    }
    out.push(b'"');
}

/// The bytes of an operand that is only read: a buffer's, or a `bytes`
/// literal's. A literal is compiler-emitted immortal text, the only value
/// without a destructor that the compiler passes as a byte source.
pub(super) unsafe fn source<'a>(value: u128) -> &'a [u8] {
    // SAFETY: the operand is a live buffer or literal, both of which begin
    // with a header.
    unsafe {
        if (*(value as *const Header)).destroy.is_none() {
            strings::heap_bytes(value as *const strings::Text)
        } else {
            (*(value as *const Storage)).as_slice()
        }
    }
}

/// The bytes of a `&[u8]` view operand: the address of its first byte in the
/// low word and its length in the high word, as slice views lower. The
/// caller's loan keeps the viewed owner in place through the call.
pub(crate) unsafe fn view_bytes<'a>(value: u128) -> &'a [u8] {
    let (address, len) = (value as u64 as usize as *const u8, (value >> 64) as usize);
    if len == 0 {
        return &[];
    }
    // SAFETY: a view selects `len` initialized bytes of a live owner.
    unsafe { std::slice::from_raw_parts(address, len) }
}

/// The operand a `&[u8]` view of `bytes` lowers to, for runtime tests.
#[cfg(test)]
pub(crate) fn view_operand(bytes: &[u8]) -> u128 {
    bytes.as_ptr() as u128 | (bytes.len() as u128) << 64
}

/// Whether the `view` operand shares a byte with the buffer `storage`, so a
/// native writing `storage` while reading `view` would alias them.
pub(crate) unsafe fn view_overlaps(view: u128, storage: u128) -> bool {
    // SAFETY: the caller passes a live view and a live storage prefix.
    let (input, output) = unsafe { (view_bytes(view), (*(storage as *const Storage)).as_slice()) };
    !input.is_empty()
        && !output.is_empty()
        && input.as_ptr() < output.as_ptr_range().end
        && output.as_ptr() < input.as_ptr_range().end
}

/// A view into the destination must become offsets before a mutable loan or
/// relocation. Valid views into one buffer are wholly contained in it.
unsafe fn overlapping_range(view: u128, owner: u128) -> Option<std::ops::Range<usize>> {
    if !unsafe { view_overlaps(view, owner) } {
        return None;
    }
    let bytes = unsafe { (*(owner as *const Storage)).as_slice() };
    let offset = (view as u64 as usize)
        .checked_sub(bytes.as_ptr().addr())
        .expect("contained byte view");
    let end = offset
        .checked_add((view >> 64) as usize)
        .expect("contained byte view");
    assert!(end <= bytes.len());
    Some(offset..end)
}

/// Owning bracket slice. The source view never determines the destination's
/// allocator; even an empty selected result keeps its own provider.
pub(super) fn slice(
    source: &[u8],
    start: i64,
    stop: i64,
    step: i64,
    flags: i64,
    allocator: Option<&Allocator>,
) -> Result<u128, AllocError> {
    let (first, step, count) = super::slice_positions(source.len(), start, stop, step, flags);
    let owner = match allocator {
        Some(a) => create_in(a, count)?,
        None => create(count)?,
    };
    // SAFETY: fresh, distinct final buffer; normalization proves all positions.
    let bytes = unsafe { &mut *owner };
    if step == 1 {
        bytes.extend_reserved(&source[first..first + count]);
    } else {
        bytes.gather_reserved((0..count).map(|k| source[super::slice_position(first, step, k)]));
    }
    Ok(owner as u128)
}

pub(super) fn size(value: u128) -> usize {
    usize::try_from(value as i64).unwrap_or_else(|_| crate::fail("negative byte offset"))
}

pub(super) fn range(start: u128, stop: u128, len: usize) -> std::ops::Range<usize> {
    let (start, stop) = (size(start), size(stop));
    if start > stop || stop > len {
        crate::fail_kind(
            crate::actor_heap::TrapKind::Index,
            "byte range out of bounds",
        );
    }
    start..stop
}

/// Strict method indexing: negative offsets are invalid, unlike `bytes[i]`.
#[inline]
fn byte_at(bytes: &[u8], index: u128) -> u8 {
    *bytes.get(size(index)).unwrap_or_else(|| {
        crate::fail_kind(
            crate::actor_heap::TrapKind::Index,
            "byte index out of bounds",
        )
    })
}

#[inline]
fn set_byte(bytes: &mut [u8], index: u128, value: u8) {
    *bytes.get_mut(size(index)).unwrap_or_else(|| {
        crate::fail_kind(
            crate::actor_heap::TrapKind::Index,
            "byte index out of bounds",
        )
    }) = value;
}

/// A found index, or -1: `std.bytes` turns the sentinel into an `Option`.
fn found(index: Option<usize>) -> u128 {
    index.map_or(-1i64, |index| index as i64) as u128
}

pub(super) fn result(value: Result<u128, AllocError>) -> u128 {
    match value {
        Ok(value) => wrap(value, 0),
        Err(error) => wrap(wrap(0, error as u64), 1),
    }
}

/// `__bytes_to_text` in the dispatcher's `Result[Option[str], AllocError]`
/// layout: `Nothing` for bytes that are not valid UTF-8.
#[inline]
fn to_text(bytes: &[u8]) -> u128 {
    if let Some(text) = strings::inline_ascii_text(bytes) {
        return result(Ok(wrap(text as u128, 1)));
    }
    result(match strings::try_from_utf8(bytes) {
        Some(text) => text.map(|text| wrap(text as u128, 1)),
        None => Ok(wrap(0, 0)),
    })
}

/// Whether `bytes` holds `other` at `offset`. Too few remaining bytes is a
/// mismatch; an offset past the end is a skipped check in `std.bytes`.
fn prefixed(bytes: &[u8], offset: usize, other: &[u8]) -> bool {
    match bytes.get(offset..) {
        Some(tail) => tail.starts_with(other),
        None => crate::fail_kind(
            crate::actor_heap::TrapKind::Index,
            "byte offset out of bounds",
        ),
    }
}

/// Operands are live values of the statically checked signature. A mutable
/// operation's first operand is exclusively borrowed and never aliases another.
/// `site` locates indexed access, the only byte operation a correct program
/// can trap in; null prints the message alone.
// Inlined so each operation's entry symbol keeps only its own arm.
#[inline(always)]
pub(super) unsafe fn call(
    op: i64,
    operands: [u128; 5],
    descriptor: *const Type,
    site: *const crate::Site,
) -> u128 {
    let [a, b, c, d, e] = operands;
    // SAFETY: see above; descriptors are process-lifetime compiler metadata.
    unsafe {
        let storage = |value: u128| &mut *(value as *mut Storage);
        let target = |value: u128| storage(value).as_mut_slice();
        // Scans only read, and their operands may be the same buffer.
        let view = |value: u128| (*(value as *const Storage)).as_slice();
        match op {
            crate::collection_opcodes::BYTES_EMPTY_LIKE => result(
                (*(a as *const Storage))
                    .empty_like()
                    .map(|owner| owner as u128),
            ),
            crate::collection_opcodes::BYTES_TO_STATIC => result(to_static(view_bytes(a))),
            170 => result(create(size(a)).map(|owner| owner as u128)),
            280 => crate::formatting::write_float(target(a), f64::from_bits(b as u64)) as u128,
            281 => crate::formatting::write_float_spec(
                target(a),
                f64::from_bits(b as u64),
                c as i64,
                d as i64,
                e as i64,
            ) as u128,
            171 => view(a).len() as u128,
            172 => (*(a as *const Storage)).capacity() as u128,
            173 => byte_at(view(a), b) as u128,
            174 => {
                set_byte(target(a), b, c as u8);
                0
            }
            175 => result(storage(a).reserve(size(b), false).map(|()| 0)),
            176 => {
                let (bytes, len) = (storage(a), size(b));
                let additional = len.saturating_sub(bytes.as_slice().len());
                result(bytes.reserve(additional, true).map(|()| {
                    bytes.resize_reserved(len, c as u8);
                    0
                }))
            }
            178 => {
                if let Some(within) = overlapping_range(b, a) {
                    let bytes = storage(a);
                    let old_len = bytes.as_slice().len();
                    result(bytes.reserve(within.len(), true).map(|()| {
                        bytes.resize_reserved(old_len + within.len(), 0);
                        bytes.as_mut_slice().copy_within(within, old_len);
                        0
                    }))
                } else {
                    let source = view_bytes(b);
                    let bytes = storage(a);
                    result(bytes.reserve(source.len(), true).map(|()| {
                        bytes.extend_reserved(source);
                        0
                    }))
                }
            }
            179 => {
                let offset = size(b);
                let count = (c >> 64) as usize;
                if offset
                    .checked_add(count)
                    .is_none_or(|end| end > view(a).len())
                {
                    crate::fail_kind(
                        crate::actor_heap::TrapKind::Index,
                        "byte range out of bounds",
                    );
                }
                if let Some(within) = overlapping_range(c, a) {
                    target(a).copy_within(within, offset);
                } else {
                    target(a)[offset..offset + count].copy_from_slice(view_bytes(c));
                }
                0
            }
            180 => result(from_slice(view_bytes(a))),
            181 => {
                let ty = (*descriptor).variants[0].fields[0];
                let bytes = view(a);
                result(super::try_collection_new(ty, bytes.len()).and_then(|list| {
                    // The guard releases a partially filled list.
                    let owner = OwnedValue {
                        value: list as u128,
                        ty,
                    };
                    for byte in bytes.iter() {
                        (*list).try_insert(*byte as u128, 0)?;
                    }
                    Ok(owner.into_value())
                }))
            }
            182 => result(from_slice(strings::bytes(&(a as *const strings::Text)))),
            183 => to_text(view_bytes(a)),
            425 => {
                let bytes = target(a);
                let within = range(b, c, bytes.len());
                text_io::result(crate::files::socket_read_now(
                    d as *mut _,
                    &mut bytes[within],
                ))
            }
            426 => text_io::result(crate::files::socket_write_now(b as *mut _, view_bytes(a))),
            188 => {
                let bytes = target(a);
                let within = range(b, c, bytes.len());
                let target = &mut bytes[within];
                text_io::result(crate::files::read_bytes(
                    d as *mut crate::files::File,
                    target,
                ))
            }
            189 => {
                let source = view_bytes(a);
                text_io::result(crate::files::write_bytes(
                    b as *mut crate::files::File,
                    source,
                ))
            }
            190 => {
                let bytes = target(a);
                let within = range(b, c, bytes.len());
                let target = &mut bytes[within];
                crate::io::io_result(text_io::Stdin.read(target).map(|count| count as u128))
            }
            191 => {
                let source = view_bytes(a);
                // The process streams keep their existing buffering, so bytes
                // stay ordered with `print` and the text writers.
                let written = if b == 2 {
                    // Entrypoint reports must finish cleanup even if their pipe closes.
                    crate::files::without_sigpipe(|| crate::io::stderr().write(source))
                } else {
                    std::io::stdout().lock().write(source)
                };
                crate::io::io_result(written.map(|count| count as u128))
            }
            // Scans read a `&[u8]` view; indices are relative to it.
            230 => found(byte_scan::find(view_bytes(a), b as u8)),
            231 => found(byte_scan::find_in(view_bytes(a), view_bytes(b), c != 0)),
            crate::collection_opcodes::BYTES_FIND_TABLE => found(find_table(
                view_bytes(a),
                strings::heap_bytes(b as *const strings::Text),
            )),
            232 => found(byte_scan::find_bytes(view_bytes(a), view_bytes(b))),
            // memchr guarantees linear time and constant space even for
            // repetitive input. The dependency already serves regex searches.
            crate::collection_opcodes::BYTES_PUSH_WITHIN => {
                u128::from(plenty_bytes_push_within(a as *mut u8, b as u64, c as i64))
            }
            crate::collection_opcodes::BYTES_RFIND => {
                found(memchr::memmem::rfind(view_bytes(a), view_bytes(b)))
            }
            233 => byte_scan::count(view_bytes(a), b as u8) as u128,
            234 => prefixed(view_bytes(a), size(b), view_bytes(c)) as u128,
            235 => prefixed(view_bytes(a), size(b), super::text_views::bytes(c)) as u128,
            236 => {
                let bytes = view_bytes(a);
                let run = if b == 0 {
                    byte_scan::ascii_run(bytes)
                } else {
                    byte_scan::utf8_run(bytes)
                };
                run as u128
            }
            237 => {
                let bytes = target(a);
                let within = range(b, c, bytes.len());
                bytes[within].fill(d as u8);
                0
            }
            283 => result(slice(
                source(a),
                b as i64,
                c as i64,
                d as i64,
                e as i64,
                None,
            )),
            // `copy_within`: memmove inside one buffer, so the ranges may overlap.
            282 => {
                let bytes = target(a);
                let within = range(b, c, bytes.len());
                let to = size(d);
                if to > bytes.len() - within.len() {
                    crate::fail_kind(
                        crate::actor_heap::TrapKind::Index,
                        "byte range out of bounds",
                    );
                }
                bytes.copy_within(within, to);
                0
            }
            // `b[i]` and `b[i] = v`: list index rules, negatives from the end.
            238 => {
                let bytes = view(a);
                bytes[super::index(b as i64, bytes.len(), site)] as u128
            }
            239 => {
                let bytes = target(a);
                let index = super::index(b as i64, bytes.len(), site);
                bytes[index] = c as u8;
                0
            }
            248 | 249 => {
                let bytes = target(a);
                let within = range(b, c, bytes.len());
                let read = if op == 248 {
                    crate::entropy::read
                } else {
                    crate::entropy::read_now
                };
                crate::io::io_result(read(&mut bytes[within]))
            }
            _ => unreachable!("byte storage opcode"),
        }
    }
}

// Narrow ABI for the per-byte queries (issue #364): a live borrowed storage
// owner in a register, no ownership transfer, and no dispatcher argument
// block. Indexing uses the dispatcher's list rules and trap message.

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_bytes_len(owner: *const u8) -> u64 {
    // SAFETY: the compiler keeps the storage owner alive through the call.
    unsafe { (*owner.cast::<Storage>()).as_slice().len() as u64 }
}

/// Strict byte access used by `Bytes.get`, without the wide dispatcher ABI.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_bytes_get(owner: *const u8, index: i64) -> u64 {
    // SAFETY: the compiler keeps the shared storage owner alive through the call.
    u64::from(byte_at(
        unsafe { (*owner.cast::<Storage>()).as_slice() },
        index as u128,
    ))
}

/// Strict byte update used by `Bytes.set`; it cannot allocate or call Plenty.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_bytes_set(owner: *mut u8, index: i64, value: u64) {
    // SAFETY: the caller holds an exclusive loan of a live storage owner.
    set_byte(
        unsafe { (*owner.cast::<Storage>()).as_mut_slice() },
        index as u128,
        value as u8,
    );
}

/// The first byte of a buffer, cached by a read-only loop.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_byte_view_rows(owner: *const u8) -> *const u8 {
    // SAFETY: the compiler holds a shared loan of a live storage owner.
    unsafe { (*owner.cast::<Storage>()).view_parts().0 }
}

/// The first byte of a buffer, cached by a loop that can write it.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_byte_view_rows_mut(owner: *mut u8) -> *mut u8 {
    // SAFETY: cache setup exclusively borrows the live storage owner. The
    // loop preserves the allocation and checks a receiver loan at each use.
    unsafe { (*owner.cast::<Storage>()).view_parts_mut().0 }
}

/// Two result words returned through the target C ABI.
#[repr(C)]
pub(crate) struct Words(pub(crate) u64, pub(crate) u64);

impl Words {
    /// The low and high halves of a dispatcher result word.
    pub(crate) fn new(value: u128) -> Self {
        Self(value as u64, (value >> 64) as u64)
    }
}

/// The first byte address and count for a shared slice of a buffer or literal.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_byte_view(owner: *const u8) -> Words {
    // SAFETY: either layout starts with a live header. The caller's loan
    // keeps a buffer in place, and a literal is immutable and immortal.
    let (address, len) = unsafe {
        if (*owner.cast::<Header>()).destroy.is_none() {
            let bytes = strings::heap_bytes(owner.cast());
            (bytes.as_ptr(), bytes.len())
        } else {
            (*owner.cast::<Storage>()).view_parts()
        }
    };
    Words(address as u64, len as u64)
}

/// First occurrence relative to the borrowed range, or -1.
///
/// # Safety
/// The caller lends a live byte view for this call. An empty view may
/// have a null address.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_bytes_find(
    address: *const u8,
    count: u64,
    byte: u64,
) -> i64 {
    // SAFETY: the loan supplies the range and view_bytes handles empty views.
    let bytes = unsafe { view_bytes(address as usize as u128 | (count as u128) << 64) };
    byte_scan::find(bytes, byte as u8).map_or(-1, |index| index as i64)
}

/// The first byte address and count for an exclusive slice of a buffer.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_byte_view_mut(owner: *mut u8) -> Words {
    // SAFETY: the caller lends a live buffer for the selected range and
    // keeps it in place. No reference to disjoint bytes is formed here.
    let (address, len) = unsafe { (*owner.cast::<Storage>()).view_parts_mut() };
    Words(address as u64, len as u64)
}

fn find_table(bytes: &[u8], predicate: &[u8]) -> Option<usize> {
    let table = predicate.first_chunk::<256>().expect("compiler byte table");
    // Use one index for the loop bound and result (issue #1096).
    (0..bytes.len()).find(|&i| table[bytes[i] as usize] != 0)
}

/// As for the dynamic set scan, return a view-relative index or -1.
///
/// # Safety
/// The source is borrowed for this call. The compiler supplies a 256-byte
/// literal with a nonzero entry exactly where the scan should stop.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_bytes_find_table(
    address: *const u8,
    count: u64,
    predicate: *const strings::Text,
) -> i64 {
    // SAFETY: the loan and literal live through both reads. Empty views
    // may have null addresses, which view_bytes handles.
    let bytes = unsafe { view_bytes(address as usize as u128 | (count as u128) << 64) };
    let predicate = unsafe { strings::heap_bytes(predicate) };
    find_table(bytes, predicate).map_or(-1, |index| index as i64)
}

/// `__bytes_to_text` without the dispatcher's argument block (issue #931):
/// a view's address and count in, the two words of the dispatcher's
/// `Result[Option[str], AllocError]` out.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_bytes_to_text(address: *const u8, count: u64) -> Words {
    // SAFETY: the caller's loan keeps the viewed bytes in place.
    let bytes = unsafe { view_bytes(address as usize as u128 | (count as u128) << 64) };
    Words::new(to_text(bytes))
}

/// `std.text.find_in`/`find_not_in`: the scalar position of the first scalar
/// of `text` that is (`member` 1) or is not (0) an ASCII byte of the `set`
/// view (its address and length), or -1 (issue #383).
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_text_find_in(
    text: *const strings::Text,
    set: *const u8,
    set_len: u64,
    member: u64,
) -> i64 {
    // SAFETY: the compiler passes both operands through shared loans that
    // outlive the call; an inline text view borrows the parameter.
    let found = unsafe {
        byte_scan::text_find_in(
            strings::bytes(&text),
            view_bytes(set as usize as u128 | u128::from(set_len) << 64),
            member != 0,
        )
    };
    found.map_or(-1, |index| index as i64)
}

/// The same scalar-relative scan for a text view's address/count pair.
///
/// # Safety
/// Both ranges must be live under shared loans throughout the call. `text`
/// selects scalar boundaries in valid UTF-8; empty ranges may have null pointers.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_text_view_find_in(
    text: *const u8,
    text_len: u64,
    set: *const u8,
    set_len: u64,
    member: u64,
) -> i64 {
    // SAFETY: the compiler's view loans provide the ranges documented above;
    // view_bytes avoids constructing a slice from an empty range's pointer.
    let found = unsafe {
        byte_scan::text_find_in(
            view_bytes(text as usize as u128 | u128::from(text_len) << 64),
            view_bytes(set as usize as u128 | u128::from(set_len) << 64),
            member != 0,
        )
    };
    found.map_or(-1, |index| index as i64)
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_bytes_item(
    owner: *const u8,
    i: i64,
    site: *const crate::Site,
) -> u64 {
    // SAFETY: as for `plenty_bytes_len`.
    unsafe {
        let bytes = (*owner.cast::<Storage>()).as_slice();
        u64::from(bytes[super::index(i, bytes.len(), site)])
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_bytes_set_item(
    owner: *mut u8,
    i: i64,
    value: u64,
    site: *const crate::Site,
) {
    // SAFETY: the caller holds an exclusive loan of a live storage owner.
    unsafe {
        let bytes = (*owner.cast::<Storage>()).as_mut_slice();
        let index = super::index(i, bytes.len(), site);
        bytes[index] = value as u8;
    }
}

/// `Bytes.push` (issue #389): the high word of the dispatcher's
/// `Result[(), AllocError]`, whose low word is zero in both cases.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_bytes_push(owner: *mut u8, value: u64) -> u64 {
    // SAFETY: the caller holds an exclusive loan of a live storage owner.
    let bytes = unsafe { &mut *owner.cast::<Storage>() };
    let pushed = bytes.reserve(1, true).map(|()| {
        bytes.extend_reserved(&[value as u8]);
        0
    });
    (result(pushed) >> 64) as u64
}

/// `FixedBytes.push`: append `value` if the length is below `limit`, which
/// std keeps at most the reserved capacity, and return 1; otherwise return 0.
/// One call replaces a length query and `plenty_bytes_push`'s reservation.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_bytes_push_within(
    owner: *mut u8,
    value: u64,
    limit: i64,
) -> u64 {
    // SAFETY: the caller holds an exclusive loan of a live storage owner.
    let bytes = unsafe { &mut *owner.cast::<Storage>() };
    if bytes.as_slice().len() as i64 >= limit {
        return 0;
    }
    if bytes.as_slice().len() >= bytes.capacity() {
        crate::fail("FixedBytes: push beyond its reserved storage");
    }
    bytes.extend_reserved(&[value as u8]);
    1
}

#[cfg(test)]
mod tests {
    mod selected;
    use super::*;

    struct Owner(u128);
    impl Drop for Owner {
        fn drop(&mut self) {
            // SAFETY: each test owner holds the sole count of live storage.
            unsafe { memory::plenty_release(self.0 as *mut Header) }
        }
    }

    unsafe fn run(op: i64, operands: [u128; 5]) -> u128 {
        unsafe { call(op, operands, std::ptr::null(), std::ptr::null()) }
    }

    fn bytes(owner: &Owner) -> &[u8] {
        // SAFETY: the owner outlives the returned view within each test.
        unsafe { (*(owner.0 as *const Storage)).as_slice() }
    }

    #[test]
    fn one_byte_per_element_and_exact_explicit_capacity() {
        unsafe {
            let owner = Owner(run(170, [64, 0, 0, 0, 0]));
            assert_eq!(run(171, [owner.0, 0, 0, 0, 0]), 0);
            assert_eq!(run(172, [owner.0, 0, 0, 0, 0]), 64);
            assert_eq!(size_of::<Storage>(), size_of::<Header>() + 24);
        }
    }

    #[test]
    fn a_static_copy_is_a_literal_that_releases_never_touch() {
        for length in [0usize, 1, 7, 8, 300] {
            let source: Vec<u8> = (0..length).map(|index| index as u8).collect();
            let text = to_static(&source).unwrap() as *mut strings::Text;
            drop(source);
            // SAFETY: the copy is never freed, so it outlives its source.
            unsafe {
                memory::plenty_retain(text.cast());
                memory::plenty_release(text.cast());
                memory::plenty_release(text.cast());
                assert_eq!(strings::byte_len(text), length as u64);
                let expected: Vec<u8> = (0..length).map(|index| index as u8).collect();
                assert_eq!(strings::heap_bytes(text), expected);
            }
        }
    }

    #[test]
    fn append_overwrite_and_resize_preserve_every_byte_value() {
        unsafe {
            let source = Owner(from_slice(&[0, 255, 0x80, b'\n', 0]).unwrap());
            let target = Owner(run(170, [0; 5]));
            let all = bytes(&source);
            assert_eq!(run(178, [target.0, view_operand(&all[1..4]), 0, 0, 0]), 0);
            assert_eq!(bytes(&target), [255, 0x80, b'\n']);
            assert_eq!(run(178, [target.0, view_operand(&[]), 0, 0, 0]), 0);
            assert_eq!(bytes(&target).len(), 3);
            assert_eq!(run(176, [target.0, 6, 7, 0, 0]), 0);
            assert_eq!(bytes(&target), [255, 0x80, b'\n', 7, 7, 7]);
            run(179, [target.0, 4, view_operand(&all[..2]), 0, 0]);
            assert_eq!(bytes(&target), [255, 0x80, b'\n', 7, 0, 255]);
            assert_eq!(run(176, [target.0, 1, 0, 0, 0]), 0);
            assert_eq!(bytes(&target), [255]);
            assert!(!equal(target.0, source.0));
            assert!(equal(target.0, target.0));
            let mut out = crate::render_buffer::Buffer::default();
            render(source.0, &mut out);
            assert_eq!(out.finish().unwrap(), br#"b"\x00\xff\x80\n\x00""#);
        }
    }

    #[test]
    fn scans_report_view_relative_indices_or_the_missing_sentinel() {
        const NONE: u128 = -1i64 as u128;
        unsafe {
            let text = b"key=\"a,b\";\r\nnext line";
            let data = view_operand(text);
            let tail = view_operand(&text[4..]);
            assert_eq!(run(230, [data, b'=' as u128, 0, 0, 0]), 3);
            assert_eq!(run(230, [tail, b'=' as u128, 0, 0, 0]), NONE);
            let set = view_operand(b",;");
            assert_eq!(run(231, [data, set, 1, 0, 0]), 6);
            assert_eq!(run(231, [view_operand(&text[7..]), set, 1, 0, 0]), 2);
            assert_eq!(run(231, [view_operand(&text[10..]), set, 1, 0, 0]), NONE);
            assert_eq!(run(231, [view_operand(&text[6..]), set, 0, 0, 0]), 1);
            assert_eq!(run(231, [data, data, 0, 0, 0]), NONE);
            let crlf = view_operand(b"\r\n");
            assert_eq!(run(232, [data, crlf, 0, 0, 0]), 10);
            assert_eq!(run(232, [view_operand(&text[..11]), crlf, 0, 0, 0]), NONE);
            assert_eq!(run(233, [data, b'e' as u128, 0, 0, 0]), 3);
            assert_eq!(run(234, [data, 10, crlf, 0, 0]), 1);
            assert_eq!(run(234, [data, 9, crlf, 0, 0]), 0);
            let len = text.len() as u128;
            assert_eq!(run(234, [data, len - 1, crlf, 0, 0]), 0);
            assert_eq!(run(234, [data, len, view_operand(&[]), 0, 0]), 1);
            let next = view_operand(b"next");
            assert_eq!(run(235, [data, 12, next, 0, 0]), 1);
            assert_eq!(run(235, [data, 13, next, 0, 0]), 0);
            let mixed: &[u8] = &[b'a', b'b', 0xc3, 0xa9, 0xff, b'c'];
            assert_eq!(run(236, [view_operand(mixed), 0, 0, 0, 0]), 2);
            assert_eq!(run(236, [view_operand(mixed), 1, 0, 0, 0]), 4);
            assert_eq!(run(236, [view_operand(&mixed[5..]), 1, 0, 0, 0]), 1);
            assert_eq!(run(236, [view_operand(&mixed[..3]), 1, 0, 0, 0]), 2);
        }
    }

    #[test]
    fn narrow_text_views_keep_scalar_offsets_and_accept_empty_ranges() {
        let source = "!é\0🙂;!".as_bytes();
        let text = &source[1..source.len() - 1];
        let scan = |set: &[u8], member| {
            // SAFETY: these shared slices outlive the call and text selects
            // scalar boundaries of the UTF-8 source.
            unsafe {
                plenty_text_view_find_in(
                    text.as_ptr(),
                    text.len() as u64,
                    set.as_ptr(),
                    set.len() as u64,
                    member,
                )
            }
        };
        assert_eq!(scan(b";", 1), 3);
        assert_eq!(scan(b"\0", 1), 1);
        assert_eq!(scan(b"!", 1), -1);
        assert_eq!(scan(b"\xc3\xa9", 1), -1);
        assert_eq!(scan(b"\0", 0), 0);
        assert_eq!(scan(b"", 1), -1);
        assert_eq!(scan(b"", 0), 0);
        // SAFETY: empty ranges need no dereferenceable address.
        assert_eq!(
            unsafe { plenty_text_view_find_in(std::ptr::null(), 0, std::ptr::null(), 0, 1) },
            -1
        );
    }

    #[test]
    fn strict_narrow_access_matches_dispatcher_for_every_byte() {
        // SAFETY: the sole owner outlives every call; no reference into its
        // buffer survives a mutable call.
        unsafe {
            let values: Vec<u8> = (0..=255).collect();
            let owner = Owner(from_slice(&values).unwrap());
            let pointer = owner.0 as *mut u8;
            for index in 0..256 {
                assert_eq!(
                    plenty_bytes_get(pointer, index),
                    run(173, [owner.0, index as u128, 0, 0, 0]) as u64
                );
                plenty_bytes_set(pointer, index, (255 - index) as u64);
                assert_eq!(
                    run(173, [owner.0, index as u128, 0, 0, 0]),
                    (255 - index) as u128
                );
                run(174, [owner.0, index as u128, index as u128, 0, 0]);
                assert_eq!(plenty_bytes_get(pointer, index), index as u64);
            }
            assert_eq!(bytes(&owner), values);
        }
    }

    #[test]
    fn fill_and_indexed_access_follow_list_index_rules() {
        unsafe {
            let owner = Owner(from_slice(&[1, 2, 3, 4, 5]).unwrap());
            assert_eq!(run(237, [owner.0, 1, 4, 9, 0]), 0);
            assert_eq!(bytes(&owner), [1, 9, 9, 9, 5]);
            assert_eq!(run(237, [owner.0, 5, 5, 0, 0]), 0);
            assert_eq!(run(238, [owner.0, 0, 0, 0, 0]), 1);
            assert_eq!(run(238, [owner.0, -1i64 as u128, 0, 0, 0]), 5);
            assert_eq!(run(238, [owner.0, -5i64 as u128, 0, 0, 0]), 1);
            assert_eq!(run(239, [owner.0, -2i64 as u128, 255, 0, 0]), 0);
            assert_eq!(bytes(&owner), [1, 9, 9, 255, 5]);
        }
    }

    #[test]
    fn copy_within_moves_overlapping_ranges_in_both_directions() {
        unsafe {
            let owner = Owner(from_slice(&[0, 1, 2, 3, 4, 5]).unwrap());
            // Toward the front, as buffer compaction does.
            assert_eq!(run(282, [owner.0, 2, 6, 0, 0]), 0);
            assert_eq!(bytes(&owner), [2, 3, 4, 5, 4, 5]);
            // Toward the back.
            assert_eq!(run(282, [owner.0, 0, 4, 2, 0]), 0);
            assert_eq!(bytes(&owner), [2, 3, 2, 3, 4, 5]);
            // An empty range may sit at the end.
            assert_eq!(run(282, [owner.0, 3, 3, 6, 0]), 0);
            assert_eq!(bytes(&owner), [2, 3, 2, 3, 4, 5]);
        }
    }

    #[test]
    fn text_conversion_validates_and_keeps_embedded_nul() {
        unsafe {
            let valid = "a\0é".as_bytes();
            let value = run(183, [view_operand(valid), 0, 0, 0, 0]);
            // Ok(Some(text)): the option tag sits above the result tag.
            assert_eq!(value >> 64, 2);
            let text = value as u64 as *const strings::Text;
            assert_eq!(strings::bytes(&text), valid);
            memory::plenty_release(text as *mut Header);
            // A view converts only its own bytes.
            let value = run(183, [view_operand(&valid[1..2]), 0, 0, 0, 0]);
            assert_eq!(value >> 64, 2);
            let text = value as u64 as *const strings::Text;
            assert_eq!(strings::bytes(&text), b"\0");
            memory::plenty_release(text as *mut Header);
            // Cutting the two-byte é in half is invalid.
            assert_eq!(run(183, [view_operand(&valid[..3]), 0, 0, 0, 0]), 0);
            assert_eq!(run(183, [view_operand(&[0xff, 0xfe]), 0, 0, 0, 0]), 0);
        }
    }

    #[test]
    fn impossible_sizes_fail_without_changing_the_buffer() {
        unsafe {
            let value = run(170, [i64::MAX as u128, 0, 0, 0, 0]);
            assert_eq!(value >> 64, (AllocError::OutOfMemory as u128) * 2 + 1);
            let owner = Owner(from_slice(b"ab").unwrap());
            let value = run(176, [owner.0, i64::MAX as u128, 0, 0, 0]);
            assert_eq!(value >> 64, (AllocError::OutOfMemory as u128) * 2 + 1);
            let value = run(175, [owner.0, i64::MAX as u128, 0, 0, 0]);
            assert_eq!(value >> 64, (AllocError::CapacityOverflow as u128) * 2 + 1);
            assert_eq!(run(172, [owner.0, 0, 0, 0, 0]), 2);
            assert_eq!(bytes(&owner), b"ab");
        }
    }
}
