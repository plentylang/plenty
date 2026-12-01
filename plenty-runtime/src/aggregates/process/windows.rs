//! Foreground executable proxy. CreateProcess inherits an explicit handle list
//! atomically; the caller waits and exits with the child's full DWORD status.
use super::*;
use std::cmp::Ordering;
use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr;

#[repr(C)]
#[derive(Default)]
struct StartupInfo {
    size: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    dimensions: [u32; 7],
    flags: u32,
    show: u16,
    reserved_size: u16,
    reserved_bytes: *mut u8,
    streams: [RawHandle; 3],
}

#[repr(C)]
#[derive(Default)]
struct StartupInfoEx {
    info: StartupInfo,
    attributes: *mut c_void,
}

#[repr(C)]
#[derive(Default)]
struct ProcessInfo {
    process: RawHandle,
    thread: RawHandle,
    pid: u32,
    tid: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetStdHandle(which: u32) -> RawHandle;
    fn GetCurrentProcess() -> RawHandle;
    fn DuplicateHandle(
        source_process: RawHandle,
        source: RawHandle,
        dest_process: RawHandle,
        dest: *mut RawHandle,
        access: u32,
        inherit: i32,
        options: u32,
    ) -> i32;
    fn SetHandleInformation(handle: RawHandle, mask: u32, flags: u32) -> i32;
    fn InitializeProcThreadAttributeList(
        list: *mut c_void,
        count: u32,
        flags: u32,
        size: *mut usize,
    ) -> i32;
    fn UpdateProcThreadAttribute(
        list: *mut c_void,
        flags: u32,
        key: usize,
        value: *const c_void,
        size: usize,
        previous: *mut c_void,
        returned: *mut usize,
    ) -> i32;
    fn DeleteProcThreadAttributeList(list: *mut c_void);
    fn CreateProcessW(
        app: *const u16,
        cmd: *mut u16,
        process_security: *const c_void,
        thread_security: *const c_void,
        inherit: i32,
        flags: u32,
        env: *const u16,
        cwd: *const u16,
        startup: *mut StartupInfo,
        result: *mut ProcessInfo,
    ) -> i32;
    fn WaitForSingleObject(handle: RawHandle, timeout: u32) -> u32;
    fn GetExitCodeProcess(handle: RawHandle, code: *mut u32) -> i32;
    fn CompareStringOrdinal(
        a: *const u16,
        alen: i32,
        b: *const u16,
        blen: i32,
        ignore_case: i32,
    ) -> i32;
}

fn checked(result: i32) -> Result<(), Error> {
    if result == 0 {
        Err(io::Error::last_os_error().into())
    } else {
        Ok(())
    }
}

fn wide(text: &[u8]) -> Result<Vec<u16>, Error> {
    Ok(std::str::from_utf8(text)
        .map_err(|_| Error::InvalidUtf8)?
        .encode_utf16()
        .collect())
}

// Quote each CRT argument, doubling backslashes before a quote or closing delimiter.
fn append_arg(line: &mut Vec<u16>, arg: &[u16]) {
    const QUOTE: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    line.extend([32, QUOTE]);
    let mut slashes = 0;
    for &unit in arg {
        if unit == SLASH {
            slashes += 1;
            continue;
        }
        let count = if unit == QUOTE {
            2 * slashes + 1
        } else {
            slashes
        };
        line.extend(std::iter::repeat_n(SLASH, count));
        line.push(unit);
        slashes = 0;
    }
    line.extend(std::iter::repeat_n(SLASH, 2 * slashes));
    line.push(QUOTE);
}

fn key_order(a: &[u16], b: &[u16]) -> Ordering {
    // All keys come from valid, bounded Windows environment entries or command edits.
    unsafe { CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) }
        .cmp(&2)
}

fn environment<'a>(edits: impl Iterator<Item = &'a [u8]>, clear: bool) -> Result<Vec<u16>, Error> {
    let mut vars: Vec<(Vec<u16>, Vec<u16>)> = Vec::new();
    if !clear {
        vars.extend(
            std::env::vars_os()
                .map(|(key, value)| (key.encode_wide().collect(), value.encode_wide().collect())),
        );
    }
    for edit in edits {
        let mut pair = edit.splitn(2, |&b| b == b'=');
        let key = wide(pair.next().unwrap())?;
        if key.is_empty() {
            return Err(Kind::InvalidInput.into());
        }
        vars.retain(|(old, _)| !key_order(old, &key).is_eq());
        if let Some(value) = pair.next() {
            vars.push((key, wide(value)?));
        }
    }
    vars.sort_by(|(a, _), (b, _)| key_order(a, b));
    let mut block = Vec::new();
    for (key, value) in vars {
        block.extend(key);
        block.push(61);
        block.extend(value);
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

struct Attributes(Vec<usize>);

impl Attributes {
    fn new(handles: &[RawHandle]) -> Result<Self, Error> {
        let mut size = 0;
        // First call measures the opaque attribute list. Vec<usize> supplies its alignment.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut size) };
        if size == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
        let list = storage.as_mut_ptr().cast();
        checked(unsafe { InitializeProcThreadAttributeList(list, 1, 0, &mut size) })?;
        let owner = Self(storage);
        // PROC_THREAD_ATTRIBUTE_HANDLE_LIST retains this slice through CreateProcessW.
        checked(unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                0x20002,
                handles.as_ptr().cast(),
                size_of_val(handles),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        })?;
        Ok(owner)
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) }
    }
}

