//! Issue #843: a loop that cannot resize or replace a `Bytes` buffer reads its
//! length and first-byte address once, so `get` and `set` in the loop need no
//! length call, owner reload, signed test or native call. An index the loop
//! cannot prove in range still traps through the method itself.
use std::path::Path;
use std::process::Command;

mod support;

const KERNEL: &str = r#"
import std.bytes

def transform(data: &mut std.bytes.Bytes) -> ():
    for i in range(data.len()):
        data.set(i, data.get(i) ^ 32u8)

def main() -> Result[(), AllocError | IoError]:
    mut data = std.bytes.from_text("ACGT")?
    transform(&mut data)
    print(data)?
    Ok(())
"#;

fn plenty(dir: &Path, args: &[&str]) -> String {
    let output = Command::new(support::plenty_bin())
        .current_dir(dir)
        .env("PLENTY_CACHE", "off")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The `--dump` file `kind` of `source`, compiled with `flags`.
fn dump(source: &str, flags: &[&str], kind: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("main.plenty"), source).unwrap();
    let mut args = flags.to_vec();
    args.extend(["--dump", kind, "main.plenty", "-o", "out"]);
    plenty(dir.path(), &args);
    std::fs::read_to_string(dir.path().join(format!("out/{kind}.txt"))).unwrap()
}

#[test]
fn range_loop_reads_bytes_directly() {
    assert_eq!(support::run_file_stdout(KERNEL), "b\"acgt\"");
    let asm = dump(KERNEL, &["--release"], "asm");
    let body = support::asm_body(&asm, "transform");
    let calls = |symbol: &str| {
        body.lines()
            .filter(|line| support::native_call(line) && line.contains(symbol))
            .count()
    };
    // One length and one address read before the loop; no access calls.
    assert_eq!(calls("plenty_bytes_len"), 1, "{body}");
    assert_eq!(calls("plenty_byte_view_rows_mut"), 1, "{body}");
    assert_eq!(calls("plenty_byte_view_rows"), 1, "{body}");
    for symbol in ["plenty_bytes_get", "plenty_bytes_set", "plenty_trap"] {
        assert_eq!(calls(symbol), 0, "{symbol}:\n{body}");
    }
    // The hoisted `len()` names its call site in its own trap records
    // (issue #842), so the function sets no caller context.
    assert_eq!(calls("plenty_caller_enter"), 0, "{body}");
}

const ACCESS_MODES: &str = r#"
import std.alloc as alloc
from std.bytes import Bytes, from_text

def shared_slice(data: &Bytes) -> u8:
    view = &data[1:]
    view[0]

def exclusive_slice(data: &mut Bytes) -> (u8, u8):
    view = &mut data[:1]
    tail = &data[1:]
    view[0] = 120u8
    (view[0], tail[0])

def literal_slice(data: bytes) -> u8:
    view = &data[1:]
    view[0]

def shared_rows(data: &mut Bytes) -> u8:
    mut total = 0u8
    for i in range(data.len()):
        total = total ^ data.get(i)
    total

def mixed_rows(data: &mut Bytes) -> ():
    for i in range(data.len()):
        old = data.get(i)
        data.set(i, old ^ 32u8)

def branch_rows(data: &mut Bytes, read: bool) -> u8:
    earlier = &data
    for i in range(1):
        if read:
            return earlier.get(i)
        data.set(i, 122u8)
        return 0u8
    0u8

def exercise(buffer: Bytes) -> Result[(), AllocError | IoError]:
    mut data = buffer
    print(shared_slice(&data), exclusive_slice(&mut data), literal_slice(b"xyz"))?
    print(shared_rows(&mut data))?
    mixed_rows(&mut data)
    print(branch_rows(&mut data, True), branch_rows(&mut data, False), data)?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    exercise(from_text("abc")?)?
    out = alloc.system()
    exercise(out.slice_bytes(b"cba", step=-1)?)
"#;

