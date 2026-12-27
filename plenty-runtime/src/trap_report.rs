//! Reports of traps contained in an actor.
//!
//! The actor's worker writes the report, and every other actor of that worker
//! waits meanwhile. Standard error can be a pipe that is full because nobody
//! reads it, so the write must never wait: a report that does not fit now is
//! dropped and counted, and the next one that fits says how many are missing.
//!
//! Nothing here allocates, because the trap can be an exhausted heap, or takes
//! the lock of `std::io::stderr`, which a thread blocked in a write can hold.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

/// A pipe accepts a write of at most `PIPE_BUF` (4096) bytes whole or not at
/// all. Reports are far shorter; this bounds the stack a trap needs.
const CHUNK: usize = 1024;

/// Reports missing from standard error since the last one written in full.
static DROPPED: AtomicU64 = AtomicU64::new(0);

/// Writes `report`, and the note that the trap was contained, if standard
/// error can take them now.
pub(crate) fn contained(report: &dyn std::fmt::Display) {
    contained_to(&DROPPED, report, now::write);
}

fn contained_to(
    dropped: &AtomicU64,
    report: &dyn std::fmt::Display,
    write: impl FnMut(&[u8]) -> bool,
) {
    let missing = dropped.swap(0, Ordering::Relaxed);
    let mut out = Chunks {
        bytes: [0; CHUNK],
        used: 0,
        refused: false,
        write,
    };
    // `Chunks` fails only once `refused` is set, which is read below.
    if missing > 0 {
        let _ = writeln!(
            out,
            "note: {missing} earlier trap reports are missing or cut short; \
             standard error was full"
        );
    }
    let _ = writeln!(
        out,
        "{report}note: contained in an actor; its heap is discarded"
    );
    out.flush();
    if out.refused {
        dropped.fetch_add(missing + 1, Ordering::Relaxed);
    }
}

struct Chunks<W> {
    bytes: [u8; CHUNK],
    used: usize,
    refused: bool,
    write: W,
}

impl<W: FnMut(&[u8]) -> bool> Chunks<W> {
    fn flush(&mut self) {
        if !self.refused && self.used > 0 {
            self.refused = !(self.write)(&self.bytes[..self.used]);
        }
        self.used = 0;
    }
}

impl<W: FnMut(&[u8]) -> bool> std::fmt::Write for Chunks<W> {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        let mut rest = text.as_bytes();
        while !rest.is_empty() {
            if self.used == CHUNK {
                self.flush();
            }
            if self.refused {
                return Err(std::fmt::Error);
            }
            let count = rest.len().min(CHUNK - self.used);
            self.bytes[self.used..self.used + count].copy_from_slice(&rest[..count]);
            self.used += count;
            rest = &rest[count..];
        }
        Ok(())
    }
}

mod now {
    use std::io::{Error, ErrorKind, Result};

    /// Whether standard error took all of `bytes` without waiting.
    pub(super) fn write(bytes: &[u8]) -> bool {
        write_to(libc::STDERR_FILENO, bytes)
    }

    pub(super) fn write_to(fd: i32, bytes: &[u8]) -> bool {
        let mut rest = bytes;
        while !rest.is_empty() {
            // A closed reader is an error here, not a SIGPIPE that ends the
            // process: the trap is contained.
            match crate::files::without_sigpipe(|| attempt(fd, rest)) {
                Ok(0) => return false,
                Ok(count) => rest = &rest[count..],
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => return false,
            }
        }
        true
    }

