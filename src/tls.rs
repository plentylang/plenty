//! Native primitives behind `std.tls`: rustls with its ring provider in the
//! runtime. A session never touches a socket: `std.tls` moves ciphertext
//! between it and a `std.net` stream, so the stream's deadlines and
//! cancellation bound every handshake and transfer. See
//! book/src/design/stdlib/tls.md.
use crate::effects::Effect;
use crate::{op::Ty, sum};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TlsOp {
    Roots,
    RootsCount,
    ClientConfig,
    ServerConfig,
    Client,
    Server,
    Feed,
    Take,
    Read,
    Write,
    State,
    Close,
    Builder,
    BuilderRoots,
    BuilderCertificate,
    BuilderProtocol,
    BuilderVersion,
    BuilderSuite,
    BuilderRevocations,
    Build,
    Protocol,
    ServerName,
    PeerCertificate,
    Version,
    Suite,
    SystemRoots,
    SendNow,
}

impl TlsOp {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "__tls_system_roots" => Self::SystemRoots,
            "__tls_roots" => Self::Roots,
            "__tls_roots_count" => Self::RootsCount,
            "__tls_client_config" => Self::ClientConfig,
            "__tls_server_config" => Self::ServerConfig,
            "__tls_client" => Self::Client,
            "__tls_server" => Self::Server,
            "__tls_feed" => Self::Feed,
            "__tls_send_now" => Self::SendNow,
            "__tls_take" => Self::Take,
            "__tls_read" => Self::Read,
            "__tls_write" => Self::Write,
            "__tls_state" => Self::State,
            "__tls_close" => Self::Close,
            "__tls_builder" => Self::Builder,
            "__tls_builder_roots" => Self::BuilderRoots,
            "__tls_builder_certificate" => Self::BuilderCertificate,
            "__tls_builder_protocol" => Self::BuilderProtocol,
            "__tls_builder_version" => Self::BuilderVersion,
            "__tls_builder_suite" => Self::BuilderSuite,
            "__tls_builder_revocations" => Self::BuilderRevocations,
            "__tls_build" => Self::Build,
            "__tls_protocol" => Self::Protocol,
            "__tls_server_name" => Self::ServerName,
            "__tls_peer_certificate" => Self::PeerCertificate,
            "__tls_version" => Self::Version,
            "__tls_suite" => Self::Suite,
            _ => return None,
        })
    }

    /// Roots, configurations and sessions are byte storage owned by
    /// `std.tls`. Failures are negative codes that `std.tls` names; transfers
    /// return a byte count.
    pub fn signature(self) -> (Vec<Ty>, Ty) {
        let handle = || Ty::ByteStorage;
        let session = || Ty::Ref(std::sync::Arc::new(handle()), false);
        let opened = || sum::result(handle(), Ty::I64);
        let range = || vec![handle(), handle(), Ty::I64, Ty::I64];
        match self {
            Self::SystemRoots => (vec![], opened()),
            Self::SendNow => (
                vec![session(), Ty::Ref(std::sync::Arc::new(Ty::File), false)],
                sum::result(Ty::I64, sum::io_error()),
            ),
            // PEM text.
            Self::Roots => (vec![crate::frontend::text_view()], opened()),
            Self::RootsCount => (vec![handle()], Ty::I64),
            Self::State | Self::Close | Self::Version | Self::Suite => (vec![session()], Ty::I64),
            Self::ClientConfig | Self::Build => (vec![handle()], opened()),
            // Construction can trap on an actor heap's allocation limit. A
            // borrowed handle avoids an abandoned retained configuration
            // temporary in the caller when recovery skips that call frame.
            Self::Server => (
                vec![Ty::Ref(std::sync::Arc::new(handle()), false)],
                opened(),
            ),
            // 1 for a server builder, 0 for a client's.
            Self::Builder => (vec![Ty::I64], opened()),
            // Builder, roots, and whether clients must present a certificate.
            Self::BuilderRoots => (vec![handle(), handle(), Ty::I64], Ty::I64),
            // Builder, certificate chain and private key.
            Self::BuilderCertificate => (
                vec![
                    handle(),
                    crate::frontend::text_view(),
                    crate::frontend::text_view(),
                ],
                Ty::I64,
            ),
            // Builder and an ALPN name or revocation list PEM.
            Self::BuilderProtocol | Self::BuilderRevocations => {
                (vec![handle(), crate::frontend::text_view()], Ty::I64)
            }
            // Builder and minimum version (12 or 13) or suite index.
            Self::BuilderVersion | Self::BuilderSuite => (vec![handle(), Ty::I64], Ty::I64),
            // Session and the buffer that receives the detail.
            Self::Protocol | Self::ServerName | Self::PeerCertificate => (range(), Ty::I64),
            // Certificate chain and private key, both PEM.
            Self::ServerConfig => (
                vec![crate::frontend::text_view(), crate::frontend::text_view()],
                opened(),
            ),
            // Configuration and server name.
            Self::Client => (
                vec![
                    Ty::Ref(std::sync::Arc::new(handle()), false),
                    crate::frontend::text_view(),
                ],
                opened(),
            ),
            // Session, buffer, start, stop.
            Self::Take | Self::Read => (
                vec![session(), Ty::Ref(handle().into(), true), Ty::I64, Ty::I64],
                Ty::I64,
            ),
            // Session and the `&[u8]` ciphertext or plaintext read (B90).
            Self::Feed | Self::Write => (vec![session(), crate::bytes::byte_view()], Ty::I64),
        }
    }

    /// The buffer that `Take`, `Read` and the detail copies fill. A session's state lives behind
    /// a lock in the runtime, never in its byte view, so sessions are shared
    /// operands; so is a builder's plan.
    pub fn exclusive(self, operand: usize) -> bool {
        matches!(
            self,
            Self::Take | Self::Read | Self::Protocol | Self::ServerName | Self::PeerCertificate
        ) && operand == 1
    }

    /// Starting a session draws randomness; feeding one may verify a
    /// certificate against the wall clock. Sending queued records uses a socket.
    pub fn effect(self) -> Effect {
        match self {
            Self::Client | Self::Server => Effect::Entropy,
            Self::Feed => Effect::Clock,
            Self::SendNow => Effect::Handle,
            Self::SystemRoots => Effect::Environment,
            Self::Roots
            | Self::RootsCount
            | Self::ClientConfig
            | Self::ServerConfig
            | Self::Take
            | Self::Read
            | Self::Write
            | Self::State
            | Self::Close
            | Self::Builder
            | Self::BuilderRoots
            | Self::BuilderCertificate
            | Self::BuilderProtocol
            | Self::BuilderVersion
            | Self::BuilderSuite
            | Self::BuilderRevocations
            | Self::Build
            | Self::Protocol
            | Self::ServerName
            | Self::PeerCertificate
            | Self::Version
            | Self::Suite => Effect::Compute,
        }
    }

    pub fn opcode(self) -> i64 {
        470 + self as i64
    }
}
