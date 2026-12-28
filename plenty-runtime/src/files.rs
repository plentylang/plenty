//! Opaque, unbuffered file owners. No descriptor or Rust layout is public ABI.
use crate::aggregates::Type;
use crate::memory::{self, Header};
use crate::text_io::{self, Error, Kind, OpenMode};
use std::io::{Read, Seek, SeekFrom, Write};

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
type ActorWatchOwner = std::cell::Cell<u64>;
#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
)))]
type ActorWatchOwner = ();

#[repr(C)]
pub(crate) struct File {
    header: Header,
    ty: &'static Type,
    file: Option<std::fs::File>,
    #[cfg(all(windows, target_pointer_width = "64"))]
    pub(crate) network: Option<crate::aggregates::net::windows::NetworkFile>,
    // Only the actor owner thread reads or writes this hint. The descriptor
    // remains owned by this File and ordinary selectors ignore the hint.
    pub(crate) actor_watch_owner: ActorWatchOwner,
    writable: bool,
    readable: bool,
    skip_lf: bool,
    /// The write end of a child's stdin, or a socket: a reader that has gone
    /// must be an error value here, not a SIGPIPE that ends this program.
    pipe: bool,
}

/// Runs `write` with SIGPIPE blocked on this thread. The signal a failed
/// write raised is consumed before the mask is restored; one that was already
/// pending is left for whoever expects it.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub(crate) fn without_sigpipe<T>(write: impl FnOnce() -> std::io::Result<T>) -> std::io::Result<T> {
    // glibc's sigset_t is 1024 bits; signal 13 is bit 12 of the first word.
    type Set = [u64; 16];
    #[repr(C)]
    struct Timespec {
        seconds: i64,
        nanoseconds: i64,
    }
    unsafe extern "C" {
        fn pthread_sigmask(how: i32, set: *const Set, previous: *mut Set) -> i32;
        fn sigpending(set: *mut Set) -> i32;
        fn sigtimedwait(
            set: *const Set,
            info: *mut std::ffi::c_void,
            timeout: *const Timespec,
        ) -> i32;
    }
    const SIGPIPE: u64 = 1 << 12;
    const BROKEN_PIPE: i32 = 32;
    let mut only: Set = [0; 16];
    only[0] = SIGPIPE;
    let (mut pending, mut previous): (Set, Set) = ([0; 16], [0; 16]);
    let now = Timespec {
        seconds: 0,
        nanoseconds: 0,
    };
    // SAFETY: every set is a full sigset_t; SIG_BLOCK is 0 and SIG_SETMASK 2.
    unsafe {
        sigpending(&mut pending);
        pthread_sigmask(0, &only, &mut previous);
        let result = write();
        let raised = matches!(&result, Err(error) if error.raw_os_error() == Some(BROKEN_PIPE));
        if raised && pending[0] & SIGPIPE == 0 {
            sigtimedwait(&only, std::ptr::null_mut(), &now);
        }
        pthread_sigmask(2, &previous, std::ptr::null_mut());
        result
    }
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
pub(crate) fn without_sigpipe<T>(write: impl FnOnce() -> std::io::Result<T>) -> std::io::Result<T> {
    write()
}

pub(crate) fn open(path: &str, mode: &str, ty: &'static Type) -> Result<u128, Error> {
    open_bytes(path.as_bytes(), mode, ty)
}

pub(crate) fn open_bytes(path: &[u8], mode: &str, ty: &'static Type) -> Result<u128, Error> {
    let writable = mode != "r";
    let readable = mode == "r" || mode.ends_with('+');
    let mode = OpenMode::parse(mode).ok_or(Kind::InvalidMode)?;
    // Reserve the owner before opening/truncating anything. Path allocation in
    // open_file is also fallible and precedes the native open call.
    let pointer = memory::try_allocate::<File, u8>(0)?;
    match text_io::open_file_bytes(path, mode) {
        Ok(file) => {
            // SAFETY: fresh storage has the exact File layout and no prior value.
            unsafe {
                pointer.write(File {
                    header: Header::new(destroy),
                    ty,
                    file: Some(file),
                    #[cfg(all(windows, target_pointer_width = "64"))]
                    network: None,
                    writable,
                    readable,
                    actor_watch_owner: ActorWatchOwner::default(),
                    skip_lf: false,
                    pipe: false,
                });
            }
            crate::actor_heap::track_file(pointer);
            Ok(pointer as u128)
        }
        Err(error) => {
            // SAFETY: no File was initialized and no descriptor was returned.
            unsafe {
                memory::free::<File, u8>(pointer, 0);
            }
            Err(error)
        }
    }
}

