//! Operations which can make stage progress depend on I/O, elapsed time or
//! another thread. This is independent of permission to run on a worker.
use super::Effect;
use crate::collection::CollectionOp;
use crate::net::NetOp;
use crate::op::Op;
use crate::process::ProcessOp;
use crate::stream::StreamOp;
use crate::time::TimeOp;
use crate::tls::TlsOp;

/// Native leaf of a synchronous call chain. Indirect Plenty calls are
/// resolved in the same graph as ordinary function calls.
pub(crate) fn actor_blocking(op: &Op) -> Option<String> {
    let name = match op {
        Op::Collection(op) => return collection_blocker(op),
        Op::ForeignCall { declaration, .. } => {
            return declaration.may_block.then(|| {
                format!(
                    "foreign call `{}` is declared `@may_block`",
                    declaration.symbol().unwrap_or("indirect address")
                )
            });
        }
        Op::Channel(_) => "channel wait",
        Op::Mutex(_) => "mutex acquisition",
        Op::Thread(_) => "thread join",
        Op::Executor(_) => "executor wait",
        Op::Control(_) => "cancellation wait",
        _ => return None,
    };
    crate::ownership::blocking::blocks(op).then(|| format!("{name} can wait on the calling thread"))
}

fn collection_blocker(op: &CollectionOp) -> Option<String> {
    use CollectionOp::*;
    let name = match op {
        Formatted(f) => return collection_blocker(&f.operation),
        TextView(crate::text::TextViewOp::Apply(inner)) => return collection_blocker(inner),
        Time(TimeOp::Sleep) => "__time_sleep",
        Time(TimeOp::WallSeconds | TimeOp::WallNanoseconds | TimeOp::Monotonic) => return None,
        Net(NetOp::ReadyWait) => return None,
        // `Wait` parks the handler, and the others never wait.
        Pool(_) => return None,
        Net(NetOp::WorkerWait) => "__ready_worker_wait",
        Net(NetOp::Select) => "__ready_select",
        // DNS runs on a separate resolver thread. The receiver is used with
        // a readiness watch and the same one-attempt read as TCP.
        Net(
            NetOp::Open
            | NetOp::Accept
            | NetOp::FinishConnect
            | NetOp::Address
            | NetOp::Shutdown
            | NetOp::SetOption
            | NetOp::SendTo
            | NetOp::ReceiveFrom
            | NetOp::Resolve
            | NetOp::SelectorOpen
            | NetOp::ActorWatch
            | NetOp::Peer
            | NetOp::PeerToken
            | NetOp::PeerForget
            | NetOp::SelectorWatch
            | NetOp::ReadyNumber
            | NetOp::ErrorClass
            | NetOp::ReadNow
            | NetOp::WriteNow,
        ) => return None,
        Stream(StreamOp::Poll | StreamOp::EntropyNow) => return None,
        Stream(StreamOp::FileRead) => "__io_file_read",
        Stream(StreamOp::FileWrite) => "__io_file_write",
        Stream(StreamOp::FileSeek) => "__io_file_seek",
        Stream(StreamOp::EntropyRead) => "__io_entropy_read",
        Stream(StreamOp::StdWrite) => "__io_std_write",
        Stream(StreamOp::StdinRead) => "__io_stdin_read",
        Stream(StreamOp::Wait) => return None,
        Tls(TlsOp::SystemRoots) => "__tls_system_roots",
        // TLS buffer transfers and the nonblocking socket send never wait
        // for a peer. System trust-store discovery can read files.
        Tls(TlsOp::Feed | TlsOp::Client | TlsOp::Server | TlsOp::SendNow) => return None,
        FileClosed
        | FileClose
        | FileReadable
        | FileWritable
        | Args
        | ArgsBytes
        | SerialStackReady { .. }
        | CallerLocation
        | Process(ProcessOp::EnvGet | ProcessOp::EnvVars | ProcessOp::FileDescriptor) => {
            return None;
        }
        Process(ProcessOp::CurrentDir) => "current_dir",
        System(crate::system::SystemOp::AvailableParallelism) => "available_parallelism",
        TryPrint(_) | TryPrintMany(_) => "print",
        ReportEntryError(_) => "error reporting",
        ReservedRow(
            _,
            crate::collection::ReservedRow::Text | crate::collection::ReservedRow::Bytes,
        ) => "SQLite column access",
        _ => match op.effect() {
            Effect::Compute => return None,
            // Paths, ordinary handles, and standard streams may wait even
            // when the individual OS call advertises no retry.
            Effect::Clock
            | Effect::Environment
            | Effect::Entropy
            | Effect::ProcessStream
            | Effect::Path
            | Effect::Handle
            | Effect::Child
            | Effect::Network
            | Effect::ProcessGlobal
            | Effect::SignalDisposition => {
                return Some(format!("{op:?} can wait on the calling thread"));
            }
        },
    };
    Some(format!("{name} can wait on the calling thread"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlite::SqliteOp;
    #[test]
    fn bounded_and_unbounded_waits_are_stage_effects() {
        for (blocked, name) in [
            (CollectionOp::Net(NetOp::Select), "__ready_select"),
            (CollectionOp::Time(TimeOp::Sleep), "__time_sleep"),
            (CollectionOp::Stream(StreamOp::FileRead), "__io_file_read"),
            (CollectionOp::Stream(StreamOp::FileWrite), "__io_file_write"),
            (CollectionOp::Process(ProcessOp::Poll), "Poll"),
            (CollectionOp::Sqlite(SqliteOp::Step), "Step"),
            (CollectionOp::Tls(TlsOp::SystemRoots), "__tls_system_roots"),
        ] {
            assert!(collection_blocker(&blocked).unwrap().contains(name));
        }
        for allowed in [
            CollectionOp::Time(TimeOp::Monotonic),
            CollectionOp::Time(TimeOp::WallSeconds),
            CollectionOp::Net(NetOp::SelectorWatch),
            CollectionOp::Net(NetOp::ReadyWait),
            CollectionOp::Stream(StreamOp::Wait),
            CollectionOp::Net(NetOp::ReadNow),
            CollectionOp::Net(NetOp::WriteNow),
            CollectionOp::Net(NetOp::Resolve),
            CollectionOp::Pool(crate::pool::PoolOp::Wait),
            CollectionOp::Stream(StreamOp::Poll),
            CollectionOp::Tls(TlsOp::Read),
        ] {
            assert_eq!(collection_blocker(&allowed), None);
        }
    }
}
