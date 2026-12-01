//! Windows path operations and directory-handle-relative child acquisition.
use super::{AllocError, Error, Kind};
use std::ffi::c_void;
use std::fs::{self, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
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
    fn SetKernelObjectSecurity(
        handle: *mut c_void,
        information: u32,
        descriptor: *mut c_void,
    ) -> i32;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorA(
        sddl: *const u8,
        revision: u32,
        descriptor: *mut *mut c_void,
        size: *mut u32,
    ) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandleEx(
        handle: *mut c_void,
        class: i32,
        info: *mut c_void,
        size: u32,
    ) -> i32;
    fn GetFinalPathNameByHandleW(
        handle: *mut c_void,
        buffer: *mut u16,
        len: u32,
        flags: u32,
    ) -> u32;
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
    persistent_acl(&directory)
}

fn persistent_acl(directory: &fs::File) -> Result<(), Error> {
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

/// Lexical joining keeps both operands' spelling. A rooted child without a
/// drive retains the base prefix. A prefixed child supplies its own drive.
pub(super) fn join(mut base: Vec<u8>, child: Vec<u8>) -> Result<Vec<u8>, Error> {
    use std::path::{Component, Prefix};

    let base_path = Path::new(std::str::from_utf8(&base).map_err(|_| Error::InvalidUtf8)?);
    let child_path = Path::new(std::str::from_utf8(&child).map_err(|_| Error::InvalidUtf8)?);
    if matches!(child_path.components().next(), Some(Component::Prefix(_))) {
        return Ok(child);
    }
    let prefix = match base_path.components().next() {
        Some(Component::Prefix(prefix)) => Some(prefix),
        _ => None,
    };
    let verbatim = prefix.is_some_and(|p| p.kind().is_verbatim());
    if child_path.has_root() {
        base.truncate(prefix.map_or(0, |p| p.as_os_str().len()));
    } else {
        let bare_drive = prefix.is_some_and(|p| {
            matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
                && p.as_os_str().len() == base.len()
        });
        if !bare_drive && base.last().is_some_and(|b| !matches!(b, b'/' | b'\\')) {
            super::reserve(&mut base, 1)?;
            base.push(b'\\');
        }
    }
    super::reserve(&mut base, child.len())?;
    if verbatim {
        // Verbatim filesystem paths recognize only backslashes as separators.
        base.extend(child.into_iter().map(|b| if b == b'/' { b'\\' } else { b }));
    } else {
        base.extend_from_slice(&child);
    }
    Ok(base)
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

fn checked_path(bytes: &[u8]) -> Result<&Path, Error> {
    if bytes.is_empty() || bytes.contains(&0) {
        return Err(Kind::InvalidInput.into());
    }
    Ok(Path::new(
        std::str::from_utf8(bytes).map_err(|_| Error::InvalidUtf8)?,
    ))
}

const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;

pub(super) fn open_root(bytes: &[u8]) -> Result<fs::File, Error> {
    let path = checked_path(bytes)?;
    // A trailing separator can make the link an intermediate component. Keep
    // drive/share roots intact, including the distinction between C: and C:\.
    let path = if path.file_name().is_some() {
        Path::new(
            path.to_str()
                .ok_or(Error::InvalidUtf8)?
                .trim_end_matches(['/', '\\']),
        )
    } else {
        path
    };
    // A caller may open a read-only root. Keep WRITE_DAC when available so
    // mode changes use the original handle without looking the name up again.
    let mut options = OpenOptions::new();
    options.custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT);
    let file = match options.access_mode(0x80 | 0x40000).open(path) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            options.access_mode(0x80).open(path)?
        }
        result => result?,
    };
    let metadata = file.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & 0x400 != 0 {
        return Err(Kind::InvalidInput.into());
    }
    Ok(file)
}

/// Open a permanent lockfile without truncating it or following a final reparse point.
pub(crate) fn open_lock(bytes: &[u8], exclusive: bool) -> Result<fs::File, Error> {
    let path = checked_path(bytes)?;
    // Path::file_name strips trailing separators and ".". The lock must
    // refer to the caller's final named file, not a normalized predecessor.
    if bytes
        .rsplit(|b| matches!(b, b'/' | b'\\'))
        .next()
        .is_none_or(|name| name.is_empty() || name == b".")
    {
        return Err(Kind::InvalidInput.into());
    }
    let leaf = path.file_name().ok_or(Kind::InvalidInput)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let directory = OpenOptions::new()
        .access_mode(0x80)
        .custom_flags(BACKUP_SEMANTICS)
        .open(parent)?;
    open_child(
        &directory,
        leaf.as_encoded_bytes(),
        Child::Lock { exclusive },
    )
}