// These are command-owned non-inheritable duplicates. Keep their numeric values
// stable for child argv/env and restore every flag, including after a failed launch.
struct Selected(Vec<RawHandle>);
impl Drop for Selected {
    fn drop(&mut self) {
        for &handle in &self.0 {
            unsafe { SetHandleInformation(handle, 1, 0) };
        }
    }
}

fn launch(
    app: &[u16],
    line: &mut [u16],
    env: &[u16],
    inherited: &Collection,
) -> Result<OwnedHandle, Error> {
    let mut startup = StartupInfoEx::default();
    let mut handles = Vec::with_capacity(3 + inherited.entries.len());
    let mut streams = Vec::with_capacity(3);
    for (index, slot) in startup.info.streams.iter_mut().enumerate() {
        let raw = unsafe { GetStdHandle((-10 - index as i32) as u32) };
        if raw.is_null() {
            continue;
        }
        if raw as isize == -1 {
            return Err(io::Error::last_os_error().into());
        }
        let process = unsafe { GetCurrentProcess() };
        checked(unsafe { DuplicateHandle(process, raw, process, slot, 0, 1, 2) })?;
        streams.push(unsafe { OwnedHandle::from_raw_handle(*slot) });
        handles.push(*slot);
    }
    let mut selected = Selected(Vec::with_capacity(inherited.entries.len()));
    for entry in inherited.entries.iter() {
        // SAFETY: spawn_call borrows the compiler-checked list[File] during launch.
        let file = unsafe { &*(entry.key as *const crate::files::File) }.held()?;
        let handle = file.as_raw_handle();
        checked(unsafe { SetHandleInformation(handle, 1, 1) })?;
        selected.0.push(handle);
        handles.push(handle);
    }
    let mut attributes = if handles.is_empty() {
        None
    } else {
        Some(Attributes::new(&handles)?)
    };
    if let Some(list) = &mut attributes {
        startup.attributes = list.0.as_mut_ptr().cast();
    }
    startup.info.size = size_of::<StartupInfoEx>() as u32;
    startup.info.flags = 0x100; // STARTF_USESTDHANDLES
    let mut info = ProcessInfo::default();
    // Pointers to the UTF-16 strings, handle array and startup data remain valid.
    checked(unsafe {
        CreateProcessW(
            app.as_ptr(),
            line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            i32::from(!handles.is_empty()),
            0x80000 | 0x400,
            env.as_ptr(),
            ptr::null(),
            &mut startup.info,
            &mut info,
        )
    })?;
    unsafe {
        drop(OwnedHandle::from_raw_handle(info.thread));
        Ok(OwnedHandle::from_raw_handle(info.process))
    }
}

pub(super) fn exec(
    spec: &[u8],
    argc: u128,
    flags: u128,
    inherited: &Collection,
) -> Result<u128, Error> {
    const CLEAR_ENV: u128 = 1 << 25;
    if flags & !CLEAR_ENV != 0 || inherited.entries.len() > 64 {
        return Err(Kind::InvalidInput.into());
    }
    let mut parts = spec
        .strip_suffix(&[0])
        .ok_or(Kind::InvalidInput)?
        .split(|&b| b == 0);
    let path = std::str::from_utf8(parts.next().unwrap()).map_err(|_| Error::InvalidUtf8)?;
    if !std::path::Path::new(path).is_absolute() || path.contains('"') {
        return Err(Kind::InvalidInput.into());
    }
    let mut app: Vec<u16> = path.encode_utf16().collect();
    let mut line = vec![34];
    line.extend_from_slice(&app);
    line.push(34);
    app.push(0);
    for _ in 0..argc {
        append_arg(&mut line, &wide(parts.next().ok_or(Kind::InvalidInput)?)?);
    }
    line.push(0);
    if line.len() > 32767 {
        return Err(Kind::InvalidInput.into());
    }
    let env = environment(parts, flags & CLEAR_ENV != 0)?;
    let process = launch(&app, &mut line, &env, inherited)?;
    let mut code = 0;
    if unsafe { WaitForSingleObject(process.as_raw_handle(), u32::MAX) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    checked(unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) })?;
    std::process::exit(code as i32)
}
