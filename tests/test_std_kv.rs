//! Ordered byte storage over SQLite, including transactions and format guards.
mod support;

const HEADER: &str = r#"import std.db.kv as kv
import std.db.sqlite as sqlite
import std.bytes as buffers
import std.tempfile
import std.path
from std.bytes import BytesError
from std.fs import FsError

def aborted(store: &mut kv.Store) -> Result[(), AllocError | kv.KvError | BytesError]:
    mut transaction = store.begin()?
    key = buffers.from_text("aborted")?
    value = buffers.from_text("discard")?
    store.put("data", &key, &value)?
    Err(kv.KvError.InvalidName)

def dump(scan: &mut kv.Scan) -> Result[(), AllocError | kv.KvError | BytesError | IoError]:
    while True:
        match scan.next()?:
            case Some(entry):
                print(entry.key.to_list()?, entry.value.to_list()?)?
            case Nothing:
                break
    Ok(())

"#;

fn native(body: &str, expected: &str) {
    let body = body
        .trim_matches('\n')
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    let source = format!(
        "{HEADER}def main() -> Result[(), kv.KvError | sqlite.DbError | AllocError | IoError | BytesError | FsError]:\n{body}    Ok(())\n"
    );
    let actual = support::run_file_stdout(&source);
    let actual = actual
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(actual, expected.trim_matches('\n'), "{source}");
}

#[test]
fn names_are_bound_data_and_blobs_are_ordered_lexicographically() {
    native(
        r#"
mut store = kv.memory()?
table = "quotes'\"; DROP TABLE plenty_kv; --\0"
value = buffers.from_bytes(b"\xff\0")?
for literal in [b"b", b"\xff", b"", b"a\0", b"a"]?:
    key = buffers.from_bytes(&literal)?
    store.put(&table, &key, &value)?
key = buffers.from_bytes(b"a")?
replacement = buffers.from_bytes(b"new")?
store.put(&table, &key, &replacement)?
store.put("other", &key, &value)?
print(store.len(&table)?, store.len("missing")?, store.contains("other", &key)?)?
mut scan = store.scan_all(&table, 10)?
dump(&mut scan)?
drop(scan)
match store.get(&table, &key)?:
    case Some(found):
        print(found.to_text()?)?
    case Nothing:
        print("missing")?
print(store.remove(&table, &key)?, store.remove(&table, &key)?, store.clear(&table)?, store.len("other")?)?
store.close()?
"#,
        "5 0 True\n[] [255, 0]\n[97] [110, 101, 119]\n[97, 0] [255, 0]\n[98] [255, 0]\n[255] [255, 0]\nnew\nTrue False 4 1",
    );
}

#[test]
fn scans_have_bounds_limits_direction_and_owned_rows() {
    native(
        r#"
mut store = kv.memory()?
empty = buffers.empty()?
for literal in [b"a", b"b", b"c", b"d"]?:
    key = buffers.from_bytes(&literal)?
    store.put("t", &key, &empty)?
start = buffers.from_bytes(b"b")?
stop = buffers.from_bytes(b"d")?
mut scan = store.scan("t", &start, &stop, 10)?
dump(&mut scan)?
mut scan_after = store.scan("t", &start, &stop, 10, after=True)?
dump(&mut scan_after)?
mut backwards = store.scan_all("t", 2, reverse=True)?
dump(&mut backwards)?
mut zero = store.scan_all("t", 0)?
print(zero.next()?.is_none(), zero.next()?.is_none())?
mut single = store.scan_all("t", 1)?
entry = single.next()?.unwrap()
drop(single)
print(entry.key.to_text()?, entry.value.len())?
"#,
        "[98] []\n[99] []\n[99] []\n[100] []\n[99] []\nTrue True\na 0",
    );
}

#[test]
fn transactions_commit_rollback_and_propagate_without_partial_changes() {
    native(
        r#"
mut store = kv.memory()?
key = buffers.from_text("committed")?
value = buffers.from_text("value")?
mut transaction = store.begin()?
store.put("data", &key, &value)?
transaction.commit()?
drop(transaction)
mut discarded = store.begin()?
drop(store.clear("data")?)
discarded.rollback()?
drop(discarded)
match aborted(&mut store):
    case Err(_):
        print("rolled back")?
    case Ok(_):
        print("unexpected success")?
print(store.len("data")?, store.contains("data", &key)?)?
mut outer = store.begin()?
match store.begin():
    case Err(_):
        print("nested rejected")?
    case Ok(_):
        print("unexpected success")?
outer.rollback()?
"#,
        "rolled back\n1 True\nnested rejected",
    );
}

