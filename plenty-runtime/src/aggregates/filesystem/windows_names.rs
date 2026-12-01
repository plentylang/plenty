//! Name-only streams created by Root.names. Each stream has its own file cursor.
use super::windows::{Child, IoStatusBlock, RtlNtStatusToDosError, open_child};
use super::{Error, Header, Kind, Type, byte_list, memory};
use crate::aggregates::wrap;
use crate::memory::AllocError;
use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::ptr;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryDirectoryFile(
        handle: *mut c_void,
        event: *mut c_void,
        apc: *mut c_void,
        context: *mut c_void,
        status: *mut IoStatusBlock,
        buffer: *mut c_void,
        length: u32,
        class: u32,
        single: u8,
        filter: *mut c_void,
        restart: u8,
    ) -> i32;
}

#[repr(C)]
struct Owner<T> {
    header: Header,
    data: T,
}

impl<T> Owner<T> {
    fn create(data: T) -> Result<u128, Error> {
        let owner = memory::try_allocate::<Self, u8>(0)?;
        // SAFETY: fresh aligned storage, released by its matching destructor.
        unsafe {
            owner.write(Self {
                header: Header::new(Self::destroy),
                data,
            })
        };
        Ok(owner as u128)
    }

    unsafe extern "C" fn destroy(pointer: *mut Header) {
        // SAFETY: Header is the first field and the last reference was released.
        unsafe {
            ptr::drop_in_place(pointer.cast::<Self>());
            memory::free::<Self, u8>(pointer.cast(), 0);
        }
    }
}

pub(super) fn open(root: &File) -> Result<u128, Error> {
    Owner::create(Some(open_child(root, b"", Child::ListHeldDirectory)?))
}

fn read_name(file: &File) -> Result<Option<String>, Error> {
    // FILE_NAMES_INFORMATION has a 12-byte prefix followed by counted UTF-16.
    // 32K code units cover the maximum NT component name.
    let mut buffer = [0u32; 3 + 16384];
    loop {
        let mut status = IoStatusBlock {
            status_or_pointer: 0,
            information: 0,
        };
        // SAFETY: this synchronous single-entry query finishes before return.
        let result = unsafe {
            NtQueryDirectoryFile(
                file.as_raw_handle(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                &mut status,
                buffer.as_mut_ptr().cast(),
                size_of_val(&buffer) as u32,
                12,
                1,
                ptr::null_mut(),
                0,
            )
        };
        match result as u32 {
            0x80000006 | 0xc000000f => return Ok(None), // NO_MORE_FILES or NO_SUCH_FILE
            0 => (),
            _ => {
                return Err(io::Error::from_raw_os_error(
                    unsafe { RtlNtStatusToDosError(result) } as i32
                )
                .into());
            }
        }
        let length = buffer[2] as usize;
        if !(12..=size_of_val(&buffer)).contains(&status.information)
            || !length.is_multiple_of(2)
            || length > status.information - 12
        {
            return Err(Kind::InvalidInput.into());
        }
        // SAFETY: the aligned payload is wholly within the returned record.
        let units =
            unsafe { std::slice::from_raw_parts(buffer[3..].as_ptr().cast::<u16>(), length / 2) };
        if units == [46] || units == [46, 46] {
            continue;
        }
        let mut name = String::new();
        name.try_reserve(units.len() * 3)
            .map_err(|_| AllocError::OutOfMemory)?;
        for character in char::decode_utf16(units.iter().copied()) {
            name.push(character.map_err(|_| Error::InvalidUtf8)?);
        }
        return Ok(Some(name));
    }
}

// SAFETY: only Root.names constructs these directory and detached-entry owners on Windows.
pub(super) unsafe fn call(op: i64, a: u128, ty: *const Type) -> Result<u128, Error> {
    if op == 154 {
        let name = unsafe { &(*(a as *const Owner<String>)).data };
        return unsafe { byte_list(name.as_bytes(), (&*ty).variants[0].fields[0]) };
    }
    if op == 153 {
        return Ok(unsafe { &(*(a as *const Owner<Option<File>>)).data }.is_none() as u128);
    }
    let stream = unsafe { &mut (*(a as *mut Owner<Option<File>>)).data };
    match op {
        151 => {
            if let Some(file) = stream {
                let result = read_name(file).and_then(|name| name.map(Owner::create).transpose());
                match result {
                    Ok(Some(entry)) => return Ok(wrap(entry, 1)),
                    Ok(None) => (),
                    Err(error) => {
                        stream.take();
                        return Err(error);
                    }
                }
            }
            stream.take();
            Ok(0)
        }
        152 => {
            stream.take();
            Ok(0)
        }
        _ => unreachable!(),
    }
}