pub(super) fn private_directory(file: &fs::File, mode: u32) -> Result<(), Error> {
    if mode != 0o700 || !file.metadata()?.is_dir() {
        return Err(Kind::Unsupported.into());
    }
    persistent_acl(file)?;
    let acl = OwnerAcl::new()?;
    // Update the DACL and mark it protected; preserve the owner and group.
    // SAFETY: the descriptor and file both live throughout the call.
    if unsafe { SetKernelObjectSecurity(file.as_raw_handle(), 0x80000004, acl.0) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

pub(super) fn canonicalize(bytes: &[u8]) -> Result<String, Error> {
    let file = OpenOptions::new()
        .access_mode(0x80)
        .custom_flags(BACKUP_SEMANTICS)
        .open(checked_path(bytes)?)?;
    let mut wide = Vec::<u16>::new();
    loop {
        // SAFETY: a zero-length query does not write. Otherwise the buffer
        // has exactly the advertised initialized length. Keep the handle live.
        let len = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                wide.as_mut_ptr(),
                wide.len() as u32,
                0,
            )
        };
        if len == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let len = len as usize;
        if len < wide.len() {
            wide.truncate(len);
            break;
        }
        // On insufficient space the returned count includes the terminator.
        wide.try_reserve(len - wide.len())
            .map_err(|_| AllocError::OutOfMemory)?;
        wide.resize(len, 0);
    }
    let mut text = String::new();
    text.try_reserve(wide.len() * 3)
        .map_err(|_| AllocError::OutOfMemory)?;
    for ch in char::decode_utf16(wide) {
        text.push(ch.map_err(|_| Error::InvalidUtf8)?);
    }
    Ok(text)
}

// NtCreateFile accepts a directory handle and a counted UTF-16 child name.
// Win32 CreateDirectoryW takes only a path and cannot provide this contract.
#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}
#[repr(C)]
struct ObjectAttributes {
    length: u32,
    root: *mut c_void,
    name: *mut UnicodeString,
    attributes: u32,
    security_descriptor: *mut c_void,
    security_qos: *mut c_void,
}
#[repr(C)]
pub(super) struct IoStatusBlock {
    pub(super) status_or_pointer: usize,
    pub(super) information: usize,
}
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtCreateFile(
        handle: *mut *mut c_void,
        access: u32,
        attributes: *const ObjectAttributes,
        status: *mut IoStatusBlock,
        allocation: *const i64,
        file_attributes: u32,
        sharing: u32,
        disposition: u32,
        options: u32,
        ea_buffer: *const c_void,
        ea_length: u32,
    ) -> i32;
    pub(super) fn RtlNtStatusToDosError(status: i32) -> u32;
}

pub(super) enum Child {
    Directory(Option<u32>),
    ListHeldDirectory,
    CreateFile(u32),
    ReadFile,
    Lock { exclusive: bool },
    RemoveFile,
    RemoveDir,
    Move,
}

