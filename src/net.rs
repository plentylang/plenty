//! Socket primitives behind `std.net`. Each is one OS request on a socket
//! descriptor that a `File` owner holds. Address parsing, deadlines,
//! cancellation, retries and error naming live in `std.net`; see
//! book/src/design/stdlib/net.md.
//!
//! The readiness primitives (`__ready_*`) back `std.ready`: a wait that a
//! cancellation token ends directly, and epoll selectors owned by a `File`.
//!
//! An address crosses the boundary as `list[u8]`: the family (4 or 6), the
//! port in network order, the address bytes and, for IPv6, the scope id in
//! network order. That is 7 or 23 bytes.
use crate::effects::Effect;
use crate::{op::Ty, sum};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NetOp {
    Open,
    Accept,
    FinishConnect,
    Address,
    Shutdown,
    SetOption,
    SendTo,
    ReceiveFrom,
    Resolve,
    ReadyWait,
    SelectorOpen,
    SelectorWatch,
    Select,
    ReadyNumber,
    ErrorClass,
    ReadNow,
    WriteNow,
    ActorWatch,
    WorkerWait,
    Peer,
    PeerToken,
    PeerForget,
}

impl NetOp {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "__net_read_now" => Self::ReadNow,
            "__net_write_now" => Self::WriteNow,
            "__net_open" => Self::Open,
            "__net_accept" => Self::Accept,
            "__net_finish_connect" => Self::FinishConnect,
            "__net_address" => Self::Address,
            "__net_shutdown" => Self::Shutdown,
            "__net_set_option" => Self::SetOption,
            "__net_send_to" => Self::SendTo,
            "__net_receive_from" => Self::ReceiveFrom,
            "__net_resolve" => Self::Resolve,
            "__ready_wait" => Self::ReadyWait,
            "__ready_selector" => Self::SelectorOpen,
            "__ready_watch" => Self::SelectorWatch,
            "__ready_select" => Self::Select,
            "__net_error_class" => Self::ErrorClass,
            "__ready_actor_watch" => Self::ActorWatch,
            "__ready_worker_wait" => Self::WorkerWait,
            "__ready_peer" => Self::Peer,
            "__ready_peer_token" => Self::PeerToken,
            "__ready_peer_forget" => Self::PeerForget,
            "__ready_number" => Self::ReadyNumber,
            _ => return None,
        })
    }

    pub fn signature(self) -> (Vec<Ty>, Ty) {
        let address = || Ty::List(Ty::arc(Ty::U8));
        let range = || vec![Ty::ByteStorage, Ty::I64, Ty::I64, Ty::File];
        let (inputs, output) = match self {
            // Address, socket kind, listen backlog.
            Self::ErrorClass => return (vec![Ty::I32], Ty::I32),
            Self::ReadNow => (range(), Ty::I64),
            Self::WriteNow => (vec![crate::bytes::byte_view(), Ty::File], Ty::I64),
            Self::Open => (vec![address(), Ty::U8, Ty::I64], Ty::File),
            Self::Accept => (vec![Ty::File], Ty::File),
            Self::FinishConnect => (vec![Ty::File], Ty::I64),
            // 0 is the local address, 1 the peer's.
            Self::Address => (vec![Ty::File, Ty::U8], address()),
            Self::Shutdown => (vec![Ty::File, Ty::U8], Ty::I64),
            Self::SetOption => (vec![Ty::File, Ty::U8, Ty::I64], Ty::I64),
            // The datagram is a `&[u8]` view (B90).
            Self::SendTo => (
                vec![crate::bytes::byte_view(), Ty::File, address()],
                Ty::I64,
            ),
            // The sender's address is written into the last buffer.
            Self::ReceiveFrom => ([range(), vec![Ty::ByteStorage]].concat(), Ty::I64),
            // A socket carrying the reply of a lookup on a helper thread.
            Self::Resolve => (vec![crate::frontend::text_view()], Ty::File),
            // Handle, interest, timeout in nanoseconds; readiness bits.
            Self::ReadyWait => (
                vec![Ty::File, Ty::U8, Ty::U64, Ty::CancellationToken],
                Ty::I64,
            ),
            Self::SelectorOpen => (vec![], Ty::File),
            // Selector, handle, key, interest (0 removes).
            Self::SelectorWatch => (vec![Ty::File, Ty::File, Ty::U64, Ty::U8], Ty::I64),
            // Event buffer, selector, timeout; the number of events written.
            Self::Select => (
                vec![Ty::ByteStorage, Ty::File, Ty::U64, Ty::CancellationToken],
                Ty::I64,
            ),
            Self::ActorWatch => (vec![Ty::File, Ty::U64, Ty::U8], Ty::I64),
            Self::WorkerWait => (vec![Ty::File, Ty::U64], Ty::I64),
            // The connection that the running actor serves; a token that its
            // loss cancels; the end of that token's watch.
            Self::Peer => (vec![Ty::File], Ty::I64),
            Self::PeerToken => (vec![], Ty::CancellationToken),
            Self::PeerForget => (vec![], Ty::I64),
            // The handle's descriptor number, which selector keys can hold to
            // tell handles apart.
            Self::ReadyNumber => (vec![Ty::File], Ty::I64),
        };
        (inputs, sum::result(output, sum::io_error()))
    }

    /// Operands the primitive writes through or whose socket state it
    /// changes. Accepting and reading addresses share a listener, so several
    /// workers can accept from one borrowed listener.
    pub fn exclusive(self, operand: usize) -> bool {
        match self {
            Self::FinishConnect | Self::Shutdown | Self::SetOption | Self::SelectorWatch => {
                operand == 0
            }
            Self::Select => operand == 0,
            Self::ReadNow => matches!(operand, 0 | 3),
            Self::WriteNow | Self::SendTo => operand == 1,
            Self::ReceiveFrom => matches!(operand, 0 | 3 | 4),
            Self::Open
            | Self::Accept
            | Self::Address
            | Self::Resolve
            | Self::ReadyWait
            | Self::SelectorOpen
            | Self::ActorWatch
            | Self::WorkerWait
            | Self::Peer
            | Self::PeerToken
            | Self::PeerForget
            | Self::ReadyNumber
            | Self::ErrorClass => false,
        }
    }

    pub fn opcode(self) -> i64 {
        410 + self as i64
    }

    pub fn effect(self) -> Effect {
        match self {
            Self::ErrorClass => Effect::Compute,
            Self::Open | Self::Resolve => Effect::Network,
            Self::ReadNow
            | Self::WriteNow
            | Self::Accept
            | Self::FinishConnect
            | Self::Address
            | Self::Shutdown
            | Self::SetOption
            | Self::SendTo
            | Self::ReceiveFrom
            | Self::ReadyWait
            | Self::SelectorOpen
            | Self::SelectorWatch
            | Self::Select
            | Self::ActorWatch
            | Self::WorkerWait
            | Self::Peer
            | Self::PeerToken
            | Self::PeerForget
            | Self::ReadyNumber => Effect::Handle,
        }
    }
}
