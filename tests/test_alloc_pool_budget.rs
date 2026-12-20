//! `std.alloc.budget` and `std.alloc.pool`: providers written in Plenty that
//! cap the bytes an allocator grants and serve fixed storage from a region
//! reserved at startup.
mod support;
use support::assert_visible_stdout as native;

/// A parent that reports each request and release, without sizes, which
/// depend on private metadata. When the provider is destroyed it reports
/// whether every byte it granted came back.
const COUNTER: &str = r#"import std.alloc as alloc

pub class Counter:
    root: alloc.Allocator
    name: str
    outstanding: i64
    pub def allocate(self: &mut Counter, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        print(self.name, "asked").unwrap()
        block = self.root.block(request)?
        unchecked:
            self.outstanding += block.len()
        Ok(block)
    pub def release(self: &mut Counter, storage: alloc.ByteBlock) -> ():
        print(self.name, "released").unwrap()
        unchecked:
            self.outstanding -= storage.len()
        drop(storage)
    def __del__(self) -> ():
        match print(self.name, "outstanding", self.outstanding):
            case _:
                pass

def counter(name: str) -> alloc.Allocator:
    root = alloc.system()
    alloc.allocator(&root, Counter(root.share(), name, 0)).unwrap()
"#;

#[test]
fn a_budget_refuses_without_asking_its_parent_and_restores_on_release() {
    native(
        &format!(
            r#"{COUNTER}
def main() -> Result[(), AllocError | IoError | alloc.LayoutError]:
    parent = counter("parent")
    # Registration makes two allocations through the parent.
    limited = alloc.budget(&parent, 4096)?
    print("registered")?
    first = limited.block(&alloc.layout(3000)?)?
    match limited.block(&alloc.layout(3000)?):
        case Ok(_):
            print("unexpected")?
        case Err(error):
            print("refused", error)?
    print(limited.block(&alloc.layout(100000)?).is_err())?
    drop(first)
    print("released")?
    again = limited.block(&alloc.layout(3000)?)?
    print(again.len())?
    Ok(())
"#
        ),
        "parent asked\nparent asked\nregistered\nparent asked\nrefused AllocError.OutOfMemory\nTrue\nparent released\nreleased\nparent asked\n3000\nparent released\nparent released\nparent released\nparent outstanding 0",
    );
}

#[test]
fn refused_growth_leaves_a_list_intact_and_usable() {
    native(
        r#"import std.alloc as alloc

def main() -> Result[(), AllocError | IoError]:
    root = alloc.system()
    limited = alloc.budget(&root, 1024)?
    mut values = limited.list_with_capacity[i64](4)?
    mut refused = 0
    for i in range(200):
        match values.append(i):
            case Ok(_):
                pass
            case Err(error):
                print("refused", error)?
                refused = i
                break
    mut last = 0
    unchecked:
        last = values[len(values) - 1] + 1
    print(refused > 4, values[0] == 0, last == refused, len(values) == refused)?
    # Removing elements releases nothing, but dropping the list does.
    values.clear()
    for i in range(10):
        values.append(i)?
    print(values)?
    drop(values)
    mut more = limited.list_with_capacity[i64](64)?
    more.append(1)?
    print(len(more), more.capacity() >= 64)?
    Ok(())
"#,
        "refused AllocError.OutOfMemory\nTrue True True True\n[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]\n1 True",
    );
}

#[test]
fn nested_budgets_enforce_the_tighter_limit() {
    native(
        &format!(
            r#"{COUNTER}
def main() -> Result[(), AllocError | IoError | alloc.LayoutError]:
    parent = counter("parent")
    server = alloc.budget(&parent, 100000)?
    request = alloc.budget(&server, 8000)?
    print("built")?
    # The inner limit is tighter: refused before the server or parent hears.
    print(request.block(&alloc.layout(20000)?).is_err())?
    a = request.block(&alloc.layout(1000)?)?
    print("a", a.len())?
    # Most of the server budget is held elsewhere, so it is now the tighter
    # limit even though the request budget has room.
    held = server.block(&alloc.layout(97000)?)?
    print(request.block(&alloc.layout(3000)?).is_err())?
    drop(held)
    c = request.block(&alloc.layout(1000)?)?
    print("c", c.len())?
    Ok(())
"#
        ),
        "parent asked\nparent asked\nparent asked\nparent asked\nbuilt\nTrue\nparent asked\na 1000\nparent asked\nTrue\nparent released\nparent asked\nc 1000\nparent released\nparent released\nparent released\nparent released\nparent released\nparent released\nparent outstanding 0",
    );
}

#[test]
fn a_shared_budget_bounds_several_collections_together() {
    native(
        r#"import std.alloc as alloc

def fill(out: &alloc.Allocator, name: str) -> Result[i64, AllocError]:
    mut rows = out.empty_list[i64]()?
    for i in range(100000):
        match rows.append(i):
            case Ok(_):
                pass
            case Err(_):
                return Ok(len(rows))
    Ok(len(rows))

def main() -> Result[(), AllocError | IoError]:
    root = alloc.system()
    shared = alloc.budget(&root, 4096)?
    other = shared.share()
    mut held = shared.list_with_capacity[i64](256)?
    held.append(1)?
    # The 2 KiB already held leaves less than 2 KiB for the second list.
    print(fill(&other, "second")? < 256)?
    drop(held)
    print(fill(&other, "third")? >= 256)?
    zero = alloc.budget(&root, 0)?
    print(zero.empty_list[i64]().is_err())?
    Ok(())
"#,
        "True\nTrue\nTrue",
    );
}

#[test]
fn a_negative_limit_is_rejected_where_it_is_known() {
    let error = support::check_file_error(
        "import std.alloc as alloc\n\ndef main() -> Result[(), AllocError]:\n    root = alloc.system()\n    b = alloc.budget(&root, -1)?\n    Ok(())\n",
    );
    assert!(error.contains("NonNegative"), "{error}");
}

#[test]
fn a_pool_reuses_released_blocks_and_fails_only_when_exhausted() {
    native(
        r#"import std.alloc as alloc

def main() -> Result[(), AllocError | IoError | alloc.LayoutError]:
    root = alloc.system()
    # Enough bookkeeping that the region, not the block count, runs out.
    pool = alloc.pool(&root, 65536, 2000)?
    request = alloc.layout(200)?
    mut blocks: list[alloc.ByteBlock] = []?
    while True:
        match pool.block(&request):
            case Ok(block):
                blocks.append(block)?
            case Err(error):
                print("exhausted", error)?
                break
    carved = len(blocks)
    print(carved > 100, carved < 65536 // 200 + 1)?
    # A released block is reused whole, zeroed.
    drop(blocks.pop())
    mut e = pool.block(&request)?
    print(e.len(), e.get(0), e.get(199))?
    e.set(0, 7u8)
    blocks.append(e)?
    # A smaller request may take a larger free block whole.
    drop(blocks.pop())
    f = pool.block(&alloc.layout(8)?)?
    print(f.len())?
    drop(f)
    blocks.clear()
    # Free blocks are never merged: the region is carved into small blocks,
    # so a larger request fails even though nothing is in use.
    print(pool.block(&alloc.layout(2000)?).is_err())?
    # Requests of the original size succeed again, as many as before.
    for _ in range(carved):
        blocks.append(pool.block(&request)?)?
    print(len(blocks) == carved, pool.block(&request).is_err())?
    Ok(())
"#,
        "exhausted AllocError.OutOfMemory\nTrue True\n200 0 0\n8\nTrue\nTrue True",
    );
}

#[test]
fn a_pool_runs_out_of_bookkeeping_slots_before_bytes() {
    native(
        r#"import std.alloc as alloc

def main() -> Result[(), AllocError | IoError | alloc.LayoutError]:
    root = alloc.system()
    pool = alloc.pool(&root, 65536, 2)?
    request = alloc.layout(8)?
    a = pool.block(&request)?
    b = pool.block(&request)?
    print(pool.block(&request).is_err())?
    drop(a)
    c = pool.block(&request)?
    none = alloc.pool(&root, 65536, 0)?
    print(none.block(&request).is_err())?
    empty = alloc.pool(&root, 0, 8)?
    print(empty.block(&alloc.layout(0)?).is_err())?
    Ok(())
"#,
        "True\nTrue\nTrue",
    );
}

#[test]
fn pool_blocks_meet_the_requested_alignment() {
    native(
        r#"import std.alloc as alloc

def main() -> Result[(), AllocError | IoError | alloc.LayoutError]:
    root = alloc.system()
    pool = alloc.pool(&root, 65536, 32)?
    mut blocks: list[alloc.ByteBlock] = []?
    for alignment in [16, 64, 8, 32, 64, 16]?:
        block = pool.block(&alloc.layout(24, alignment)?)?
        print(alignment, block.alignment() >= alignment)?
        blocks.append(block)?
    # The region is aligned to 64 bytes, so a stricter request is refused.
    print(pool.block(&alloc.layout(24, 128)?).is_err())?
    # Released blocks may lie on a 128-byte boundary by chance; the request
    # is still refused, so the answer does not depend on addresses.
    drop(blocks.pop())
    drop(blocks.pop())
    print(pool.block(&alloc.layout(24, 128)?).is_err())?
    # A released block is reused only when it is aligned enough.
    again = pool.block(&alloc.layout(24, 64)?)?
    print(again.alignment() >= 64)?
    Ok(())
"#,
        "16 True\n64 True\n8 True\n32 True\n64 True\n16 True\nTrue\nTrue\nTrue",
    );
}

#[test]
fn fixed_collections_take_their_storage_from_a_pool_or_budget() {
    native(
        r#"import std.alloc as alloc
from std.alloc import CapacityError

def main() -> Result[(), AllocError | IoError]:
    root = alloc.system()
    pool = alloc.pool(&root, 65536, 64)?
    limited = alloc.budget(&root, 16384)?
    for out in [pool.share(), limited.share()]?:
        with use(&out):
            mut xs = alloc.FixedList[i64].with_capacity(4)?
            for i in range(5):
                match xs.append(i):
                    case Ok(_):
                        pass
                    case Err(CapacityError.Full(v)):
                        print("full", v)?
            mut d = alloc.FixedDict[str, i64].with_capacity(2)?
            d.insert("a", 1).unwrap()
            d.insert("b", 2).unwrap()
            print(d.insert("c", 3).is_err())?
            mut s = alloc.FixedSet[i64].with_capacity(8)?
            s.add(3).unwrap()
            mut b = alloc.FixedBytes.with_capacity(4)?
            b.extend(b"abcd").unwrap()
            full = b.push(0u8).is_err()
            print(xs, d, s, b, full)?
    # Every block went back to its provider, so the same storage serves again.
    for round in range(50):
        mut xs = with use(&pool):
            alloc.FixedList[i64].with_capacity(100)?
        xs.append(round).unwrap()
        d = with use(&pool):
            alloc.FixedDict[i64, i64].with_capacity(64)?
        b = with use(&limited):
            alloc.FixedBytes.with_capacity(4096)?
    print("reused")?
    first = with use(&limited):
        alloc.FixedBytes.with_capacity(20000).is_err()
    second = with use(&pool):
        alloc.FixedList[i64].with_capacity(10000).is_err()
    print(first, second)?
    Ok(())
"#,
        "full 4\nTrue\n[0, 1, 2, 3] {\"a\": 1, \"b\": 2} {3} b\"abcd\" True\nfull 4\nTrue\n[0, 1, 2, 3] {\"a\": 1, \"b\": 2} {3} b\"abcd\" True\nreused\nTrue True",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn fixed_collections_from_a_pool_never_reach_the_system_allocator_after_startup() {
    native(
        r#"import std.alloc as alloc
from std.alloc import FixedList, FixedDict, FixedSet, FixedBytes

def work() -> Result[i64, AllocError]:
    mut total = 0
    for round in range(20):
        mut xs = alloc.FixedList[i64].with_capacity(64)?
        mut d = alloc.FixedDict[i64, i64].with_capacity(32)?
        mut s = alloc.FixedSet[i64].with_capacity(32)?
        mut b = alloc.FixedBytes.with_capacity(256)?
        for i in range(32):
            xs.append(i).unwrap()
            d.insert(i, round).unwrap()
            s.add(i).unwrap()
            b.push(u8(i)).unwrap()
        unchecked:
            total += len(xs) + len(d) + len(s) + len(b)
    Ok(total)

def main() -> Result[(), AllocError | IoError]:
    root = alloc.system()
    pool = alloc.pool(&root, 262144, 256)?
    print("__test_begin_no_allocations__")?
    print("__test_fail_allocations_after_0__")?
    total = with use(&pool):
        work()?
    print("__test_restore_allocations__")?
    print("__test_end_no_allocations__")?
    print(total)?
    Ok(())
"#,
        "2560",
    );
}

#[test]
fn randomized_pool_traffic_matches_a_model() {
    // Random traffic of mixed sizes and alignments, including empty blocks,
    // alignments the pool refuses, and pools small enough that the region or
    // the block count runs out. Refusals are allowed; every granted block
    // must have the requested length and alignment, start zeroed, and keep
    // its own fill byte until released, so overlapping blocks would show.
    native(
        r#"import std.alloc as alloc
import std.random as random

def run(seed: u64, region: i64, slots: i64) -> Result[(i64, i64), AllocError | IoError | OverflowError[i64] | RangeError | alloc.LayoutError | random.RandomError]:
    sizes = [0, 1, 8, 24, 100, 216, 300, 500, 1000, 3000, 9000]?
    alignments = [1, 8, 16, 32, 64, 128]?
    root = alloc.system()
    pool = alloc.pool(&root, NonNegative.try_from(region)?, NonNegative.try_from(slots)?)?
    mut rng = random.seeded(seed)
    mut live: list[alloc.ByteBlock] = list[alloc.ByteBlock].with_capacity(512)?
    mut marks: list[u8] = []?
    mut granted = 0
    mut refused = 0
    for step in range(3000):
        if len(live) < 500 and rng.next_bool():
            size = sizes[rng.index(len(sizes))?]
            alignment = alignments[rng.index(len(alignments))?]
            match pool.block(&alloc.layout(size, alignment)?):
                case Ok(block):
                    mut b = block
                    if b.len() != size or alignment > 64 or (size > 0 and b.alignment() < alignment):
                        print("bad block", step)?
                    mark = u8(step % 251 + 1)
                    for i in range(b.len()):
                        if b.get(i) != 0u8:
                            print("not zeroed", step)?
                            break
                        b.set(i, mark)
                    live.append(b)?
                    marks.append(mark)?
                    granted += 1
                case Err(_):
                    refused += 1
        elif len(live) > 0:
            at = rng.index(len(live))?
            last = len(live) - 1
            (&mut live[:]).swap(at, last)
            (&mut marks[:]).swap(at, last)
            b = live.pop().unwrap()
            mark = marks.pop().unwrap()
            for i in range(b.len()):
                if b.get(i) != mark:
                    print("overwritten", step)?
                    break
    for i in range(len(live)):
        for j in range(live[i].len()):
            if live[i].get(j) != marks[i]:
                print("overwritten at end")?
                break
    Ok((granted, refused))

def main() -> Result[(), AllocError | IoError | OverflowError[i64] | RangeError | alloc.LayoutError | random.RandomError]:
    # Small regions and block counts exhaust the pool; the last run has room
    # for most traffic, so its refusals come mainly from 128-byte alignment.
    mut granted = 0
    mut refused = 0
    for seed in range(12):
        (g, r) = run(u64(seed), 4096 + seed * 9973, 3 + seed * 7)?
        granted += g
        refused += r
    (g, r) = run(99u64, 1048576, 2000)?
    print(granted > 1000, refused > 1000, g > 1000, r > 100)?
    Ok(())
"#,
        "True True True True",
    );
}

/// Fixed collections request storage once. Filling, clearing, refilling and
/// overflowing them asks the provider for nothing, and dropping them returns
/// every byte. The construction requests are not counted, because their
/// number depends on private layout.
#[test]
fn fixed_collections_from_an_allocator_make_no_later_requests() {
    let source = format!(
        r#"{COUNTER}
def fill() -> Result[(), AllocError | IoError]:
    mut xs = alloc.FixedList[i64].with_capacity(3)?
    mut s = alloc.FixedSet[i64].with_capacity(3)?
    mut d = alloc.FixedDict[i64, i64].with_capacity(3)?
    mut b = alloc.FixedBytes.with_capacity(3)?
    print("built")?
    for round in range(2):
        for i in range(3):
            xs.append(i).unwrap()
            s.add(i).unwrap()
            d.insert(i, round).unwrap()
            b.push(97).unwrap()
        print(xs.append(9).is_err(), s.add(9).is_err(), d.insert(9, 9).is_err(), b.push(98).is_err())?
        xs.clear()
        s.clear()
        d.clear()
        b.clear()
    print("filled")?
    Ok(())

def main() -> Result[(), AllocError | IoError]:
    provider = counter("provider")
    with use(&provider):
        fill()?
    Ok(())
"#
    );
    let output = support::run_stdout(&source);
    let after = output
        .split_once("built\n")
        .unwrap_or_else(|| panic!("{output}"))
        .1;
    assert!(!after.contains("asked"), "{output}");
    assert!(
        after.starts_with("True True True True\nTrue True True True\nfilled\n"),
        "{output}"
    );
    assert!(after.ends_with("provider outstanding 0\n"), "{output}");
}

#[test]
fn pool_repairs_moved_class_links_and_reuses_all_slots() {
    native(
        r#"import std.alloc as alloc

def main() -> Result[(), AllocError | IoError | alloc.LayoutError]:
    root = alloc.system()
    pool = alloc.pool(&root, 4096, 5)?
    small = alloc.layout(16)?
    medium = alloc.layout(128)?
    large = alloc.layout(512, 16)?
    for _ in range(32):
        a = pool.block(&small)?
        b = pool.block(&medium)?
        c = pool.block(&large)?
        d = pool.block(&large)?
        e = pool.block(&large)?
        drop(a)
        drop(b)
        drop(c)
        drop(d)
        drop(e)
        # Move the head of the large class, then its middle. The
        # third take must follow the repaired link to the middle
        # and move the oldest large block into the vacated slot.
        x = pool.block(&small)?
        y = pool.block(&medium)?
        z = pool.block(&large)?
        w = pool.block(&large)?
        # Only a larger class can satisfy this request.
        v = pool.block(&alloc.layout(256)?)?
        if pool.block(&small).is_ok():
            print("extra block")?
        drop(v)
        drop(w)
        drop(z)
        drop(y)
        drop(x)
    print("ok")?
    Ok(())
"#,
        "ok",
    );
}

/// Only the block itself leaves storage. Popping three link words on
/// every take used to require three pushes on every return (issue #1087).
#[test]
fn pool_take_keeps_the_link_slots() {
    let dir = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(support::plenty_bin())
        .args([
            "--dump",
            "ops",
            "--dump-std",
            "--dump-filter",
            "_Pool._take",
        ])
        .arg("experiments/kernels/block-moves/blocks.plenty")
        .arg("-o")
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ops = std::fs::read_to_string(dir.path().join("ops.txt")).unwrap();
    assert!(ops.contains("std.alloc._Pool._take"), "{ops}");
    assert!(!ops.contains("ListPop(List(I64))"), "{ops}");
}

#[test]
fn nested_budget_releases_each_block_before_reusing_its_quota() {
    native(
        &format!(
            r#"{COUNTER}
# This hook must run before its managed field releases the parent block.
class Held:
    storage: alloc.ByteBlock
    def __del__(self) -> ():
        print("held").unwrap()

def main() -> Result[(), AllocError | IoError | alloc.LayoutError]:
    parent = counter("root")
    outer = alloc.budget(&parent, 65536)?
    inner = alloc.budget(&outer, 4096)?
    request = alloc.layout(3000)?
    print("ready")?
    first = Held(inner.block(&request)?)
    print(inner.block(&request).is_err())?
    drop(first)
    print("again")?
    second = inner.block(&request)?
    drop(second)
    print("done")?
    Ok(())
"#
        ),
        "root asked\nroot asked\nroot asked\nroot asked\nready\nroot asked\nTrue\nheld\nroot released\nagain\nroot asked\nroot released\ndone\nroot released\nroot released\nroot released\nroot released\nroot outstanding 0",
    );
}