fn child_name(bytes: &[u8]) -> Result<Vec<u16>, Error> {
    if bytes.is_empty()
        || matches!(bytes, b"." | b"..")
        || bytes.iter().any(|b| matches!(b, 0 | b'/' | b'\\' | b':'))
    {
        return Err(Kind::InvalidInput.into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Error::InvalidUtf8)?;
    let units = text.encode_utf16().count();
    u16::try_from(units.saturating_mul(2)).map_err(|_| Kind::InvalidInput)?;
    let mut wide = Vec::new();
    wide.try_reserve_exact(units)
        .map_err(|_| AllocError::OutOfMemory)?;
    wide.extend(text.encode_utf16());
    Ok(wide)
}

pub(super) fn open_child(
    parent: &fs::File,
    bytes: &[u8],
    operation: Child,
) -> Result<fs::File, Error> {
    // A zero-length NT name reopens the root handle's own object. Keep it
    // private to enumeration; user-supplied child names still require a leaf.
    let mut wide = if matches!(operation, Child::ListHeldDirectory) {
        Vec::new()
    } else {
        child_name(bytes)?
    };
    let length = (wide.len() * 2) as u16;
    let mut name = UnicodeString {
        length,
        maximum_length: length,
        buffer: wide.as_mut_ptr(),
    };
    let create = matches!(operation, Child::CreateFile(_) | Child::Directory(Some(_)));
    let acl = match operation {
        Child::CreateFile(0o600) | Child::Lock { .. } | Child::Directory(Some(0o700)) => {
            persistent_acl(parent)?;
            Some(OwnerAcl::new()?)
        }
        Child::CreateFile(_) | Child::Directory(Some(_)) => return Err(Kind::Unsupported.into()),
        _ => None,
    };
    let (access, kind) = match operation {
        Child::ListHeldDirectory => (1, 1), // FILE_LIST_DIRECTORY, FILE_DIRECTORY_FILE
        Child::Directory(_) => (0x40080, 1), // WRITE_DAC | FILE_READ_ATTRIBUTES, directory
        Child::Lock { exclusive: false } => (0x80000000, 0x40), // GENERIC_READ, non-directory
        Child::CreateFile(_) | Child::Lock { exclusive: true } => (0xc0000000, 0x40), // GENERIC_READ | GENERIC_WRITE, non-directory
        Child::ReadFile => (0x80000000, 0x40),
        Child::RemoveFile => (0x10000, 0x40), // DELETE, non-directory
        Child::RemoveDir => (0x10080, 1),     // DELETE | FILE_READ_ATTRIBUTES, directory
        Child::Move => (0x10000, 0),          // DELETE, either file or directory
    };
    let attributes = ObjectAttributes {
        length: size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(),
        name: &mut name,
        attributes: 0x40, // OBJ_CASE_INSENSITIVE
        security_descriptor: acl.as_ref().map_or(ptr::null_mut(), |acl| acl.0),
        security_qos: ptr::null_mut(),
    };
    let open = |access: u32| -> io::Result<fs::File> {
        let mut handle = ptr::null_mut();
        let mut status = IoStatusBlock {
            status_or_pointer: 0,
            information: 0,
        };
        // SAFETY: all buffers and the parent and ACL outlive this synchronous call.
        let result = unsafe {
            NtCreateFile(
                &mut handle,
                access | 0x0010_0000,
                &attributes,
                &mut status,
                ptr::null(),
                0,
                match operation {
                    // The reservation belongs to the file object and survives
                    // in a duplicate handle even if the opening process dies.
                    Child::Lock { exclusive: false } => 1, // FILE_SHARE_READ
                    Child::Lock { exclusive: true } => 0,
                    _ => 7,
                },
                if matches!(operation, Child::Lock { .. }) {
                    3
                } else if create {
                    2
                } else {
                    1
                }, // OPEN_IF / CREATE / OPEN
                0x0020_0020 | kind, // FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT
                ptr::null(),
                0,
            )
        };
        if result < 0 {
            // SAFETY: pure conversion of the returned NTSTATUS.
            return Err(io::Error::from_raw_os_error(
                unsafe { RtlNtStatusToDosError(result) } as i32,
            ));
        }
        // SAFETY: a successful call returned a new, owned handle.
        Ok(unsafe { fs::File::from_raw_handle(handle) })
    };
    let child = match open(access) {
        // FILE_READ_ATTRIBUTES | WRITE_DAC
        Err(e)
            if matches!(operation, Child::Directory(None))
                && e.kind() == io::ErrorKind::PermissionDenied =>
        {
            open(0x80)?
        }
        result => result?,
    };
    if matches!(
        operation,
        Child::Directory(None) | Child::ReadFile | Child::Lock { .. } | Child::RemoveDir
    ) && child.metadata()?.file_attributes() & 0x400 != 0
    {
        return Err(Kind::InvalidInput.into());
    }
    Ok(child)
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtSetInformationFile(
        handle: *mut c_void,
        status: *mut IoStatusBlock,
        data: *mut c_void,
        len: u32,
        class: u32,
    ) -> i32;
}

// The native call consumes the buffer synchronously and never retains it.
fn set_information(file: &fs::File, class: u32, data: &mut [u8]) -> Result<(), Error> {
    let mut io = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    // SAFETY: data has the layout and alignment required by the specified class.
    let result = unsafe {
        NtSetInformationFile(
            file.as_raw_handle(),
            &mut io,
            data.as_mut_ptr().cast(),
            data.len() as u32,
            class,
        )
    };
    if result < 0 {
        return Err(
            io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(result) } as i32).into(),
        );
    }
    Ok(())
}

#[repr(C)]
#[derive(Default, Eq, PartialEq)]
struct FileIdInfo {
    volume: u64,
    id: [u8; 16],
}

fn directory_id(file: &fs::File) -> Result<FileIdInfo, Error> {
    let mut info = FileIdInfo::default();
    // FileIdInfo (18) identifies the open object by volume and 128-bit file ID.
    // SAFETY: this live, aligned output is exactly the required structure size.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            18,
            ptr::from_mut(&mut info).cast(),
            size_of::<FileIdInfo>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(info)
}

