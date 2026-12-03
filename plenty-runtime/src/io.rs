use crate::strings::{self, Text};
use std::io::{IsTerminal, Write};

pub(crate) fn is_terminal(stream: u8) -> bool {
    match stream {
        0 => std::io::stdin().is_terminal(),
        1 => std::io::stdout().is_terminal(),
        2 => std::io::stderr().is_terminal(),
        _ => false,
    }
}

/// Prepare a terminal for ANSI escapes. A caller that explicitly forces ANSI
/// output can still write escapes to a pipe or a file.
#[cfg(not(windows))]
pub(crate) fn enable_ansi_stdout() -> bool {
    is_terminal(1)
}

#[cfg(windows)]
pub(crate) fn enable_ansi_stdout() -> bool {
    use std::os::windows::io::AsRawHandle;

    const ENABLE_PROCESSED_OUTPUT: u32 = 0x0001;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;
    const FILE_TYPE_PIPE: u32 = 3;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileType(handle: std::os::windows::io::RawHandle) -> u32;
        fn GetConsoleMode(handle: std::os::windows::io::RawHandle, mode: *mut u32) -> i32;
        fn SetConsoleMode(handle: std::os::windows::io::RawHandle, mode: u32) -> i32;
    }

    let stdout = std::io::stdout();
    if !stdout.is_terminal() {
        return false;
    }
    let _guard = stdout.lock();
    let handle = stdout.as_raw_handle();
    let mut mode = 0;
    // SAFETY: stdout supplies the OS handle. GetConsoleMode only writes to
    // mode during the call. The console functions borrow the handle.
    unsafe {
        if GetConsoleMode(handle, &mut mode) == 0 {
            // Rust also recognizes MSYS/Cygwin PTY pipes as terminals.
            return GetFileType(handle) == FILE_TYPE_PIPE;
        }
        let enabled_mode = mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
        mode == enabled_mode || SetConsoleMode(handle, enabled_mode) != 0
    }
}

/// `IoError` has nine variants, so its tag is wider than the one bit `wrap`
/// writes. Must match the variant count in the compiler's `sum::io_error`.
const IO_ERROR_TAG_BITS: u32 = 4;

pub(crate) fn io_error(payload: u128, tag: u64) -> u128 {
    (payload & u64::MAX as u128) | ((((payload >> 64) << IO_ERROR_TAG_BITS) | tag as u128) << 64)
}

pub(crate) fn system_error(error: std::io::Error) -> u128 {
    use crate::text_io::Kind;
    match error.raw_os_error() {
        Some(code) => io_error(code as u32 as u128, 0),
        // std reports a few conditions, such as a short write, without a code.
        None => {
            let kind = match error.kind() {
                std::io::ErrorKind::InvalidInput => Kind::InvalidInput,
                std::io::ErrorKind::Unsupported => Kind::Unsupported,
                _ => Kind::Other,
            };
            io_error(0, kind as u64)
        }
    }
}

pub(crate) fn io_result(result: std::io::Result<u128>) -> u128 {
    use crate::aggregates::wrap;
    match result {
        Ok(value) => wrap(value, 0),
        Err(error) => wrap(system_error(error), 1),
    }
}

/// Standard error written through its descriptor. Rust's `Stderr` reports
/// EBADF (fd 2 closed or opened read-only) as a complete write; this writer
/// returns it. Standard error is unbuffered in Rust too, so bypassing it
/// preserves output order. The held lock serializes with Rust's own users,
/// such as caller-location prefixes.
pub(crate) struct Stderr {
    _lock: std::io::StderrLock<'static>,
}

pub(crate) fn stderr() -> Stderr {
    Stderr {
        _lock: std::io::stderr().lock(),
    }
}

