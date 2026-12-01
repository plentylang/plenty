//! Fallible text I/O. No infallible growing buffers or allocated diagnostics.
pub(crate) use crate::open_modes::OpenMode;
use crate::{aggregates::wrap, memory::AllocError, strings};
use std::io::{Read, Seek, Write};
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

static ARG_COUNT: AtomicUsize = AtomicUsize::new(0);
static ARG_VECTOR: AtomicPtr<*const u8> = AtomicPtr::new(std::ptr::null_mut());

#[cfg(plenty_runtime_embedded)]
pub(crate) unsafe fn set_arguments(argc: i32, argv: *const *const u8) {
    ARG_VECTOR.store(argv.cast_mut(), Ordering::Relaxed);
    ARG_COUNT.store(argc.max(0) as usize, Ordering::Release);
}

// The ordinary Windows application has a narrow CRT main. Ask the same CRT
// for its wide, unexpanded argv so quoting and empty arguments retain their
// native meaning. Custom executable entry points still own their supplied argv.
#[cfg(all(
    target_env = "msvc",
    plenty_runtime_embedded,
    not(feature = "executable")
))]
mod windows_arguments {
    use super::*;
    use std::sync::OnceLock;

    unsafe extern "C" {
        fn _configure_wide_argv(mode: i32) -> i32;
        fn __p___argc() -> *const i32;
        fn __p___wargv() -> *const *const *const u16;
    }

    pub(super) fn snapshot() -> Result<Vec<String>, Error> {
        static CONFIGURED: OnceLock<i32> = OnceLock::new();
        // UCRT owns this immutable, process-lifetime argv after initialization.
        if *CONFIGURED.get_or_init(|| unsafe { _configure_wide_argv(1) }) != 0 {
            return Err(AllocError::OutOfMemory.into());
        }
        let count = unsafe { *__p___argc() } as usize;
        let argv = unsafe { *__p___wargv() };
        let mut result = Vec::new();
        result
            .try_reserve_exact(count)
            .map_err(|_| AllocError::OutOfMemory)?;
        for index in 0..count {
            let start = unsafe { *argv.add(index) };
            let mut len = 0;
            while unsafe { *start.add(len) } != 0 {
                len += 1;
            }
            result.push(wide_text(unsafe {
                std::slice::from_raw_parts(start, len)
            })?);
        }
        Ok(result)
    }
}

#[cfg(windows)]
pub(crate) fn wide_text(wide: &[u16]) -> Result<String, Error> {
    let mut text = String::new();
    text.try_reserve(
        wide.len()
            .checked_mul(3)
            .ok_or(AllocError::CapacityOverflow)?,
    )
    .map_err(|_| AllocError::OutOfMemory)?;
    for scalar in char::decode_utf16(wide.iter().copied()) {
        text.push(scalar.map_err(|_| Error::InvalidUtf8)?);
    }
    Ok(text)
}

pub(crate) struct Arguments {
    #[cfg(all(
        target_env = "msvc",
        plenty_runtime_embedded,
        not(feature = "executable")
    ))]
    wide: Vec<String>,
}

impl Arguments {
    pub(crate) fn snapshot() -> Result<Self, Error> {
        Ok(Self {
            #[cfg(all(
                target_env = "msvc",
                plenty_runtime_embedded,
                not(feature = "executable")
            ))]
            wide: windows_arguments::snapshot()?,
        })
    }

    pub(crate) fn bytes(&self) -> impl ExactSizeIterator<Item = &[u8]> {
        #[cfg(all(
            target_env = "msvc",
            plenty_runtime_embedded,
            not(feature = "executable")
        ))]
        {
            self.wide.iter().map(String::as_bytes)
        }
        #[cfg(not(all(
            target_env = "msvc",
            plenty_runtime_embedded,
            not(feature = "executable")
        )))]
        {
            let count = ARG_COUNT.load(Ordering::Acquire);
            let vector = ARG_VECTOR.load(Ordering::Relaxed);
            // Startup publishes immutable, process-lifetime arguments.
            (0..count).map(move |index| unsafe {
                std::ffi::CStr::from_ptr((*vector.add(index)).cast()).to_bytes()
            })
        }
    }
}

