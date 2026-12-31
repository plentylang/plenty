//! The worker-thread effect contract of every native primitive.
//!
//! Worker eligibility is closed-world: `threading::check` walks each reachable
//! body and asks every native operation for its effect. The classification is
//! a match without a wildcard over the operations that reach the operating
//! system, so a new primitive cannot compile until it states its effect.
//! Imports grant nothing: a standard-library helper is certified by the same
//! walk as user code. See book/src/design/facilities/03-concurrency/effects.md.
mod actor;
pub(crate) use actor::actor_blocking;

use crate::collection::CollectionOp;
use crate::filesystem::FsOp;
use crate::process::ProcessOp;
use crate::stream::StreamOp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Memory and computation only.
    Compute,
    /// Reads a clock or blocks the calling thread for a bounded time.
    Clock,
    /// Reads the operating system's entropy source.
    Entropy,
    /// Standard streams, printing and arguments: shared, internally
    /// synchronized, with no ordering between threads.
    ProcessStream,
    /// Resolves a path in the shared filesystem namespace. A relative path
    /// resolves against the process working directory.
    Path,
    /// Acts through a handle the caller owns or borrows under the ordinary
    /// loan rules: files, directory roots and streams, child pipes.
    Handle,
    /// Reads environment variables or the working directory. Nothing in the
    /// language writes the environment.
    Environment,
    /// Spawns, waits for, or signals a child through the runtime's
    /// synchronized child table.
    Child,
    /// Opens a socket or resolves a host name: the process's network
    /// namespace and resolver configuration, which the kernel and C library
    /// synchronize.
    Network,
    /// Changes state that every thread observes.
    ProcessGlobal,
    /// Changes what the whole process does when a signal arrives.
    SignalDisposition,
}

impl Effect {
    /// Why a worker may not perform this effect, or `None` when it may.
    pub fn worker_denial(self) -> Option<&'static str> {
        match self {
            Self::ProcessGlobal => Some(
                "changing the working directory affects every thread's relative paths; change it on the main thread before starting workers",
            ),
            Self::SignalDisposition => Some(
                "catching signals changes how every thread's process ends; call std.signal.listen on the main thread",
            ),
            Self::Compute
            | Self::Clock
            | Self::Entropy
            | Self::ProcessStream
            | Self::Path
            | Self::Handle
            | Self::Environment
            | Self::Child
            | Self::Network => None,
        }
    }
}

impl FsOp {
    pub fn effect(self) -> Effect {
        match self {
            Self::Open
            | Self::OpenFilePath
            | Self::EntryMetadata
            | Self::Metadata
            | Self::ReadLink
            | Self::Symlink
            | Self::MakeDirPath
            | Self::CreateWindowsDirs
            | Self::CheckDirPath
            | Self::Canonicalize
            | Self::Root
            | Self::WatchAdd
            | Self::LockOpen => Effect::Path,
            Self::Next
            | Self::Close
            | Self::Closed
            | Self::Child
            | Self::ReadFile
            | Self::CreateFile
            | Self::SetUnixMode
            | Self::MakeDir
            | Self::RemoveFile
            | Self::RemoveDir
            | Self::Move
            | Self::RootEntries
            | Self::Anonymous
            | Self::Publish
            | Self::SameDir
            | Self::DuplicateRoot
            | Self::MakeTemporaryDir
            | Self::FileMetadata
            | Self::ApplyCopyMetadata
            | Self::IsWithin
            | Self::ChildMetadata
            | Self::WatchOpen
            | Self::WatchRemove
            | Self::LockTry => Effect::Handle,
            Self::Name
            | Self::Path
            | Self::FileType
            | Self::MetadataField
            | Self::Join
            | Self::Lexical
            | Self::Components
            | Self::Display => Effect::Compute,
        }
    }
}

impl StreamOp {
    pub fn effect(self) -> Effect {
        match self {
            Self::FileRead | Self::FileWrite | Self::FileSeek | Self::Wait | Self::Poll => {
                Effect::Handle
            }
            Self::StdinRead | Self::StdWrite => Effect::ProcessStream,
            Self::EntropyRead | Self::EntropyNow => Effect::Entropy,
        }
    }
}