impl Write for Stderr {
    /// One `write(2)` call: a short count and EINTR (as `Interrupted`) reach
    /// the caller, so `write_all` and the reporting loop keep their retries.
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn write(fd: i32, buffer: *const std::ffi::c_void, count: usize) -> isize;
            }
            let count = bytes.len().min(isize::MAX as usize);
            // SAFETY: the slice is readable for `count` bytes. The process
            // owns fd 2; a closed descriptor is an ordinary OS error.
            let written = unsafe { write(2, bytes.as_ptr().cast(), count) };
            if written < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(written as usize)
            }
        }
        #[cfg(not(unix))]
        {
            std::io::stderr().write(bytes)
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn write_stream(source: &str, stderr: bool) -> u128 {
    let result = if stderr {
        self::stderr().write_all(source.as_bytes())
    } else {
        std::io::stdout().lock().write_all(source.as_bytes())
    };
    io_result(result.map(|()| source.chars().count() as u128))
}

pub(crate) fn flush_stream(stderr: bool) -> u128 {
    let result = if stderr {
        self::stderr().flush()
    } else {
        std::io::stdout().lock().flush()
    };
    io_result(result.map(|()| 0))
}

/// A single write exposes exact byte progress to the checked reporting loop.
/// Offsets can split UTF-8 after an OS short write; no decoding occurs here.
pub(crate) unsafe fn report_write(text: u128, offset: i64) -> u128 {
    // SAFETY: the dispatcher borrows the text throughout the operation.
    let source = unsafe { crate::aggregates::text_views::bytes(text) };
    let result = match usize::try_from(offset).ok().and_then(|at| source.get(at..)) {
        Some(bytes) => crate::files::without_sigpipe(|| stderr().write(bytes)),
        None => Err(std::io::Error::from(std::io::ErrorKind::InvalidInput)),
    };
    io_result(result.map(|written| written as u128))
}

#[cfg(feature = "allocation-checks")]
fn output(bytes: &[u8]) {
    if std::io::stdout().lock().write_all(bytes).is_err() {
        crate::fail("cannot write stdout");
    }
}
pub(crate) fn flush() {
    let _ = std::io::stdout().lock().flush();
}

pub(crate) unsafe fn repr(text: *const Text, out: &mut crate::render_buffer::Buffer) {
    // SAFETY: the caller borrows a live, validated string throughout rendering.
    repr_text(unsafe { strings::utf8(&text) }, out);
}

/// The quoted spelling of `text`, which `str.repr` writes.
pub(crate) fn repr_text(text: &str, out: &mut crate::render_buffer::Buffer) {
    out.push(b'"');
    for c in text.chars() {
        if out.failed() {
            return;
        }
        out.extend_from_slice(crate::strings::quoted_scalar(c, &mut [0; 6]));
    }
    out.push(b'"');
}
/// Act on an allocation-test marker string that a test program prints, then
/// print it.
#[cfg(feature = "allocation-checks")]
pub(crate) unsafe fn print_test_marker(text: *const Text) {
    match unsafe { strings::bytes(&text) } {
        b"__test_small_live_heap__" => crate::accounting::checkpoint(),
        b"__test_begin_no_allocations__" => crate::accounting::begin_no_allocations(),
        b"__test_end_no_allocations__" => crate::accounting::end_no_allocations(),
        b"__test_restore_allocations__" => crate::accounting::fail_after(None),
        b"__test_fail_thread_starts__" => crate::threads::fail_after(Some(0)),
        b"__test_one_thread_start__" => crate::threads::fail_after(Some(1)),
        b"__test_restore_thread_starts__" => crate::threads::fail_after(None),
        marker if marker.starts_with(b"__test_fail_allocations_after_") => {
            let count = marker
                .strip_prefix(b"__test_fail_allocations_after_")
                .and_then(|n| n.strip_suffix(b"__"))
                .and_then(|n| std::str::from_utf8(n).ok())
                .and_then(|n| n.parse().ok())
                .expect("valid allocation failure marker");
            crate::accounting::fail_after(Some(count));
        }
        _ => {}
    }
    unsafe {
        output(strings::bytes(&text));
    }
    output(b"\n");
}
#[unsafe(no_mangle)]
pub(crate) extern "C" fn plenty_trap_overflow(site: *const crate::Site) -> ! {
    crate::fail_kind_at(
        crate::actor_heap::TrapKind::Arithmetic,
        site,
        format_args!("integer overflow"),
    )
}
#[unsafe(no_mangle)]
pub(crate) extern "C" fn plenty_trap_arithmetic_overflow(site: *const crate::Site) -> ! {
    crate::fail_kind_at(
        crate::actor_heap::TrapKind::Arithmetic,
        site,
        format_args!("arithmetic overflow"),
    )
}
#[unsafe(no_mangle)]
pub(crate) extern "C" fn plenty_trap_div_zero(site: *const crate::Site) -> ! {
    crate::fail_kind_at(
        crate::actor_heap::TrapKind::Arithmetic,
        site,
        format_args!("division by zero"),
    )
}
/// `unwrap()` on the variant without a value: `Nothing` for an option, `Err`
/// for a result.
#[unsafe(no_mangle)]
pub(crate) extern "C" fn plenty_trap_unwrap(site: *const crate::Site, option: u64) -> ! {
    let variant = if option != 0 { "Nothing" } else { "Err" };
    crate::fail_kind_at(
        crate::actor_heap::TrapKind::Unwrap,
        site,
        format_args!("unwrap on {variant}"),
    )
}
/// std's `__trap(message)`: an argument outside the domain that the
/// operation's type cannot express.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn plenty_trap_message(
    text: *const Text,
    site: *const crate::Site,
) -> ! {
    // SAFETY: the compiler passes a live counted string literal.
    let message = String::from_utf8_lossy(unsafe { strings::bytes(&text) });
    crate::fail_at(site, format_args!("{message}"))
}
#[unsafe(no_mangle)]
pub(crate) extern "C" fn plenty_trap_shift(site: *const crate::Site) -> ! {
    crate::fail_kind_at(
        crate::actor_heap::TrapKind::Arithmetic,
        site,
        format_args!("shift count outside integer width"),
    )
}
#[unsafe(no_mangle)]
pub(crate) extern "C" fn plenty_trap_cast_range(site: *const crate::Site) -> ! {
    crate::fail_kind_at(
        crate::actor_heap::TrapKind::Arithmetic,
        site,
        format_args!("integer cast out of range"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::ErrorKind;

    #[test]
    fn os_codes_are_kept_and_codeless_errors_keep_their_kind() {
        let tag = |error: u128| (error >> 64) & ((1 << IO_ERROR_TAG_BITS) - 1);
        let coded = system_error(std::io::Error::from_raw_os_error(2));
        assert_eq!((tag(coded), coded as u64), (0, 2));
        for (kind, expected) in [
            (ErrorKind::InvalidInput, 6),
            (ErrorKind::Unsupported, 7),
            (ErrorKind::WriteZero, 8),
            (ErrorKind::UnexpectedEof, 8),
        ] {
            let error = system_error(kind.into());
            assert_eq!((tag(error), error as u64), (expected, 0), "{kind:?}");
        }
        // The nested `DataError` tags sit above the `IoError` tag.
        let data = io_error(crate::aggregates::wrap(0, 1), 1);
        assert_eq!((tag(data), data >> (64 + IO_ERROR_TAG_BITS)), (1, 1));
    }
}
