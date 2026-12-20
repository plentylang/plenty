//! POSIX directory streams with detached entries and fallible owned buffers.
//! Rust's read_dir/scandir contracts, without Rust DirEntry's retained descriptor
//! or its infallible Arc/PathBuf allocations. Native records never cross the ABI.
//!
//! Native filesystem ABI bindings use the [libc crate](https://github.com/rust-lang/libc),
//! licensed MIT OR Apache-2.0.
use super::{Collection, OwnedValue, Type};
use crate::memory::{self, AllocError, Header};
use crate::text_io::{self, Error, Kind};

fn reserve(bytes: &mut Vec<u8>, count: usize) -> Result<(), Error> {
    bytes
        .len()
        .checked_add(count)
        .filter(|n| *n <= isize::MAX as usize)
        .ok_or(AllocError::CapacityOverflow)?;
    bytes
        .try_reserve(count)
        .map_err(|_| AllocError::OutOfMemory)?;
    Ok(())
}

fn display_path(bytes: Vec<u8>) -> Result<u128, Error> {
    let mut escaped = Vec::new();
    reserve(
        &mut escaped,
        bytes
            .len()
            .checked_mul(4)
            .ok_or(AllocError::CapacityOverflow)?,
    )?;
    escaped.extend(display_bytes(&bytes));
    Ok(crate::strings::try_new(std::str::from_utf8(&escaped).expect("ASCII escapes"))? as u128)
}

pub(super) fn display_bytes(bytes: &[u8]) -> impl Iterator<Item = u8> + Clone + '_ {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    bytes.iter().copied().flat_map(|byte| {
        let (escaped, len) = match byte {
            b'\\' | b'"' => ([b'\\', byte, 0, 0], 2),
            0x20..=0x7e => ([byte, 0, 0, 0], 1),
            _ => (
                [
                    b'\\',
                    b'x',
                    HEX[(byte >> 4) as usize],
                    HEX[(byte & 15) as usize],
                ],
                4,
            ),
        };
        escaped.into_iter().take(len)
    })
}

#[cfg(all(
    any(windows, target_os = "linux", target_os = "macos"),
    target_pointer_width = "64"
))]
pub(super) fn path_part(bytes: &[u8], name: bool) -> Result<Option<&[u8]>, Error> {
    use std::path::Path;
    #[cfg(unix)]
    let path = Path::new(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(bytes));
    #[cfg(windows)]
    let path = Path::new(std::str::from_utf8(bytes).map_err(|_| Error::InvalidUtf8)?);
    let part = if name {
        path.file_name()
    } else {
        path.parent().map(Path::as_os_str)
    };
    Ok(part.map(std::ffi::OsStr::as_encoded_bytes))
}

pub(super) unsafe fn contiguous(value: u128) -> Result<Vec<u8>, Error> {
    // SAFETY: the compiler supplies a live borrowed list[u8].
    let list = unsafe { &*(value as *const Collection) };
    let mut bytes = Vec::new();
    reserve(&mut bytes, list.entries.len())?;
    bytes.extend(list.entries.iter().map(|e| e.key as u8));
    Ok(bytes)
}

pub(super) unsafe fn byte_list(bytes: &[u8], ty: &'static Type) -> Result<u128, Error> {
    // SAFETY: metadata describes list[u8].
    unsafe { super::bytes::copy_in(&[bytes], ty, super::CopyDestination::Ordinary) }
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    target_pointer_width = "64"
))]
pub(super) mod posix;

#[cfg(all(windows, target_pointer_width = "64"))]
mod windows;
#[cfg(all(windows, target_pointer_width = "64"))]
mod windows_names;
#[cfg(all(windows, target_pointer_width = "64"))]
pub(super) use windows::open_lock;

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    target_pointer_width = "64"
))]
mod directory_open {
    use super::*;
    use std::os::fd::FromRawFd;

    pub(super) fn terminated(mut bytes: Vec<u8>) -> Result<Vec<u8>, Error> {
        if bytes.contains(&0) {
            return Err(Kind::InvalidInput.into());
        }
        reserve(&mut bytes, 1)?;
        bytes.push(0);
        Ok(bytes)
    }

    pub(super) fn leaf(bytes: Vec<u8>) -> Result<Vec<u8>, Error> {
        if bytes.is_empty() || matches!(bytes.as_slice(), b"." | b"..") || bytes.contains(&b'/') {
            return Err(Kind::InvalidInput.into());
        }
        terminated(bytes)
    }

    pub(super) fn open(
        fd: i32,
        name: Vec<u8>,
        root: bool,
        directory: bool,
    ) -> Result<std::fs::File, Error> {
        let path = if root {
            let mut path = name;
            // Strip trailing slashes so O_NOFOLLOW applies to the final component.
            while path.len() > 1 && path.last() == Some(&b'/') {
                path.pop();
            }
            terminated(path)?
        } else {
            leaf(name)?
        };
        let flags = libc::O_RDONLY
            | libc::O_CLOEXEC
            | libc::O_NOFOLLOW
            | if directory {
                libc::O_DIRECTORY
            } else {
                libc::O_NONBLOCK
            };
        // SAFETY: path is NUL terminated. No creation flags require a mode argument.
        let result = unsafe { libc::openat(fd, path.as_ptr().cast(), flags) };
        if result < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        // SAFETY: the successful open returned a new owned descriptor.
        let file = unsafe { std::fs::File::from_raw_fd(result) };
        if !directory && !file.metadata()?.is_file() {
            return Err(Kind::InvalidInput.into());
        }
        Ok(file)
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    target_pointer_width = "64"
))]
mod native {
    use super::directory_open::{leaf, terminated};
    use super::posix::{checked, copy, join};
    use super::*;
    use std::ffi::CStr;
    #[cfg(target_os = "linux")]
    use std::ffi::c_char;
    use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
    #[cfg(test)]
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;

