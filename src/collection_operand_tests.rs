//! Cross-check shared native scratch arity against independently typed APIs.
//! Exhaustive matches make a newly added primitive require a test decision.
use crate::{
    bytes::BytesOp, compress::CompressOp, crypto::CryptoOp, net::NetOp, pool::PoolOp,
    process::ProcessOp, sqlite::SqliteOp, stream::StreamOp, tls::TlsOp,
};

#[test]
fn provider_calls_on_existing_buffers_exclude_in_place_writes() {
    use crate::{
        clist::ClistOp,
        collection::{BufferGrowth, CollectionOp as C},
        op::Ty,
    };
    let columns = Ty::Clist(Ty::I64.into());
    for (operation, expected) in [
        (C::Bytes(BytesOp::Append), Some(BufferGrowth::Bytes)),
        (C::Bytes(BytesOp::EmptyLike), Some(BufferGrowth::Bytes)),
        (C::Bytes(BytesOp::Overwrite), None),
        (C::Net(NetOp::ReceiveFrom), Some(BufferGrowth::Bytes)),
        (C::Net(NetOp::SendTo), None),
        (
            C::Clist(ClistOp::Reserve(columns.clone())),
            Some(BufferGrowth::Columns),
        ),
        (
            C::Clist(ClistOp::Append(columns.clone())),
            Some(BufferGrowth::Columns),
        ),
        (C::Clist(ClistOp::Set(columns, 0)), None),
    ] {
        assert_eq!(operation.buffer_growth(), expected, "{operation:?}");
    }
}

macro_rules! check_family {
    ($family:ident: $($variant:ident),+ $(,)?) => {{
        for operation in [$($family::$variant),+] {
            match operation { $($family::$variant)|+ => {} }
            let count = operation.signature().0.len();
            assert_eq!(crate::collection_opcodes::scratch_operand_count(operation.opcode()),
                count.saturating_sub(3), "{operation:?}");
        }
    }};
}

#[test]
fn scratch_operand_contract_matches_typed_primitives() {
    check_family!(ProcessOp: EnvGet, EnvVars, CurrentDir, ChangeDir, Spawn, Pipe, Wait,
        Signal, Poll, SignalListen, DuplicateFile, FileDescriptor, Exec);
    check_family!(BytesOp: New, Len, Capacity, Get, Set, Reserve, Resize, Push,
        Append, Overwrite, FromList, ToList, FromText, ToText, WriteFloat,
        WriteFloatSpec, Find, FindIn, FindTable, FindBytes, Count, Matches, MatchesText,
        Run, Fill, Item, SetItem, ValueItem, CopyWithin, Slice,
        SliceLiteral, RFindBytes, PushWithin, EmptyLike, ToStatic);
    check_family!(CryptoOp: New, NewKeyed, Update, UpdateText, Finish, Verify,
        Equal, NewDeriveKey, AesSeal, AesOpen, ChaChaSeal, ChaChaOpen, EdPublic,
        EdSign, EdVerify, Hkdf, XNew, XPublic, XAgree, KeyNew, RsaLoad, P256Load,
        KeySize, KeyPublic, KeySign, RsaVerify, P256Verify, P256Check,
        Pbkdf2New, Pbkdf2Step);
    check_family!(CompressOp: New, Step, Flush, Ended, Restart, Crc32);
    check_family!(StreamOp: FileRead, FileWrite, StdinRead, StdWrite, FileSeek,
        EntropyRead, EntropyNow, Wait, Poll);
    check_family!(NetOp: Open, Accept, FinishConnect, Address, Shutdown,
        SetOption, SendTo, ReceiveFrom, Resolve, ReadyWait, SelectorOpen,
        SelectorWatch, Select, ReadyNumber, ErrorClass, ReadNow, WriteNow, ActorWatch, WorkerWait,
        Peer, PeerToken, PeerForget);
    check_family!(PoolOp: Open, Hold, Acquire, Wait, Connect, Connected, Read,
        Write, Number, Copy, HoldNumber, State, Release, Close,
        Secure, StartTls);
    check_family!(TlsOp: Roots, RootsCount, ClientConfig, ServerConfig, Client,
        Server, Feed, Take, Read, Write, State, Close, Builder, BuilderRoots,
        BuilderCertificate, BuilderProtocol, BuilderVersion, BuilderSuite,
        BuilderRevocations, Build, Protocol, ServerName, PeerCertificate,
        Version, Suite, SystemRoots, SendNow);
    check_family!(SqliteOp: Open, Message, Execute, Prepare, Changes, LastRowid,
        BusyTimeout, Close, Begin, Commit, Rollback, Step, Reset, ClearBindings,
        ParameterCount, ParameterIndex, BindNull, BindInteger, BindReal, BindText,
        BindBlob, ColumnCount, ColumnType, ColumnInteger, ColumnReal, ColumnText,
        ColumnBlob, ColumnName, LoadExtension, BlobLength, BlobCopy, FieldIndex);
}
