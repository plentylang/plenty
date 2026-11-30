//! Ordinary, path-based creation. Confined Root operations require a separate
//! handle-relative backend. Existing entries retain their security descriptors.
use super::{AllocError, Error, Kind};
use std::ffi::c_void;
use std::fs::{self, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr;

#[repr(C)]
struct SecurityAttributes {
    length: u32,
    descriptor: *mut c_void,
    inherit_handle: i32,
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorA(
        sddl: *const u8,
        revision: u32,
        descriptor: *mut *mut c_void,
        size: *mut u32,
    ) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateDirectoryW(path: *const u16, security: *const SecurityAttributes) -> i32;
    fn LocalFree(pointer: *mut c_void) -> *mut c_void;
    fn GetVolumeInformationByHandleW(
        file: *mut c_void,
        name: *mut u16,
        name_size: u32,
        serial: *mut u32,
        max_component: *mut u32,
        flags: *mut u32,
        fs_name: *mut u16,
        fs_name_size: u32,
    ) -> i32;
}

struct OwnerAcl(*mut c_void);

impl OwnerAcl {
    fn new() -> Result<Self, Error> {
        let mut descriptor = ptr::null_mut();
        // Protected DACL. OWNER RIGHTS receives full access to the directory
        // and child objects. Supply it when creating, never after publication.
        // SAFETY: constant terminated SDDL and writable pointer output.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorA(
                c"D:P(A;OICI;FA;;;OW)".as_ptr().cast(),
                1,
                &mut descriptor,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self(descriptor))
    }
}
impl Drop for OwnerAcl {
    fn drop(&mut self) {
        // SAFETY: the conversion API returned one LocalAlloc allocation.
        unsafe { LocalFree(self.0) };
    }
}

fn require_persistent_acl(parent: &Path) -> Result<(), Error> {
    let directory = OpenOptions::new()
        .access_mode(0x80) // FILE_READ_ATTRIBUTES
        .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS opens directories
        .open(parent)?;
    let mut flags = 0;
    // SAFETY: directory owns the handle; flags is writable; omitted outputs are null.
    if unsafe {
        GetVolumeInformationByHandleW(
            directory.as_raw_handle(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut flags,
            ptr::null_mut(),
            0,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    if flags & 8 == 0 {
        // FILE_PERSISTENT_ACLS
        return Err(Kind::Unsupported.into());
    }
    Ok(())
}

fn is_directory(path: &Path) -> io::Result<()> {
    if fs::metadata(path)?.is_dir() {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(267)) // ERROR_DIRECTORY
    }
}

pub(super) fn create_dirs(bytes: &[u8], mode: u32) -> Result<(), Error> {
    if bytes.is_empty() || bytes.contains(&0) || mode > 0o777 {
        return Err(Kind::InvalidInput.into());
    }
    if mode != 0o700 {
        return Err(Kind::Unsupported.into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Error::InvalidUtf8)?;
    let path = Path::new(text);
    let mut prefixes = Vec::new();
    for prefix in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        prefixes
            .try_reserve(1)
            .map_err(|_| AllocError::OutOfMemory)?;
        prefixes.push(prefix);
    }
    let acl = OwnerAcl::new()?;
    let attrs = SecurityAttributes {
        length: size_of::<SecurityAttributes>() as u32,
        descriptor: acl.0,
        inherit_handle: 0,
    };
    let mut wide = Vec::new();
    wide.try_reserve(text.len().saturating_add(1))
        .map_err(|_| AllocError::OutOfMemory)?;
    for prefix in prefixes.into_iter().rev() {
        match is_directory(prefix) {
            Ok(()) => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        let Some(parent) = prefix.parent() else {
            // A missing drive or share root cannot be constructed.
            return Err(io::Error::from_raw_os_error(3).into());
        };
        require_persistent_acl(if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        })?;
        wide.clear();
        // All prefixes borrow portions of the validated UTF-8 input.
        wide.extend(prefix.to_str().ok_or(Error::InvalidUtf8)?.encode_utf16());
        wide.push(0);
        // SAFETY: the UTF-16 pathname is terminated and the descriptor lives across the call.
        if unsafe { CreateDirectoryW(wide.as_ptr(), &attrs) } == 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::AlreadyExists {
                return Err(error.into());
            }
            is_directory(prefix)?;
        }
    }
    Ok(())
}