/// Wraps an already open descriptor, such as one end of a child's pipe. A
/// failed owner allocation closes it.
pub(crate) fn adopt(file: std::fs::File, readable: bool, ty: &'static Type) -> Result<u128, Error> {
    prepare(readable, ty, || Ok(file))
}

/// Wraps a socket, which reads and writes through one descriptor. A peer that
/// has gone is an error value, as for a child's pipe. A failed owner
/// allocation closes the socket.
#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    target_pointer_width = "64"
))]
pub(crate) fn adopt_socket(file: std::fs::File, ty: &'static Type) -> Result<u128, Error> {
    let pointer = adopt(file, true, ty)?;
    // SAFETY: `adopt` initialized this owner and nothing else refers to it yet.
    unsafe {
        let owner = &mut *(pointer as *mut File);
        owner.writable = true;
        owner.pipe = true;
    }
    Ok(pointer)
}

#[cfg(all(windows, target_pointer_width = "64"))]
pub(crate) fn adopt_network(
    network: crate::aggregates::net::windows::NetworkFile,
    ty: &'static Type,
) -> Result<u128, Error> {
    let pointer = memory::try_allocate::<File, u8>(0)?;
    let writable = matches!(
        network,
        crate::aggregates::net::windows::NetworkFile::Stream(_)
    );
    unsafe {
        pointer.write(File {
            header: Header::new(destroy),
            ty,
            file: None,
            network: Some(network),
            writable,
            readable: true,
            actor_watch_owner: ActorWatchOwner::default(),
            skip_lf: false,
            pipe: false,
        })
    };
    crate::actor_heap::track_file(pointer);
    Ok(pointer as u128)
}

/// Wraps a regular file opened for reading and writing, such as an unnamed
/// temporary file that is written and then read back.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub(crate) fn adopt_read_write(file: std::fs::File, ty: &'static Type) -> Result<u128, Error> {
    prepare_read_write(ty, || Ok(file))
}

/// Reserve a read/write owner before creating a named file, so allocation
/// failure cannot leave a file behind without returning its owner.
pub(crate) fn prepare_read_write(
    ty: &'static Type,
    open: impl FnOnce() -> Result<std::fs::File, Error>,
) -> Result<u128, Error> {
    let pointer = prepare(true, ty, open)?;
    // SAFETY: `prepare` initialized this owner and nothing else refers to it yet.
    unsafe {
        let owner = &mut *(pointer as *mut File);
        owner.writable = true;
        owner.pipe = false;
    }
    Ok(pointer)
}

/// Reserve owner storage before a filesystem operation creates a named object.
pub(crate) fn prepare(
    readable: bool,
    ty: &'static Type,
    open: impl FnOnce() -> Result<std::fs::File, Error>,
) -> Result<u128, Error> {
    let pointer = memory::try_allocate::<File, u8>(0)?;
    let file = match open() {
        Ok(file) => file,
        Err(error) => {
            // SAFETY: this allocation has not been initialized yet.
            unsafe { memory::free::<File, u8>(pointer, 0) };
            return Err(error);
        }
    };
    // SAFETY: fresh storage has the exact File layout and no prior value.
    unsafe {
        pointer.write(File {
            file: Some(file),
            ..File::empty(ty, readable)
        })
    };
    crate::actor_heap::track_file(pointer);
    Ok(pointer as u128)
}

impl File {
    fn empty(ty: &'static Type, readable: bool) -> Self {
        Self {
            header: Header::new(destroy),
            ty,
            file: None,
            #[cfg(all(windows, target_pointer_width = "64"))]
            network: None,
            writable: !readable,
            readable,
            actor_watch_owner: ActorWatchOwner::default(),
            skip_lf: false,
            pipe: !readable,
        }
    }
}

/// Reserve the actor cleanup entry before removing a connection from the listen queue.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub(crate) fn prepare_accepted_socket(
    ty: &'static Type,
    accept: impl FnOnce() -> Result<std::fs::File, Error>,
) -> Result<u128, Error> {
    // Outside actor heaps an empty queue is an allocation-free WouldBlock.
    if !crate::actor_heap::file_cleanup_required() {
        return adopt_socket(accept()?, ty);
    }
    let pointer = memory::try_allocate::<File, u8>(0)?;
    // SAFETY: a registered owner must be valid for abandonment even before accept.
    unsafe {
        pointer.write(File {
            writable: true,
            pipe: true,
            ..File::empty(ty, true)
        })
    };
    let result = if crate::actor_heap::track_file(pointer) {
        accept()
    } else {
        Err(std::io::Error::from_raw_os_error(libc::EMFILE).into())
    };
    match result {
        Ok(file) => {
            // SAFETY: this worker still owns the unpublished handle.
            unsafe { (*pointer).file = Some(file) };
            Ok(pointer as u128)
        }
        Err(error) => {
            // SAFETY: the initialized owner holds no descriptor. Destroy
            // also releases the cleanup entry if the syscall failed.
            unsafe { destroy(pointer.cast()) };
            Err(error)
        }
    }
}