#[test]
fn byte_view_helpers_preserve_the_access_mode() {
    use crate::test_text_bytes_fast_paths::runtime_calls;

    for (function, expected) in [
        ("shared_slice", &["plenty_byte_view"][..]),
        (
            "exclusive_slice",
            &["plenty_byte_view", "plenty_byte_view_mut"],
        ),
        ("literal_slice", &["plenty_byte_view"]),
        ("shared_rows", &["plenty_byte_view_rows"]),
        ("mixed_rows", &["plenty_byte_view_rows_mut"]),
        // The get via the prior alias is cached, and the branch-local set
        // cannot acquire a writable pointer at loop entry.
        ("branch_rows", &["plenty_byte_view_rows"]),
    ] {
        let mut calls = runtime_calls(ACCESS_MODES, function);
        calls.retain(|symbol| symbol.starts_with("plenty_byte_view"));
        calls.sort();
        assert_eq!(calls, expected, "{function}");
    }
    assert_eq!(
        support::run_file_stdout(ACCESS_MODES),
        ["98 (120, 98) 121\n121\n88 0 b\"zBC\""; 2].join("\n")
    );
}

const RESIZING: &str = r#"
import std.bytes

class Holder:
    data: std.bytes.Bytes

def grow(data: &mut std.bytes.Bytes) -> Result[(), AllocError]:
    data.push(1u8)?
    Ok(())

def pushes(data: &mut std.bytes.Bytes) -> Result[u8, AllocError]:
    mut total = 0u8
    for i in range(4):
        total = total ^ data.get(i)
        data.push(7u8)?
        data.set(i, 9u8)
    Ok(total)

def calls(data: &mut std.bytes.Bytes) -> Result[u8, AllocError]:
    mut total = 0u8
    for i in range(4):
        grow(data)?
        total = total ^ data.get(i)
    Ok(total)

def field(holder: &mut Holder) -> ():
    for i in range(holder.data.len()):
        holder.data.set(i, holder.data.get(i) ^ 1u8)

def owned() -> Result[u8, AllocError]:
    mut data = std.bytes.from_text("abcd")?
    mut total = 0u8
    for i in range(data.len()):
        data.set(i, data.get(i) ^ 32u8)
    for i in range(data.len()):
        total = total ^ data.get(i)
    Ok(total)

def shared(data: &std.bytes.Bytes) -> u8:
    mut total = 0u8
    for i in range(data.len()):
        total = total ^ data.get(i)
    total

def nested(data: &mut std.bytes.Bytes) -> Result[i64, AllocError]:
    mut total = 0
    for j in range(2):
        for i in range(data.len()):
            data.set(i, data.get(i) ^ 2u8)
        data.push(48u8)?
        total = total ^ data.len()
    Ok(total)

def main() -> Result[(), AllocError | IoError]:
    mut data = std.bytes.from_text("ABCD")?
    print(pushes(&mut data)?)?
    print(data)?
    print(calls(&mut data)?)?
    print(data.len())?
    mut holder = Holder(data=std.bytes.from_text("abc")?)
    field(&mut holder)
    print(holder.data)?
    print(owned()?)?
    print(shared(&holder.data))?
    mut more = std.bytes.from_text("xy")?
    print(nested(&mut more)?)?
    print(more)?
    Ok(())
"#;

// A loop that may resize the buffer, directly or through a call, keeps the
// method calls; the other receivers read the buffer once per loop.
#[test]
fn only_loops_that_cannot_resize_cache_bytes() {
    let expected =
        "4\nb\"\\t\\t\\t\\t\\x07\\x07\\x07\\x07\"\n0\n12\nb\"`cb\"\n4\n97\n7\nb\"xy20\"\n";
    for flags in [&["--fast-compile"][..], &["--release"]] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("main.plenty"), RESIZING).unwrap();
        let mut args = flags.to_vec();
        args.push("main.plenty");
        assert_eq!(plenty(dir.path(), &args), expected, "{flags:?}");
    }
    let ops = dump(RESIZING, &["--release"], "ops");
    let cached = |name: &str| support::asm_body(&ops, name).contains("BytesGetView");
    for name in ["field", "owned", "shared", "nested"] {
        assert!(cached(name), "{name}:\n{}", support::asm_body(&ops, name));
    }
    for name in ["pushes", "calls"] {
        assert!(!cached(name), "{name}:\n{}", support::asm_body(&ops, name));
    }
    // Issue #844: the inlined methods read the one-word owner through
    // `&mut Bytes`; a two-word load would keep a dead high-word load.
    let clif = dump(RESIZING, &["--release"], "clif-opt");
    for name in ["pushes", "calls"] {
        let body = support::asm_body(&clif, name);
        assert!(!body.contains("load.i128"), "{name}:\n{body}");
    }
}

