//! Single-call byte transport between byte buffers and files or the standard
//! streams, plus byte-offset seeking and the OS entropy read. Each primitive
//! performs at most one native read or write; retry, EOF and partial-progress
//! policy lives in `std.io` and `std.secrets`.
use crate::{op::Ty, sum};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StreamOp {
    FileRead,
    FileWrite,
    StdinRead,
    StdWrite,
    FileSeek,
    EntropyRead,
    /// Fails instead of waiting for an uninitialized generator.
    EntropyNow,
    Wait,
    /// A readiness check that never blocks, so it is not a wait for the
    /// live-endpoint join rule.
    Poll,
}

impl StreamOp {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "__io_file_read" => Self::FileRead,
            "__io_file_write" => Self::FileWrite,
            "__io_stdin_read" => Self::StdinRead,
            "__io_std_write" => Self::StdWrite,
            "__io_file_seek" => Self::FileSeek,
            "__io_entropy_read" => Self::EntropyRead,
            "__io_entropy_now" => Self::EntropyNow,
            "__io_wait" => Self::Wait,
            "__io_poll" => Self::Poll,
            _ => return None,
        })
    }

    pub fn signature(self) -> (Vec<Ty>, Ty) {
        let range = || vec![Ty::ByteStorage, Ty::I64, Ty::I64];
        let inputs = match self {
            Self::FileRead => [range(), vec![Ty::File]].concat(),
            // Writes read a `&[u8]` view (B90).
            Self::FileWrite => vec![crate::bytes::byte_view(), Ty::File],
            Self::StdinRead | Self::EntropyRead | Self::EntropyNow => range(),
            Self::StdWrite => vec![crate::bytes::byte_view(), Ty::U8],
            Self::FileSeek => vec![Ty::File, Ty::U8, Ty::I64],
            // Interest mask and a timeout in nanoseconds; readiness only
            // observes the handle.
            Self::Wait => vec![Ty::File, Ty::U8, Ty::U64],
            Self::Poll => vec![Ty::File, Ty::U8],
        };
        (inputs, sum::result(Ty::I64, sum::io_error()))
    }

    /// Operands the primitive writes through, which need exclusive loans. A
    /// file is always exclusive: transfers move its cursor.
    pub fn exclusive(self, operand: usize) -> bool {
        match self {
            Self::FileRead => operand == 0 || operand == 3,
            Self::FileWrite => operand == 1,
            Self::StdinRead | Self::FileSeek | Self::EntropyRead | Self::EntropyNow => operand == 0,
            Self::StdWrite | Self::Wait | Self::Poll => false,
        }
    }

    pub fn opcode(self) -> i64 {
        match self {
            // Outside the contiguous stream block, which later opcodes follow.
            Self::EntropyRead => 248,
            Self::EntropyNow => 249,
            Self::Wait => 390,
            Self::Poll => 391,
            _ => 188 + self as i64,
        }
    }
}
