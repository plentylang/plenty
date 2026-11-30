//! Descriptor-relative mutations and native path operations on 64-bit Linux and macOS.
use super::directory_open::leaf;
use super::*;
use std::ffi::{CStr, OsStr, c_char};
use std::os::fd::FromRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

// Keep the existing Linux ABI on libc targets that omit the Rust declaration.
#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn renameat2(from: i32, old: *const c_char, to: i32, new: *const c_char, flags: u32) -> i32;
}

pub(super) fn checked(status: i32) -> Result<u128, Error> {
    if status == 0 {
        Ok(0)
    } else {
        Err(std::io::Error::last_os_error().into())
    }
}

pub(super) fn join(root: &[u8], name: &[u8]) -> Result<Vec<u8>, Error> {
    if Path::new(OsStr::from_bytes(name)).is_absolute() {
        return copy(name);
    }
    let mut path = copy(root)?;
    if !path.is_empty() && !path.ends_with(b"/") {
        reserve(&mut path, 1)?;
        path.push(b'/');
    }
    reserve(&mut path, name.len())?;
    path.extend_from_slice(name);
    Ok(path)
}

pub(super) fn copy(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let mut owned = Vec::new();
    reserve(&mut owned, bytes.len())?;
    owned.extend_from_slice(bytes);
    Ok(owned)
}

// Bound both the native conversion and realpath's caller-owned output to
// the platform PATH_MAX. Reject oversized inputs before copying into stack storage.
unsafe fn bounded_path(value: u128) -> Result<[c_char; libc::PATH_MAX as usize], Error> {
    // SAFETY: compiler supplies a live borrowed list[u8].
    let list = unsafe { &*(value as *const Collection) };
    if list.entries.len() >= libc::PATH_MAX as usize {
        return Err(std::io::Error::from_raw_os_error(libc::ENAMETOOLONG).into());
    }
    let mut bytes = [0 as c_char; libc::PATH_MAX as usize];
    for (index, entry) in list.entries.iter().enumerate() {
        if entry.key as u8 == 0 {
            return Err(Kind::InvalidInput.into());
        }
        bytes[index] = entry.key as u8 as c_char;
    }
    Ok(bytes)
}

unsafe fn canonicalize(value: u128, ty: &'static Type) -> Result<u128, Error> {
    // SAFETY: compiler supplies a live borrowed path list.
    let path = unsafe { bounded_path(value)? };
    // realpath with a non-null buffer requires PATH_MAX bytes, including
    // NUL. Let libc implement link traversal, directory checks and errno;
    // realpath(NULL) would instead allocate an unbounded owned C buffer.
    let mut resolved = [0 as c_char; libc::PATH_MAX as usize];
    // SAFETY: terminated input and a writable PATH_MAX-byte output buffer.
    let result = unsafe { libc::realpath(path.as_ptr().cast(), resolved.as_mut_ptr()) };
    if result.is_null() {
        return Err(std::io::Error::last_os_error().into());
    }
    // SAFETY: successful realpath NUL-terminates within the supplied buffer.
    let bytes = unsafe { CStr::from_ptr(resolved.as_ptr()) }.to_bytes();
    // SAFETY: caller supplies the result's list[u8] descriptor.
    unsafe { byte_list(bytes, ty) }
}