    // Linux's architecture-independent statx ABI, also used by Rust's Unix fs
    // backend. Reserve all 256 bytes, including kernel extension fields.
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Timestamp {
        seconds: i64,
        nanos: u32,
        reserved: i32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Stat {
        mask: u32,
        block_size: u32,
        attributes: u64,
        links: u32,
        uid: u32,
        gid: u32,
        mode: u16,
        spare: u16,
        inode: u64,
        size: u64,
        blocks: u64,
        attributes_mask: u64,
        accessed: Timestamp,
        created: Timestamp,
        changed: Timestamp,
        modified: Timestamp,
        rdev_major: u32,
        rdev_minor: u32,
        dev_major: u32,
        dev_minor: u32,
        mount_id: u64,
        dio_memory_align: u32,
        dio_offset_align: u32,
        extensions: [u64; 12],
    }
    const _: () = {
        assert!(size_of::<Stat>() == 256);
        assert!(std::mem::offset_of!(Stat, accessed) == 64);
    };

    #[cfg(target_os = "linux")]
    type Dirent = libc::dirent64;
    #[cfg(target_os = "macos")]
    type Dirent = libc::dirent;

    #[cfg(target_os = "linux")]
    unsafe extern "C" {
        fn statx(fd: i32, path: *const c_char, flags: i32, mask: u32, stat: *mut Stat) -> i32;
    }

    struct Stream(*mut libc::DIR);
    impl Stream {
        fn close(self) -> Result<(), Error> {
            // SAFETY: disarm Drop before consuming the sole native handle.
            let pointer = self.0;
            std::mem::forget(self);
            if unsafe { libc::closedir(pointer) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(())
        }
    }
    impl Drop for Stream {
        fn drop(&mut self) {
            // SAFETY: this guard owns one successful opendir, closed once.
            unsafe {
                libc::closedir(self.0);
            }
        }
    }

    #[repr(C)]
    struct Directory {
        header: Header,
        root: Vec<u8>,
        stream: Option<Stream>,
    }
    #[repr(C)]
    struct Entry {
        header: Header,
        path: Vec<u8>,
        name_start: usize,
        kind: u8,
    }
    #[repr(C)]
    struct Metadata {
        header: Header,
        data: Stat,
    }

    unsafe extern "C" fn destroy_directory(pointer: *mut Header) {
        // SAFETY: the last owner has gone; drop closes any active stream.
        unsafe {
            std::ptr::drop_in_place(pointer.cast::<Directory>());
            memory::free::<Directory, u8>(pointer.cast(), 0);
        }
    }
    unsafe extern "C" fn destroy_entry(pointer: *mut Header) {
        // SAFETY: the last detached entry owner has gone.
        unsafe {
            std::ptr::drop_in_place(pointer.cast::<Entry>());
            memory::free::<Entry, u8>(pointer.cast(), 0);
        }
    }
    unsafe extern "C" fn destroy_metadata(pointer: *mut Header) {
        // SAFETY: the last metadata observation owner has gone.
        unsafe {
            std::ptr::drop_in_place(pointer.cast::<Metadata>());
            memory::free::<Metadata, u8>(pointer.cast(), 0);
        }
    }

    const DIRECTORY: i32 = libc::O_DIRECTORY;
    const NOFOLLOW: i32 = libc::O_NOFOLLOW;
    const CLOEXEC: i32 = libc::O_CLOEXEC;

    fn open_at(fd: i32, path: &[u8], flags: i32) -> Result<std::fs::File, Error> {
        open_at_mode(fd, path, flags, 0o600)
    }

    fn open_at_mode(fd: i32, path: &[u8], flags: i32, mode: u32) -> Result<std::fs::File, Error> {
        // SAFETY: callers provide a terminated buffer; ownership transfers once.
        let result = unsafe { libc::openat(fd, path.as_ptr().cast(), flags | CLOEXEC, mode) };
        if result < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(unsafe { std::fs::File::from_raw_fd(result) })
    }

    fn directory_entries(fd: i32) -> Result<u128, Error> {
        let pointer = memory::try_allocate::<Directory, u8>(0)?;
        let result = (|| {
            let file = open_at(fd, b".\0", DIRECTORY)?;
            // fdopendir takes ownership only on success.
            let stream = unsafe { libc::fdopendir(file.as_raw_fd()) };
            if stream.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            let _ = file.into_raw_fd();
            Ok(Stream(stream))
        })();
        match result {
            Ok(stream) => {
                unsafe {
                    pointer.write(Directory {
                        header: Header::new(destroy_directory),
                        root: Vec::new(),
                        stream: Some(stream),
                    });
                }
                Ok(pointer as u128)
            }
            Err(error) => {
                unsafe {
                    memory::free::<Directory, u8>(pointer, 0);
                }
                Err(error)
            }
        }
    }

    // Use procfs for unprivileged O_TMPFILE publication. AT_EMPTY_PATH would
    // require CAP_DAC_READ_SEARCH. The source fd remains owned for this call.
    #[cfg(target_os = "linux")]
    fn publish(source: i32, destination: i32, name: &[u8]) -> Result<u128, Error> {
        let mut path = [0u8; 64];
        let prefix = b"/proc/self/fd/";
        path[..prefix.len()].copy_from_slice(prefix);
        let mut digits = [0u8; 10];
        let mut count = 0;
        let mut number = source as u32;
        loop {
            digits[count] = b'0' + (number % 10) as u8;
            count += 1;
            number /= 10;
            if number == 0 {
                break;
            }
        }
        for index in 0..count {
            path[prefix.len() + index] = digits[count - index - 1];
        }
        checked(unsafe {
            libc::linkat(
                -100,
                path.as_ptr().cast(),
                destination,
                name.as_ptr().cast(),
                0x400,
            )
        })
    }

    fn apply_copy_metadata(fd: i32, observation: &Stat) -> Result<u128, Error> {
        // Refuse incomplete observations before mutating the target. The policy
        // intentionally excludes ownership, ACLs, xattrs and special mode bits.
        if observation.mask & 0x62 != 0x62 {
            return Err(Kind::Unsupported.into());
        }
        let times = [observation.accessed, observation.modified].map(|time| libc::timespec {
            tv_sec: time.seconds,
            tv_nsec: time.nanos as _,
        });
        // SAFETY: both timespec entries are initialized and borrowed until return;
        // descriptor validity and permission failures are reported by the kernel.
        unsafe {
            checked(libc::futimens(fd, times.as_ptr()))?;
            checked(libc::fchmod(fd, (observation.mode & 0o777) as libc::mode_t))
        }
    }

    // Inlined so each operation's entry symbol keeps only its own arm.
    #[inline(always)]
    pub(super) unsafe fn rooted_call(
        op: i64,
        a: u128,
        b: u128,
        c: u128,
        ty: &'static Type,
    ) -> Result<u128, Error> {
        // SAFETY: signatures supply live File loans and byte lists; none of
        // these descriptor-relative operations changes an existing cursor.
        unsafe {
            let fd = crate::files::descriptor(a as *const crate::files::File)?;
            match op {
                267 => directory_entries(fd),
                #[cfg(target_os = "macos")]
                268 | 269 => Err(Kind::Unsupported.into()),
                #[cfg(target_os = "linux")]
                268 => {
                    let file = open_at(fd, b".\0", libc::O_TMPFILE | libc::O_RDWR)?;
                    crate::files::adopt_read_write(file, ty.variants[0].fields[0])
                }
                #[cfg(target_os = "linux")]
                269 => {
                    let target = crate::files::descriptor(b as *const crate::files::File)?;
                    let name = leaf(contiguous(c)?)?;
                    publish(fd, target, &name)
                }
                270 => {
                    let parent = crate::files::descriptor(b as *const crate::files::File)?;
                    let name = leaf(contiguous(c)?)?;
                    let original = open_at(fd, b".\0", DIRECTORY)?.metadata()?;
                    let current = open_at(parent, &name, DIRECTORY | NOFOLLOW)?.metadata()?;
                    Ok(
                        (original.ino() == current.ino() && original.dev() == current.dev())
                            as u128,
                    )
                }
                271 => crate::files::adopt(
                    open_at(fd, b".\0", DIRECTORY)?,
                    true,
                    ty.variants[0].fields[0],
                ),
                272 => {
                    let name = leaf(contiguous(b)?)?;
                    crate::files::prepare(true, ty.variants[0].fields[0], || {
                        checked(libc::mkdirat(fd, name.as_ptr().cast(), 0o700))?;
                        match open_at(fd, &name, DIRECTORY | NOFOLLOW) {
                            Ok(file) => Ok(file),
                            Err(error) => {
                                // Name and owner allocations precede mkdir;
                                // rollback must work under allocator exhaustion.
                                libc::unlinkat(fd, name.as_ptr().cast(), libc::AT_REMOVEDIR);
                                Err(error)
                            }
                        }
                    })
                }
                // AT_EMPTY_PATH: the open file itself, however it was reached,
                // so the observation cannot be redirected by a renamed path.
                273 => owned_metadata(stat_fd(fd)?),
                516 => apply_copy_metadata(fd, &(*(b as *const Metadata)).data),
                517 => {
                    let ancestor = stat_fd(fd)?;
                    let descendant = crate::files::descriptor(b as *const crate::files::File)?;
                    let mut current = open_at(descendant, b".\0", DIRECTORY)?;
                    // A fixed traversal cap bounds unusual mount namespaces.
                    // At most two transient ancestor descriptors are live.
                    for _ in 0..4096 {
                        let here = stat_fd(current.as_raw_fd())?;
                        let same = |other: &Stat| {
                            here.inode == other.inode
                                && here.dev_major == other.dev_major
                                && here.dev_minor == other.dev_minor
                        };
                        if same(&ancestor) {
                            return Ok(1);
                        }
                        let parent = open_at(current.as_raw_fd(), b"..\0", DIRECTORY | NOFOLLOW)?;
                        if same(&stat_fd(parent.as_raw_fd())?) {
                            return Ok(0);
                        }
                        current = parent;
                    }
                    Err(Kind::InvalidInput.into())
                }
                518 => {
                    let name = leaf(contiguous(b)?)?;
                    owned_metadata(stat_at(fd, &name, libc::AT_SYMLINK_NOFOLLOW)?)
                }
                _ => unreachable!("rooted filesystem opcode"),
            }
        }
    }

    unsafe fn open(value: u128) -> Result<u128, Error> {
        open_bytes(unsafe { contiguous(value)? })
    }

    fn open_bytes(bytes: Vec<u8>) -> Result<u128, Error> {
        let mut root = terminated(bytes)?;
        let owner = memory::try_allocate::<Directory, u8>(0)?;
        // SAFETY: checked NUL-terminated path. Owner storage precedes opening.
        let stream = unsafe { libc::opendir(root.as_ptr().cast()) };
        if stream.is_null() {
            let error = std::io::Error::last_os_error();
            unsafe {
                memory::free::<Directory, u8>(owner, 0);
            }
            return Err(error.into());
        }
        root.pop();
        unsafe {
            owner.write(Directory {
                header: Header::new(destroy_directory),
                root,
                stream: Some(Stream(stream)),
            });
        }
        Ok(owner as u128)
    }

    /// EOF and any advance/allocation failure terminate and close the stream.
    unsafe fn next(owner: &mut Directory) -> Result<u128, Error> {
        // SAFETY: the caller holds exclusive directory access.
        unsafe {
            next_with(owner, |stream| {
                #[cfg(target_os = "linux")]
                let (errno, advance) = (libc::__errno_location(), libc::readdir64);
                #[cfg(target_os = "macos")]
                let (errno, advance) = (libc::__error(), libc::readdir);
                *errno = 0;
                let entry = advance(stream);
                if entry.is_null() && *errno != 0 {
                    Err(std::io::Error::last_os_error().into())
                } else {
                    Ok(entry)
                }
            })
        }
    }

    unsafe fn next_with(
        owner: &mut Directory,
        mut read: impl FnMut(*mut libc::DIR) -> Result<*const Dirent, Error>,
    ) -> Result<u128, Error> {
        let Some(stream) = &owner.stream else {
            return Ok(super::super::wrap(0, 0));
        };
        let result = (|| {
            loop {
                let entry = read(stream.0)?;
                if entry.is_null() {
                    return Ok(0);
                }
                // SAFETY: libc's result remains live until the next readdir call.
                // Copy all data before advancing, never retain the native record.
                let kind = unsafe { (*entry).d_type };
                // A native record can be shorter than the declared d_name
                // array. Form only a pointer to its trailing NUL-terminated
                // bytes, never a reference spanning the entire Rust record.
                let name = unsafe { CStr::from_ptr(std::ptr::addr_of!((*entry).d_name).cast()) }
                    .to_bytes();
                if matches!(name, b"." | b"..") {
                    continue;
                }
                let path = join(&owner.root, name)?;
                let name_start = path.len() - name.len();
                let result = memory::try_allocate::<Entry, u8>(0)?;
                unsafe {
                    result.write(Entry {
                        header: Header::new(destroy_entry),
                        path,
                        name_start,
                        kind,
                    });
                }
                return Ok(super::super::wrap(result as u128, 1));
            }
        })();
        if !matches!(result, Ok(value) if value != 0) {
            owner.stream.take();
        }
        result
    }

    fn stat(path: &[u8], follow: bool) -> Result<Stat, Error> {
        #[cfg(test)]
        STAT_CALLS.with(|count| count.set(count.get() + 1));
        let path = terminated(copy(path)?)?;
        // AT_FDCWD preserves relative lookup.
        stat_at(
            libc::AT_FDCWD,
            &path,
            if follow { 0 } else { libc::AT_SYMLINK_NOFOLLOW },
        )
    }

    #[cfg(target_os = "linux")]
    fn stat_at(fd: i32, path: &[u8], flags: i32) -> Result<Stat, Error> {
        let mut data = Stat::default();
        // SAFETY: statx writes the stable 256-byte record, using a checked
        // NUL-terminated native path. Unlike std::fs::metadata's long-path
        // CString fallback, all Rust allocation here is fallible.
        if unsafe { statx(fd, path.as_ptr().cast(), flags, 0xfff, &mut data) } != 0 {
            let error = std::io::Error::last_os_error();
            return Err(if error.raw_os_error() == Some(38) {
                Kind::Unsupported.into()
            } else {
                error.into()
            });
        }
        if data.mask & 0x39b != 0x39b {
            return Err(Kind::Unsupported.into());
        }
        Ok(data)
    }

    #[cfg(target_os = "linux")]
    fn stat_fd(fd: i32) -> Result<Stat, Error> {
        stat_at(fd, b"\0", libc::AT_EMPTY_PATH)
    }

    #[cfg(target_os = "macos")]
    fn stat_fd(fd: i32) -> Result<Stat, Error> {
        darwin_stat(|out| unsafe { libc::fstat(fd, out) })
    }

    #[cfg(target_os = "macos")]
    fn stat_at(fd: i32, path: &[u8], flags: i32) -> Result<Stat, Error> {
        darwin_stat(|out| unsafe { libc::fstatat(fd, path.as_ptr().cast(), out, flags) })
    }

    #[cfg(target_os = "macos")]
    fn darwin_stat(observe: impl FnOnce(*mut libc::stat) -> i32) -> Result<Stat, Error> {
        let mut out = std::mem::MaybeUninit::uninit();
        checked(observe(out.as_mut_ptr()))?;
        // SAFETY: successful fstat/fstatat initialized the native record.
        let data = unsafe { out.assume_init() };
        let timestamp = |seconds, nanos| Timestamp {
            seconds,
            nanos: nanos as u32,
            reserved: 0,
        };
        Ok(Stat {
            mask: 0xfff,
            mode: data.st_mode,
            size: data.st_size as u64,
            inode: data.st_ino,
            dev_minor: data.st_dev as u32,
            uid: data.st_uid,
            gid: data.st_gid,
            accessed: timestamp(data.st_atime, data.st_atime_nsec),
            modified: timestamp(data.st_mtime, data.st_mtime_nsec),
            changed: timestamp(data.st_ctime, data.st_ctime_nsec),
            created: timestamp(data.st_birthtime, data.st_birthtime_nsec),
            ..Stat::default()
        })
    }

    #[cfg(test)]
    thread_local! { static STAT_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

    fn metadata(path: &[u8], follow: bool) -> Result<u128, Error> {
        owned_metadata(stat(path, follow)?)
    }

    fn owned_metadata(data: Stat) -> Result<u128, Error> {
        let owner = memory::try_allocate::<Metadata, u8>(0)?;
        unsafe {
            owner.write(Metadata {
                header: Header::new(destroy_metadata),
                data,
            });
        }
        Ok(owner as u128)
    }

    fn kind(mode: u16) -> u8 {
        match mode >> 12 {
            8 => 8,
            4 => 4,
            10 => 10,
            _ => 0,
        }
    }

    fn file_type(entry: &Entry) -> Result<u128, Error> {
        if entry.kind != 0 {
            return Ok(match entry.kind {
                8 | 4 | 10 => entry.kind as u128,
                _ => 0,
            });
        }
        Ok(kind(stat(&entry.path, false)?.mode) as u128)
    }

    fn field(data: &Stat, index: u8) -> u128 {
        let value = match index {
            0 => kind(data.mode) as u64,
            1 => data.size,
            2 => (data.mode & 0o222 == 0) as u64,
            3 => data.mode as u64,
            4 => data.uid as u64,
            5 => data.gid as u64,
            // Linux makedev encoding, matching Unix MetadataExt::dev.
            #[cfg(target_os = "macos")]
            6 => data.dev_minor as u64,
            #[cfg(target_os = "linux")]
            6 => {
                ((data.dev_major as u64 & 0xfffff000) << 32)
                    | ((data.dev_major as u64 & 0xfff) << 8)
                    | ((data.dev_minor as u64 & 0xffffff00) << 12)
                    | (data.dev_minor as u64 & 0xff)
            }
            7 => data.inode,
            8..=16 => {
                let (mask, time) = match (index - 8) / 3 {
                    0 => (0x40, data.modified),
                    1 => (0x20, data.accessed),
                    _ => (0x800, data.created),
                };
                if data.mask & mask == 0 {
                    0
                } else {
                    match (index - 8) % 3 {
                        0 => 1,
                        1 => time.seconds as u64,
                        _ => time.nanos as u64,
                    }
                }
            }
            17 => data.changed.seconds as u64,
            18 => data.changed.nanos as u64,
            _ => 0,
        };
        value as u128
    }

    fn read_link(path: Vec<u8>) -> Result<Vec<u8>, Error> {
        let path = terminated(path)?;
        let mut bytes = Vec::new();
        let mut size = 256usize;
        loop {
            reserve(&mut bytes, size)?;
            bytes.resize(size, 0);
            // SAFETY: checked path and writable buffer. A full buffer may have
            // truncated a changing target; grow and retry rather than return it.
            let count = unsafe {
                libc::readlink(path.as_ptr().cast(), bytes.as_mut_ptr().cast(), bytes.len())
            };
            if count < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            if (count as usize) < bytes.len() {
                bytes.truncate(count as usize);
                return Ok(bytes);
            }
            bytes.clear();
            size = size.checked_mul(2).ok_or(AllocError::CapacityOverflow)?;
        }
    }

    // Inlined so each operation's entry symbol keeps only its own arm.
    #[inline(always)]
    pub(super) unsafe fn call(
        op: i64,
        a: u128,
        b: u128,
        descriptor: &'static Type,
    ) -> Result<u128, Error> {
        // SAFETY: compiler signatures check owners and list metadata; all raw
        // borrows end before the caller releases its temporary retained inputs.
        unsafe {
            match op {
                150 => open(a),
                151 => next(&mut *(a as *mut Directory)),
                152 => {
                    if let Some(stream) = (*(a as *mut Directory)).stream.take() {
                        stream.close()?;
                    }
                    Ok(0)
                }
                153 => Ok((*(a as *const Directory)).stream.is_none() as u128),
                154 | 155 => {
                    let entry = &*(a as *const Entry);
                    byte_list(
                        if op == 154 {
                            &entry.path[entry.name_start..]
                        } else {
                            &entry.path
                        },
                        descriptor.variants[0].fields[0],
                    )
                }
                156 => file_type(&*(a as *const Entry)),
                157 => metadata(&(*(a as *const Entry)).path, false),
                158 => metadata(&contiguous(a)?, b != 0),
                159 => Ok(field(&(*(a as *const Metadata)).data, b as u8)),
                160 => byte_list(
                    &read_link(contiguous(a)?)?,
                    descriptor.variants[0].fields[0],
                ),
                _ => unreachable!("filesystem opcode"),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::os::unix::fs::MetadataExt;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SEQUENCE: AtomicUsize = AtomicUsize::new(0);

        struct Fixture(std::path::PathBuf);
        impl Fixture {
            fn new() -> Self {
                let root = std::env::temp_dir().join(format!(
                    "plenty-native-fs-{}-{}",
                    std::process::id(),
                    SEQUENCE.fetch_add(1, Ordering::Relaxed)
                ));
                std::fs::create_dir(&root).unwrap();
                Self(root)
            }
            fn bytes(&self) -> Vec<u8> {
                self.0.as_os_str().as_bytes().to_vec()
            }
        }
        impl Drop for Fixture {
            fn drop(&mut self) {
                std::fs::remove_dir_all(&self.0).unwrap();
            }
        }

        struct Owner(u128);
        impl Drop for Owner {
            fn drop(&mut self) {
                // SAFETY: each test wraps one fresh owner and releases it once.
                unsafe {
                    memory::plenty_release(self.0 as *mut Header);
                }
            }
        }

        #[test]
        fn rooted_streams_are_independent_and_follow_the_held_directory_after_a_rename() {
            let fixture = Fixture::new();
            let path = fixture.0.join("tree");
            std::fs::create_dir(&path).unwrap();
            let held = std::fs::File::open(&path).unwrap();
            let name = "child";
            std::fs::write(path.join(name), []).unwrap();
            std::fs::rename(&path, fixture.0.join("moved")).unwrap();
            std::fs::create_dir(path).unwrap();
            let first = Owner(directory_entries(held.as_raw_fd()).unwrap());
            let second = Owner(directory_entries(held.as_raw_fd()).unwrap());
            for owner in [first, second] {
                // SAFETY: owner holds a fresh exclusive stream and next detaches the entry.
                unsafe {
                    let stream = &mut *(owner.0 as *mut Directory);
                    let item = next(stream).unwrap();
                    assert_eq!(item >> 64, 1);
                    let entry = Owner(item as u64 as u128);
                    assert_eq!(
                        (*(entry.0 as *const Entry)).path.as_slice(),
                        name.as_bytes()
                    );
                    assert_eq!(next(stream).unwrap(), 0);
                }
            }
        }

        #[test]
        fn copy_metadata_rejects_missing_times_before_changing_permissions() {
            use std::os::unix::fs::PermissionsExt;
            let fixture = Fixture::new();
            let path = fixture.0.join("target");
            std::fs::write(&path, b"data").unwrap();
            let target = std::fs::File::open(&path).unwrap();
            target
                .set_permissions(std::fs::Permissions::from_mode(0o600))
                .unwrap();
            let observation = Stat {
                mode: 0o777,
                ..Stat::default()
            };
            assert!(matches!(
                apply_copy_metadata(target.as_raw_fd(), &observation),
                Err(Error::Kind(Kind::Unsupported))
            ));
            assert_eq!(target.metadata().unwrap().mode() & 0o777, 0o600);
            let observation = Stat {
                mask: 0x62,
                ..observation
            };
            assert!(
                matches!(apply_copy_metadata(-1, &observation), Err(Error::System(error)) if error.raw_os_error() == Some(libc::EBADF))
            );
        }

        #[test]
        fn rooted_leaf_validation_preserves_bytes_without_navigation() {
            for invalid in [b"".as_slice(), b".", b"..", b"a/b", b"a\0b"] {
                assert!(matches!(
                    leaf(invalid.to_vec()),
                    Err(Error::Kind(Kind::InvalidInput))
                ));
            }
            assert_eq!(leaf(b"raw\xff".to_vec()).unwrap(), b"raw\xff\0");
        }

        #[test]
        #[cfg(target_os = "linux")]
        fn rooted_no_follow_rejects_directory_link_and_anonymous_publish_refuses_collision() {
            let fixture = Fixture::new();
            let parent = std::fs::File::open(&fixture.0).unwrap();
            std::fs::create_dir(fixture.0.join("directory")).unwrap();
            std::os::unix::fs::symlink("directory", fixture.0.join("link")).unwrap();
            assert!(open_at(parent.as_raw_fd(), b"link\0", DIRECTORY | NOFOLLOW).is_err());
            let temporary =
                open_at(parent.as_raw_fd(), b".\0", libc::O_TMPFILE | libc::O_RDWR).unwrap();
            std::fs::write(fixture.0.join("collision"), b"keep").unwrap();
            assert!(
                matches!(publish(temporary.as_raw_fd(), parent.as_raw_fd(), b"collision\0"), Err(Error::System(error)) if error.raw_os_error() == Some(17))
            );
            assert_eq!(std::fs::read(fixture.0.join("collision")).unwrap(), b"keep");
            publish(temporary.as_raw_fd(), parent.as_raw_fd(), b"published\0").unwrap();
            assert!(fixture.0.join("published").is_file());
        }

        #[test]
        fn detached_entries_known_types_and_unknown_type_fallback() {
            let fixture = Fixture::new();
            std::fs::write(fixture.0.join("file"), b"abc").unwrap();
            let directory = Owner(open_bytes(fixture.bytes()).unwrap());
            // SAFETY: tests keep the owners alive, with exclusive access during
            // advance and only shared entry access after stream destruction.
            unsafe {
                let value = next(&mut *(directory.0 as *mut Directory)).unwrap();
                assert_eq!(value >> 64, 1);
                let entry = Owner(value as u64 as u128);
                assert_eq!(next(&mut *(directory.0 as *mut Directory)).unwrap(), 0);
                assert!((*(directory.0 as *const Directory)).stream.is_none());
                drop(directory);
                let entry = &mut *(entry.0 as *mut Entry);
                assert_eq!(&entry.path[entry.name_start..], b"file");
                STAT_CALLS.with(|count| count.set(0));
                entry.kind = 8;
                assert_eq!(file_type(entry).unwrap(), 8);
                assert_eq!(STAT_CALLS.with(|count| count.get()), 0);
                entry.kind = 0;
                assert_eq!(file_type(entry).unwrap(), 8);
                assert_eq!(STAT_CALLS.with(|count| count.get()), 1);
                std::fs::remove_file(fixture.0.join("file")).unwrap();
                assert!(matches!(file_type(entry), Err(Error::System(_))));
            }
        }

        #[test]
        fn advance_error_is_not_eof_and_closes_before_returning() {
            let fixture = Fixture::new();
            let directory = Owner(open_bytes(fixture.bytes()).unwrap());
            // SAFETY: an injected fetch failure does not modify the native stream.
            unsafe {
                let owner = &mut *(directory.0 as *mut Directory);
                let failure =
                    next_with(owner, |_| Err(std::io::Error::from_raw_os_error(5).into()));
                assert!(matches!(failure, Err(Error::System(e)) if e.raw_os_error() == Some(5)));
                assert!(owner.stream.is_none());
                assert_eq!(next(owner).unwrap(), 0);
            }
        }

        #[test]
        fn statx_fields_match_rust_and_preserve_negative_fractional_timestamps() {
            let fixture = Fixture::new();
            let path = fixture.0.join("file");
            std::fs::write(&path, b"abc").unwrap();
            let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            file.set_times(
                std::fs::FileTimes::new()
                    .set_modified(std::time::UNIX_EPOCH - std::time::Duration::from_millis(500)),
            )
            .unwrap();
            let data = stat(path.as_os_str().as_bytes(), true).unwrap();
            let baseline = std::fs::metadata(&path).unwrap();
            for (index, expected) in [
                (1, baseline.len()),
                (3, baseline.mode() as u64),
                (4, baseline.uid() as u64),
                (5, baseline.gid() as u64),
                (6, baseline.dev()),
                (7, baseline.ino()),
            ] {
                assert_eq!(field(&data, index), expected as u128);
            }
            assert_eq!(field(&data, 8), 1);
            assert_eq!(field(&data, 9) as u64 as i64, -1);
            assert_eq!(field(&data, 10), 500_000_000);
            assert_eq!(field(&data, 14) != 0, baseline.created().is_ok());
        }
    }
}

// Inlined so each operation's entry symbol keeps only its own arm.
#[inline(always)]
pub(super) unsafe fn call(op: i64, a: u128, b: u128, descriptor: *const Type) -> u128 {
    if op == 164 {
        // SAFETY: the display operand is a live, borrowed byte list.
        return text_io::result(unsafe { contiguous(a) }.and_then(display_path));
    }
    #[cfg(all(
        any(windows, target_os = "linux", target_os = "macos"),
        target_pointer_width = "64"
    ))]
    if op == 162 {
        // SAFETY: codegen supplies a borrowed byte list and Result[Option[list[u8]], IoError].
        return text_io::result(unsafe {
            (|| {
                let bytes = contiguous(a)?;
                match path_part(&bytes, b != 0)? {
                    None => Ok(0),
                    Some(part) => Ok(super::wrap(
                        byte_list(
                            part,
                            (&*descriptor).variants[0].fields[0].variants[1].fields[0],
                        )?,
                        1,
                    )),
                }
            })()
        });
    }
    #[cfg(all(windows, target_pointer_width = "64"))]
    if op == 161 {
        // SAFETY: both operands are live borrowed byte lists.
        return text_io::result(unsafe {
            (|| {
                byte_list(
                    &windows::join(contiguous(a)?, contiguous(b)?)?,
                    (&*descriptor).variants[0].fields[0],
                )
            })()
        });
    }
    #[cfg(all(windows, target_pointer_width = "64"))]
    if op == 631 {
        // SAFETY: codegen supplies a live path list and a list[u8] result descriptor.
        return text_io::result(unsafe {
            (|| {
                let path = windows::canonicalize(&contiguous(a)?)?;
                byte_list(path.as_bytes(), (&*descriptor).variants[0].fields[0])
            })()
        });
    }
    #[cfg(all(windows, target_pointer_width = "64"))]
    if matches!(op, 151..=154) {
        let result = unsafe { windows_names::call(op, a, descriptor) };
        return if op == 153 {
            result.expect("infallible directory observation")
        } else {
            text_io::result(result)
        };
    }
    if op == 634 {
        #[cfg(all(windows, target_pointer_width = "64"))]
        // SAFETY: the compiler supplies a live list[u8] and a u32 mode.
        return text_io::result(
            unsafe { contiguous(a) }
                .and_then(|path| windows::create_dirs(&path, b as u32))
                .map(|()| 0),
        );
        #[cfg(not(all(windows, target_pointer_width = "64")))]
        return text_io::result(Err(Kind::Unsupported.into()));
    }
    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64"
    ))]
    if matches!(op, 161 | 163 | 630..=633) {
        // SAFETY: codegen supplies the path operation's result descriptor.
        return text_io::result(unsafe { posix::path_call(op, a, b, &*descriptor) });
    }
    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64"
    ))]
    {
        // SAFETY: codegen supplies process-lifetime output metadata.
        let result = unsafe { native::call(op, a, b, &*descriptor) };
        if matches!(op, 153 | 159) {
            return result.expect("infallible filesystem observation");
        }
        text_io::result(result)
    }
    #[cfg(not(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64"
    )))]
    {
        let _ = (a, b, descriptor);
        if matches!(op, 153 | 159) {
            return 0;
        }
        text_io::result(Err(Kind::Unsupported.into()))
    }
}

