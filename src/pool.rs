//! Connection pool primitives behind `std.net.pool`. A hold is a native owner,
//! typed `ByteStorage`, for the pool itself or one request to it. Dropping it
//! returns what it holds. Deadlines, retries and address parsing live in
//! `std.net.pool`; see plenty-runtime/src/aggregates/pool.rs.
use crate::effects::Effect;
use crate::{op::Ty, sum};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PoolOp {
    Open,
    Hold,
    Acquire,
    Wait,
    Connect,
    Connected,
    Read,
    Write,
    Number,
    Copy,
    HoldNumber,
    State,
    Release,
    Close,
    Secure,
    StartTls,
}

impl PoolOp {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "__pool_open" => Self::Open,
            "__pool_hold" => Self::Hold,
            "__pool_acquire" => Self::Acquire,
            "__pool_wait" => Self::Wait,
            "__pool_connect" => Self::Connect,
            "__pool_connected" => Self::Connected,
            "__pool_read" => Self::Read,
            "__pool_write" => Self::Write,
            "__pool_number" => Self::Number,
            "__pool_copy" => Self::Copy,
            "__pool_hold_number" => Self::HoldNumber,
            "__pool_state" => Self::State,
            "__pool_release" => Self::Release,
            "__pool_close" => Self::Close,
            "__pool_secure" => Self::Secure,
            "__pool_start_tls" => Self::StartTls,
            _ => return None,
        })
    }

    pub fn signature(self) -> (Vec<Ty>, Ty) {
        let view = crate::bytes::byte_view;
        let hold = Ty::ByteStorage;
        let (inputs, output) = match self {
            // Host, setup bytes, then packed limits: port, connections and
            // side places; waiters and state bytes; idle nanoseconds.
            Self::Open => (
                vec![
                    crate::frontend::text_view(),
                    view(),
                    Ty::U64,
                    Ty::U64,
                    Ty::U64,
                ],
                hold,
            ),
            // Pool id, and 1 for a side connection.
            Self::Hold => (vec![Ty::U64, Ty::U8], hold),
            Self::Acquire | Self::Connected | Self::Close | Self::StartTls => (vec![hold], Ty::I64),
            // Hold, interest, timeout in nanoseconds; readiness bits.
            Self::Wait => (vec![hold, Ty::U8, Ty::U64, Ty::CancellationToken], Ty::I64),
            // Packed family (4 or 6), port and scope; then the address halves.
            Self::Connect => (vec![hold, Ty::U64, Ty::U64, Ty::U64], Ty::I64),
            Self::Read => (vec![Ty::ByteStorage, Ty::I64, Ty::I64, hold], Ty::I64),
            Self::Write => (vec![view(), hold], Ty::I64),
            // Pool id, and which number.
            Self::Number => (vec![Ty::U64, Ty::U8], Ty::I64),
            // Target, pool id, and 0 for the host or 1 for the setup bytes.
            Self::Copy => (vec![Ty::ByteStorage, Ty::U64, Ty::U8], Ty::I64),
            // 0 is the pool id, 1 the size of the client's saved state, 2
            // whether the connection uses TLS, and 3 whether it could.
            Self::HoldNumber => (vec![hold, Ty::U8], Ty::I64),
            Self::State => (vec![Ty::ByteStorage, hold], Ty::I64),
            Self::Release => (vec![hold, view()], Ty::I64),
            // The pool, a `std.tls` client configuration, a server name, and
            // the memory of each session, with 0 for the usual size.
            Self::Secure => (
                vec![
                    hold,
                    Ty::Ref(Ty::arc(Ty::ByteStorage), false),
                    crate::frontend::text_view(),
                    Ty::U64,
                ],
                Ty::I64,
            ),
        };
        (inputs, sum::result(output, sum::io_error()))
    }

    /// Operands the primitive writes through or whose state it changes.
    pub fn exclusive(self, operand: usize) -> bool {
        match self {
            Self::Acquire
            | Self::Connect
            | Self::Connected
            | Self::Release
            | Self::Close
            | Self::Secure
            | Self::StartTls
            | Self::Copy
            | Self::State => operand == 0,
            Self::Read => matches!(operand, 0 | 3),
            Self::Write => operand == 1,
            Self::Open | Self::Hold | Self::Wait | Self::Number | Self::HoldNumber => false,
        }
    }

    pub fn opcode(self) -> i64 {
        770 + self as i64
    }

    pub fn effect(self) -> Effect {
        match self {
            Self::Connect => Effect::Network,
            Self::StartTls => Effect::Entropy,
            _ => Effect::Handle,
        }
    }
}

#[cfg(all(
    test,
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
mod tests {
    /// Every size of session memory from almost none to enough either works or
    /// reports an allocation failure, and the pool can be used afterwards.
    #[test]
    fn exhausted_session_memory_is_an_allocation_error() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = std::fs::read_to_string(root.join("tests/fixtures/pool/arena/main.plenty"))
            .unwrap()
            .replace(
                "FIXTURES",
                root.join("tests/fixtures/tls").to_str().unwrap(),
            );
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("main.plenty");
        std::fs::write(&input, source).unwrap();
        let exe = dir.path().join("arena");
        crate::compile_file_to_executable(&input, &exe, None).unwrap();
        let output = std::process::Command::new(exe).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "handshakes True transfers True complete True reused 0\n"
        );
    }
}