    /// One write that does not wait. `O_NONBLOCK` on the descriptor itself
    /// would also change it for every process that shares it.
    fn attempt(fd: i32, bytes: &[u8]) -> Result<usize> {
        // SAFETY: a zeroed stat is valid storage for fstat to fill.
        let mode = unsafe {
            let mut stat: libc::stat = std::mem::zeroed();
            if libc::fstat(fd, &mut stat) != 0 {
                return Err(Error::last_os_error());
            }
            stat.st_mode & libc::S_IFMT
        };
        if mode == libc::S_IFREG {
            return plain(fd, bytes);
        }
        if mode == libc::S_IFSOCK {
            // SAFETY: the slice is readable for its length.
            return count(unsafe {
                libc::send(fd, bytes.as_ptr().cast(), bytes.len(), libc::MSG_DONTWAIT)
            });
        }
        let part = libc::iovec {
            iov_base: bytes.as_ptr().cast_mut().cast(),
            iov_len: bytes.len(),
        };
        // Called by number: the C library may predate the wrapper. Offset -1,
        // in two halves, writes at the current position.
        // SAFETY: one readable part, which the kernel does not modify.
        let written = count(unsafe {
            libc::syscall(
                libc::SYS_pwritev2,
                fd as libc::c_long,
                &raw const part,
                1 as libc::c_long,
                -1 as libc::c_long,
                -1 as libc::c_long,
                libc::RWF_NOWAIT as libc::c_long,
            ) as isize
        });
        match written {
            // This kernel, sandbox or device has no such write.
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(libc::EOPNOTSUPP | libc::ENOSYS | libc::EINVAL | libc::EPERM)
                ) =>
            {
                reopened(fd, bytes)
            }
            result => result,
        }
    }

    /// Writes through a nonblocking descriptor of the same pipe or terminal.
    fn reopened(fd: i32, bytes: &[u8]) -> Result<usize> {
        let mut path = [0u8; 32];
        {
            use std::io::Write as _;
            // The last byte stays zero and ends the path.
            write!(&mut path[..31], "/proc/self/fd/{fd}")?;
        }
        // SAFETY: the path is NUL-terminated; the new descriptor is private.
        unsafe {
            let own = libc::open(
                path.as_ptr().cast(),
                libc::O_WRONLY | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC,
            );
            if own >= 0 {
                let written = plain(own, bytes);
                libc::close(own);
                return written;
            }
        }
        // Without /proc, or without permission to reopen another user's pipe,
        // another writer can fill the pipe between these two calls.
        let mut state = libc::pollfd {
            fd,
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: one live entry.
        if unsafe { libc::poll(&mut state, 1, 0) } != 1 || state.revents & libc::POLLOUT == 0 {
            return Err(ErrorKind::WouldBlock.into());
        }
        plain(fd, bytes)
    }

    fn plain(fd: i32, bytes: &[u8]) -> Result<usize> {
        // SAFETY: the slice is readable for its length.
        count(unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) })
    }

    fn count(written: isize) -> Result<usize> {
        usize::try_from(written).map_err(|_| Error::last_os_error())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::io::Read;
        use std::os::fd::AsRawFd;

        type Attempt = fn(i32, &[u8]) -> Result<usize>;

        #[test]
        fn a_full_pipe_refuses_at_once_and_takes_a_report_when_read() {
            for write in [attempt as Attempt, reopened] {
                let (mut reader, writer) = std::io::pipe().unwrap();
                let fd = writer.as_raw_fd();
                let mut filled = 0;
                while write(fd, &[b'x'; 1024]).is_ok() {
                    filled += 1024;
                }
                assert!(filled >= 4096, "{filled}");
                let error = write(fd, b"y").unwrap_err();
                assert_eq!(error.kind(), ErrorKind::WouldBlock);
                // SAFETY: a live descriptor and no pointer.
                let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
                assert_eq!(flags & libc::O_NONBLOCK, 0);
                reader.read_exact(&mut vec![0; filled]).unwrap();
                assert_eq!(write(fd, b"report").unwrap(), 6);
                drop(writer);
                let mut rest = String::new();
                reader.read_to_string(&mut rest).unwrap();
                assert_eq!(rest, "report");
            }
        }

        #[test]
        fn a_closed_reader_refuses() {
            let (reader, writer) = std::io::pipe().unwrap();
            drop(reader);
            assert!(!write_to(writer.as_raw_fd(), b"report"));
        }

        #[test]
        fn a_full_socket_refuses() {
            let (mut reader, writer) = std::os::unix::net::UnixStream::pair().unwrap();
            while write_to(writer.as_raw_fd(), &[b'x'; 1024]) {}
            assert!(reader.read(&mut [0; 1]).unwrap() == 1);
        }

        #[test]
        fn a_file_takes_every_report() {
            let mut file = std::fs::File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(std::env::temp_dir().join(format!("trap-report-{}", std::process::id())))
                .unwrap();
            assert!(write_to(file.as_raw_fd(), b"one\n"));
            assert!(write_to(file.as_raw_fd(), b"two\n"));
            use std::io::Seek;
            file.rewind().unwrap();
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            assert_eq!(text, "one\ntwo\n");
            std::fs::remove_file(
                std::env::temp_dir().join(format!("trap-report-{}", std::process::id())),
            )
            .unwrap();
        }
    }
}

/// No actor runs on these targets, so no trap is contained.
#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "note: contained in an actor; its heap is discarded\n";

    #[test]
    fn a_long_report_arrives_in_full() {
        let long = format!("error: {}\n", "é".repeat(3000));
        let mut out = Vec::new();
        let dropped = AtomicU64::new(0);
        contained_to(&dropped, &long, |bytes| {
            out.extend_from_slice(bytes);
            true
        });
        assert_eq!(String::from_utf8(out).unwrap(), format!("{long}{NOTE}"));
        assert_eq!(dropped.into_inner(), 0);
    }

    #[test]
    fn dropped_reports_are_counted_and_announced_once() {
        let dropped = AtomicU64::new(0);
        for _ in 0..3 {
            contained_to(&dropped, &"error: lost\n", |_| false);
        }
        let mut out = Vec::new();
        for _ in 0..2 {
            contained_to(&dropped, &"error: kept\n", |bytes| {
                out.extend_from_slice(bytes);
                true
            });
        }
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!(
                "note: 3 earlier trap reports are missing or cut short; standard error was full\n\
                 error: kept\n{NOTE}error: kept\n{NOTE}"
            )
        );
    }
}