// Inlined so each operation's entry symbol keeps only its own arm.
#[inline(always)]
pub(super) unsafe fn rooted_call(
    op: i64,
    a: u128,
    b: u128,
    c: u128,
    descriptor: *const Type,
) -> u128 {
    #[cfg(all(windows, target_pointer_width = "64"))]
    if op == 267 {
        let owner = unsafe { &*(a as *const crate::files::File) };
        return text_io::result(owner.held().and_then(windows_names::open));
    }
    #[cfg(all(windows, target_pointer_width = "64"))]
    if matches!(op, 261..=266 | 272 | 610) {
        use windows::Child;
        // SAFETY: codegen supplies a live parent and byte list. Only child
        // opens return File owners. Move takes a second borrowed byte list.
        return text_io::result(unsafe {
            (|| {
                let parent = (&*(a as *const crate::files::File)).held()?;
                let name = contiguous(b)?;
                match op {
                    261 | 262 => {
                        let operation = if op == 261 {
                            Child::Directory(None)
                        } else {
                            Child::ReadFile
                        };
                        let child = windows::open_child(parent, &name, operation)?;
                        crate::files::adopt(child, true, (&*descriptor).variants[0].fields[0])
                    }
                    263 => windows::open_child(parent, &name, Child::Directory(Some(c as u32)))
                        .map(|_| 0),
                    264 => windows::remove_file(parent, &name).map(|()| 0),
                    265 => windows::remove_dir(parent, &name).map(|()| 0),
                    272 => {
                        crate::files::prepare(true, (&*descriptor).variants[0].fields[0], || {
                            windows::open_child(parent, &name, Child::Directory(Some(0o700)))
                        })
                    }
                    266 => windows::move_child(parent, &name, &contiguous(c)?).map(|()| 0),
                    610 => crate::files::prepare_read_write(
                        (&*descriptor).variants[0].fields[0],
                        || windows::open_child(parent, &name, Child::CreateFile(c as u32)),
                    ),
                    _ => unreachable!(),
                }
            })()
        });
    }
    #[cfg(all(windows, target_pointer_width = "64"))]
    if matches!(op, 270 | 271) {
        // SAFETY: both operations borrow live directory handles. SameDir also
        // borrows the parent and a leaf name; DuplicateRoot returns a new owner.
        return text_io::result(unsafe {
            (|| {
                let held = (&*(a as *const crate::files::File)).held()?;
                if op == 270 {
                    let parent = (&*(b as *const crate::files::File)).held()?;
                    return Ok(windows::same_directory(held, parent, &contiguous(c)?)? as u128);
                }
                crate::files::adopt(
                    held.try_clone()?,
                    true,
                    (&*descriptor).variants[0].fields[0],
                )
            })()
        });
    }
    #[cfg(all(windows, target_pointer_width = "64"))]
    if op == 260 {
        // SAFETY: the path list is borrowed and the success descriptor is a File.
        return text_io::result(unsafe {
            (|| {
                let file = windows::open_root(&contiguous(a)?)?;
                crate::files::adopt(file, true, (&*descriptor).variants[0].fields[0])
            })()
        });
    }
    #[cfg(all(windows, target_pointer_width = "64"))]
    if op == 611 {
        // SAFETY: the compiler borrows the live File owner throughout this call.
        let owner = unsafe { &*(a as *const crate::files::File) };
        return text_io::result(
            owner
                .held()
                .and_then(|file| windows::private_directory(file, b as u32))
                .map(|()| 0),
        );
    }
    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64"
    ))]
    if matches!(op, 260..=262) {
        // SAFETY: root takes a path, child opens take a live directory File and path.
        return text_io::result(unsafe {
            (|| {
                let (fd, path) = if op == 260 {
                    (libc::AT_FDCWD, contiguous(a)?)
                } else {
                    (crate::files::descriptor(a as *const _)?, contiguous(b)?)
                };
                let file = directory_open::open(fd, path, op == 260, op != 262)?;
                crate::files::adopt(file, true, (&*descriptor).variants[0].fields[0])
            })()
        });
    }
    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64"
    ))]
    if matches!(op, 263..=266 | 610 | 611) {
        // SAFETY: the root/file owner remains borrowed throughout the operation.
        return text_io::result(unsafe { posix::rooted_call(op, a, b, c, &*descriptor) });
    }
    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64"
    ))]
    {
        text_io::result(unsafe { native::rooted_call(op, a, b, c, &*descriptor) })
    }
    #[cfg(not(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64"
    )))]
    {
        let _ = (op, a, b, c, descriptor);
        text_io::result(Err(Kind::Unsupported.into()))
    }
}