/// A separately owned, close-on-exec copy sharing the open file description.
#[cfg(all(
    any(windows, target_os = "linux", target_os = "macos"),
    target_pointer_width = "64"
))]
pub(crate) unsafe fn duplicate(pointer: *const File, ty: &'static Type) -> Result<u128, Error> {
    // SAFETY: the compiler holds a shared File loan through this operation.
    let source = unsafe { &*pointer };
    let file = source.file.as_ref().ok_or(Kind::Closed)?;
    let copy = prepare(source.readable, ty, || Ok(file.try_clone()?))?;
    // SAFETY: prepare returned a newly initialized owner, still private here.
    let owner = unsafe { &mut *(copy as *mut File) };
    owner.writable = source.writable;
    owner.pipe = source.pipe;
    owner.skip_lf = source.skip_lf;
    Ok(copy)
}

#[cfg(all(windows, target_pointer_width = "64"))]
impl File {
    pub(crate) fn held(&self) -> Result<&std::fs::File, Error> {
        self.file.as_ref().ok_or_else(|| Kind::Closed.into())
    }
}

#[cfg(all(windows, target_pointer_width = "64"))]
pub(crate) unsafe fn try_lock(pointer: *const File, exclusive: bool) -> Result<bool, Error> {
    // SAFETY: the caller holds a live File loan throughout the operation.
    let file = unsafe { &*pointer }.file.as_ref().ok_or(Kind::Closed)?;
    let result = if exclusive {
        file.try_lock()
    } else {
        file.try_lock_shared()
    };
    match result {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
    }
}

/// Windows child protocols receive a native HANDLE value. Kernel handles
/// are interoperable between 32- and 64-bit processes via their low 32 bits.
#[cfg(all(windows, target_pointer_width = "64"))]
pub(crate) unsafe fn descriptor(pointer: *const File) -> Result<i32, Error> {
    use std::os::windows::io::AsRawHandle;
    Ok(unsafe { &*pointer }.held()?.as_raw_handle() as usize as i32)
}

/// Borrow only the descriptor; directory-relative operations never change a
/// file cursor or outlive the compiler's shared loan.
#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    target_pointer_width = "64"
))]
pub(crate) unsafe fn descriptor(pointer: *const File) -> Result<i32, Error> {
    use std::os::fd::AsRawFd;
    unsafe {
        (*pointer)
            .file
            .as_ref()
            .map(AsRawFd::as_raw_fd)
            .ok_or_else(|| Kind::Closed.into())
    }
}

/// A close-on-exec duplicate of the descriptor for a child's standard
/// stream: `write` streams need a writable file, stdin a readable one. The
/// duplicate shares the open file description, so offsets and append mode
/// are shared too.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub(crate) unsafe fn child_stream(
    pointer: *const File,
    write: bool,
) -> Result<std::fs::File, Error> {
    // SAFETY: the caller supplies a live borrowed file owner.
    let owner = unsafe { &*pointer };
    let file = owner.file.as_ref().ok_or(Kind::Closed)?;
    match (write, owner.writable, owner.readable) {
        (true, false, _) => Err(Kind::NotWritable.into()),
        (false, _, false) => Err(Kind::NotReadable.into()),
        _ => Ok(file.try_clone()?),
    }
}

