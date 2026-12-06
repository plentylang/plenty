//! Resolver replies use private pipes. Winsock streams retain their socket
//! ownership so closesocket, recv and send are used throughout their lifetime.
use super::{Error, Kind, Type, byte_list, contiguous};
use crate::{files, memory::AllocError};
use std::ffi::c_void;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::os::windows::io::{AsRawHandle, AsRawSocket, FromRawSocket};
use std::ptr;
use std::sync::{
    OnceLock,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

#[repr(C)]
struct PollFd {
    socket: usize,
    events: i16,
    returned: i16,
}

#[link(name = "ws2_32")]
unsafe extern "system" {
    fn WSAStartup(version: u16, data: *mut c_void) -> i32;
    fn WSAGetLastError() -> i32;
    fn WSASocketW(
        family: i32,
        kind: i32,
        protocol: i32,
        info: *const c_void,
        group: u32,
        flags: u32,
    ) -> usize;
    fn connect(socket: usize, addr: *const c_void, len: i32) -> i32;
    fn WSAPoll(fds: *mut PollFd, count: u32, timeout_ms: i32) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn PeekNamedPipe(
        pipe: *mut c_void,
        buffer: *mut c_void,
        size: u32,
        read: *mut u32,
        available: *mut u32,
        left: *mut u32,
    ) -> i32;
}

fn socket_error() -> io::Error {
    io::Error::from_raw_os_error(unsafe { WSAGetLastError() })
}

pub(crate) enum NetworkFile {
    Lookup(io::PipeReader),
    Stream(TcpStream),
}

impl NetworkFile {
    pub(crate) fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Lookup(r) => r.read(data),
            Self::Stream(s) => s.read(data),
        }
    }
    pub(crate) fn read_now(&mut self, data: &mut [u8]) -> Result<usize, Error> {
        if matches!(self, Self::Lookup(_)) {
            // The resolver has one reader; once peek reports data no other
            // consumer can drain it before this read. Hangup means EOF.
            match self.wait(1, 0)? {
                0 => return Err(io::Error::from_raw_os_error(10035).into()),
                4 => return Ok(0),
                _ => {}
            }
        }
        Ok(self.read(data)?)
    }
    pub(crate) fn write(&mut self, data: &[u8]) -> Result<usize, Error> {
        match self {
            Self::Lookup(_) => Err(Kind::NotWritable.into()),
            Self::Stream(s) => Ok(s.write(data)?),
        }
    }
    pub(crate) fn wait(&self, interest: u8, timeout: u64) -> Result<u128, Error> {
        if !(1..=3).contains(&interest) {
            return Err(Kind::InvalidInput.into());
        }
        match self {
            Self::Lookup(pipe) => {
                if interest & 1 == 0 {
                    return Err(Kind::Unsupported.into());
                }
                let span = Duration::from_nanos(timeout);
                let start = Instant::now();
                loop {
                    let mut available = 0;
                    // Peek only on our synchronous private resolver pipe. The
                    // writer runs on a separate thread and never owns this end.
                    let ok = unsafe {
                        PeekNamedPipe(
                            pipe.as_raw_handle(),
                            ptr::null_mut(),
                            0,
                            ptr::null_mut(),
                            &mut available,
                            ptr::null_mut(),
                        )
                    };
                    if ok == 0 {
                        let error = io::Error::last_os_error();
                        return if error.kind() == io::ErrorKind::BrokenPipe {
                            Ok(4)
                        } else {
                            Err(error.into())
                        };
                    }
                    if available != 0 {
                        return Ok(1);
                    }
                    let remaining = span.saturating_sub(start.elapsed());
                    if remaining.is_zero() {
                        return Ok(0);
                    }
                    std::thread::sleep(remaining.min(Duration::from_millis(1)));
                }
            }
            Self::Stream(stream) => {
                // Winsock POLLRDNORM and POLLWRNORM.
                let events = (if interest & 1 != 0 { 0x100 } else { 0 })
                    | (if interest & 2 != 0 { 0x10 } else { 0 });
                let mut fd = PollFd {
                    socket: stream.as_raw_socket() as usize,
                    events,
                    returned: 0,
                };
                if unsafe {
                    WSAPoll(
                        &mut fd,
                        1,
                        timeout.div_ceil(1_000_000).min(i32::MAX as u64) as i32,
                    )
                } < 0
                {
                    return Err(socket_error().into());
                }
                let flags = fd.returned;
                if flags & 4 != 0 {
                    return Err(Kind::Closed.into());
                }
                Ok(u128::from(flags & 0x100 != 0)
                    | (u128::from(flags & 0x10 != 0) << 1)
                    | (u128::from(flags & 2 != 0) << 2)
                    | (u128::from(flags & 1 != 0) << 3))
            }
        }
    }
}

