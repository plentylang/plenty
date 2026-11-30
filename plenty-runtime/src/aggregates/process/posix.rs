use super::*;
use std::ffi::{CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::process::Command;

const CHANGE_DIR: u64 = 1 << 24;
const CLEAR_ENV: u64 = 1 << 25;

pub(super) unsafe fn current_directory(ty: &'static Type) -> Result<u128, Error> {
    let mut size = 256usize;
    let mut bytes = Vec::new();
    loop {
        bytes
            .try_reserve(size - bytes.len())
            .map_err(|_| crate::memory::AllocError::OutOfMemory)?;
        bytes.resize(size, 0u8);
        // SAFETY: the buffer holds size writable bytes. On success getcwd
        // writes a terminated path into that buffer, which we copy before
        // releasing it. A supplied buffer forbids libc allocating storage.
        if !unsafe { libc::getcwd(bytes.as_mut_ptr().cast(), size) }.is_null() {
            let path = unsafe { std::ffi::CStr::from_ptr(bytes.as_ptr().cast()) };
            return unsafe { byte_list(path.to_bytes(), ty) };
        }
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ERANGE) {
            return Err(error.into());
        }
        size = size
            .checked_mul(2)
            .filter(|size| *size <= isize::MAX as usize)
            .ok_or(crate::memory::AllocError::CapacityOverflow)?;
    }
}

pub(super) fn command(
    spec: &[u8],
    argc: u128,
    flags: u64,
    replace: bool,
) -> Result<Command, Error> {
    // Replacement permits only environment edits and explicit inherited files.
    // Reject process-global setup before Command can apply any of it.
    if replace && flags & !CLEAR_ENV != 0 {
        return Err(Kind::InvalidInput.into());
    }
    let spec = spec.strip_suffix(&[0]).ok_or(Kind::InvalidInput)?;
    let mut parts = spec.split(|byte| *byte == 0);
    let mut next = || parts.next().ok_or(Kind::InvalidInput);
    let program = next()?;
    if program.is_empty() || (replace && !program.starts_with(b"/")) {
        return Err(Kind::InvalidInput.into());
    }
    let mut command = Command::new(OsStr::from_bytes(program));
    for _ in 0..argc as u64 {
        command.arg(OsStr::from_bytes(next()?));
    }
    if flags & CHANGE_DIR != 0 {
        command.current_dir(OsStr::from_bytes(next()?));
    }
    if flags & CLEAR_ENV != 0 {
        command.env_clear();
    }
    for edit in parts {
        match edit.iter().position(|byte| *byte == b'=') {
            Some(0) => return Err(Kind::InvalidInput.into()),
            Some(at) => {
                command.env(
                    OsStr::from_bytes(&edit[..at]),
                    OsStr::from_bytes(&edit[at + 1..]),
                );
            }
            None if edit.is_empty() => return Err(Kind::InvalidInput.into()),
            None => {
                command.env_remove(OsStr::from_bytes(edit));
            }
        }
    }
    Ok(command)
}

pub(super) unsafe fn descriptors(inherited: &Collection) -> Result<([i32; 64], usize), Error> {
    let count = inherited.entries.len();
    if count > 64 {
        return Err(Kind::InvalidInput.into());
    }
    let mut descriptors = [0i32; 64];
    for (slot, entry) in descriptors.iter_mut().zip(inherited.entries.iter()) {
        // SAFETY: the compiler checks the borrowed list[File] operand.
        *slot = unsafe { crate::files::descriptor(entry.key as *const crate::files::File)? };
        if *slot < 3 {
            return Err(Kind::InvalidInput.into());
        }
    }
    Ok((descriptors, count))
}

pub(super) unsafe fn exec(
    spec: &[u8],
    argc: u128,
    flags: u64,
    inherited: &Collection,
) -> Result<u128, Error> {
    let command = command(spec, argc, flags, true)?;
    // SAFETY: the intrinsic borrows all selected File owners for the call.
    let (descriptors, count) = unsafe { descriptors(inherited)? };
    // Construct execve's environment without changing this process.
    // Rust Command::exec can reset signal dispositions before a failed
    // exec; direct execve keeps failure transparent for proxy callers.
    let mut environment = if flags & CLEAR_ENV != 0 {
        std::collections::BTreeMap::new()
    } else {
        std::env::vars_os().collect()
    };
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => {
                environment.insert(key.to_owned(), value.to_owned());
            }
            None => {
                environment.remove(key);
            }
        }
    }
    let cstring = |value: &[u8]| CString::new(value).map_err(|_| Error::from(Kind::InvalidInput));
    let executable = cstring(command.get_program().as_bytes())?;
    let mut arguments = vec![executable.clone()];
    for argument in command.get_args() {
        arguments.push(cstring(argument.as_bytes())?);
    }
    let mut variables = Vec::with_capacity(environment.len());
    for (key, value) in environment {
        let mut pair = key.as_bytes().to_vec();
        pair.push(b'=');
        pair.extend_from_slice(value.as_bytes());
        variables.push(cstring(&pair)?);
    }
    let mut argv: Vec<_> = arguments.iter().map(|value| value.as_ptr()).collect();
    argv.push(std::ptr::null());
    let mut envp: Vec<_> = variables.iter().map(|value| value.as_ptr()).collect();
    envp.push(std::ptr::null());
    // Owners remain live across the syscall; only exec success skips
    // restoration. Callers must quiesce other threads that spawn tools.
    let mut old_flags = [-1; 64];
    let outcome = (|| {
        for (index, &fd) in descriptors[..count].iter().enumerate() {
            // SAFETY: live borrowed File descriptors.
            old_flags[index] = unsafe { libc::fcntl(fd, libc::F_GETFD) };
            if old_flags[index] == -1 {
                return Err(std::io::Error::last_os_error());
            }
        }
        for &fd in &descriptors[..count] {
            // SAFETY: live borrowed File descriptors.
            if unsafe { libc::fcntl(fd, libc::F_SETFD, 0) } == -1 {
                return Err(std::io::Error::last_os_error());
            }
        }
        // SAFETY: NUL-terminated argv/envp arrays borrow live CStrings.
        unsafe { libc::execve(executable.as_ptr(), argv.as_ptr(), envp.as_ptr()) };
        Err(std::io::Error::last_os_error())
    })();
    for (index, &fd) in descriptors[..count].iter().enumerate() {
        // SAFETY: owners remain borrowed and each flag was observed.
        if old_flags[index] != -1
            && unsafe { libc::fcntl(fd, libc::F_SETFD, old_flags[index]) } == -1
        {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    outcome.map_err(Into::into)
}