const REPLACING: &str = r#"
import std.bytes
from std.bytes import Bytes

class Holder:
    data: Bytes

    def grow(self: &mut Holder) -> Result[(), AllocError]:
        self.data.push(1u8)?
        Ok(())

    def method(self: &mut Holder) -> Result[u8, AllocError]:
        mut total = 0u8
        for i in range(self.data.len()):
            total = total ^ self.data.get(i)
            if i == 0:
                self.grow()?
        Ok(total)

def assigned(holder: &mut Holder) -> Result[u8, AllocError]:
    mut total = 0u8
    for i in range(holder.data.len()):
        total = total ^ holder.data.get(i)
        holder.data = std.bytes.from_text("zzzzz")?
    Ok(total)

def replaced(holder: &mut Holder) -> Result[u8, AllocError]:
    mut total = 0u8
    for i in range(holder.data.len()):
        total = total ^ holder.data.get(i)
        old = replace(holder.data, std.bytes.from_text("qqqqq")?)
        drop(old)
    Ok(total)

def truncated(data: &mut Bytes) -> u8:
    mut total = 0u8
    for i in range(data.len()):
        total = total ^ data.get(i)
        data.truncate(data.len())
    total

def inner_clears(data: &mut Bytes) -> u8:
    mut total = 0u8
    for j in range(data.len()):
        total = total ^ data.get(j)
        for k in range(1):
            if total == 0u8:
                data.clear()
    total

def main() -> Result[(), AllocError | IoError]:
    mut holder = Holder(data=std.bytes.from_text("abcd")?)
    print(holder.method()?)?
    print(holder.data.len())?
    print(assigned(&mut holder)?)?
    print(replaced(&mut holder)?)?
    mut data = std.bytes.from_text("abc")?
    print(truncated(&mut data))?
    print(inner_clears(&mut data))?
    print(data.len())?
    Ok(())
"#;

// Every way the loop can resize or replace the buffer keeps the method
// calls: an owner method, assignment, `replace`, `truncate`, and an inner
// loop that clears the buffer the outer loop reads.
#[test]
fn loops_that_resize_or_replace_keep_method_calls() {
    let expected = "4\n5\n97\n122\n96\n96\n3\n";
    for flags in [&["--fast-compile"][..], &["--release"]] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("main.plenty"), REPLACING).unwrap();
        let mut args = flags.to_vec();
        args.push("main.plenty");
        assert_eq!(plenty(dir.path(), &args), expected, "{flags:?}");
    }
    let ops = dump(REPLACING, &["--release"], "ops");
    for name in [
        "Holder.method",
        "assigned",
        "replaced",
        "truncated",
        "inner_clears",
    ] {
        let body = support::asm_body(&ops, name);
        assert!(!body.is_empty(), "{name} missing from ops dump");
        assert!(!body.contains("BytesGetView"), "{name}:\n{body}");
    }
}

const TRAPS: &str = r#"
import std.bytes

def read(data: &std.bytes.Bytes, start: i64, stop: i64) -> u8:
    mut total = 0u8
    for i in range(start, stop):
        total = total ^ data.get(i)
    total

def write(data: &mut std.bytes.Bytes, start: i64, stop: i64) -> ():
    for i in range(start, stop):
        data.set(i, 1u8)

