//! `std.db.sqlite`: typed bindings over the vendored SQLite library.
mod support;
use support::{build_file as build, run_file as run};

const HEADER: &str = r#"import std.bytes
import std.time
import std.db.sqlite
from std.bytes import Bytes
from std.db.sqlite import Begin, Connection, DbError, Mode, Statement, ValueType

# "ok", or the error: a SQLite failure as its extended code, primary code
# and message, anything else by name.
def report[T](result: Result[T, DbError]) -> Result[(), AllocError | IoError]:
    match result:
        case Ok(_):
            print("ok")?
        case Err(error):
            match &error:
                case DbError.Sqlite(cause):
                    print("Sqlite", cause.code, cause.primary(), cause.message)?
                case _:
                    print(str.repr(error)?)?
    Ok(())

def count(db: &mut Connection, sql: &str) -> Result[i64, DbError]:
    mut query = db.prepare(sql)?
    query.step()?
    query.integer(0)
"#;

fn program(body: &str) -> String {
    let body = body
        .trim_matches('\n')
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    format!(
        "{HEADER}def main() -> Result[(), AllocError | IoError | std.db.sqlite.DbError | std.bytes.BytesError | OverflowError[i64]]:\n{body}    Ok(())\n"
    )
}

fn output(source: &str) -> String {
    let output = run(source);
    assert!(
        output.status.success(),
        "{source}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("std.db.sqlite.DbError.", "")
        .replace("std.db.sqlite.ValueType.", "")
        .replace("std.db.sqlite.DbError", "E")
}

fn native(body: &str, expected: &str) {
    assert_eq!(
        output(&program(body)),
        expected.trim_matches('\n'),
        "{body}"
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn native_blob_field_refusal_retries_before_accepting_text_fallback() {
    let source = r#"import std.db.sqlite as sql
import std.db.sqlite.rows as rows
from std.bytes import Bytes

@serial
class Photo:
    image: Bytes
    id: i64

def main() -> Result[(), IoError | AllocError]:
    mut db = sql.memory(4096).unwrap()
    stmt = db.prepare("SELECT 1 AS id, x'0061ff' AS image UNION ALL SELECT 2, '/wA=' UNION ALL SELECT 3, x''").unwrap()
    mut reader = rows.reader[Photo](stmt)
    print("__test_fail_allocations_after_0__")?
    failed = reader.next()
    print("__test_restore_allocations__")?
    print(failed.is_err())?
    photos = reader.collect().unwrap()
    for photo in &photos:
        print(photo.id, photo.image.to_list()?)?
    Ok(())
"#;
    for optimize in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.plenty");
        let exe = dir.path().join("program");
        std::fs::write(&path, source).unwrap();
        plenty::compile_file_to_executable_with_options(
            &path,
            &exe,
            None,
            &plenty::CompileOptions {
                optimize,
                test_hooks: true,
                ..Default::default()
            },
        )
        .unwrap();
        let output = std::process::Command::new(exe).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "__test_fail_allocations_after_0__\n__test_restore_allocations__\nTrue\n1 [0, 97, 255]\n2 [255, 0]\n3 []\n"
        );
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn selected_statement_results_need_no_ordinary_storage() {
    super::test_std_alloc::assert_stdout(
        r#"import std.alloc as alloc
import std.db.sqlite as sql

pub class Spare:
    blocks: list[alloc.ByteBlock]
    pub def allocate(self: &mut Spare, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        self.blocks.pop().ok_or(AllocError.OutOfMemory)
    pub def release(self: &mut Spare, block: alloc.ByteBlock) -> ():
        drop(block)

def main() -> Result[(), IoError | AllocError | sql.DbError]:
    root = alloc.system()
    layout = alloc.layout(4096, 64).unwrap()
    mut blocks = list[alloc.ByteBlock].with_capacity(32)?
    for _ in range(32):
        blocks.append(root.block(&layout)?)?
    pool = alloc.allocator(&root, Spare(blocks)).unwrap()
    mut db = sql.memory(65536)?
    mut stmt = db.prepare("SELECT x'00ff' AS binary_data, 'café with milk' AS café_label, NULL, zeroblob(0)")?
    print("__test_fail_allocations_after_0__")?
    print("__test_begin_no_allocations__")?
    label = stmt.column_name_in(1, &pool)?
    stmt.step()?
    mut binary = stmt.blob_in(0, &pool)?
    optional = with use(&pool):
        (stmt.optional_text(1)?.unwrap(), stmt.optional_blob(0)?.unwrap(), stmt.optional_blob(2)?)
    text, other, absent = optional
    empty = stmt.blob_in(3, &pool)?
    drop(stmt)
    drop(pool)
    binary.resize(128, 9u8)?
    print("__test_end_no_allocations__")?
    print("__test_restore_allocations__")?
    print(label, text, binary[0], binary[1], binary[127], other[1], absent.is_none(), empty.len())?
    Ok(())
"#,
        concat!(
            "__test_fail_allocations_after_0__\n__test_begin_no_allocations__\n",
            "__test_end_no_allocations__\n__test_restore_allocations__\n",
            "café_label café with milk 0 255 9 255 True 0\n",
        ),
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn selected_collection_and_direct_column_names_need_no_ordinary_storage() {
    super::test_std_alloc::assert_stdout(
        r#"import std.alloc as alloc
import std.db.sqlite as sql
import std.db.sqlite.rows as rows
from std.bytes import Bytes

@serial
class Picture:
    @serial.name("café caption")
    display_name: str
    photo_data: Bytes

pub class Spare:
    blocks: list[alloc.ByteBlock]
    pub def allocate(self: &mut Spare, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        self.blocks.pop().ok_or(AllocError.OutOfMemory)
    pub def release(self: &mut Spare, block: alloc.ByteBlock) -> ():
        drop(block)

def spare(layout: &alloc.Layout) -> alloc.ByteBlock:
    alloc.system().block(layout).unwrap()

def register(state: Spare) -> alloc.Allocator:
    alloc.allocator(&alloc.system(), state).unwrap()

def main() -> Result[(), IoError | AllocError | sql.DbError]:
    layout = alloc.layout(4096, 64).unwrap()
    mut blocks = list[alloc.ByteBlock].with_capacity(32)?
    for _ in range(32):
        blocks.append(spare(&layout))?
    pool = register(Spare(blocks))
    mut db = sql.memory(65536)?
    reader = rows.reader[Picture](db.prepare("SELECT x'00ff' AS photo_data, 'first picture' AS 'café caption' UNION ALL SELECT '/wA=', 'second picture'")?)
    print("__test_fail_allocations_after_0__")?
    print("__test_begin_no_allocations__")?
    pictures = reader.collect_in(&pool).unwrap()
    drop(pool)
    print("__test_end_no_allocations__")?
    print("__test_restore_allocations__")?
    for pic in &pictures:
        print(pic.display_name, pic.photo_data.to_list()?)?
    Ok(())
"#,
        concat!(
            "__test_fail_allocations_after_0__\n__test_begin_no_allocations__\n",
            "__test_end_no_allocations__\n__test_restore_allocations__\n",
            "first picture [0, 255]\nsecond picture [255, 0]\n"
        ),
    );
}

#[test]
fn selected_sqlite_validates_before_allocation_and_retries_the_current_row() {
    super::test_std_alloc::assert_stdout(
        r#"import std.alloc as alloc
import std.db.sqlite as sql
from std.db.sqlite import DbError

def report[T](result: Result[T, DbError]) -> ():
    match result:
        case Err(DbError.Allocation(cause)):
            print(str.repr(cause).unwrap()).unwrap()
        case Err(DbError.TypeMismatch(_)):
            print("mismatch").unwrap()
        case Err(DbError.OutOfRange):
            print("range").unwrap()
        case Err(DbError.NoRow):
            print("no row").unwrap()
        case _:
            print("unexpected").unwrap()

def main() -> Result[(), IoError | AllocError | DbError]:
    root = alloc.system()
    none = alloc.budget(&root, 0)?
    mut db = sql.memory(65536)?
    mut stmt = db.prepare("SELECT zeroblob(512) AS long_column_name, 1 AS x, NULL")?
    report(stmt.column_name_in(-1, &none))
    report(stmt.column_name_in(3, &none))
    report(stmt.blob_in(0, &none))
    report(stmt.column_name_in(0, &none))
    print(stmt.column_name_in(1, &none)?, stmt.column_name_in(0, &root)?)?
    stmt.step()?
    report(stmt.blob_in(1, &none))
    with use(&none):
        report(stmt.optional_blob(1))
        report(stmt.optional_text(0))
        print(stmt.optional_text(2)?.is_none(), stmt.optional_blob(2)?.is_none())?
    report(stmt.blob_in(0, &none))
    data = stmt.blob_in(0, &root)?
    print(data.len(), data[511], stmt.step()?)?
    Ok(())
"#,
        concat!(
            "range\nrange\nno row\nAllocError.OutOfMemory\nx long_column_name\n",
            "mismatch\nmismatch\nmismatch\nTrue True\nAllocError.OutOfMemory\n512 0 False\n"
        ),
    );
}

#[test]
fn selected_text_reads_validate_before_allocating_and_retry_the_row() {
    let source = r#"import std.alloc as alloc
import std.db.sqlite as sql

pub class Counted:
    root: alloc.Allocator
    calls: i64

    pub def allocate(self: &mut Counted, layout: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        unchecked:
            self.calls += 1
        print("request", self.calls).unwrap()
        if self.calls == 1:
            return Err(AllocError.CapacityOverflow)
        self.root.block(layout)

    pub def release(self: &mut Counted, block: alloc.ByteBlock) -> ():
        drop(block)

def main() -> Result[(), IoError | AllocError]:
    root = alloc.system()
    pool = alloc.allocator(&root, Counted(root.share(), 0)).unwrap()
    mut db = sql.memory(4096).unwrap()
    mut stmt = db.prepare("SELECT 'café with milk', x'00', 'tiny', CAST(x'c080' AS TEXT)").unwrap()
    print(stmt.step().unwrap(), stmt.text_in(2, &pool).unwrap())?
    print(str.repr(stmt.text_in(1, &pool))?, str.repr(stmt.text_in(3, &pool))?)?
    print(str.repr(stmt.text_in(0, &pool))?)?
    text = stmt.text_in(0, &pool).unwrap()
    drop(stmt)
    drop(pool)
    print(text)?
    Ok(())
"#;
    for optimize in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.plenty");
        let exe = dir.path().join("program");
        std::fs::write(&path, source).unwrap();
        plenty::compile_file_to_executable_with_options(
            &path,
            &exe,
            None,
            &plenty::CompileOptions {
                optimize,
                ..Default::default()
            },
        )
        .unwrap();
        let output = std::process::Command::new(exe).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            concat!(
                "True tiny\n",
                "Result[str, std.db.sqlite.DbError].Err(std.db.sqlite.DbError.TypeMismatch(std.db.sqlite.ValueType.Blob)) ",
                "Result[str, std.db.sqlite.DbError].Err(std.db.sqlite.DbError.InvalidUtf8)\nrequest 1\n",
                "Result[str, std.db.sqlite.DbError].Err(std.db.sqlite.DbError.Allocation(AllocError.CapacityOverflow))\nrequest 2\ncafé with milk\n"
            )
        );
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn selected_text_reads_without_an_ordinary_result_copy() {
    super::test_std_alloc::assert_stdout(
        r#"import std.alloc as alloc
import std.db.sqlite as sql

pub class Preallocated:
    blocks: list[alloc.ByteBlock]

    pub def allocate(self: &mut Preallocated, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        self.blocks.pop().ok_or(AllocError.OutOfMemory)

    pub def release(self: &mut Preallocated, block: alloc.ByteBlock) -> ():
        drop(block)

def main() -> Result[(), IoError | AllocError | sql.DbError]:
    root = alloc.system()
    layout = alloc.layout(1024, 64).unwrap()
    blocks = [root.block(&layout)?]?
    pool = alloc.allocator(&root, Preallocated(blocks)).unwrap()
    mut db = sql.memory(4096)?
    mut stmt = db.prepare("SELECT 'café with milk'")?
    stmt.step()?
    print("__test_fail_allocations_after_0__")?
    selected = stmt.text_in(0, &pool)
    ordinary = stmt.text(0)
    print("__test_restore_allocations__")?
    print(selected?, str.repr(ordinary)?)?
    Ok(())
"#,
        concat!(
            "__test_fail_allocations_after_0__\n__test_restore_allocations__\n",
            "café with milk Result[str, std.db.sqlite.DbError].Err(std.db.sqlite.DbError.Allocation(AllocError.OutOfMemory))\n"
        ),
    );
}

#[test]
fn nested_text_backing_can_reenter_the_same_release_method_on_another_instance() {
    super::test_std_alloc::assert_stdout(
        include_str!("fixtures/sqlite_nested_provider.plenty"),
        "allocate inner\nallocate outer\ncafé with milk\nenter outer\nenter inner\nexit inner\nexit outer\nallocate outer\nTrue\n",
    );
}

#[test]
fn checked_sqlite_spare_blocks_require_system_backing_and_bounded_callbacks() {
    let source = include_str!("fixtures/serial_sqlite_spare.plenty");
    super::test_std_alloc::assert_stdout(
        source,
        "1\ncafé with milk\n-1\n2\n-1\nstd.serial.Fault.UnexpectedKind\n3\nstd.serial.Fault.Unrepresentable\n",
    );
    // An unbounded allocate path rejects before provider entry. A recursive
    // release also invalidates the text-bearing rejection path at compile time.
    let recursion = "def depth(n: i64) -> i64:\n    if n == 0:\n        return 0\n    unchecked:\n        return 1 + depth(n - 1)\n\n";
    let recursive = format!("{recursion}{source}");
    super::test_std_alloc::assert_stdout(
        &recursive.replace("print(self.calls)", "print(depth(self.calls))"),
        "std.serial.Fault.StackLimit\nstd.serial.Fault.StackLimit\nstd.serial.Fault.StackLimit\n",
    );
    let nested = source.replace("[block, second]", "[block, nested]").replace("    pool = register", "    inner = register(Spare([second].unwrap(), 0))\n    nested = inner.block(&alloc.layout(1024, 64).unwrap()).unwrap()\n    pool = register");
    let bootstrap = source.replace("    pool = register(Spare([block, second].unwrap(), 0))",
        "    inner = register(Spare([second].unwrap(), 0))\n    pool = alloc.allocator(&inner, Spare([block].unwrap(), 0)).unwrap()");
    for unsafe_path in [
        nested,
        bootstrap,
        recursive.replace("print(-1)", "print(depth(1))"),
    ] {
        assert_unknown_rejection(&unsafe_path);
    }
}

#[test]
fn checked_sqlite_text_accepts_a_system_only_handle() {
    let source = include_str!("fixtures/serial_sqlite_text.plenty");
    super::test_std_alloc::assert_stdout(source, "café with milk\n");
    let custom = source.replace("def main()", r#"pub class Refusing:
    pub def allocate(self: &mut Refusing, layout: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        print("provider entered").unwrap()
        Err(AllocError.OutOfMemory)

    pub def release(self: &mut Refusing, block: alloc.ByteBlock) -> ():
        drop(block)

def main()"#).replace("mut source = Source(stmt, alloc.system(), False)",
        "root = alloc.system()\n    pool = alloc.allocator(&root, Refusing()).unwrap()\n    mut source = Source(stmt, pool, False)");
    // The rejection bridge takes Fault by value. Cleaning up a text-bearing
    // variant can invoke this provider even when the actual fault is StackLimit.
    assert_unknown_rejection(&custom);
}

fn assert_unknown_rejection(source: &str) {
    let dir = tempfile::tempdir().unwrap();
    for optimize in [false, true] {
        let error = plenty::compile_source_to_executable_with_options(
            source,
            &dir.path().join("probe"),
            &plenty::CompileOptions {
                optimize,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("cannot safely report serialization stack exhaustion"),
            "{error}"
        );
    }
}

#[test]
fn ordinary_sqlite_text_does_not_activate_selected_allocator_effects() {
    let source = r#"import std.actor as actors
import std.db.sqlite as sql

def main() -> Result[(), sql.DbError]:
    drop(actors.heaps_live())
    mut db = sql.memory(4096)?
    mut stmt = db.prepare("SELECT 'plain'")?
    stmt.step()?
    drop(stmt.text(0)?)
    Ok(())
"#;
    drop(build(source));
    let selected = r#"import std.actor as actors
import std.alloc as alloc
import std.db.sqlite as sql

def read(stmt: &sql.Statement, pool: &alloc.Allocator) -> ():
    drop(stmt.text_in(0, pool))

def main() -> ():
    drop(actors.heaps_live())
"#;
    assert!(support::check_error(selected).contains("retained allocator use cannot be combined"));
}

#[test]
fn ordinary_row_destination_with_an_unrelated_block_provider() {
    let source = r#"import std.alloc as alloc
import std.db.sqlite as sql
import std.db.sqlite.rows as rows
from std.bytes import Bytes

pub class Other:
    root: alloc.Allocator
    pub def allocate(self: &mut Other, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        self.root.block(request)
    pub def release(self: &mut Other, block: alloc.ByteBlock) -> ():
        drop(block)

@serial
class Picture:
    name: str
    photo: Bytes

def main() -> Result[(), IoError | AllocError | sql.DbError]:
    root = alloc.system()
    pool = alloc.allocator(&root, Other(root.share())).unwrap()
    drop(pool.block(&alloc.layout(64, 16).unwrap())?)
    mut db = sql.memory(4096)?
    stmt = db.prepare("SELECT 'ordinary text' AS name, x'ff' AS photo")?
    mut reader = rows.reader[Picture](stmt)
    mut out = list[Picture].with_capacity(0)?
    reader.collect_into(&mut out).unwrap()
    print(out[0].name, out[0].photo.to_list()?)?
    Ok(())
"#;
    super::test_std_alloc::assert_stdout(source, "ordinary text [255]\n");
    // A factory for another list element type cannot select Picture rows.
    let unrelated = source.replace(
        "pool.block(&alloc.layout(64, 16).unwrap())",
        "pool.list_with_capacity[i64](2)",
    );
    super::test_std_alloc::assert_stdout(&unrelated, "ordinary text [255]\n");
    // An unused matching factory must not affect native stack budgeting.
    // Call it (without using its result), and the same proof must reject.
    let unused = unrelated.replace(
        "def main()",
        "def make_rows(pool: &alloc.Allocator) -> ():\n    drop(pool.list_with_capacity[Picture](2))\n\ndef main()",
    );
    super::test_std_alloc::assert_stdout(&unused, "ordinary text [255]\n");
    assert_unknown_rejection(&unused.replace("    mut db =", "    make_rows(&pool)\n    mut db ="));
    // The same unproven provider must not be admitted for a selected list.
    assert_unknown_rejection(&unrelated.replace(
        "list[Picture].with_capacity",
        "pool.list_with_capacity[Picture]",
    ));
}

#[test]
fn row_field_workers_only_inherit_provider_locks_from_possible_selected_lists() {
    let base = include_str!("fixtures/sqlite_row_worker.plenty");
    let join = base.replace(
        "# WORKER_CHECK",
        "with spawn(work, out[0].name).drop_job().unwrap() as task:
        with guard.lock():
            task.join()",
    );
    super::test_std_alloc::assert_stdout(&join, "ordinary text [255]\n");
    let nested = base.replace("# WORKER_CHECK", "with ThreadPoolExecutor(1, 4).unwrap() as jobs:
        jobs.submit_nowait(parent, jobs.submitter(), guard.share(), out[0].name).drop_job().unwrap()");
    plenty::check_source(&nested).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let module = dir.path().join("module.plenty");
    for (program, diagnostic) in [
        (&join, "worker can lock a `Mutex[i64]`"),
        (&nested, "locks a `Mutex[i64]`"),
    ] {
        // The same lowered user helper supplies a matching factory only when
        // referenced from main. Its result need not flow to this worker.
        let unused = program.replace(
            "def main()",
            "def make_rows(pool: &alloc.Allocator) -> ():\n    drop(pool.list_with_capacity[Picture](2))\n\ndef main()",
        );
        super::test_std_alloc::assert_stdout(&unused, "ordinary text [255]\n");
        let called = unused.replace("    mut db =", "    make_rows(&pool)\n    mut db =");
        let error = support::check_error(&called);
        assert!(error.contains(diagnostic), "{error}");
        // A module caller can provide selected backing even without a list factory.
        let no_factory = program.replace("    drop(pool.list_with_capacity[i64](2)?)\n", "");
        std::fs::write(&module, no_factory).unwrap();
        let error = plenty::check_module_file(&module, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains(diagnostic), "{error}");
    }
}

#[test]
fn collect_into_places_derived_fields_in_the_reserved_row() {
    let source = include_str!("fixtures/sqlite_direct_rows.plenty");
    super::test_std_alloc::assert_stdout(
        source,
        "refused 5 std.db.sqlite.rows.ReadError.Column(std.db.sqlite.DbError.TypeMismatch(std.db.sqlite.ValueType.Integer))\nTrue 5\nlong text 1 [49] True\nlong text 2 [50] True\nlong text 3 [51] True\nlong text 4 [52] True\nlong text 5 [53] True\nlong text 7 [255, 0] True\n",
    );
    // Output alone also passes when building an entire temporary Picture.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/sqlite_direct_rows.plenty");
    let dump = plenty::dump_file(
        &path,
        None,
        &Default::default(),
        &plenty::DumpOptions {
            standard_library: true,
            stages: vec![plenty::DumpStage::Ops],
            filter: None,
        },
    )
    .unwrap();
    let ops = &dump
        .files
        .iter()
        .find(|(file, _)| file == "ops.txt")
        .unwrap()
        .1;
    for operation in ["Put(0)", "Put(1)", "Put(2)", "Abort", "Publish"] {
        assert!(
            ops.contains(&format!("ReservedRow(List(Class(Picture)), {operation})")),
            "{operation}"
        );
    }
    assert!(!ops.contains("==== std.serial.decode[Picture,"));
}

#[test]
fn collect_into_reads_optional_payloads_and_preserves_base64_faults() {
    super::test_std_alloc::assert_stdout(
        r#"import std.db.sqlite as sql
import std.db.sqlite.rows as rows
from std.bytes import Bytes
@serial
class R:
    x: Option[str]
    y: Option[Bytes]
def main() -> Result[(), IoError | AllocError | sql.DbError]:
    mut db = sql.memory(65536)?
    stmt = db.prepare("SELECT 'hello world' AS x, 'aGVsbG8=' AS y UNION ALL SELECT NULL,NULL UNION ALL SELECT NULL,'TE=='")?
    mut reader = rows.reader[R](stmt)
    mut out = list[R].with_capacity(2)?
    match reader.collect_into(&mut out):
        case Err(e):
            print(len(out), str.repr(e.cause)?)?
        case Ok(_):
            print("unexpected")?
    print(out[0].x.unwrap(), out[0].y.is_some(), out[1].x.is_none(), out[1].y.is_none())?
    Ok(())
"#,
        "2 std.db.sqlite.rows.ReadError.Schema(std.serial.Fault.InvalidBase64(std.encoding.EncodingError.NonCanonical(1)))\nhello world True True True\n",
    );
}

#[test]
fn collect_into_places_64_optional_payload_fields() {
    for (ty, literal, output, expected) in [
        (
            "str",
            "'wide text payload'",
            "row.f63.unwrap()",
            "wide text payload",
        ),
        (
            "Bytes",
            "x'00ff'",
            "row.f63.unwrap().to_list()?",
            "[0, 255]",
        ),
    ] {
        let fields = (0..64)
            .map(|i| format!("    f{i}: Option[{ty}]\n"))
            .collect::<String>();
        let source = format!(
            r#"import std.db.sqlite as sql
import std.db.sqlite.rows as rows
from std.bytes import Bytes

@serial
class Wide:
{fields}
def main() -> Result[(), IoError | AllocError | sql.DbError]:
    mut db = sql.memory(65536)?
    stmt = db.prepare("SELECT {literal} AS f63, NULL AS f0")?
    mut reader = rows.reader[Wide](stmt)
    mut out = list[Wide].with_capacity(1)?
    reader.collect_into(&mut out).unwrap()
    drop(reader)
    row = out.pop().unwrap()
    print(row.f0.is_none(), row.f62.is_none(), {output})?
    Ok(())
"#
        );
        super::test_std_alloc::assert_stdout(&source, &format!("True True {expected}\n"));
    }
}

#[test]
fn collect_into_rejects_unproven_spare_list_backing() {
    let source = include_str!("fixtures/sqlite_selected_rows.plenty").replace(
        "mut blocks = list[alloc.ByteBlock].with_capacity(32)?",
        "mut blocks = alloc.system().list_with_capacity[alloc.ByteBlock](32)?",
    );
    assert_unknown_rejection(&source);
}

#[test]
fn collect_into_rolls_back_selected_text_and_retries_blob() {
    let expected = "-2\n-1\n5 std.db.sqlite.rows.ReadError.Column(std.db.sqlite.DbError.Allocation(AllocError.CapacityOverflow))\nlong text 1 [49]\nlong text 2 [50]\nlong text 3 [51]\nlong text 4 [52]\nlong text 5 [53]\nlong text 6 [54]\nlong text 7 [255, 0]\n".to_owned() + &"-1\n".repeat(24);
    let source = include_str!("fixtures/sqlite_selected_rows.plenty");
    super::test_std_alloc::assert_stdout(source, &expected);
    // Optional payloads use the same selected allocations and rollback path.
    let optional = source
        .replace("photo: Bytes", "photo: Option[Bytes]")
        .replace("name: str", "name: Option[str]")
        .replace("for item in &out:", "for item in out:")
        .replace(
            "item.name, item.photo.to_list()",
            "item.name.unwrap(), item.photo.unwrap().to_list()",
        );
    // Consuming the list releases each row's text and two Bytes allocations
    // immediately after printing it; the three list allocations drop last.
    let mut consumed = String::new();
    for line in expected.lines().take(10) {
        consumed.push_str(line);
        consumed.push('\n');
        if line.starts_with("long text") {
            consumed.push_str("-1\n-1\n-1\n");
        }
    }
    consumed.push_str("-1\n-1\n-1\n");
    super::test_std_alloc::assert_stdout(&optional, &consumed);
}

#[test]
fn fresh_sqlite_collection_releases_partial_rows_and_backing_on_each_refusal() {
    // Reuse the provider that fails on its twentieth call, varying its
    // starting count to walk each allocation in a two-row collection.
    let (provider, _) = include_str!("fixtures/sqlite_selected_rows.plenty")
        .split_once("def main()")
        .unwrap();
    let source = format!(
        r#"{provider}
def main() -> Result[(), IoError | AllocError | sql.DbError]:
    mut db = sql.memory(65536)?
    layout = alloc.layout(4096, 64).unwrap()
    for attempt in range(1, 11):
        mut blocks = list[alloc.ByteBlock].with_capacity(12)?
        for _ in range(12):
            blocks.append(spare(&layout))?
        start = unchecked:
            20 - attempt
        pool = register(Spare(blocks, start))
        stmt = db.prepare("SELECT 'long text 1' AS name, x'ff' AS photo UNION ALL SELECT 'long text 2', '/wA='")?
        reader = rows.reader[Picture](stmt)
        match reader.collect_in(&pool):
            case Err(e):
                print(str.repr(e.cause)?)?
            case Ok(out):
                print(len(out))?
    Ok(())
"#
    );
    let mut expected = String::new();
    for attempt in 1..=9 {
        expected.push_str("-2\n");
        expected.push_str(&"-1\n".repeat(attempt - 1));
        expected.push_str("std.db.sqlite.rows.ReadError.");
        expected.push_str(match attempt {
            1..=3 | 8..=9 => "Allocation(AllocError.CapacityOverflow)\n",
            _ => "Column(std.db.sqlite.DbError.Allocation(AllocError.CapacityOverflow))\n",
        });
    }
    expected.push_str("2\n");
    expected.push_str(&"-1\n".repeat(9));
    super::test_std_alloc::assert_stdout(&source, &expected);
}

#[test]
fn direct_sqlite_names_preserve_duplicate_and_unknown_field_diagnostics() {
    super::test_std_alloc::assert_stdout(
        r#"import std.db.sqlite as sql
import std.db.sqlite.rows as rows
import std.serial as serial

@serial
class Row:
    @serial.name("long field")
    id: i64

def main() -> Result[(), IoError | AllocError | sql.DbError]:
    mut db = sql.memory(65536)?
    for query in ["SELECT 1 AS 'long field', 2 AS 'long field'", "SELECT 1 AS 'long field!', 2 AS 'long field'"]?:
        reader = rows.reader[Row](db.prepare(&query)?)
        match reader.collect():
            case Err(e):
                match e.cause:
                    case rows.ReadError.Schema(serial.Fault.DuplicateField(name)):
                        print("duplicate", name)?
                    case rows.ReadError.Schema(serial.Fault.UnknownField(name)):
                        print("unknown", name)?
                    case _:
                        print("wrong error")?
            case Ok(_):
                print("unexpected")?
    Ok(())
"#,
        "duplicate long field\nunknown long field!\n",
    );
}

#[test]
fn collect_into_grows_a_selected_destination_geometrically() {
    super::test_std_alloc::assert_stdout(
        r#"import std.alloc as alloc
import std.db.sqlite as sql
import std.db.sqlite.rows as rows
pub class Count:
    root: alloc.Allocator
    pub def allocate(self: &mut Count, req: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        print("allocate").unwrap()
        self.root.block(req)
    pub def release(self: &mut Count, block: alloc.ByteBlock) -> ():
        drop(block)
@serial
class Pair:
    x: i64
    y: i64
def main() -> Result[(), IoError | AllocError | sql.DbError]:
    root = alloc.system()
    pool = alloc.allocator(&root, Count(root.share())).unwrap()
    mut out = pool.list_with_capacity[Pair](0)?
    mut db = sql.memory(65536)?
    print("rows")?
    stmt = db.prepare("WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<10) SELECT i AS x, i AS y FROM n")?
    mut reader = rows.reader[Pair](stmt)
    reader.collect_into(&mut out).unwrap()
    print(len(out))?
    Ok(())
"#,
        "allocate\nallocate\nrows\nallocate\nallocate\nallocate\n10\n",
    );
}

#[test]
fn collect_into_calls_explicit_initializer_and_applies_defaults() {
    super::test_std_alloc::assert_stdout(
        r#"import std.db.sqlite as sql
import std.db.sqlite.rows as rows
@serial
class Row:
    name: str
    id: i64
    def __init__(self: &mut Row, name: str, id: i64 = 41) -> ():
        self.name = name
        self.id = unchecked:
            id + 1

def main() -> Result[(), IoError | AllocError | sql.DbError]:
    mut db = sql.memory(4096)?
    stmt = db.prepare("SELECT 'long text value' AS name")?
    mut reader = rows.reader[Row](stmt)
    mut out = list[Row].with_capacity(1)?
    reader.collect_into(&mut out).unwrap()
    print(out[0].name, out[0].id)?
    Ok(())
"#,
        "long text value 42\n",
    );
}

#[test]
fn typed_rows_append_whole_rows_and_retry_before_skipping() {
    let source = r#"import std.db.sqlite as sql
import std.db.sqlite.rows as rows

@serial
class Pair:
    left: i64
    right: i64

def main() -> Result[(), IoError]:
    mut db = sql.memory(1048576).unwrap()
    stmt = db.prepare("SELECT 2 AS right, 1 AS left UNION ALL SELECT 4, 'bad' UNION ALL SELECT 6, 5").unwrap()
    mut reader = rows.reader[Pair](stmt)
    mut out = [Pair(0, 0)].unwrap()
    print(reader.collect_into(&mut out).is_err(), len(out), out[1].left, out[1].right)?
    print(reader.next().is_err())?
    reader.skip_pending()
    reader.collect_into(&mut out).unwrap()
    print(len(out), out[2].left, out[2].right)?
    Ok(())
"#;
    assert_eq!(output(source), "True 2 1 2\nTrue\n3 5 6");
}

#[test]
fn typed_rows_retry_destination_growth_but_never_restart_after_fetch_error() {
    let source = r#"import std.db.sqlite as sql
import std.db.sqlite.rows as rows
import std.alloc as alloc

from std.atomic import Atomic, Ordering

pub class RefuseGrowth:
    root: alloc.Allocator
    armed: Shared[Atomic[bool]]

    pub def allocate(self: &mut RefuseGrowth, layout: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        if self.armed.swap(False, Ordering.Relaxed):
            return Err(AllocError.CapacityOverflow)
        self.root.block(layout)

    pub def release(self: &mut RefuseGrowth, block: alloc.ByteBlock) -> ():
        drop(block)

@serial
class Row:
    id: i64

def main() -> Result[(), AllocError | IoError | sql.DbError]:
    root = alloc.system()
    armed = Shared(Atomic[bool](False))?
    pool = alloc.allocator(&root, RefuseGrowth(root.share(), armed.share())).unwrap()
    mut out = pool.list_with_capacity[Row](8)?
    out.append(Row(-2))?
    out.append(Row(-1))?
    out.append(Row(0))?
    mut db = sql.memory(65536)?
    stmt = db.prepare("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<8) SELECT CASE WHEN x=8 THEN abs(-9223372036854775808) ELSE x END AS id FROM n")?
    mut reader = rows.reader[Row](stmt)
    armed.store(True, Ordering.Relaxed)
    match reader.collect_into(&mut out):
        case Err(error):
            match error.cause:
                case rows.ReadError.Allocation(cause):
                    print(str.repr(cause)?, len(out))?
                case _:
                    print("unexpected first error")?
        case Ok(_):
            print("unexpected success")?
    match reader.collect_into(&mut out):
        case Err(error):
            match error.cause:
                case rows.ReadError.Fetch(_):
                    print("fetch", len(out))?
                case _:
                    print("unexpected second error")?
        case Ok(_):
            print("unexpected success")?
    for row in &out:
        print(row.id)?
    print(reader.next().unwrap().is_none())?
    Ok(())
"#;
    super::test_std_alloc::assert_stdout(
        source,
        "AllocError.CapacityOverflow 8\nfetch 10\n-2\n-1\n0\n1\n2\n3\n4\n5\n6\n7\nTrue\n",
    );
    // Row six has both a full destination and the wrong SQL type. The
    // destination refusal must win; retry then exposes the column error.
    let malformed = source
        .replace("ELSE x END", "WHEN x=6 THEN 'bad' ELSE x END")
        .replace(
            "case rows.ReadError.Fetch(_):",
            "case rows.ReadError.Column(_):",
        )
        .replace(
            "print(\"fetch\", len(out))?",
            "print(\"column\", len(out))?\n                    reader.skip_pending()",
        )
        .replace(
            "print(reader.next().unwrap().is_none())?",
            "print(reader.next().unwrap().unwrap().id)?",
        );
    super::test_std_alloc::assert_stdout(
        &malformed,
        "AllocError.CapacityOverflow 8\ncolumn 8\n-2\n-1\n0\n1\n2\n3\n4\n5\n7\n",
    );
}

#[test]
fn blob_append_uses_destination_and_retries_without_stepping() {
    let source = r#"import std.alloc as alloc

pub class Counting:
    root: alloc.Allocator
    calls: i64

    pub def allocate(self: &mut Counting, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        unchecked:
            self.calls += 1
        print("request", self.calls).unwrap()
        if self.calls == 3:
            return Err(AllocError.OutOfMemory)
        self.root.block(request)

    pub def release(self: &mut Counting, block: alloc.ByteBlock) -> ():
        drop(block)

import std.db.sqlite as sql
def main() -> Result[(), IoError]:
    root = alloc.system()
    pool = alloc.allocator(&root, Counting(root.share(), 0)).unwrap()
    mut buf = pool.bytes_with_capacity(2).unwrap()
    buf.extend(b"H:").unwrap()
    mut db = sql.memory(4096).unwrap()
    mut stmt = db.prepare("SELECT x'0061ff', '', x'', zeroblob(3)").unwrap()
    print(stmt.blob_append(0, &mut buf).is_err(), stmt.step().unwrap())?
    print(stmt.blob_append(1, &mut buf).is_err(), stmt.blob_append(2, &mut buf).is_ok())?
    print(stmt.blob_append(3, &mut buf).is_err(), buf.len(), buf.capacity())?
    stmt.blob_append(3, &mut buf).unwrap()
    print(buf.to_list().unwrap())?
    buf.clear()
    stmt.blob_append(0, &mut buf).unwrap()
    drop(stmt)
    print(buf.to_list().unwrap())?
    Ok(())
"#;
    for optimize in [false, true] {
        let options = plenty::CompileOptions {
            optimize,
            ..Default::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.plenty");
        let executable = dir.path().join("program");
        std::fs::write(&path, source).unwrap();
        plenty::compile_file_to_executable_with_options(&path, &executable, None, &options)
            .unwrap();
        let run = std::process::Command::new(executable).output().unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&run.stdout).trim_end(),
            "request 1\nrequest 2\nTrue True\nTrue True\nrequest 3\nTrue 2 2\nrequest 4\n[72, 58, 0, 0, 0]\n[0, 97, 255]"
        );
    }
}

/// A fresh directory for database files, and a Plenty string literal naming
/// `name` inside it.
fn database(name: &str) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    let literal = format!("{:?}", path.to_str().unwrap());
    (dir, literal)
}

#[cfg(feature = "runtime-checks")]
#[test]
fn blob_copy_refusal_preserves_the_row_and_retry_returns_independent_bytes() {
    let source = program(
        r#"
mut db = std.db.sqlite.memory(4096)?
mut query = db.prepare("SELECT x FROM (SELECT 1 AS n, x'0061ff' AS x UNION ALL SELECT 2, x'ff6200') ORDER BY n")?
print(query.step()?)?
mut out = std.bytes.with_capacity(4)?
out.push(72u8)?
print("__test_fail_allocations_after_0__")?
appended = query.blob_append(0, &mut out)
failed = query.blob(0)
print("__test_restore_allocations__")?
report(failed)?
print(appended.is_ok(), out.to_list()?)?
first = query.blob(0)?
print(query.step()?)?
second = query.blob(0)?
print(query.step()?, first == std.bytes.from_bytes(b"\x00a\xff")?, second == std.bytes.from_bytes(b"\xffb\x00")?)?
"#,
    );
    for optimize in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.plenty");
        let executable = dir.path().join("program");
        std::fs::write(&path, &source).unwrap();
        plenty::compile_file_to_executable_with_options(
            &path,
            &executable,
            None,
            &plenty::CompileOptions {
                optimize,
                test_hooks: true,
                ..Default::default()
            },
        )
        .unwrap();
        let output = std::process::Command::new(executable).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "True\n__test_fail_allocations_after_0__\n__test_restore_allocations__\nstd.db.sqlite.DbError.Allocation(AllocError.OutOfMemory)\nTrue [72, 0, 97, 255]\nTrue\nFalse True True\n"
        );
    }
}

#[test]
fn values_round_trip_with_their_storage_class() {
    native(
        r#"
mut db = std.db.sqlite.memory(4096)?
db.execute("CREATE TABLE t(a, b, c, d, e)")?
mut insert = db.prepare("INSERT INTO t VALUES (?, ?, ?, ?, ?)")?
data = std.bytes.from_list(&[0u8, 255u8, 0u8]?)?
insert.bind_integer(1, -9223372036854775807 - 1)?
insert.bind_real(2, 0.1)?
insert.bind_text(3, "naïve ☃")?
insert.bind_blob(4, &data)?
insert.bind_null(5)?
insert.run()?
insert.bind_integer(1, 9223372036854775807)?
insert.bind_real(2, -2.5)?
insert.bind_text(3, "")?
insert.bind_blob(4, &std.bytes.empty()?)?
insert.bind_integer(5, 7)?
insert.run()?
print(db.changes(), db.last_insert_rowid())?
mut query = db.prepare("SELECT a, b, c, d, e AS last FROM t ORDER BY rowid")?
print(query.column_count(), query.column_name(0)?, query.column_name(4)?)?
while query.step()?:
    blob = query.blob(3)?
    print(query.integer(0)?, query.real(1)?, str.repr(query.text(2)?)?, blob.len(), str.repr(query.optional_integer(4)?)?)?
    print(str.repr(query.kind(3)?)?, query.is_null(4)?)?
print(query.step()?)?
"#,
        r#"
1 2
5 a last
-9223372036854775808 0.1 "naïve ☃" 3 Option[i64].Nothing
Blob True
9223372036854775807 -2.5 "" 0 Option[i64].Some(7)
Blob False
False
"#,
    );
}

#[test]
fn typed_reads_do_not_convert() {
    native(
        r#"
mut db = std.db.sqlite.memory(4096)?
mut query = db.prepare("SELECT 1, 'one', 1.5, NULL")?
report(query.integer(0))?
query.step()?
report(query.text(0))?
report(query.integer(1))?
report(query.real(0))?
report(query.integer(3))?
report(query.optional_text(3))?
report(query.blob(1))?
report(query.integer(4))?
report(query.integer(-1))?
report(query.column_name(9))?
query.step()?
report(query.integer(0))?
"#,
        r#"
NoRow
TypeMismatch(Integer)
TypeMismatch(Text)
TypeMismatch(Integer)
TypeMismatch(Null)
ok
TypeMismatch(Text)
OutOfRange
OutOfRange
OutOfRange
NoRow
"#,
    );
}

#[test]
fn bound_values_never_become_sql() {
    native(
        r#"
mut db = std.db.sqlite.memory(4096)?
db.execute("CREATE TABLE users(name TEXT NOT NULL)")?
hostile = "x'); DROP TABLE users; --"
mut insert = db.prepare("INSERT INTO users(name) VALUES (:name)")?
index = insert.parameter_index(":name")?
print(insert.parameter_count(), index)?
insert.bind_text(index, hostile)?
insert.run()?
mut find = db.prepare("SELECT count(*) FROM users WHERE name = ?1")?
find.bind_text(1, hostile)?
find.step()?
print(find.integer(0)?)?
print(count(&mut db, "SELECT count(*) FROM sqlite_master")?)?
report(insert.parameter_index(":missing"))?
"#,
        "1 1\n1\n1\nOutOfRange",
    );
}

#[test]
fn statement_errors_are_values() {
    native(
        r#"
mut db = std.db.sqlite.memory(4096)?
db.execute("CREATE TABLE t(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE)")?
report(db.execute("CREATE TABLE t(x)"))?
report(db.prepare("SELEC 1"))?
report(db.prepare("  -- only a comment"))?
report(db.prepare("SELECT 1; SELECT 2"))?
report(db.prepare("SELECT 1;  -- trailing comment"))?
mut insert = db.prepare("INSERT INTO t(name) VALUES (?)")?
report(insert.bind_text(2, "x"))?
report(insert.bind_real(1, 0.0 / 0.0))?
report(insert.run())?
insert.bind_text(1, "a")?
insert.run()?
report(insert.run())?
print(count(&mut db, "SELECT count(*) FROM t")?)?
"#,
        r#"
Sqlite 1 1 table t already exists
Sqlite 1 1 near "SELEC": syntax error
EmptySql
TrailingSql
ok
OutOfRange
OutOfRange
Sqlite 1299 19 NOT NULL constraint failed: t.name
Sqlite 2067 19 UNIQUE constraint failed: t.name
1
"#,
    );
}

#[test]
fn a_finished_statement_stays_finished_until_reset() {
    native(
        r#"
mut db = std.db.sqlite.memory(4096)?
report(db.execute("SELECT 1"))?
mut rows = db.prepare("WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 2) SELECT x FROM n")?
print(rows.step()?, rows.step()?, rows.step()?, rows.step()?)?
rows.reset()
print(rows.step()?, rows.integer(0)?)?
mut add = db.prepare("SELECT ?1 + 1")?
add.bind_integer(1, 1)?
add.step()?
print(add.integer(0)?)?
add.bind_integer(1, 41)?
add.step()?
print(add.integer(0)?)?
add.clear_bindings()?
add.step()?
print(add.is_null(0)?)?
"#,
        "ok\nTrue True False False\nTrue 1\n2\n42\nTrue",
    );
}

#[test]
fn transactions_commit_roll_back_and_roll_back_on_drop() {
    native(
        r#"
mut db = std.db.sqlite.memory(4096)?
db.execute("CREATE TABLE t(x)")?
mut tx = db.begin(Begin.Deferred)?
report(db.begin(Begin.Immediate))?
db.execute("INSERT INTO t VALUES (1)")?
tx.commit()?
report(tx.commit())?
report(tx.rollback())?
mut undone = db.begin(Begin.Immediate)?
db.execute("INSERT INTO t VALUES (2)")?
undone.rollback()?
dropped = db.begin(Begin.Exclusive)?
db.execute("INSERT INTO t VALUES (3)")?
drop(dropped)
print(count(&mut db, "SELECT count(*) FROM t")?)?
mut outside = db.begin(Begin.Deferred)?
db.execute("COMMIT")?
report(outside.commit())?
mut again = db.begin(Begin.Deferred)?
again.commit()?
"#,
        "TransactionActive\nTransactionFinished\nTransactionFinished\n1\nTransactionFinished",
    );
}

#[test]
fn files_modes_and_paths() {
    let (_dir, path) = database("app.db");
    let (_missing_dir, missing) = database("missing.db");
    native(
        &format!(
            r#"
mut db = std.db.sqlite.connect({path}, Mode.Create, 4096)?
db.execute("CREATE TABLE t(x); INSERT INTO t VALUES (1)")?
db.close()?
report(db.execute("SELECT 1"))?
mut reader = std.db.sqlite.connect({path}, Mode.ReadOnly, 4096)?
print(count(&mut reader, "SELECT x FROM t")?)?
report(reader.execute("INSERT INTO t VALUES (2)"))?
report(std.db.sqlite.connect({missing}, Mode.ReadWrite, 4096))?
report(std.db.sqlite.connect("", Mode.Create, 4096))?
report(std.db.sqlite.connect(":memory:", Mode.Create, 4096))?
report(std.db.sqlite.connect("a\0b", Mode.Create, 4096))?
report(std.db.sqlite.memory(1023))?
report(std.db.sqlite.memory(1000000001))?
"#
        ),
        r#"
Closed
1
Sqlite 8 8 attempt to write a readonly database
Sqlite 14 14 unable to open database file
InvalidPath
InvalidPath
InvalidPath
OutOfRange
OutOfRange
"#,
    );
}

#[test]
fn busy_contention_fails_fast_and_waits_when_asked() {
    let (_dir, path) = database("shared.db");
    native(
        &format!(
            r#"
mut first = std.db.sqlite.connect({path}, Mode.Create, 4096)?
first.execute("CREATE TABLE t(x)")?
mut second = std.db.sqlite.connect({path}, Mode.ReadWrite, 4096)?
mut writing = first.begin(Begin.Immediate)?
first.execute("INSERT INTO t VALUES (1)")?
report(second.begin(Begin.Immediate))?
second.set_busy_timeout(&std.time.milliseconds(20u32))?
report(second.execute("INSERT INTO t VALUES (2)"))?
report(second.set_busy_timeout(&std.time.nanoseconds(u64.MAX)))?
writing.commit()?
mut later = second.begin(Begin.Immediate)?
second.execute("INSERT INTO t VALUES (2)")?
later.commit()?
print(count(&mut first, "SELECT count(*) FROM t")?)?
"#
        ),
        "Sqlite 5 5 database is locked\nSqlite 5 5 database is locked\nOutOfRange\n2",
    );
}

#[test]
fn closing_waits_for_statements_and_transactions() {
    native(
        r#"
mut db = std.db.sqlite.memory(4096)?
query = db.prepare("SELECT 1")?
report(db.close())?
drop(query)
tx = db.begin(Begin.Deferred)?
report(db.close())?
drop(tx)
db.close()?
db.close()?
report(db.prepare("SELECT 1"))?
report(db.begin(Begin.Deferred))?
report(db.set_busy_timeout(&std.time.milliseconds(1u32)))?
print(db.changes())?
"#,
        "InUse\nInUse\nClosed\nClosed\nClosed\n0",
    );
}

#[test]
fn statements_keep_their_connection_alive() {
    let source = format!(
        r#"{HEADER}
def prepared() -> Result[Statement, DbError]:
    mut db = std.db.sqlite.memory(4096)?
    db.prepare("SELECT 7")

def main() -> Result[(), AllocError | IoError | std.db.sqlite.DbError]:
    mut query = prepared()?
    query.step()?
    print(query.integer(0)?)?
    Ok(())
"#
    );
    assert_eq!(output(&source), "7");
}

#[test]
fn values_beyond_the_limit_are_rejected() {
    let (_dir, path) = database("big.db");
    native(
        &format!(
            r#"
mut wide = std.db.sqlite.connect({path}, Mode.Create, 100000)?
wide.execute("CREATE TABLE t(x)")?
wide.execute("INSERT INTO t VALUES (zeroblob(2000))")?
mut narrow = std.db.sqlite.connect({path}, Mode.ReadWrite, 1024)?
mut small = narrow.prepare("INSERT INTO t VALUES (?)")?
mut data = std.bytes.with_capacity(1025)?
data.resize(1025, 0u8)?
report(small.bind_blob(1, &data))?
data.resize(1000, 0u8)?
small.bind_blob(1, &data)?
small.run()?
report(narrow.execute("INSERT INTO t VALUES (zeroblob(1025))"))?
mut read = narrow.prepare("SELECT length(x) FROM t ORDER BY rowid")?
report(read.step())?
report(std.db.sqlite.memory(1023))?
"#
        ),
        "TooLarge\nTooLarge\nTooLarge\nOutOfRange",
    );
}

#[test]
fn invalid_stored_text_is_reported() {
    native(
        r#"
mut db = std.db.sqlite.memory(4096)?
mut query = db.prepare("SELECT CAST(x'ff' AS TEXT)")?
query.step()?
report(query.text(0))?
"#,
        "InvalidUtf8",
    );
}

// Issue #633: the SQLite primitives are std-only intrinsics.
#[test]
fn handles_cannot_be_forged() {
    let error = support::check_file_error(&program(
        "fake = __bytes_new(0)?\n\
         print(__sqlite_step(fake))?\n",
    ));
    assert!(
        error.contains("`__sqlite_step` is reserved for the standard library"),
        "{error}"
    );
}

#[test]
fn connections_work_in_worker_threads() {
    let (_dir, path) = database("worker.db");
    let source = format!(
        r#"{HEADER}
def work(path: str) -> Result[(), AllocError | IoError | std.db.sqlite.DbError]:
    mut db = std.db.sqlite.connect(&path, Mode.ReadWrite, 4096)?
    mut tx = db.begin(Begin.Immediate)?
    db.execute("INSERT INTO t VALUES ('from a thread')")?
    tx.commit()?
    report(db.execute("SELECT * FROM missing"))?
    Ok(())

def main() -> Result[(), AllocError | IoError | std.db.sqlite.DbError | SpawnError[()]]:
    mut db = std.db.sqlite.connect({path}, Mode.Create, 4096)?
    db.execute("CREATE TABLE t(x TEXT)")?
    with spawn(work, {path}).drop_job()?:
        pass
    mut query = db.prepare("SELECT x FROM t")?
    query.step()?
    print(query.text(0)?)?
    Ok(())
"#
    );
    assert_eq!(
        output(&source),
        "Sqlite 1 1 no such table: missing\nfrom a thread"
    );
}

#[test]
fn the_vendored_sources_are_the_documented_release() {
    let root = env!("CARGO_MANIFEST_DIR");
    let header = std::fs::read_to_string(format!(
        "{root}/plenty-runtime/native/sqlite-3.54.0/sqlite3.h"
    ))
    .unwrap();
    assert!(header.contains("#define SQLITE_VERSION        \"3.54.0\""));
    let reference =
        std::fs::read_to_string(format!("{root}/book/src/design/stdlib/sqlite.md")).unwrap();
    assert!(reference.contains("3.54.0"));
    native(
        r#"
mut db = std.db.sqlite.memory(4096)?
mut query = db.prepare("SELECT sqlite_version()")?
query.step()?
print(query.text(0)?)?
"#,
        "3.54.0",
    );
}

#[test]
fn native_extensions_load_explicitly_and_sql_loading_stays_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("extension.c");
    let library = dir.path().join("fixture.so");
    // No system SQLite headers/library: SQLite supplies its API table to
    // the extension. This fixture checks the handshake and failure path.
    std::fs::write(
        &source,
        r#"
int sqlite3_extension_init(void *db, char **error, const void *api) {
    return db && error && api ? 0 : 1;
}
int plenty_alternate_init(void *db, char **error, const void *api) {
    return db && error && api ? 0 : 1;
}
int plenty_failed_init(void *db, char **error, const void *api) {
    return 1;
}
"#,
    )
    .unwrap();
    let compiled = std::process::Command::new("cc")
        .args(["-shared", "-fPIC"])
        .arg(&source)
        .arg("-o")
        .arg(&library)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let path = format!("{:?}", library.to_str().unwrap());
    let body = format!(
        r#"
mut db = std.db.sqlite.memory(65536)?
report(db.execute("SELECT load_extension('missing')"))?
db.load_extension({path})?
db.load_extension({path}, entrypoint="plenty_alternate_init")?
print("loaded")?
report(db.execute("SELECT load_extension('missing')"))?
match db.load_extension({path}, "plenty_failed_init"):
    case Err(DbError.Sqlite(error)):
        print(error.primary(), "initialization" in error.message)?
    case _:
        print("unexpected")?
match db.load_extension({path}, "missing_init"):
    case Err(DbError.Sqlite(error)):
        print(error.primary(), "missing_init" in error.message)?
    case _:
        print("unexpected")?
report(db.execute("SELECT load_extension('missing')"))?
db.load_extension({path})?
print(count(&mut db, "SELECT 42")?)?
db.close()?
report(db.load_extension({path}))?
"#
    );
    native(
        &body,
        "Sqlite 1 1 not authorized\nloaded\nSqlite 1 1 not authorized\n1 True\n1 True\nSqlite 1 1 not authorized\n42\nClosed",
    );
}

#[test]
fn extension_paths_and_entrypoints_are_checked() {
    native(
        r#"
mut db = std.db.sqlite.memory(65536)?
report(db.load_extension(""))?
report(db.load_extension("bad\0path"))?
report(db.load_extension("missing", "bad\0entry"))?
match db.load_extension("/definitely-missing-plenty-extension.so"):
    case Err(DbError.Sqlite(error)):
        print(error.primary(), "definitely-missing-plenty-extension" in error.message)?
    case _:
        print("unexpected")?
"#,
        "InvalidPath\nInvalidPath\nInvalidExtensionEntry\n1 True",
    );
}

#[test]
fn fts5_supports_search_and_document_deletion() {
    native(
        r#"
mut db = std.db.sqlite.memory(65536)?
db.execute("CREATE VIRTUAL TABLE docs USING fts5(body); INSERT INTO docs(rowid, body) VALUES (1, 'owned resources'), (2, 'fallible allocation')")?
print(count(&mut db, "SELECT count(*) FROM docs WHERE docs MATCH 'resources'")?)?
db.execute("UPDATE docs SET body = 'borrowed values' WHERE rowid = 1")?
print(count(&mut db, "SELECT count(*) FROM docs WHERE docs MATCH 'resources'")?)?
db.execute("DELETE FROM docs WHERE rowid = 2")?
print(count(&mut db, "SELECT count(*) FROM docs WHERE docs MATCH 'allocation'")?)?
"#,
        "1\n0\n0",
    );
}

#[test]
#[ignore = "requires sqlite-vec 0.1.9 shared library in PLENTY_SQLITE_VEC"]
fn sqlite_vec_search_trial() {
    let extension = std::env::var("PLENTY_SQLITE_VEC").expect("PLENTY_SQLITE_VEC");
    let (dir, executable) = build(include_str!("../examples/semantic_search.plenty"));
    let database = dir.path().join("search.db");
    let chunks = dir.path().join("chunks.json");
    let vector = dir.path().join("query.json");
    std::fs::write(&vector, "[1.0, 0.0]").unwrap();
    let invoke = |args: &[&str]| {
        std::process::Command::new(&executable)
            .args([
                extension.as_str(),
                database.to_str().unwrap(),
                "fixture-model-v1",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    let success = |args: &[&str]| {
        let out = invoke(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    assert!(success(&["init", "2"]).contains("initialized"));
    std::fs::write(&chunks, r#"[{"text":"resource cleanup", "embedding":[1,0]}, {"text":"owned handles", "embedding":[0.9,0.1]}]"#).unwrap();
    let input = chunks.to_str().unwrap();
    assert!(success(&["put", "doc:a", "Ownership", input]).contains("updated"));
    assert!(success(&["put", "doc:a", "Ownership", input]).contains("unchanged"));
    assert!(success(&["status"]).contains("documents 1 chunks 2"));
    let query = vector.to_str().unwrap();
    assert!(success(&["query", query, "cleanup"]).contains("resource cleanup"));
    assert!(success(&["query", query, ""]).contains("doc:a"));
    std::fs::write(
        &chunks,
        r#"[{"text":"bad dimension", "embedding":[1,0,0]}]"#,
    )
    .unwrap();
    assert!(
        !invoke(&["put", "doc:a", "Ownership", input])
            .status
            .success()
    );
    assert!(success(&["show", "doc:a"]).contains("resource cleanup"));
    assert!(!invoke(&["init", "3"]).status.success());
    std::fs::write(
        &chunks,
        r#"[{"text":"borrowed values", "embedding":[0,1]}]"#,
    )
    .unwrap();
    success(&["put", "doc:a", "Borrowing", input]);
    assert!(success(&["status"]).contains("documents 1 chunks 1"));
    let results = success(&["query", query, "cleanup"]);
    assert!(!results.contains("resource cleanup"));
    assert!(results.contains("borrowed values"));
    success(&["delete", "doc:a"]);
    assert!(success(&["status"]).contains("documents 0 chunks 0"));
    assert!(success(&["query", query, "values"]).trim().is_empty());

    // The inference process sees text only. Verify Unicode chunking, unchanged
    // input bypassing inference, and failure preserving the previous document.
    let helper = dir.path().join("inference.py");
    std::fs::write(&helper, "import json, sys\ntexts = json.load(sys.stdin)\nassert all(len(t) <= 400 for t in texts)\njson.dump([[1.0, 0.0] for t in texts], sys.stdout)\n").unwrap();
    let source = dir.path().join("document.md");
    std::fs::write(&source, "é".repeat(450)).unwrap();
    let index = [
        "index",
        "doc:b",
        "Unicode",
        source.to_str().unwrap(),
        "python3",
        helper.to_str().unwrap(),
        "unused-cache",
    ];
    assert!(success(&index).contains("updated"));
    assert!(success(&["status"]).contains("documents 1 chunks 2"));
    assert!(
        success(&[
            "find",
            "related concepts",
            "python3",
            helper.to_str().unwrap(),
            "unused-cache"
        ])
        .contains("doc:b")
    );
    std::fs::write(&helper, "import sys\nsys.exit('inference unavailable')\n").unwrap();
    assert!(success(&index).contains("unchanged"));
    std::fs::write(&source, "changed text").unwrap();
    let failure = invoke(&index);
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("inference unavailable"));
    assert!(success(&["status"]).contains("documents 1 chunks 2"));
    success(&["delete", "doc:b"]);
    assert!(success(&["status"]).contains("documents 0 chunks 0"));
}

#[cfg(feature = "runtime-checks")]
#[test]
fn allocation_failure_is_reported_without_leaks() {
    // Each of the runtime's own allocations (the path copy, the connection,
    // statement and transaction owners, a copied-out text) fails in turn.
    // The exit-time balance check verifies nothing leaks.
    for after in 0..6 {
        let body = format!(
            r#"
print("__test_fail_allocations_after_{after}__")?
result = attempt()
print("__test_restore_allocations__")?
report(result)?
"#
        );
        let source = program(&body).replace(
            "def main()",
            r#"def attempt() -> Result[str, DbError]:
    mut db = std.db.sqlite.memory(4096)?
    mut query = db.prepare("SELECT 'a longer text value'")?
    mut tx = db.begin(Begin.Deferred)?
    query.step()?
    text = query.text(0)?
    tx.commit()?
    Ok(text)

def main()"#,
        );
        let out = output(&source);
        assert!(
            out == "ok" || out == "Allocation(AllocError.OutOfMemory)",
            "after {after}: {out}"
        );
        if after < 4 {
            assert_eq!(out, "Allocation(AllocError.OutOfMemory)", "after {after}");
        }
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn stepping_and_reading_numbers_does_not_allocate_in_the_runtime() {
    native(
        r#"
mut db = std.db.sqlite.memory(4096)?
db.execute("CREATE TABLE t(x INTEGER, y REAL)")?
mut insert = db.prepare("INSERT INTO t VALUES (?1, ?2)")?
mut query = db.prepare("SELECT x, y FROM t")?
mut total = 0
print("__test_begin_no_allocations__")?
for i in range(0, 100):
    insert.bind_integer(1, i)?
    insert.bind_real(2, 0.5)?
    insert.run()?
while query.step()?:
    total += query.integer(0)?
print("__test_end_no_allocations__")?
print(total)?
"#,
        "4950",
    );
}

#[test]
fn busy_duration_rounding_checks_the_native_millisecond_limit() {
    native(
        r#"
mut db = std.db.sqlite.memory(4096)?
report(db.set_busy_timeout(&std.time.nanoseconds(1u64)))?
report(db.set_busy_timeout(&std.time.nanoseconds(2147483647000000u64)))?
report(db.set_busy_timeout(&std.time.nanoseconds(2147483647000001u64)))?
report(db.set_busy_timeout(&std.time.milliseconds(0u32)))?
"#,
        "ok\nok\nOutOfRange\nok",
    );
}

#[test]
fn sqlite_primary_preserves_modulo_and_native_errors_in_both_modes() {
    let source = program(
        r#"
for code in [i64.MIN, -257, -256, -1, 0, 7, 256, 275, i64.MAX]?:
    cause = std.db.sqlite.SqliteError(code, "")
    print(cause.primary())?
mut db = std.db.sqlite.memory(4096)?
report(db.execute("SELECT * FROM missing"))?
report(db.prepare(""))?
report(db.prepare("SELECT 1; SELECT 2"))?
db.close()?
report(db.execute("SELECT 1"))?
"#,
    );
    for optimize in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.plenty");
        let executable = dir.path().join("program");
        std::fs::write(&path, &source).unwrap();
        plenty::compile_file_to_executable_with_options(
            &path,
            &executable,
            None,
            &plenty::CompileOptions {
                optimize,
                test_hooks: true,
                ..Default::default()
            },
        )
        .unwrap();
        let output = std::process::Command::new(executable).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        let text = String::from_utf8(output.stdout).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(
            &lines[..9],
            ["0", "255", "0", "255", "0", "7", "0", "19", "255"]
        );
        assert!(lines[9].starts_with("Sqlite 1 1 "), "{text}");
        assert_eq!(
            &lines[10..],
            [
                "std.db.sqlite.DbError.EmptySql",
                "std.db.sqlite.DbError.TrailingSql",
                "std.db.sqlite.DbError.Closed"
            ]
        );
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn sqlite_native_sentinel_decoding_is_allocation_free_in_both_modes() {
    // Extract the actual Plenty classification, without invoking native state.
    // Only its fallback message source is stubbed; real engine tests cover it.
    let module = include_str!("../stdlib/std/db/sqlite.plenty");
    let declarations = module
        .split_once("@copy\npub enum Mode:")
        .unwrap()
        .1
        .split_once("# Primary result codes")
        .unwrap()
        .0;
    let failure = module
        .split_once("def failure(")
        .unwrap()
        .1
        .split_once("def status(")
        .unwrap()
        .0;
    let source = format!(
        r#"@copy
pub enum Mode:{declarations}
def message() -> str:
    return "native message"

def failure({failure}
def expected(code: i64) -> bool:
    match failure(code):
        case DbError.TrailingSql:
            code == -1
        case DbError.EmptySql:
            code == -2
        case DbError.TransactionActive:
            code == -3
        case DbError.InvalidUtf8:
            code == -4
        case DbError.InUse:
            code == -5
        case DbError.Closed:
            code == -6
        case DbError.TransactionFinished:
            code == -7
        case DbError.InvalidPath:
            code == -8
        case DbError.InvalidExtensionEntry:
            code == -9
        case DbError.Allocation(AllocError.CapacityOverflow):
            code == -10
        case DbError.Allocation(AllocError.OutOfMemory):
            code == 7
        case DbError.TooLarge:
            code == 18
        case DbError.OutOfRange:
            code == 25
        case _:
            False

def main() -> Result[(), IoError | AllocError]:
    for code in [-1, -2, -3, -4, -5, -6, -7, -8, -9, -10, 7, 18, 25]?:
        print("__test_begin_no_allocations__")?
        correct = expected(code)
        print("__test_end_no_allocations__")?
        print(correct)?
    Ok(())
"#
    );
    for optimize in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.plenty");
        let executable = dir.path().join("program");
        std::fs::write(&path, &source).unwrap();
        plenty::compile_file_to_executable_with_options(
            &path,
            &executable,
            None,
            &plenty::CompileOptions {
                optimize,
                test_hooks: true,
                ..Default::default()
            },
        )
        .unwrap();
        let output = std::process::Command::new(executable).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "__test_begin_no_allocations__\n__test_end_no_allocations__\nTrue\n".repeat(13)
        );
    }
}