pub(crate) unsafe fn arguments(ty: &'static crate::aggregates::Type) -> Result<u128, Error> {
    let args = Arguments::snapshot()?;
    let texts = args
        .bytes()
        .map(|bytes| std::str::from_utf8(bytes).map_err(|_| Error::InvalidUtf8));
    unsafe { crate::aggregates::try_text_list(texts, ty) }
}

/// Failures the runtime detects itself, so no OS error code exists for them.
/// Each discriminant is the tag of the `IoError` variant with the same name,
/// as declared by the compiler's `sum::io_error`.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Kind {
    InvalidMode = 2,
    Closed = 3,
    NotReadable = 4,
    NotWritable = 5,
    InvalidInput = 6,
    Unsupported = 7,
    Other = 8,
}

#[derive(Debug)]
pub(crate) enum Error {
    System(std::io::Error),
    Kind(Kind),
    Allocation(AllocError),
    InvalidUtf8,
}
impl From<Kind> for Error {
    fn from(kind: Kind) -> Self {
        Self::Kind(kind)
    }
}
impl From<AllocError> for Error {
    fn from(error: AllocError) -> Self {
        Self::Allocation(error)
    }
}
impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::System(error)
    }
}

pub(crate) fn result(value: Result<u128, Error>) -> u128 {
    match value {
        Ok(value) => wrap(value, 0),
        Err(error) => {
            use crate::io::io_error;
            let error = match error {
                Error::System(error) => crate::io::system_error(error),
                Error::Kind(kind) => io_error(0, kind as u64),
                Error::InvalidUtf8 => io_error(wrap(0, 0), 1),
                Error::Allocation(error) => io_error(wrap(wrap(0, error as u64), 1), 1),
            };
            wrap(error, 1)
        }
    }
}

fn push(bytes: &mut Vec<u8>, byte: u8) -> Result<(), Error> {
    if bytes.len() == i64::MAX as usize {
        return Err(AllocError::CapacityOverflow.into());
    }
    bytes.try_reserve(1).map_err(|_| AllocError::OutOfMemory)?;
    bytes.push(byte);
    Ok(())
}

pub(crate) fn open_file(path: &str, mode: OpenMode) -> Result<std::fs::File, Error> {
    open_file_bytes(path.as_bytes(), mode)
}

pub(crate) fn open_file_bytes(path: &[u8], mode: OpenMode) -> Result<std::fs::File, Error> {
    if path.contains(&0) {
        return Err(Kind::InvalidInput.into());
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use std::os::fd::FromRawFd;
        let length = path
            .len()
            .checked_add(1)
            .filter(|n| *n <= isize::MAX as usize)
            .ok_or(AllocError::CapacityOverflow)?;
        let mut name = Vec::new();
        name.try_reserve_exact(length)
            .map_err(|_| AllocError::OutOfMemory)?;
        name.extend_from_slice(path);
        name.push(0);
        let flags = libc::O_CLOEXEC
            | match mode {
                OpenMode::Read => libc::O_RDONLY,
                OpenMode::Replace => libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
                OpenMode::Append => libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND,
                OpenMode::CreateNew => libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
                OpenMode::ReadWrite => libc::O_RDWR,
                OpenMode::ReplaceRead => libc::O_RDWR | libc::O_CREAT | libc::O_TRUNC,
                OpenMode::AppendRead => libc::O_RDWR | libc::O_CREAT | libc::O_APPEND,
                OpenMode::CreateNewRead => libc::O_RDWR | libc::O_CREAT | libc::O_EXCL,
            };
        // SAFETY: name is NUL terminated and the mode is passed as a promoted C integer.
        let fd = unsafe { libc::open(name.as_ptr().cast(), flags, 0o666 as libc::c_int) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        // SAFETY: open returned a new descriptor; File takes sole ownership.
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        if matches!(mode, OpenMode::AppendRead) {
            file.seek(std::io::SeekFrom::End(0))?;
        }
        Ok(file)
    }
    #[cfg(all(windows, target_pointer_width = "64"))]
    {
        let path = std::str::from_utf8(path).map_err(|_| Error::InvalidUtf8)?;
        let mut options = std::fs::OpenOptions::new();
        match mode {
            OpenMode::Read => options.read(true),
            OpenMode::ReadWrite => options.read(true).write(true),
            OpenMode::Replace | OpenMode::ReplaceRead => options
                .read(matches!(mode, OpenMode::ReplaceRead))
                .write(true)
                .create(true)
                .truncate(true),
            OpenMode::Append | OpenMode::AppendRead => options
                .read(matches!(mode, OpenMode::AppendRead))
                .append(true)
                .create(true),
            OpenMode::CreateNew | OpenMode::CreateNewRead => options
                .read(matches!(mode, OpenMode::CreateNewRead))
                .write(true)
                .create_new(true),
        };
        let mut file = options.open(path)?;
        if matches!(mode, OpenMode::AppendRead) {
            file.seek(std::io::SeekFrom::End(0))?;
        }
        Ok(file)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        all(windows, target_pointer_width = "64")
    )))]
    {
        let _ = mode;
        Err(Kind::Unsupported.into())
    }
}