def main() -> Result[(), AllocError | IoError]:
    mut data = std.bytes.from_text("ABCD")?
    match args()?[1]:
        case "0":
            print(read(&data, -1, 4))?
        case "1":
            print(read(&data, 0, 5))?
        case "2":
            print(read(&data, 9223372036854775805, 9223372036854775807))?
        case "3":
            write(&mut data, -2, 4)
        case "4":
            write(&mut data, 0, 5)
        case "5":
            write(&mut data, 9223372036854775806, 9223372036854775807)
        case _:
            print(read(&data, 0, 4))?
    Ok(())
"#;

// The cached access traps through the method: its message, std file and the
// caller's position are those of an uncached call. The position inside std is
// not compared, since it moves whenever std source changes.
#[test]
fn unproven_cached_indexes_trap_at_the_call() {
    let get = "Bytes.get: index is outside 0..len()\n\
               note: called from main.plenty:7:25\n";
    let set = "Bytes.set: index is outside 0..len()\n\
               note: called from main.plenty:12:9\n";
    let ops = dump(TRAPS, &["--release"], "ops");
    assert!(support::asm_body(&ops, "read").contains("BytesGetView"));
    assert!(support::asm_body(&ops, "write").contains("BytesSetView"));
    for flags in [&["--fast-compile"][..], &["--release"]] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("main.plenty"), TRAPS).unwrap();
        let mut args = flags.to_vec();
        args.extend(["--compile", "main.plenty", "-o", "program"]);
        plenty(dir.path(), &args);
        let program = dir.path().join("program");
        for (case, expected) in [get, get, get, set, set, set].iter().enumerate() {
            let output = Command::new(&program)
                .arg(case.to_string())
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1), "{flags:?} case {case}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.starts_with("error: std/bytes.plenty:") && stderr.ends_with(*expected),
                "{flags:?} case {case}: {stderr}"
            );
        }
        let output = Command::new(&program).arg("6").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), "4\n");
    }
}

// Issue #939: the failing arm is one block that calls the method and has no
// successor, which the register allocator keeps from constraining the loop.
// Lowering the method's body there instead spread it over blocks that stay
// in the loop: a second length call and the runtime's store.
#[test]
fn failing_cached_index_calls_the_method_out_of_line() {
    let asm = dump(TRAPS, &["--release"], "asm");
    for (function, method, runtime) in [
        ("read", "Bytes.get", "plenty_bytes_get"),
        ("write", "Bytes.set", "plenty_bytes_set"),
    ] {
        let body = support::asm_body(&asm, function);
        let calls = |symbol: &str| {
            body.lines()
                .filter(|line| support::native_call(line) && line.contains(symbol))
                .count()
        };
        assert_eq!(calls(method), 1, "{function}:\n{body}");
        assert_eq!(calls("plenty_bytes_len"), 1, "{function}:\n{body}");
        assert_eq!(calls(runtime), 0, "{function}:\n{body}");
        assert_eq!(calls("plenty_trap"), 0, "{function}:\n{body}");
        // The call's arguments wait in a stack slot across the context call.
        // Kept in registers they would be live across it, and the allocator
        // then moves the cached row address on every pass and closes the
        // loop with a jump.
        let hot = body.split_once(" ret").unwrap().0;
        assert!(!hot.contains(" jmp "), "{function}:\n{body}");
    }
}

#[cfg(target_arch = "x86_64")]
const FILL: &str = r#"
import std.bytes

const TEXT: bytes = b"GGCCGGGCGCGGTGGCTCACGCCTGTAATCCCAGCACTTTGG"

def fill(block: &mut std.bytes.Bytes, count: i64, start: i64) -> Result[i64, OverflowError[i64]]:
    mut position = start
    for i in range(count):
        block.set(i, TEXT[position])
        position += 1
        if position == len(TEXT):
            position = 0
    Ok(position)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    mut block = std.bytes.with_capacity(64)?
    block.resize(64, 0u8)?
    print(fill(&mut block, 64, 5)?, block.get(63))?
    Ok(())