pub(super) fn same_directory(
    held: &fs::File,
    parent: &fs::File,
    name: &[u8],
) -> Result<bool, Error> {
    let current = open_child(parent, name, Child::Directory(None))?;
    Ok(directory_id(held)? == directory_id(&current)?)
}

pub(super) fn remove_dir(parent: &fs::File, bytes: &[u8]) -> Result<(), Error> {
    let child = open_child(parent, bytes, Child::RemoveDir)?;
    set_information(&child, 13, &mut [1])
}

pub(super) fn remove_file(parent: &fs::File, bytes: &[u8]) -> Result<(), Error> {
    let file = open_child(parent, bytes, Child::RemoveFile)?;
    set_information(&file, 13, &mut [1]) // FileDispositionInformation, delete on close
}

pub(super) fn move_child(parent: &fs::File, from: &[u8], to: &[u8]) -> Result<(), Error> {
    #[repr(C)]
    struct Rename {
        replace: u32,
        root: *mut c_void,
        length: u32,
        name: [u16; 1],
    }
    let name = child_name(to)?;
    let bytes = name.len() * 2;
    let size = size_of::<Rename>().max(std::mem::offset_of!(Rename, name) + bytes);
    let words = size.div_ceil(size_of::<usize>());
    let mut buffer = Vec::<usize>::new();
    buffer
        .try_reserve_exact(words)
        .map_err(|_| AllocError::OutOfMemory)?;
    buffer.resize(words, 0);
    let source = open_child(parent, from, Child::Move)?;
    // SAFETY: the initialized word buffer provides the header's pointer alignment
    // and space for the counted UTF-16 tail. Zero replace means no overwrite.
    unsafe {
        let header = buffer.as_mut_ptr().cast::<Rename>();
        (*header).root = parent.as_raw_handle();
        (*header).length = bytes as u32;
        ptr::copy_nonoverlapping(
            name.as_ptr(),
            (&raw mut (*header).name).cast::<u16>(),
            name.len(),
        );
        let data = std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), size);
        set_information(&source, 10, data) // FileRenameInformation
    }
}

#[cfg(test)]
mod lock_tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Command, Stdio};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn DuplicateHandle(
            source_process: *mut c_void,
            source: *mut c_void,
            target_process: *mut c_void,
            target: *mut *mut c_void,
            access: u32,
            inherit: i32,
            options: u32,
        ) -> i32;
    }

    #[test]
    fn lock_copy_outlives_owner_process() {
        const OWNER_PATH: &str = "PLENTY_TEST_LOCK_OWNER_PATH";
        if let Ok(path) = std::env::var(OWNER_PATH) {
            let file = open_lock(path.as_bytes(), false).unwrap();
            file.try_lock_shared().unwrap();
            println!("PLENTY_HANDLE={}", file.as_raw_handle() as usize);
            io::stdout().flush().unwrap();
            let mut end = [0];
            io::stdin().read_exact(&mut end).unwrap();
            return;
        }

        let dir = std::env::temp_dir().join(format!("plenty-lock-owner-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("compiler.lock");
        let bytes = path.to_str().unwrap().as_bytes();
        let mut owner = Command::new(std::env::current_exe().unwrap())
            .args(["lock_copy_outlives_owner_process", "--nocapture"])
            .env(OWNER_PATH, &path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let handle = BufReader::new(owner.stdout.take().unwrap())
            .lines()
            .map(Result::unwrap)
            .find_map(|line| line.split_once("PLENTY_HANDLE=")?.1.parse::<usize>().ok())
            .expect("owner did not publish its lock handle");
        let mut copy = ptr::null_mut();
        // SAFETY: the owner holds this handle until killed. The destination
        // belongs to this process and receives one independently owned handle.
        let result = unsafe {
            DuplicateHandle(
                owner.as_raw_handle(),
                handle as *mut _,
                GetCurrentProcess(),
                &mut copy,
                0,
                0,
                2,
            )
        };
        assert_ne!(result, 0, "{}", io::Error::last_os_error());
        let copy = unsafe { fs::File::from_raw_handle(copy) };
        owner.kill().unwrap();
        owner.wait().unwrap();

        let shared = open_lock(bytes, false).unwrap();
        shared.try_lock_shared().unwrap();
        drop(shared);
        assert!(matches!(open_lock(bytes, true), Err(Error::System(error))
            if error.raw_os_error() == Some(32)));
        drop(copy);
        let exclusive = open_lock(bytes, true).unwrap();
        exclusive.try_lock().unwrap();
        drop(exclusive);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