/// One `ppoll` on the descriptor for at most `timeout` nanoseconds. Interest
/// bit 0 asks for input, bit 1 for output. The result has bit 0 readable,
/// bit 1 writable, bit 2 hang-up and bit 3 error; zero means the timeout
/// elapsed. Deadlines, retries and cancellation are std.ready policy.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub(crate) unsafe fn wait_ready(
    pointer: *const File,
    interest: u8,
    timeout: u64,
) -> Result<u128, Error> {
    if interest == 0 || interest > 3 {
        return Err(Kind::InvalidInput.into());
    }
    // SAFETY: the caller holds a live shared loan of the file.
    let fd = unsafe { descriptor(pointer)? };
    let flags = if interest & 1 != 0 { libc::POLLIN } else { 0 }
        | if interest & 2 != 0 { libc::POLLOUT } else { 0 };
    Ok(readiness_bits(poll_descriptor(fd, flags, -1, timeout)?))
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub(crate) fn readiness_bits(events: i16) -> u128 {
    [
        (libc::POLLIN, 1),
        (libc::POLLOUT, 2),
        (libc::POLLHUP, 4),
        (libc::POLLERR, 8),
    ]
    .into_iter()
    .filter(|(flag, _)| events & flag != 0)
    .fold(0, |bits, (_, bit)| bits | bit)
}

/// The caller keeps both descriptors open (a negative wake fd is ignored).
/// A ready token or elapsed timeout returns zero unless the I/O is also ready.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub(crate) fn poll_descriptor(
    fd: i32,
    events: i16,
    wake_fd: i32,
    timeout: u64,
) -> Result<i16, Error> {
    let probe = |nanos: u64| -> Result<(i16, bool), Error> {
        let mut entries = [
            libc::pollfd {
                fd,
                events,
                revents: 0,
            },
            libc::pollfd {
                fd: wake_fd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let span = libc::timespec {
            tv_sec: (nanos / 1_000_000_000) as _,
            tv_nsec: (nanos % 1_000_000_000) as _,
        };
        // SAFETY: ppoll borrows the initialized entries only for this call.
        if unsafe { libc::ppoll(entries.as_mut_ptr(), 2, &span, std::ptr::null()) } < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if entries[0].revents & libc::POLLNVAL != 0 {
            return Err(Kind::Closed.into());
        }
        Ok((entries[0].revents, entries[1].revents != 0))
    };
    if timeout != 0 && crate::actor_heap::running() {
        let (ready, cancelled) = probe(0)?;
        if ready != 0 || cancelled {
            return Ok(ready);
        }
        crate::actor_heap::park_io(fd, events, wake_fd, timeout)?;
        // Readiness can change while another actor runs. The Plenty caller
        // retries against its original deadline and cancellation token.
        return Ok(probe(0)?.0);
    }
    Ok(probe(timeout)?.0)
}

#[cfg(all(target_os = "macos", target_pointer_width = "64"))]
pub(crate) unsafe fn wait_ready(
    pointer: *const File,
    interest: u8,
    timeout: u64,
) -> Result<u128, Error> {
    if !(1..=3).contains(&interest) {
        return Err(Kind::InvalidInput.into());
    }
    let mut entry = libc::pollfd {
        fd: unsafe { descriptor(pointer)? },
        events: (if interest & 1 != 0 { libc::POLLIN } else { 0 })
            | (if interest & 2 != 0 { libc::POLLOUT } else { 0 }),
        revents: 0,
    };
    // poll uses milliseconds. Round up sub-millisecond deadlines, and let
    // the caller recheck its absolute deadline after a bounded native wait.
    let ms = timeout.div_ceil(1_000_000).min(i32::MAX as u64) as i32;
    if unsafe { libc::poll(&mut entry, 1, ms) } < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    if entry.revents & libc::POLLNVAL != 0 {
        return Err(Kind::Closed.into());
    }
    let mut ready = 0;
    for (flag, bit) in [
        (libc::POLLIN, 1),
        (libc::POLLOUT, 2),
        (libc::POLLHUP, 4),
        (libc::POLLERR, 8),
    ] {
        if entry.revents & flag != 0 {
            ready |= bit;
        }
    }
    Ok(ready)
}

#[cfg(all(windows, target_pointer_width = "64"))]
pub(crate) unsafe fn wait_ready(
    pointer: *const File,
    interest: u8,
    timeout: u64,
) -> Result<u128, Error> {
    let owner = unsafe { &*pointer };
    match &owner.network {
        Some(network) => network.wait(interest, timeout),
        None if owner.file.is_none() => Err(Kind::Closed.into()),
        None => Err(Kind::Unsupported.into()),
    }
}

#[cfg(not(all(
    any(target_os = "linux", target_os = "macos", windows),
    target_pointer_width = "64"
)))]
pub(crate) unsafe fn wait_ready(_: *const File, _: u8, _: u64) -> Result<u128, Error> {
    Err(Kind::Unsupported.into())
}

pub(crate) unsafe fn close(pointer: *mut File) -> Result<u128, Error> {
    // SAFETY: the compiler holds exclusive access and supplies a live owner.
    // Taking first makes repeated close and destruction safe, even after error.
    crate::actor_heap::untrack_file(pointer);
    #[cfg(all(windows, target_pointer_width = "64"))]
    drop(unsafe { (*pointer).network.take() });
    if let Some(file) = unsafe { (*pointer).file.take() } {
        text_io::close(file)?;
    }
    Ok(0)
}

pub(crate) unsafe fn closed(pointer: *const File) -> bool {
    // SAFETY: caller holds a live shared or exclusive loan.
    #[cfg(all(windows, target_pointer_width = "64"))]
    if unsafe { (*pointer).network.is_some() } {
        return false;
    }
    unsafe { (*pointer).file.is_none() }
}