fn encode(addr: SocketAddr, data: &mut Vec<u8>) -> Result<(), AllocError> {
    data.try_reserve(23).map_err(|_| AllocError::OutOfMemory)?;
    data.push(if addr.is_ipv4() { 4 } else { 6 });
    data.extend_from_slice(&addr.port().to_be_bytes());
    match addr {
        SocketAddr::V4(a) => data.extend_from_slice(&a.ip().octets()),
        SocketAddr::V6(a) => {
            data.extend_from_slice(&a.ip().octets());
            data.extend_from_slice(&a.scope_id().to_be_bytes());
        }
    }
    Ok(())
}

static LOOKUPS: AtomicUsize = AtomicUsize::new(0);
struct LookupSlot;
impl Drop for LookupSlot {
    fn drop(&mut self) {
        LOOKUPS.fetch_sub(1, Ordering::AcqRel);
    }
}

fn start_lookup(host: &str) -> Result<NetworkFile, Error> {
    if host.is_empty() || host.contains('\0') {
        return Err(Kind::InvalidInput.into());
    }
    LOOKUPS
        .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < 32).then_some(n + 1)
        })
        .map_err(|_| io::Error::from_raw_os_error(10035))?;
    let slot = LookupSlot;
    let mut name = String::new();
    name.try_reserve_exact(host.len())
        .map_err(|_| AllocError::OutOfMemory)?;
    name.push_str(host);
    let (reader, mut writer) = io::pipe()?;
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || {
            let _slot = slot;
            let mut bytes = Vec::new();
            let mut header = [0; 5];
            match (name.as_str(), 0).to_socket_addrs() {
                Ok(mut addresses) => {
                    if addresses.any(|addr| encode(addr, &mut bytes).is_err()) {
                        header[0] = 3;
                    }
                }
                Err(error) => {
                    let code = error.raw_os_error().unwrap_or(0);
                    header[0] = match code {
                        11001 | 11004 => 1,
                        11002 => 2,
                        8 | 10055 => 3,
                        _ => {
                            header[1..].copy_from_slice(&code.to_be_bytes());
                            4
                        }
                    };
                }
            }
            if writer.write_all(&header).is_ok() && header[0] == 0 {
                let _ = writer.write_all(&bytes);
            }
        })?;
    Ok(NetworkFile::Lookup(reader))
}