pub(crate) fn read_all(reader: &mut impl Read) -> Result<*mut strings::Text, Error> {
    let mut bytes = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        let count = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        bytes
            .len()
            .checked_add(count)
            .filter(|n| *n <= i64::MAX as usize)
            .ok_or(AllocError::CapacityOverflow)?;
        bytes
            .try_reserve(count)
            .map_err(|_| AllocError::OutOfMemory)?;
        bytes.extend_from_slice(&chunk[..count]);
    }
    // Python-style universal text newlines, compacted without another allocation.
    let (mut read, mut written) = (0, 0);
    while read < bytes.len() {
        let mut byte = bytes[read];
        read += 1;
        if byte == b'\r' {
            byte = b'\n';
            if bytes.get(read) == Some(&b'\n') {
                read += 1;
            }
        }
        bytes[written] = byte;
        written += 1;
    }
    bytes.truncate(written);
    Ok(strings::try_from_utf8(&bytes).ok_or(Error::InvalidUtf8)??)
}

pub(crate) fn read_text(path: &str) -> Result<u128, Error> {
    let mut file = open_file(path, OpenMode::Read)?;
    Ok(read_all(&mut file)? as u128)
}

fn byte(reader: &mut impl Read) -> Result<Option<u8>, Error> {
    let mut value = [0];
    loop {
        match reader.read(&mut value) {
            Ok(0) => return Ok(None),
            Ok(_) => return Ok(Some(value[0])),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
}

/// A preceding CR already ended a line. Consume an optional LF on the next
/// operation, so readline never needs to read beyond its line terminator.
fn next_byte(reader: &mut impl Read, skip_lf: &mut bool) -> Result<Option<u8>, Error> {
    let value = byte(reader)?;
    if std::mem::take(skip_lf) && value == Some(b'\n') {
        byte(reader)
    } else {
        Ok(value)
    }
}

pub(crate) fn read_file_line(
    reader: &mut impl Read,
    skip_lf: &mut bool,
) -> Result<*mut strings::Text, Error> {
    let mut bytes = Vec::new();
    while let Some(byte) = next_byte(reader, skip_lf)? {
        if byte == b'\r' {
            *skip_lf = true;
            push(&mut bytes, b'\n')?;
            break;
        }
        push(&mut bytes, byte)?;
        if byte == b'\n' {
            break;
        }
    }
    Ok(strings::try_from_utf8(&bytes).ok_or(Error::InvalidUtf8)??)
}

pub(crate) fn read_remaining(
    reader: &mut impl Read,
    skip_lf: &mut bool,
) -> Result<*mut strings::Text, Error> {
    if *skip_lf && let Some(first) = next_byte(reader, skip_lf)? {
        // The one-byte prefix lives on the stack; the rest still uses bulk reads.
        return read_all(&mut std::io::Cursor::new([first]).chain(reader));
    }
    read_all(reader)
}

/// Decode one scalar at a time so a bounded read never splits UTF-8 or
/// consumes the first scalar of the next call. Newlines count after translation.
pub(crate) fn read_chars(
    reader: &mut impl Read,
    skip_lf: &mut bool,
    count: u64,
    line: bool,
) -> Result<*mut strings::Text, Error> {
    let mut bytes = Vec::new();
    for _ in 0..count {
        let Some(first) = next_byte(reader, skip_lf)? else {
            break;
        };
        if first == b'\r' {
            *skip_lf = true;
            push(&mut bytes, b'\n')?;
            if line {
                break;
            }
            continue;
        }
        let width = match first {
            0..=0x7f => 1,
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => return Err(Error::InvalidUtf8),
        };
        let mut scalar = [0; 4];
        scalar[0] = first;
        for slot in &mut scalar[1..width] {
            *slot = byte(reader)?.ok_or(Error::InvalidUtf8)?;
        }
        std::str::from_utf8(&scalar[..width]).map_err(|_| Error::InvalidUtf8)?;
        for byte in &scalar[..width] {
            push(&mut bytes, *byte)?;
        }
        if line && first == b'\n' {
            break;
        }
    }
    // Each appended scalar was validated above.
    Ok(strings::try_from_utf8(&bytes).ok_or(Error::InvalidUtf8)??)
}

pub(crate) fn write_text(path: &str, text: &str, append: bool) -> Result<u128, Error> {
    let mut file = open_file(
        path,
        if append {
            OpenMode::Append
        } else {
            OpenMode::Replace
        },
    )?;
    file.write_all(text.as_bytes())?;
    close(file)?;
    Ok(text.chars().count() as u128)
}

pub(crate) fn close(file: std::fs::File) -> Result<(), Error> {
    #[cfg(unix)]
    {
        use std::os::fd::IntoRawFd;
        unsafe extern "C" {
            fn close(fd: i32) -> i32;
        }
        let fd = file.into_raw_fd();
        // SAFETY: consume our sole descriptor exactly once. Do not retry close
        // after EINTR: on Linux it has already relinquished the descriptor.
        if unsafe { close(fd) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    #[cfg(not(unix))]
    drop(file);
    Ok(())
}

fn line(reader: &mut impl Read) -> Result<u128, Error> {
    let mut bytes = Vec::new();
    loop {
        let mut byte = [0];
        match reader.read(&mut byte) {
            Ok(0) if bytes.is_empty() => return Ok(wrap(0, 0)),
            Ok(0) => break,
            Ok(_) if byte[0] == b'\n' => {
                if bytes.last() == Some(&b'\r') {
                    bytes.pop();
                }
                break;
            }
            Ok(_) => push(&mut bytes, byte[0])?,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Ok(wrap(
        strings::try_from_utf8(&bytes).ok_or(Error::InvalidUtf8)?? as u128,
        1,
    ))
}

pub(crate) struct Stdin;
impl Read for Stdin {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn read(fd: i32, buffer: *mut std::ffi::c_void, count: usize) -> isize;
            }
            // SAFETY: the writable slice is valid for its length. The process
            // owns fd 0; a closed descriptor is an ordinary OS error. No owning
            // File or infallibly allocated standard-input buffer is constructed.
            let count = unsafe { read(0, bytes.as_mut_ptr().cast(), bytes.len()) };
            if count < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(count as usize)
            }
        }
        #[cfg(not(unix))]
        {
            let _ = bytes;
            Err(std::io::ErrorKind::Unsupported.into())
        }
    }
}

pub(crate) fn input() -> u128 {
    result(line(&mut Stdin))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::{Header, plenty_release};
    #[test]
    fn bounded_reads_validate_scalars_and_preserve_exact_cursor_positions() {
        let mut reader = std::io::Cursor::new("é🦀\r\nz".as_bytes());
        let mut skip = false;
        for (count, expected, position) in [(0, "", 0), (1, "é", 2), (8, "🦀\n", 7), (1, "z", 9)]
        {
            let text = read_chars(&mut reader, &mut skip, count, true).unwrap();
            // SAFETY: each returned text has one live owner, released once.
            unsafe {
                assert_eq!(strings::text(text), expected);
                plenty_release(text.cast());
            }
            assert_eq!(reader.position(), position);
        }
        for bad in [
            &b"\xc0\x80"[..],
            &b"\xed\xa0\x80"[..],
            &b"\xf4\x90\x80\x80"[..],
            &b"\xf0\x9f"[..],
            &b"\x80"[..],
        ] {
            assert!(matches!(
                read_chars(&mut std::io::Cursor::new(bad), &mut false, 1, false),
                Err(Error::InvalidUtf8)
            ));
        }
    }
    #[test]
    fn file_lines_preserve_terminators_without_reading_past_cr() {
        let mut reader = std::io::Cursor::new("a\ré\r\n\n\0last".as_bytes());
        let mut skip = false;
        for (expected, position) in [("a\n", 2), ("é\n", 5), ("\n", 7), ("\0last", 12), ("", 12)] {
            let text = read_file_line(&mut reader, &mut skip).unwrap();
            // SAFETY: each freshly allocated text is observed then released once.
            unsafe {
                assert_eq!(strings::text(text), expected);
                plenty_release(text.cast::<Header>());
            }
            assert_eq!(reader.position(), position);
        }
    }

    #[test]
    fn reading_remaining_text_handles_pending_crlf_and_invalid_lines() {
        for (input, remaining) in [
            ("a\r\nb\rc", "b\nc"),
            ("a\rb", "b"),
            ("a\r", ""),
            ("a\r\r\n", "\n"),
        ] {
            let mut reader = std::io::Cursor::new(input.as_bytes());
            let mut skip = false;
            let first = read_file_line(&mut reader, &mut skip).unwrap();
            let rest = read_remaining(&mut reader, &mut skip).unwrap();
            unsafe {
                assert_eq!(strings::text(first), "a\n");
                assert_eq!(strings::text(rest), remaining);
                plenty_release(first.cast::<Header>());
                plenty_release(rest.cast::<Header>());
            }
        }
        let mut reader = std::io::Cursor::new(b"\xff\r\nok\n");
        let mut skip = false;
        assert!(matches!(
            read_file_line(&mut reader, &mut skip),
            Err(Error::InvalidUtf8)
        ));
        let next = read_file_line(&mut reader, &mut skip).unwrap();
        unsafe {
            assert_eq!(strings::text(next), "ok\n");
            plenty_release(next.cast::<Header>());
        }
    }
    #[test]
    fn complete_reads_translate_newlines_across_chunks() {
        let mut input = vec![b'x'; 8191];
        input.extend_from_slice(b"\r\n\r\0\n");
        let text = read_all(&mut input.as_slice()).unwrap();
        unsafe {
            let content = strings::text(text);
            assert_eq!(content.len(), 8195);
            assert!(content.ends_with("\n\n\0\n"));
            plenty_release(text.cast());
        }
        assert!(matches!(
            read_all(&mut &b"\xff"[..]),
            Err(Error::InvalidUtf8)
        ));
    }
    #[test]
    fn lines_do_not_read_ahead_and_preserve_nul_and_utf8() {
        let mut source = "é\0\r\n\nlast".as_bytes();
        for expected in ["é\0", "", "last"] {
            let value = line(&mut source).unwrap();
            assert_eq!(value >> 64, 1);
            unsafe {
                let text = value as u64 as *const strings::Text;
                assert_eq!(strings::text(text), expected);
                plenty_release(text.cast_mut().cast::<Header>());
            }
        }
        assert_eq!(line(&mut source).unwrap(), 0);
        assert!(matches!(line(&mut &b"\xff\n"[..]), Err(Error::InvalidUtf8)));
    }
}