pub(crate) unsafe fn read(pointer: *mut File) -> Result<u128, Error> {
    // SAFETY: the compiler supplies a live exclusively borrowed owner.
    let owner = unsafe { &mut *pointer };
    let file = owner.file.as_mut().ok_or(Kind::Closed)?;
    if !owner.readable {
        return Err(Kind::NotReadable.into());
    }
    Ok(text_io::read_remaining(file, &mut owner.skip_lf)? as u128)
}

pub(crate) unsafe fn readline(pointer: *mut File) -> Result<u128, Error> {
    // SAFETY: the compiler supplies a live exclusively borrowed owner.
    let owner = unsafe { &mut *pointer };
    let file = owner.file.as_mut().ok_or(Kind::Closed)?;
    if !owner.readable {
        return Err(Kind::NotReadable.into());
    }
    Ok(text_io::read_file_line(file, &mut owner.skip_lf)? as u128)
}

pub(crate) unsafe fn read_sized(pointer: *mut File, count: i64, line: bool) -> Result<u128, Error> {
    // SAFETY: the compiler supplies a live exclusively borrowed owner.
    let owner = unsafe { &mut *pointer };
    let file = owner.file.as_mut().ok_or(Kind::Closed)?;
    if !owner.readable {
        return Err(Kind::NotReadable.into());
    }
    if count < 0 {
        if line {
            return Ok(text_io::read_file_line(file, &mut owner.skip_lf)? as u128);
        }
        return Ok(text_io::read_remaining(file, &mut owner.skip_lf)? as u128);
    }
    Ok(text_io::read_chars(file, &mut owner.skip_lf, count as u64, line)? as u128)
}

pub(crate) unsafe fn readlines(pointer: *mut File, ty: &'static Type) -> Result<u128, Error> {
    // SAFETY: compiler supplies exclusive File access and list[str] metadata.
    let owner = unsafe { &mut *pointer };
    let file = owner.file.as_mut().ok_or(Kind::Closed)?;
    if !owner.readable {
        return Err(Kind::NotReadable.into());
    }
    unsafe { crate::aggregates::try_reader_lines(file, &mut owner.skip_lf, ty) }
}

pub(crate) unsafe fn write(pointer: *mut File, text: &str) -> Result<u128, Error> {
    // SAFETY: the compiler supplies a live exclusively borrowed owner; no user
    // callback runs during writing. Validate state even for an empty string.
    let owner = unsafe { &mut *pointer };
    let file = owner.file.as_mut().ok_or(Kind::Closed)?;
    if !owner.writable {
        return Err(Kind::NotWritable.into());
    }
    if !text.is_empty() {
        owner.skip_lf = false;
    }
    if owner.pipe {
        without_sigpipe(|| file.write_all(text.as_bytes()))?;
    } else {
        file.write_all(text.as_bytes())?;
    }
    Ok(text.chars().count() as u128)
}

pub(crate) unsafe fn capability(pointer: *const File, write: bool) -> Result<u128, Error> {
    // SAFETY: capability queries only inspect a live shared owner.
    let owner = unsafe { &*pointer };
    if owner.file.is_none() {
        return Err(Kind::Closed.into());
    }
    Ok(if write {
        owner.writable
    } else {
        owner.readable
    } as u128)
}

pub(crate) unsafe fn tell(pointer: *mut File) -> Result<u128, Error> {
    // SAFETY: the caller holds exclusive access to a live File owner.
    let owner = unsafe { &mut *pointer };
    let file = owner.file.as_mut().ok_or(Kind::Closed)?;
    let offset = file.stream_position()?;
    if offset > u64::MAX >> 1 {
        return Err(Kind::InvalidInput.into());
    }
    // Text cookies reserve one bit for pending universal-newline state.
    Ok(((offset << 1) | u64::from(owner.skip_lf)) as u128)
}

pub(crate) unsafe fn seek(pointer: *mut File, cookie: u64) -> Result<u128, Error> {
    // SAFETY: the caller holds exclusive access to a live File owner.
    let owner = unsafe { &mut *pointer };
    let file = owner.file.as_mut().ok_or(Kind::Closed)?;
    file.seek(SeekFrom::Start(cookie >> 1))?;
    // Preserve decoder state on failed seeks; replace it only after success.
    owner.skip_lf = cookie & 1 != 0;
    Ok(0)
}

/// Receive once from a live, exclusively borrowed socket. MSG_DONTWAIT
/// applies to this operation even if the native descriptor is blocking.
/// An ordinary file fails with ENOTSOCK before the kernel attempts a read.
#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    target_pointer_width = "64"
))]
pub(crate) unsafe fn socket_read_now(pointer: *mut File, data: &mut [u8]) -> Result<u128, Error> {
    let fd = unsafe { descriptor(pointer)? };
    if data.is_empty() {
        return Ok(0);
    }
    // SAFETY: fd stays open and data borrows the entire writable range.
    let count = unsafe { libc::recv(fd, data.as_mut_ptr().cast(), data.len(), libc::MSG_DONTWAIT) };
    if count < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(count as u128)
}