"#;

// Issue #939: the count, the position and the cached length are live across
// the row-address call before the loop, so the allocator splits them there.
// Each piece used in the loop is moved into the register its value has
// around the loop (regalloc2 fork, `docs/spill-bundle-registers.md`). Left
// in registers of their own, the pieces were copied in before the use and
// back on the back edge on every pass.
#[cfg(target_arch = "x86_64")]
#[test]
fn values_split_before_a_loop_keep_one_register_in_it() {
    assert_eq!(support::run_file_stdout(FILL).trim(), "27 65");
    let asm = dump(FILL, &["--release"], "asm");
    let body = support::asm_body(&asm, "fill");
    let hot = body.split_once(" ret").unwrap().0;
    let address = |line: &str| {
        let (address, _) = line.trim_start().split_once(':')?;
        usize::from_str_radix(address, 16).ok()
    };
    let target = |line: &str| {
        let mut fields = line.split_whitespace().skip(1);
        let jump = fields.next().is_some_and(|field| field.starts_with('j'));
        let target = fields.next()?.strip_prefix("0x")?;
        jump.then(|| usize::from_str_radix(target, 16).ok())?
    };
    let (start, end) = hot
        .lines()
        .filter_map(|line| Some((target(line)?, address(line)?)))
        .rfind(|(target, from)| target < from)
        .unwrap_or_else(|| panic!("no loop:\n{body}"));
    let moves: Vec<&str> = hot
        .lines()
        .filter(|line| address(line).is_some_and(|at| (start..=end).contains(&at)))
        .filter(|line| {
            let mut fields = line.split_whitespace().skip(1);
            fields.next() == Some("mov")
                && fields
                    .next()
                    .is_some_and(|operands| operands.split(',').all(|op| op.starts_with('%')))
        })
        .collect();
    assert!(moves.is_empty(), "{moves:?}\n{body}");
}

// Issue #939: the block's length and the limits' address are live across the
// calls of the enclosing loop and sit in stack slots there. They are loaded
// on entry to the per-symbol loop, not on each pass of it (regalloc2 fork,
// `docs/loop-extension.md`).
#[cfg(target_arch = "x86_64")]
#[test]
fn values_spilled_around_a_loop_are_loaded_at_its_entry() {
    let source = include_str!("../benchmarks/game/fasta/plenty/fasta.plenty");
    let asm = dump(source, &["--release"], "asm");
    let body = support::asm_body(&asm, "random_fasta");
    let address = |line: &str| {
        let (address, _) = line.trim_start().split_once(':')?;
        usize::from_str_radix(address, 16).ok()
    };
    let target = |line: &str| {
        let mut fields = line.split_whitespace().skip(1);
        let jump = fields.next().is_some_and(|field| field.starts_with('j'));
        let target = fields.next()?.strip_prefix("0x")?;
        jump.then(|| usize::from_str_radix(target, 16).ok())?
    };
    let lines = |start: usize, end: usize| {
        body.lines()
            .filter(move |line| address(line).is_some_and(|at| (start..=end).contains(&at)))
    };
    // The per-symbol loop is the widest loop without a call: the block loop
    // around it calls `write_lines`.
    let (start, end) = body
        .lines()
        .filter_map(|line| Some((target(line)?, address(line)?)))
        .filter(|&(start, end)| start < end && !lines(start, end).any(support::native_call))
        .max_by_key(|(start, end)| end - start)
        .unwrap_or_else(|| panic!("no loop:\n{body}"));
    let inner = lines(start, end)
        .filter(|line| target(line).is_some_and(|to| to < address(line).unwrap()))
        .count();
    assert_eq!(
        inner, 2,
        "expected the symbol loop and its search loop:\n{body}"
    );
    let stack: Vec<&str> = lines(start, end)
        .filter(|line| line.contains("(%rsp)"))
        .collect();
    assert!(stack.is_empty(), "{stack:?}\n{body}");
}