fn open(bytes: &[u8]) -> Result<NetworkFile, Error> {
    // One Winsock reference retained for the process lifetime; WSADATA on
    // Win64 fits in this aligned 512-byte buffer.
    static START: OnceLock<i32> = OnceLock::new();
    let status =
        *START.get_or_init(|| unsafe { WSAStartup(0x0202, [0usize; 64].as_mut_ptr().cast()) });
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status).into());
    }
    let mut address = [0u32; 7];
    // Native sockaddr_in or sockaddr_in6, with a native family and scope.
    let native: &mut [u8] =
        unsafe { std::slice::from_raw_parts_mut(address.as_mut_ptr().cast(), 28) };
    let (family, size) = match bytes {
        [4, _, _, ip @ ..] if ip.len() == 4 => {
            native[4..8].copy_from_slice(ip);
            (2u16, 16)
        }
        [6, _, _, ip @ ..] if ip.len() == 20 => {
            native[8..24].copy_from_slice(&ip[..16]);
            native[24..28]
                .copy_from_slice(&u32::from_be_bytes(ip[16..].try_into().unwrap()).to_ne_bytes());
            (23, 28)
        }
        _ => return Err(Kind::InvalidInput.into()),
    };
    native[..2].copy_from_slice(&family.to_ne_bytes());
    native[2..4].copy_from_slice(&bytes[1..3]);
    // SOCK_STREAM, IPPROTO_TCP, WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT.
    let socket = unsafe { WSASocketW(family.into(), 1, 6, ptr::null(), 0, 0x81) };
    if socket == usize::MAX {
        return Err(socket_error().into());
    }
    let stream = unsafe { TcpStream::from_raw_socket(socket as _) };
    stream.set_nonblocking(true)?;
    if unsafe { connect(socket, address.as_ptr().cast(), size) } != 0 {
        let error = socket_error();
        if error.kind() != io::ErrorKind::WouldBlock {
            return Err(error.into());
        }
    }
    Ok(NetworkFile::Stream(stream))
}

pub(super) unsafe fn call(
    op: i64,
    operands: [u128; 5],
    descriptor: &'static Type,
) -> Result<u128, Error> {
    let [a, b, c, ..] = operands;
    let ty = descriptor.variants[0].fields[0];
    if op == 418 {
        let host = unsafe { super::super::text_views::text(a) };
        let reader = crate::actor_heap::outside(|| start_lookup(host))?;
        return files::adopt_network(reader, ty);
    }
    if op == 410 {
        if b != 3 {
            return Err(Kind::Unsupported.into());
        }
        return files::adopt_network(open(&unsafe { contiguous(a)? })?, ty);
    }
    if !matches!(op, 412..=415) {
        return Err(Kind::Unsupported.into());
    }
    let owner = unsafe { &*(a as *const files::File) };
    let NetworkFile::Stream(stream) = owner.network.as_ref().ok_or(Kind::Closed)? else {
        return Err(Kind::Unsupported.into());
    };
    match op {
        412 => {
            if let Some(error) = stream.take_error()? {
                return Err(error.into());
            }
            match stream.peer_addr() {
                Ok(_) => Ok(0),
                Err(e) if e.kind() == io::ErrorKind::NotConnected => {
                    Err(io::Error::from_raw_os_error(10035).into())
                }
                Err(e) => Err(e.into()),
            }
        }
        413 => {
            let addr = match b {
                0 => stream.local_addr()?,
                1 => stream.peer_addr()?,
                _ => return Err(Kind::InvalidInput.into()),
            };
            let mut out = Vec::new();
            encode(addr, &mut out)?;
            unsafe { byte_list(&out, ty) }
        }
        414 => {
            stream.shutdown(match b {
                0 => Shutdown::Read,
                1 => Shutdown::Write,
                2 => Shutdown::Both,
                _ => return Err(Kind::InvalidInput.into()),
            })?;
            Ok(0)
        }
        415 if b == 1 => {
            stream.set_nodelay(c != 0)?;
            Ok(0)
        }
        _ => Err(Kind::Unsupported.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolver_pipe_returns_would_block_then_bytes_and_eof() {
        let (reader, mut writer) = io::pipe().unwrap();
        let mut reply = NetworkFile::Lookup(reader);
        let mut data = [0; 8];
        let empty = |reply: &mut NetworkFile, data: &mut [u8]| {
            assert!(matches!(reply.read_now(data), Err(Error::System(error))
                if error.raw_os_error() == Some(10035)));
        };
        empty(&mut reply, &mut data);
        writer.write_all(b"dns").unwrap();
        assert_eq!(reply.wait(1, 0).unwrap(), 1);
        assert_eq!(reply.read_now(&mut data).unwrap(), 3);
        assert_eq!(&data[..3], b"dns");
        empty(&mut reply, &mut data);
        drop(writer);
        assert_eq!(reply.read_now(&mut data).unwrap(), 0);
    }
}