impl ProcessOp {
    pub fn effect(self) -> Effect {
        match self {
            Self::EnvGet | Self::EnvVars | Self::CurrentDir => Effect::Environment,
            Self::ChangeDir | Self::Exec => Effect::ProcessGlobal,
            Self::Spawn | Self::Pipe | Self::Wait | Self::Signal | Self::Poll => Effect::Child,
            Self::SignalListen => Effect::SignalDisposition,
            Self::DuplicateFile | Self::FileDescriptor => Effect::Handle,
        }
    }
}

impl CollectionOp {
    pub fn effect(&self) -> Effect {
        use CollectionOp::*;
        match self {
            Selected(selected) => selected.original.effect(),
            Filesystem(op) => op.effect(),
            Stream(op) => op.effect(),
            Formatted(formatted) => formatted.operation.effect(),
            Process(op) => op.effect(),
            Sqlite(op) => op.effect(),
            ReservedRow(
                _,
                crate::collection::ReservedRow::Text | crate::collection::ReservedRow::Bytes,
            ) => Effect::Handle,
            Tls(op) => op.effect(),
            Net(op) => op.effect(),
            Pool(op) => op.effect(),
            Time(_) => Effect::Clock,
            System(_) => Effect::Environment,
            SerialStackReady { .. } => Effect::Environment,
            TextView(crate::text::TextViewOp::Apply(original)) => original.effect(),
            // These primitive families transform caller-owned memory only.
            Bytes(_) | Crypto(_) | Compress(_) | Regex(_) | Text(_) | TextView(_) | Unicode(_) => {
                Effect::Compute
            }
            OpenFile | ReadBytes | WriteBytes | ReadText | WriteText | AppendText => Effect::Path,
            FileClose | FileClosed | FileRead | FileWrite | FileFlush | FileSync | FileReadLine
            | FileReadSized | FileReadLineSized | FileReadable | FileWritable | FileTell
            | FileSeek | FileTruncate | FileTruncateSized | FileReadLines | FileWriteLines => {
                Effect::Handle
            }
            WriteStdout | WriteStderr | FlushStdout | FlushStderr | Input | Args | ArgsBytes
            | InputBytes | WriteStdoutBytes | WriteStderrBytes | TryPrint(_) | TryPrintMany(_)
            | ReportEntryError(_) | ReportWrite | IsTerminal | EnableAnsiStdout
            | CallerLocation => Effect::ProcessStream,
            // The injection state belongs to the calling thread.
            TestFault => Effect::Compute,
            // A trap is allowed wherever an index or arithmetic check is.
            Trap => Effect::Compute,
            // Heap bookkeeping for std.actor; memory only.
            ActorHeap => Effect::Compute,
            EncodeUtf8
            | DecodeUtf8
            | ParseNumber(_)
            | FormatScalar(_)
            | FormatValue(_)
            | FieldRepr(_)
            | ListUnpack(_)
            | ElementRef(..)
            | TryCopy(_)
            | Next(_)
            | ArrayNew(_)
            | TryNew(_)
            | Clist(_)
            | TryReserve(_)
            | TryInsert(_)
            | SetTryInsert(_)
            | ListTryInsert(_)
            | ListPushWithin(_)
            | HashInsertWithin(_)
            | TryExtend(_)
            | DictTryUpdate(_)
            | SetTryUpdate(_)
            | SetIsSubset(_)
            | KeyView(_)
            | DictView(..)
            | ReservedRow(
                _,
                crate::collection::ReservedRow::Begin
                | crate::collection::ReservedRow::Put(_)
                | crate::collection::ReservedRow::Publish
                | crate::collection::ReservedRow::Abort
                | crate::collection::ReservedRow::Reserve,
            )
            | ListRetag(..)
            | KeyViewToSet(_)
            | KeySetRelation(..)
            | KeySetAlgebra(..)
            | SetIsSuperset(_)
            | SetIsDisjoint(_)
            | SetTryUnion(_)
            | SetTryIntersection(_)
            | SetTryDifference(_)
            | SetTrySymmetricDifference(_)
            | KeySetFilter(..)
            | SetIntersectionUpdate(_)
            | SetDifferenceUpdate(_)
            | Get(_)
            | ListGet(_)
            | ListCount(_)
            | ListFind(_)
            | ListRFind(_)
            | DictViewProbe(..)
            | DictGet(_)
            | DictPop(_)
            | DictGetRef(..)
            | ListGetRef(..)
            | DictGetOrInsert(_)
            | DictLazyProbe(_)
            | DictLazyHit(_)
            | DictLazyFinish(_)
            | DictGetOrInsertBytes(_)
            | ListPop(_)
            | SetDiscard(_)
            | SetPop(_)
            | ListReverse(_)
            | ListSwap(_)
            | ListSort(_)
            | OrderCompare(_)
            | Relate(..)
            | KeyHash(_)
            | KeyEqual(_)
            | Clear(_)
            | Len(_)
            | ListCapacity(_)
            | ListLenRef(_)
            | HashLenRef(_)
            | QueryRef(_)
            | ListScalarGetRef(_)
            | ListScalarGetView(_)
            | ListScalarSetRef(_)
            | ListScalarSetView(_)
            | BytesGetView(_)
            | BytesSetView(_)
            | ElementRefView(..)
            | ListScalarSwapRef(_)
            | ListRowsRef(_)
            | ListRowBytesRef(_)
            | ListRowRef(..)
            | ListRowTake(_)
            | SlotsGrow(_)
            | SlotsShrink(_)
            | SlotsTruncate(_)
            | ViewNew(..)
            | ViewSpan(_)
            | ViewLen(_)
            | ViewRow(..)
            | ViewItem(..)
            | ViewGetRef(..)
            | ViewEqual(_)
            | ViewSwap(_)
            | ViewSort(_)
            | ListSortBy(_)
            | IterGet(_)
            | HashIterFirst(_)
            | HashIterNext(_)
            | HashIterGet(_)
            | DictIterValue(_)
            | HashIterKeyRef(_)
            | IterTake(_)
            | Contains(_)
            | Range(_)
            | TryKeys(_)
            | TryValues(_)
            | ListTrySlice(_)
            | ListSlice(_)
            | TextSlice
            | TextByteLen
            | TextIndex
            | TextTryConcat
            | TextTryJoin(_)
            | TextTrySplit
            | TextTrySplitLines
            | TextGet
            | TextTrySlice
            | TextTryReplace
            | TextStartsWith
            | TextEndsWith
            | TextFind
            | TextRFind
            | TextCount
            | TextTryStrip
            | TextTryLStrip
            | TextTryRStrip
            | TextTryRepeat
            | TextTryRemovePrefix
            | TextTryRemoveSuffix
            | TextIsAscii
            | TextIsSpace
            | TextIsDigit
            | TextIsAlpha
            | TextIsAlnum
            | TextTryLower
            | TextTryUpper
            | TextTrySplitWhitespace
            | TextOrd
            | TextChr
            | TextCompare => Effect::Compute,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_row_payload_reads_have_handle_effects() {
        use crate::collection::ReservedRow as Row;
        let list = crate::op::Ty::List(crate::op::Ty::arc(crate::op::Ty::I64));
        for action in [Row::Text, Row::Bytes] {
            assert_eq!(
                CollectionOp::ReservedRow(list.clone(), action).effect(),
                Effect::Handle
            );
        }
        assert_eq!(
            CollectionOp::ReservedRow(list, Row::Publish).effect(),
            Effect::Compute
        );
    }

    #[test]
    fn only_process_global_effects_are_denied_to_workers() {
        assert!(ProcessOp::ChangeDir.effect().worker_denial().is_some());
        assert!(ProcessOp::Exec.effect().worker_denial().is_some());
        assert!(ProcessOp::SignalListen.effect().worker_denial().is_some());
        for op in [
            ProcessOp::EnvGet,
            ProcessOp::EnvVars,
            ProcessOp::CurrentDir,
            ProcessOp::Spawn,
            ProcessOp::Pipe,
            ProcessOp::Wait,
            ProcessOp::Signal,
            ProcessOp::Poll,
        ] {
            assert!(op.effect().worker_denial().is_none(), "{op:?}");
        }
        assert_eq!(StreamOp::Wait.effect(), Effect::Handle);
        assert_eq!(CollectionOp::OpenFile.effect(), Effect::Path);
        assert_eq!(CollectionOp::TextFind.effect(), Effect::Compute);
        use crate::net::NetOp;
        assert_eq!(CollectionOp::Net(NetOp::Open).effect(), Effect::Network);
        assert_eq!(CollectionOp::Net(NetOp::Resolve).effect(), Effect::Network);
        assert_eq!(CollectionOp::Net(NetOp::Accept).effect(), Effect::Handle);
        assert!(Effect::Network.worker_denial().is_none());
    }
}