unsafe fn symlink(target: u128, link: u128) -> Result<u128, Error> {
    // SAFETY: compiler supplies live borrowed path lists. Finish fallible
    // conversion of both arguments before creating anything in the filesystem.
    let target = unsafe { bounded_path(target)? };
    let link = unsafe { bounded_path(link)? };
    // SAFETY: both arrays contain checked, NUL-terminated native byte paths.
    if unsafe { libc::symlink(target.as_ptr().cast(), link.as_ptr().cast()) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(0)
}

#[inline(always)]
pub(super) unsafe fn path_call(
    op: i64,
    a: u128,
    b: u128,
    descriptor: &'static Type,
) -> Result<u128, Error> {
    // SAFETY: the compiler supplies live borrowed byte lists and the result metadata for op.
    unsafe {
        match op {
            632 => {
                let path = bounded_path(a)?;
                checked(libc::mkdir(path.as_ptr(), b as libc::mode_t))?;
                Ok(0)
            }
            633 => {
                let path = bounded_path(a)?;
                let mut info = std::mem::MaybeUninit::<libc::stat>::uninit();
                checked(libc::stat(path.as_ptr(), info.as_mut_ptr()))?;
                // stat follows links without requiring directory read access.
                if info.assume_init().st_mode & libc::S_IFMT != libc::S_IFDIR {
                    return Err(std::io::Error::from_raw_os_error(libc::ENOTDIR).into());
                }
                Ok(0)
            }
            630 => symlink(a, b),
            631 => canonicalize(a, descriptor.variants[0].fields[0]),
            161 => byte_list(
                &join(&contiguous(a)?, &contiguous(b)?)?,
                descriptor.variants[0].fields[0],
            ),
            162 => {
                let bytes = contiguous(a)?;
                let path = Path::new(OsStr::from_bytes(&bytes));
                let result = if b == 0 {
                    path.parent().map(Path::as_os_str)
                } else {
                    path.file_name()
                };
                match result {
                    None => Ok(0),
                    Some(part) => Ok(super::super::wrap(
                        byte_list(
                            part.as_bytes(),
                            descriptor.variants[0].fields[0].variants[1].fields[0],
                        )?,
                        1,
                    )),
                }
            }
            163 => {
                let bytes = contiguous(a)?;
                let ty = descriptor.variants[0].fields[0];
                let owner = OwnedValue {
                    value: super::super::try_collection_new(ty, 0)? as u128,
                    ty,
                };
                for component in Path::new(OsStr::from_bytes(&bytes)).components() {
                    let child = OwnedValue {
                        value: byte_list(component.as_os_str().as_bytes(), ty.key())?,
                        ty: ty.key(),
                    };
                    (*(owner.value as *mut Collection)).try_store(child.value, 0)?;
                    child.into_value();
                }
                Ok(owner.into_value())
            }
            164 => {
                let bytes = contiguous(a)?;
                let mut escaped = Vec::new();
                reserve(
                    &mut escaped,
                    bytes
                        .len()
                        .checked_mul(4)
                        .ok_or(AllocError::CapacityOverflow)?,
                )?;
                const HEX: &[u8; 16] = b"0123456789abcdef";
                for byte in bytes {
                    match byte {
                        b'\\' | b'"' => escaped.extend_from_slice(&[b'\\', byte]),
                        0x20..=0x7e => escaped.push(byte),
                        _ => escaped.extend_from_slice(&[
                            b'\\',
                            b'x',
                            HEX[(byte >> 4) as usize],
                            HEX[(byte & 15) as usize],
                        ]),
                    }
                }
                Ok(
                    crate::strings::try_new(std::str::from_utf8(&escaped).expect("ASCII escapes"))?
                        as u128,
                )
            }
            _ => unreachable!("POSIX path opcode"),
        }
    }
}

#[inline(always)]
pub(super) unsafe fn rooted_call(
    op: i64,
    a: u128,
    b: u128,
    c: u128,
    ty: &'static Type,
) -> Result<u128, Error> {
    // SAFETY: the compiler borrows the open directory/file and validated single-component names.
    unsafe {
        let fd = crate::files::descriptor(a as *const crate::files::File)?;
        match op {
            263..=265 => {
                let name = leaf(contiguous(b)?)?;
                checked(match op {
                    263 => libc::mkdirat(fd, name.as_ptr().cast(), c as libc::mode_t),
                    264 => libc::unlinkat(fd, name.as_ptr().cast(), 0),
                    _ => libc::unlinkat(fd, name.as_ptr().cast(), libc::AT_REMOVEDIR),
                })
            }
            266 => {
                let old = leaf(contiguous(b)?)?;
                let new = leaf(contiguous(c)?)?;
                #[cfg(target_os = "linux")]
                let status = renameat2(
                    fd,
                    old.as_ptr().cast(),
                    fd,
                    new.as_ptr().cast(),
                    libc::RENAME_NOREPLACE,
                );
                #[cfg(target_os = "macos")]
                let status = libc::renameatx_np(
                    fd,
                    old.as_ptr().cast(),
                    fd,
                    new.as_ptr().cast(),
                    libc::RENAME_EXCL,
                );
                checked(status)
            }
            610 => {
                let name = leaf(contiguous(b)?)?;
                crate::files::prepare_read_write(ty.variants[0].fields[0], || {
                    let opened = libc::openat(
                        fd,
                        name.as_ptr().cast(),
                        libc::O_NOFOLLOW
                            | libc::O_CLOEXEC
                            | libc::O_CREAT
                            | libc::O_EXCL
                            | libc::O_RDWR,
                        c as libc::c_uint,
                    );
                    if opened < 0 {
                        return Err(std::io::Error::last_os_error().into());
                    }
                    Ok(std::fs::File::from_raw_fd(opened))
                })
            }
            611 => checked(libc::fchmod(fd, b as libc::mode_t)),
            _ => unreachable!("POSIX directory mutation opcode"),
        }
    }
}