/// Send once without waiting for space or raising SIGPIPE on a closed peer.
#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    target_pointer_width = "64"
))]
pub(crate) unsafe fn socket_write_now(pointer: *mut File, data: &[u8]) -> Result<u128, Error> {
    let fd = unsafe { descriptor(pointer)? };
    if data.is_empty() {
        return Ok(0);
    }
    #[cfg(target_os = "macos")]
    {
        // XNU's sosendcheck can wait for buffer space despite MSG_DONTWAIT.
        // std.net opens its TCP sockets with O_NONBLOCK. Reject a blocking
        // descriptor here without changing the mode shared by its aliases.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if flags & libc::O_NONBLOCK == 0 {
            return Err(Kind::InvalidInput.into());
        }
    }
    // SAFETY: fd stays open and the input view is valid for this send.
    let count = unsafe {
        libc::send(
            fd,
            data.as_ptr().cast(),
            data.len(),
            libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
        )
    };
    if count < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(count as u128)
}

// Only the private resolver pipe and sockets opened in nonblocking mode
// enter NetworkFile. A regular file cannot reach either operation.
#[cfg(all(windows, target_pointer_width = "64"))]
pub(crate) unsafe fn socket_read_now(pointer: *mut File, data: &mut [u8]) -> Result<u128, Error> {
    let owner = unsafe { &mut *pointer };
    let network = owner.network.as_mut().ok_or(if owner.file.is_some() {
        Kind::InvalidInput
    } else {
        Kind::Closed
    })?;
    if data.is_empty() {
        return Ok(0);
    }
    Ok(network.read_now(data)? as u128)
}

#[cfg(all(windows, target_pointer_width = "64"))]
pub(crate) unsafe fn socket_write_now(pointer: *mut File, data: &[u8]) -> Result<u128, Error> {
    let owner = unsafe { &mut *pointer };
    let network = owner.network.as_mut().ok_or(if owner.file.is_some() {
        Kind::InvalidInput
    } else {
        Kind::Closed
    })?;
    if data.is_empty() {
        return Ok(0);
    }
    Ok(network.write(data)? as u128)
}

#[cfg(not(all(
    any(target_os = "linux", target_os = "macos", windows),
    target_pointer_width = "64"
)))]
pub(crate) unsafe fn socket_read_now(_: *mut File, _: &mut [u8]) -> Result<u128, Error> {
    Err(Kind::Unsupported.into())
}

#[cfg(not(all(
    any(target_os = "linux", target_os = "macos", windows),
    target_pointer_width = "64"
)))]
pub(crate) unsafe fn socket_write_now(_: *mut File, _: &[u8]) -> Result<u128, Error> {
    Err(Kind::Unsupported.into())
}

/// One native read; a short count is success and zero is end of input. An
/// interrupted call surfaces as its OS error so `std.io` owns the retry policy.
pub(crate) unsafe fn read_bytes(pointer: *mut File, target: &mut [u8]) -> Result<u128, Error> {
    // SAFETY: the compiler supplies a live exclusively borrowed owner.
    let owner = unsafe { &mut *pointer };
    #[cfg(all(windows, target_pointer_width = "64"))]
    if let Some(network) = &mut owner.network {
        return Ok(network.read(target)? as u128);
    }
    let file = owner.file.as_mut().ok_or(Kind::Closed)?;
    if !owner.readable {
        return Err(Kind::NotReadable.into());
    }
    let count = file.read(target)?;
    // Byte transfers carry no pending newline translation.
    owner.skip_lf = false;
    Ok(count as u128)
}

/// One native write, which may accept only a prefix of `source`.
pub(crate) unsafe fn write_bytes(pointer: *mut File, source: &[u8]) -> Result<u128, Error> {
    // SAFETY: the compiler supplies a live exclusively borrowed owner.
    let owner = unsafe { &mut *pointer };
    #[cfg(all(windows, target_pointer_width = "64"))]
    if let Some(network) = &mut owner.network {
        return Ok(network.write(source)? as u128);
    }
    let file = owner.file.as_mut().ok_or(Kind::Closed)?;
    if !owner.writable {
        return Err(Kind::NotWritable.into());
    }
    let count = if owner.pipe {
        without_sigpipe(|| file.write(source))?
    } else {
        file.write(source)?
    };
    owner.skip_lf = false;
    Ok(count as u128)
}