#[test]
fn persistent_files_reopen_and_interoperate_with_sqlite() {
    native(
        r#"
directory = std.tempfile.directory()?
path = directory.path().join(&std.path.from_text("store.db")?)?.to_text()?
key = buffers.from_text("hello")?
value = buffers.from_text("world")?
mut store = kv.connect(&path)?
store.put("t", &key, &value)?
store.close()?
mut reader = kv.connect(&path, kv.Mode.ReadOnly)?
print(reader.contains("t", &key)?)?
match reader.put("t", &key, &value):
    case Err(error):
        match error:
            case kv.KvError.Database(cause):
                match cause:
                    case sqlite.DbError.Sqlite(problem):
                        print(problem.primary() == sqlite.read_only)?
                    case _:
                        print(False)?
            case _:
                print(False)?
    case Ok(_):
        print(False)?
reader.close()?
mut sql = sqlite.connect(&path, sqlite.Mode.ReadOnly, 4096)?
mut statement = sql.prepare("SELECT hex(key),hex(value) FROM plenty_kv WHERE table_name='t'")?
drop(statement.step()?)
print(statement.text(0)?, statement.text(1)?)?
"#,
        "True\nTrue\n68656C6C6F 776F726C64",
    );
}

#[test]
fn format_guards_reject_foreign_files_and_newer_versions() {
    native(
        r#"
directory = std.tempfile.directory()?
path = directory.path().join(&std.path.from_text("store.db")?)?.to_text()?
mut sql = sqlite.connect(&path, sqlite.Mode.Create, 4096)?
sql.execute("CREATE TABLE sqlitexuser(value INTEGER); INSERT INTO sqlitexuser VALUES(7)")?
sql.close()?
match kv.connect(&path):
    case Err(error):
        print(error)?
    case Ok(_):
        print("unexpected success")?
mut altered = sqlite.connect(&path, sqlite.Mode.ReadWrite, 4096)?
mut count = altered.prepare("SELECT value FROM sqlitexuser")?
drop(count.step()?)
print(count.integer(0)?)?
drop(count)
altered.execute("DROP TABLE sqlitexuser; PRAGMA application_id=1347177302; PRAGMA user_version=99")?
altered.close()?
match kv.connect(&path):
    case Err(error):
        print(error)?
    case Ok(_):
        print("unexpected success")?
"#,
        "std.db.kv.KvError.ForeignDatabase\n7\nstd.db.kv.KvError.UnsupportedVersion(99)",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn allocation_failure_preserves_scan_position_and_put_is_atomic() {
    native(
        r#"
mut store = kv.memory()?
key = buffers.from_text("a")?
value = buffers.from_text("original")?
replacement = buffers.from_text("replacement")?
store.put("t", &key, &value)?
mut scan = store.scan_all("t", 1)?
print("__test_fail_allocations_after_0__")?
failed = scan.next()
print("__test_restore_allocations__")?
match failed:
    case Err(error):
        print(error)?
    case Ok(_):
        print("unexpected success")?
entry = scan.next()?.unwrap()
print(entry.key.to_text()?, entry.value.to_text()?)?
drop(scan)
print("__test_fail_allocations_after_0__")?
failed_put = store.put("t", &key, &replacement)
print("__test_restore_allocations__")?
match failed_put:
    case Err(error):
        print(error)?
    case Ok(_):
        print("unexpected success")?
print(store.get("t", &key)?.unwrap().to_text()?)?
"#,
        "std.db.kv.KvError.Allocation(AllocError.OutOfMemory)\na original\nstd.db.kv.KvError.Allocation(AllocError.OutOfMemory)\noriginal",
    );
}

#[test]
fn concurrent_connections_lock_and_observe_only_committed_changes() {
    native(
        r#"
directory = std.tempfile.directory()?
path = directory.path().join(&std.path.from_text("store.db")?)?.to_text()?
mut first = kv.connect(&path)?
mut second = kv.connect(&path, kv.Mode.ReadWrite)?
key = buffers.from_text("key")?
value = buffers.from_text("value")?
mut transaction = first.begin()?
first.put("t", &key, &value)?
print(second.contains("t", &key)?)?
match second.begin():
    case Err(error):
        match error:
            case kv.KvError.Database(cause):
                match cause:
                    case sqlite.DbError.Sqlite(problem):
                        print(problem.primary() == sqlite.busy)?
                    case _:
                        print(False)?
            case _:
                print(False)?
    case Ok(_):
        print(False)?
transaction.commit()?
drop(transaction)
print(second.contains("t", &key)?)?
mut scan = second.scan_all("t", 10)?
match second.close():
    case Err(error):
        print(error)?
    case Ok(_):
        print("unexpected success")?
drop(scan)
second.close()?
first.close()?
"#,
        "False\nTrue\nTrue\nstd.db.kv.KvError.Database(std.db.sqlite.DbError.InUse)",
    );
}

#[test]
fn limits_and_invalid_names_fail_without_writes() {
    native(
        r#"
mut store = kv.memory(1024)?
key = buffers.empty()?
mut value = buffers.empty()?
value.resize(1500, 0u8)?
match store.put("t", &key, &value):
    case Err(error):
        print(error)?
    case Ok(_):
        print("unexpected success")?
match store.put("", &key, &key):
    case Err(error):
        print(error)?
    case Ok(_):
        print("unexpected success")?
print(store.len("t")?)?
"#,
        "std.db.kv.KvError.Database(std.db.sqlite.DbError.TooLarge)\nstd.db.kv.KvError.InvalidName\n0",
    );
}

#[test]
fn a_negative_row_limit_is_a_compile_error() {
    // `max_rows` is `NonNegative[i64]`, replacing the old `InvalidLimit` error.
    let error = support::check_file_error(&format!(
        "{HEADER}def main() -> Result[(), kv.KvError]:\n    mut store = kv.memory()?\n    drop(store.scan_all(\"t\", -1))\n    Ok(())\n"
    ));
    assert!(error.contains("cannot be negative"), "{error}");
}

/// B90: keys and values are `&[u8]` views, so literals and subviews need no
/// owned buffer, and a subview binds only its own bytes.
#[test]
fn keys_and_values_accept_literals_and_subviews() {
    native(
        r#"
mut store = kv.memory()?
frame = buffers.from_bytes(b"<key>value!")?
store.put("t", &frame[1:4], &frame[5:10])?
store.put("t", b"", b"\0")?
print(store.contains("t", b"key")?, store.contains("t", &frame[1:5])?)?
match store.get("t", b"key")?:
    case Some(found):
        print(found.to_text()?)?
    case Nothing:
        print("missing")?
mut scan = store.scan("t", b"", &frame[1:2], 10)?
dump(&mut scan)?
drop(scan)
print(store.remove("t", &frame[1:4])?)?
store.close()?
"#,
        "True False\nvalue\n[] [0]\nTrue",
    );
}

#[test]
fn selected_reads_validate_inputs_and_distinguish_empty_from_absent() {
    super::test_std_alloc::assert_stdout(
        r#"import std.alloc as alloc
import std.db.kv as kv

def main() -> Result[(), IoError | AllocError | kv.KvError]:
    mut store = kv.memory()?
    store.put("café", b"", b"")?
    store.put("café", b"\x00\xff", b"\xff\x00")?
    none = alloc.budget(&alloc.system(), 0)?
    pool = alloc.budget(&alloc.system(), 4096)?
    table = "/café/"
    key = b"!\x00\xff!"
    print(store.get_in("café", b"x", &none)?.is_none())?
    match store.get_in("", b"", &none):
        case Err(kv.KvError.InvalidName):
            print("invalid")?
        case _:
            print("unexpected")?
    match store.get_in("café", b"", &none):
        case Err(kv.KvError.Allocation(AllocError.OutOfMemory)):
            print("refused")?
        case _:
            print("unexpected")?
    empty = store.get_in("café", b"", &pool)?.unwrap()
    data = store.get_in(&table[1:-1], &key[1:3], &pool)?.unwrap()
    mut zero = store.scan_all("café", 0)?
    print(zero.next_in(&none)?.is_none(), zero.next()?.is_none())?
    drop(zero)
    mut rows = store.scan_all("café", 2, reverse=True)?
    print(rows.next_in(&none).is_err())?
    first = rows.next()?.unwrap()
    last = rows.next_in(&pool)?.unwrap()
    print(rows.next_in(&none)?.is_none(), rows.next()?.is_none())?
    drop(rows)
    store.close()?
    drop(pool)
    print(empty.len(), data[0], data[1], first.key[1], last.key.len(), last.value.len())?
    Ok(())
"#,
        "True\ninvalid\nrefused\nTrue True\nTrue\nTrue True\n0 255 0 255 0 0\n",
    );
}

#[test]
fn selected_reads_release_each_partial_copy_and_retry_without_consuming_the_limit() {
    let source = r#"import std.alloc as alloc
import std.db.kv as kv

pub class Refuse:
    root: alloc.Allocator
    remaining: i64
    pub def allocate(self: &mut Refuse, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        unchecked:
            self.remaining -= 1
        if self.remaining == 0:
            return Err(AllocError.CapacityOverflow)
        self.root.block(request)
    pub def release(self: &mut Refuse, block: alloc.ByteBlock) -> ():
        print("release").unwrap()
        drop(block)

def report[T](result: Result[T, kv.KvError]) -> ():
    match result:
        case Err(kv.KvError.Allocation(AllocError.CapacityOverflow)):
            print("refused").unwrap()
        case _:
            print("unexpected").unwrap()

def main() -> Result[(), IoError | AllocError | kv.KvError]:
    root = alloc.system()
    mut store = kv.memory()?
    store.put("t", b"a", b"A")?
    store.put("t", b"b", b"B")?
    store.put("t", b"c", b"C")?
    for attempt in range(1, 3):
        pool = alloc.allocator(&root, Refuse(root.share(), attempt)).unwrap()
        report(store.get_in("t", b"b", &pool))
    print(store.get_in("t", b"b", &root)?.unwrap()[0])?
    mut rows = store.scan("t", b"a", b"d", 1, after=True)?
    for attempt in range(1, 5):
        pool = alloc.allocator(&root, Refuse(root.share(), attempt)).unwrap()
        report(rows.next_in(&pool))
    row = rows.next_in(&root)?.unwrap()
    print(row.key[0], row.value[0], rows.next()?.is_none())?
    Ok(())
"#;
    let mut expected = String::new();
    for count in [0, 1] {
        expected.push_str(&"release\n".repeat(count));
        expected.push_str("refused\n");
    }
    expected.push_str("66\n");
    for count in 0..4 {
        expected.push_str(&"release\n".repeat(count));
        expected.push_str("refused\n");
    }
    expected.push_str("98 66 True\n");
    super::test_std_alloc::assert_stdout(source, &expected);
}

#[cfg(feature = "runtime-checks")]
#[test]
fn selected_results_use_only_the_statement_and_preallocated_blocks() {
    super::test_std_alloc::assert_stdout(
        r#"import std.alloc as alloc
import std.db.kv as kv

pub class Spare:
    blocks: list[alloc.ByteBlock]
    pub def allocate(self: &mut Spare, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        self.blocks.pop().ok_or(AllocError.OutOfMemory)
    pub def release(self: &mut Spare, block: alloc.ByteBlock) -> ():
        drop(block)

def main() -> Result[(), IoError | AllocError | kv.KvError]:
    root = alloc.system()
    layout = alloc.layout(1024, 64).unwrap()
    mut blocks = list[alloc.ByteBlock].with_capacity(12)?
    for _ in range(12):
        blocks.append(root.block(&layout)?)?
    pool = alloc.allocator(&root, Spare(blocks)).unwrap()
    mut store = kv.memory()?
    store.put("t", b"k", b"v")?
    # A lookup prepares one ordinary statement. A scan already owns it.
    print("__test_fail_allocations_after_1__")?
    mut value = store.get_in("t", b"k", &pool)?.unwrap()
    print("__test_restore_allocations__")?
    mut scan = store.scan_all("t", 2)?
    drop(store)
    print("__test_fail_allocations_after_0__")?
    print("__test_begin_no_allocations__")?
    mut row = scan.next_in(&pool)?.unwrap()
    ended = scan.next_in(&pool)?.is_none()
    drop(scan)
    drop(pool)
    value.resize(256, 1u8)?
    row.key.resize(256, 2u8)?
    row.value.resize(256, 3u8)?
    print("__test_end_no_allocations__")?
    print("__test_restore_allocations__")?
    print(ended, value[0], row.key[0], row.value[0], value[255], row.key[255], row.value[255])?
    Ok(())
"#,
        concat!(
            "__test_fail_allocations_after_1__\n__test_restore_allocations__\n",
            "__test_fail_allocations_after_0__\n__test_begin_no_allocations__\n",
            "__test_end_no_allocations__\n__test_restore_allocations__\n",
            "True 118 107 118 1 2 3\n"
        ),
    );
}

#[test]
fn kv_worker_joins_account_for_selected_result_callbacks() {
    for (read, selected) in [
        ("store.get(\"t\", b\"k\")", false),
        ("store.get_in(\"t\", b\"k\", out)", true),
        ("scan.next()", false),
        ("scan.next_in(out)", true),
    ] {
        let worker = format!(
            r#"import std.db.kv as kv
def work(out: &alloc.Allocator) -> ():
    mut store = kv.memory().unwrap()
    store.put("t", b"k", b"v").unwrap()
    mut scan = store.scan_all("t", 1).unwrap()
    drop({read})"#
        );
        super::test_std_alloc_slice_clist::check_provider_join(
            &worker,
            "with spawn(work, &out).drop_job().unwrap() as task:\n        with guard.lock():\n            task.join()",
            "\"ordinary\"",
            true,
            selected.then_some("worker can lock a `Mutex[i64]`"),
        );
    }
}
