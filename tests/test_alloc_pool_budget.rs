//! `std.alloc.budget` and `std.alloc.pool`: providers written in Plenty that
//! cap the bytes an allocator grants and serve fixed storage from a region
//! reserved at startup.
mod support;
use support::assert_visible_stdout as native;

/// A parent that reports every request it receives, so a test can show which
/// requests a budget forwards.
const COUNTER: &str = r#"import std.alloc as alloc

pub class Counter:
    root: alloc.Allocator
    name: str
    pub def allocate(self: &mut Counter, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        print(self.name, "asked", request.size()).unwrap()
        self.root.block(request)
    pub def release(self: &mut Counter, storage: alloc.ByteBlock) -> ():
        print(self.name, "released", storage.len()).unwrap()
        drop(storage)

def counter(name: str) -> alloc.Allocator:
    root = alloc.system()
    alloc.allocator(&root, Counter(root.share(), name)).unwrap()
"#;

#[test]
fn a_budget_refuses_without_asking_its_parent_and_restores_on_release() {
    native(
        &format!(
            r#"{COUNTER}
def main() -> Result[(), AllocError | IoError | alloc.LayoutError]:
    parent = counter("parent")
    # Registration makes two allocations through the parent.
    limited = alloc.budget(&parent, 200)?
    print("registered")?
    # A block of n bytes is a backing request of n + 40, rounded up to 8.
    # The budget counts those requests; the parent adds its own header.
    first = limited.block(&alloc.layout(100)?)?
    match limited.block(&alloc.layout(100)?):
        case Ok(_):
            print("unexpected")?
        case Err(error):
            print("refused", error)?
    # 140 of 200 bytes are in use: a 16-byte block (56) fits, then nothing.
    exact = limited.block(&alloc.layout(16)?)?
    print(limited.block(&alloc.layout(0)?).is_err())?
    drop(first)
    drop(exact)
    print("released")?
    again = limited.block(&alloc.layout(160)?)?
    print(again.len())?
    Ok(())
"#
        ),
        "parent asked 160\nparent asked 136\nregistered\nparent asked 184\nrefused AllocError.OutOfMemory\nparent asked 96\nTrue\nparent released 184\nparent released 96\nreleased\nparent asked 240\n160\nparent released 240\nparent released 160\nparent released 136",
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
                print("refused at", len(values), error)?
                refused = i
                break
    print(values[0], values[len(values) - 1], len(values) == refused)?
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
        "refused at 32 AllocError.OutOfMemory\n0 31 True\n[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]\n1 True",
    );
}

#[test]
fn nested_budgets_enforce_the_tighter_limit() {
    native(
        &format!(
            r#"{COUNTER}
def main() -> Result[(), AllocError | IoError | alloc.LayoutError]:
    parent = counter("parent")
    server = alloc.budget(&parent, 1000)?
    # The request budget's registration counts against the server budget.
    request = alloc.budget(&server, 600)?
    print("built")?
    # The inner limit is tighter: refused before the server or parent hears.
    print(request.block(&alloc.layout(600)?).is_err())?
    # The request budget counts 540; the server counts 584, its own header
    # added, and 304 for the request budget's registration.
    a = request.block(&alloc.layout(500)?)?
    print("a", a.len())?
    # The server, with 112 bytes left, is now the tighter limit.
    b = server.block(&alloc.layout(40)?)?
    print(request.block(&alloc.layout(10)?).is_err())?
    drop(b)
    c = request.block(&alloc.layout(10)?)?
    print("c", c.len())?
    Ok(())
"#
        ),
        "parent asked 160\nparent asked 136\nparent asked 208\nparent asked 176\nbuilt\nTrue\nparent asked 624\na 500\nparent asked 120\nTrue\nparent released 120\nparent asked 136\nc 10\nparent released 136\nparent released 624\nparent released 208\nparent released 176\nparent released 160\nparent released 136",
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
    # 1 KiB region, at most four carved blocks.
    pool = alloc.pool(&root, 1024, 4)?
    # Each 200-byte block is a 240-byte request, rounded to the 256-byte class.
    request = alloc.layout(200)?
    a = pool.block(&request)?
    b = pool.block(&request)?
    c = pool.block(&request)?
    d = pool.block(&request)?
    print(pool.block(&request).is_err(), pool.block(&alloc.layout(0)?).is_err())?
    drop(b)
    # The released block is reused whole.
    e = pool.block(&request)?
    print(e.len(), pool.block(&request).is_err())?
    drop(a)
    # A smaller request takes the larger released block whole.
    f = pool.block(&alloc.layout(8)?)?
    print(f.len())?
    drop(c)
    drop(d)
    drop(e)
    drop(f)
    # Released blocks keep their class: four 256-byte blocks remain, so a
    # larger request finds no room even though nothing is in use.
    print(pool.block(&alloc.layout(400)?).is_err())?
    print(pool.block(&alloc.layout(2000)?).is_err())?
    g = pool.block(&request)?
    print(g.get(0), g.get(199))?
    Ok(())
"#,
        "True True\n200 True\n8\nTrue\nTrue\n0 0",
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
        mut xs = out.fixed_list[i64](4)?
        for i in range(5):
            match xs.append(i):
                case Ok(_):
                    pass
                case Err(CapacityError.Full(v)):
                    print("full", v)?
        mut d = out.fixed_dict[str, i64](2)?
        d.insert("a", 1).unwrap()
        d.insert("b", 2).unwrap()
        print(d.insert("c", 3).is_err())?
        mut s = out.fixed_set[i64](8)?
        s.add(3).unwrap()
        mut b = out.fixed_bytes(4)?
        b.extend(b"abcd").unwrap()
        full = b.push(0u8).is_err()
        print(xs, d, s, b, full)?
    # Every block went back to its provider, so the same storage serves again.
    for round in range(50):
        mut xs = pool.fixed_list[i64](100)?
        xs.append(round).unwrap()
        d = pool.fixed_dict[i64, i64](64)?
        b = limited.fixed_bytes(4096)?
    print("reused")?
    print(limited.fixed_bytes(20000).is_err(), pool.fixed_list[i64](10000).is_err())?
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

def work(pool: &alloc.Allocator) -> Result[i64, AllocError]:
    mut total = 0
    for round in range(20):
        mut xs = pool.fixed_list[i64](64)?
        mut d = pool.fixed_dict[i64, i64](32)?
        mut s = pool.fixed_set[i64](32)?
        mut b = pool.fixed_bytes(256)?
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
    total = work(&pool)?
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