/// Byte-offset seek: `whence` 0 is the start, 1 the cursor, 2 the end.
pub(crate) unsafe fn seek_bytes(
    pointer: *mut File,
    whence: u8,
    offset: i64,
) -> Result<u128, Error> {
    // SAFETY: the caller holds exclusive access to a live File owner.
    let owner = unsafe { &mut *pointer };
    let file = owner.file.as_mut().ok_or(Kind::Closed)?;
    let target = match whence {
        0 => SeekFrom::Start(u64::try_from(offset).map_err(|_| Kind::InvalidInput)?),
        1 => SeekFrom::Current(offset),
        2 => SeekFrom::End(offset),
        _ => return Err(Kind::InvalidInput.into()),
    };
    let position = file.seek(target)?;
    owner.skip_lf = false;
    i64::try_from(position)
        .map(|position| position as u128)
        .map_err(|_| Kind::InvalidInput.into())
}

pub(crate) unsafe fn flush(pointer: *mut File, durable: bool) -> Result<u128, Error> {
    // SAFETY: the compiler holds exclusive access for this operation.
    let file = unsafe { &mut (*pointer).file };
    let file = file.as_mut().ok_or(Kind::Closed)?;
    if durable {
        file.sync_all()?;
    } else {
        file.flush()?;
    }
    Ok(0)
}

pub(crate) unsafe fn truncate(pointer: *mut File, size: Option<i64>) -> Result<u128, Error> {
    // SAFETY: a live exclusively borrowed owner is supplied by the compiler.
    let owner = unsafe { &mut *pointer };
    let file = owner.file.as_mut().ok_or(Kind::Closed)?;
    if !owner.writable {
        return Err(Kind::NotWritable.into());
    }
    let size = match size {
        Some(size) => u64::try_from(size).map_err(|_| Kind::InvalidInput)?,
        None => file.stream_position()?,
    };
    if size > i64::MAX as u64 {
        return Err(Kind::InvalidInput.into());
    }
    file.set_len(size)?;
    Ok(size as u128)
}

/// Closes the descriptor of an owner whose actor heap is being discarded. No
/// destructor runs and the storage is not freed: the heap's pages are
/// released as a whole. Returns whether a descriptor was open.
///
/// # Safety
/// `pointer` is a tracked owner in a live heap that no handler is using.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(crate) unsafe fn abandon(pointer: *mut File) -> bool {
    // SAFETY: as the caller guarantees.
    unsafe { (*pointer).file.take() }.is_some()
}

unsafe extern "C" fn destroy(pointer: *mut Header) {
    let file = pointer.cast::<File>();
    crate::actor_heap::untrack_file(file);
    // SAFETY: the reference count reached zero. Rust's sole descriptor owner
    // closes on drop; drop cannot report close errors. Storage is freed once.
    unsafe {
        std::ptr::drop_in_place(file);
        memory::free::<File, u8>(file, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    static TYPE: Type = Type {
        inline_range: false,
        inline_bytes: 0,
        kind: b'F',
        affine: true,
        reflexive: true,
        key: None,
        value: None,
        name: "",
        variants: &[],
        drop: None,
        wrapper: None,
        plan: None,
        redacted: false,
        transparent: false,
        keyed: 0,
        decimal_key: false,
        debug: None,
        display: None,
        selected_debug: None,
        compare: None,
        replaces_equality: false,
        ownerless: false,
        quantity: None,
        finite: None,
        destroy: None,
        array: None,
    };

    #[test]
    fn closed_owner_retains_releases_and_closes_without_a_descriptor() {
        let pointer = memory::try_allocate::<File, u8>(0).unwrap();
        // SAFETY: model a previously closed owner; each retain is paired with
        // one release, and no access occurs after the final release.
        unsafe {
            pointer.write(File {
                header: Header::new(destroy),
                ty: &TYPE,
                file: None,
                #[cfg(all(windows, target_pointer_width = "64"))]
                network: None,
                writable: false,
                readable: true,
                actor_watch_owner: ActorWatchOwner::default(),
                skip_lf: false,
                pipe: false,
            });
            memory::plenty_retain(pointer.cast());
            memory::plenty_release(pointer.cast());
            assert!(closed(pointer));
            assert_eq!(close(pointer).unwrap(), 0);
            memory::plenty_release(pointer.cast());
        }
    }

    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64"
    ))]
    #[test]
    fn socket_attempts_do_not_wait_after_stale_readiness_or_a_full_send_buffer() {
        use std::io::{Read, Write};
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixStream;
        use std::sync::mpsc;
        use std::time::Duration;

        let (reader, mut peer) = UnixStream::pair().unwrap();
        let mode = reader.try_clone().unwrap();
        let mut owner = File {
            header: Header::new(destroy),
            ty: &TYPE,
            file: Some(std::fs::File::from(OwnedFd::from(reader))),
            writable: true,
            readable: true,
            actor_watch_owner: ActorWatchOwner::default(),
            skip_lf: false,
            pipe: true,
        };
        let would_block =
            |e: &Error| matches!(e, Error::System(e) if e.kind() == std::io::ErrorKind::WouldBlock);
        peer.write_all(b"a").unwrap();
        let mut byte = [0];
        // SAFETY: this test owns the live File and both transfer buffers.
        unsafe {
            assert_ne!(wait_ready(&owner, 1, 0).unwrap() & 1, 0);
            assert_eq!(socket_read_now(&mut owner, &mut byte).unwrap(), 1);
            assert_eq!(&byte, b"a");
            assert_eq!(socket_read_now(&mut owner, &mut []).unwrap(), 0);
            assert_eq!(socket_write_now(&mut owner, &[]).unwrap(), 0);
            // Ensure a broken implementation gets a byte instead of hanging
            // the suite. A genuine one-attempt receive returns WouldBlock.
            let (done, guard) = mpsc::channel();
            std::thread::scope(|scope| {
                let peer = &mut peer;
                scope.spawn(move || {
                    if guard.recv_timeout(Duration::from_secs(2)).is_err() {
                        peer.write_all(b"b").unwrap();
                    }
                });
                let result = socket_read_now(&mut owner, &mut byte);
                done.send(()).ok();
                assert!(result.as_ref().is_err_and(would_block));
            });
            // A normal std.net socket accepts writes until its buffer fills.
            mode.set_nonblocking(true).unwrap();
            assert_eq!(socket_write_now(&mut owner, b"x").unwrap(), 1);
            let block = [0u8; 8192];
            loop {
                match socket_write_now(&mut owner, &block) {
                    Ok(n) => assert_ne!(n, 0),
                    Err(e) if would_block(&e) => break,
                    result => panic!("unexpected send result: {result:?}"),
                }
            }
            mode.set_nonblocking(false).unwrap();
            // Backstop the blocking-descriptor probe even if closing the
            // peer fails to wake the send on this kernel.
            mode.set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let (done, guard) = mpsc::channel();
            std::thread::scope(|scope| {
                scope.spawn(move || {
                    let result = guard.recv_timeout(Duration::from_secs(2));
                    drop(peer);
                    result.expect("send waited for the peer to close");
                });
                let result = socket_write_now(&mut owner, &block);
                done.send(()).ok();
                #[cfg(target_os = "linux")]
                assert!(result.as_ref().is_err_and(would_block));
                #[cfg(target_os = "macos")]
                assert!(matches!(result, Err(Error::Kind(Kind::InvalidInput))));
            });
            mode.set_nonblocking(true).unwrap();
            assert!(matches!(
                socket_write_now(&mut owner, b"a"),
                Err(Error::System(_))
            ));
            // A regular descriptor must fail without consuming the byte.
            let (pipe, mut writer) = std::io::pipe().unwrap();
            writer.write_all(b"p").unwrap();
            drop(writer);
            owner.file = Some(std::fs::File::from(OwnedFd::from(pipe)));
            assert!(socket_read_now(&mut owner, &mut byte).is_err());
            assert!(socket_write_now(&mut owner, b"a").is_err());
            owner.file.as_ref().unwrap().read_exact(&mut byte).unwrap();
            assert_eq!(&byte, b"p");
        }
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn wait_ready_reports_timeout_input_hangup_and_closed_owners() {
        use std::io::{Read, Write};
        let (reader, mut writer) = std::io::pipe().unwrap();
        let mut owner = File {
            header: Header::new(destroy),
            ty: &TYPE,
            file: Some(std::fs::File::from(std::os::fd::OwnedFd::from(reader))),
            writable: false,
            readable: true,
            actor_watch_owner: ActorWatchOwner::default(),
            skip_lf: false,
            pipe: true,
        };
        let invalid = |error: Error| matches!(error, Error::Kind(Kind::InvalidInput));
        let closed = |error: Error| matches!(error, Error::Kind(Kind::Closed));
        // SAFETY: the owner is a live local for every call.
        unsafe {
            assert_eq!(wait_ready(&owner, 1, 1_000_000).ok(), Some(0));
            writer.write_all(b"x").unwrap();
            assert_eq!(wait_ready(&owner, 1, 1_000_000).ok(), Some(1));
            // Drain the byte so readable input cannot end the hangup wait early.
            owner.file.as_ref().unwrap().read_exact(&mut [0]).unwrap();
            drop(writer);
            // A concurrent fork can inherit the writer until exec closes it.
            assert_eq!(wait_ready(&owner, 1, 1_000_000_000).ok(), Some(4));
            assert!(wait_ready(&owner, 0, 0).is_err_and(invalid));
            owner.file = None;
            assert!(wait_ready(&owner, 1, 0).is_err_and(closed));
        }
    }
}
