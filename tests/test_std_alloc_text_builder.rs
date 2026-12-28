use super::test_std_alloc::assert_stdout;

const PROBE: &str = r#"import std.alloc as alloc
import std.text as text

pub class Probe:
    root: alloc.Allocator
    name: str
    left: i64
    pub def allocate(self: &mut Probe, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        if self.left == 0:
            print(self.name, "refuse").unwrap()
            return Err(AllocError.OutOfMemory)
        unchecked:
            self.left -= 1
        print(self.name, "allocate").unwrap()
        self.root.block(request)
    pub def release(self: &mut Probe, block: alloc.ByteBlock) -> ():
        print(self.name, "release").unwrap()
        drop(block)
    def __del__(self: &mut Probe) -> ():
        print(self.name, "done").unwrap()

def probe(name: str, left: i64) -> alloc.Allocator:
    root = alloc.system()
    alloc.allocator(&root, Probe(root.share(), name, left)).unwrap()
"#;

#[test]
fn builder_and_result_providers_outlive_their_handles() {
    assert_stdout(
        &format!(
            r#"{PROBE}
def main() -> Result[(), text.TextError | IoError | AllocError]:
    owner = probe("owner", 20)
    other = probe("other", 0)
    snap = probe("snap", 20)
    final = probe("finish", 20)
    mut b = with use(&owner):
        text.builder(100)?
    drop(owner)
    print("append")?
    with use(&other):
        b.append("")?
        b.append("é")?
        b.append("a")?
    print("inline")?
    small = with use(&other):
        b.to_text()?
    print(small)?
    with use(&other):
        b.append("abcdefghijk")?
    print("retry")?
    failed = with use(&other):
        b.to_text()
    print(str.repr(failed)?)?
    saved = with use(&snap):
        b.to_text()?
    drop(snap)
    print("finish")?
    result = with use(&final):
        b.finish()?
    drop(final)
    print(saved, result)?
    drop(saved)
    drop(result)
    pieces = ["abcd", "efgh"]?
    provided = probe("join", 20)
    joined = with use(&provided):
        text.join(&pieces, "-", 100)?
    drop(provided)
    print(joined)?
    drop(joined)
    Ok(())
"#
        ),
        r#"owner allocate
append
owner allocate
inline
éa
owner allocate
owner release
retry
other refuse
Result[str, std.text.TextError].Err(std.text.TextError.Bytes(std.bytes.BytesError.Allocation(AllocError.OutOfMemory)))
snap allocate
finish
finish allocate
owner release
owner release
owner done
éaabcdefghijk éaabcdefghijk
snap release
snap done
finish release
finish done
join allocate
join allocate
join allocate
join release
join allocate
join release
join release
abcd-efgh
join release
join done
other done
"#,
    );
}

#[test]
fn refusals_preserve_reusable_buffers_and_release_consumed_storage() {
    assert_stdout(
        &format!(
            r#"{PROBE}
def main() -> Result[(), text.TextError | IoError | AllocError]:
    deny = probe("deny", 0)
    failed = with use(&deny):
        text.builder(100)
    match failed:
        case Err(error):
            print(error)?
        case Ok(unexpected):
            drop(unexpected)
    owner = probe("buffer", 2)
    mut b = with use(&owner):
        text.builder(100)?
    drop(owner)
    b.append("abc")?
    print(b.append("defghijkl").is_err(), b.byte_len(), b.to_text()?)?
    b.clear()
    b.append("12345678")?
    print(b.to_text()?)?
    result = with use(&deny):
        b.finish()
    print(result.is_err())?
    pieces = ["abcd", "efgh"]?
    for count in range(4):
        out = probe("join", count)
        joined = with use(&out):
            text.join(&pieces, "-", 100)
        match joined:
            case Err(error):
                print(error)?
            case Ok(unexpected):
                drop(unexpected)
    small = ["a", "b"]?
    out = probe("tiny", 2)
    joined = with use(&out):
        text.join(&small, "-", 100)?
    drop(out)
    print(joined)?
    Ok(())
"#
        ),
        r#"deny refuse
std.text.TextError.Allocation(AllocError.OutOfMemory)
buffer allocate
buffer allocate
buffer refuse
True 3 abc
12345678
deny refuse
buffer release
buffer release
buffer done
True
join refuse
std.text.TextError.Allocation(AllocError.OutOfMemory)
join done
join allocate
join refuse
join release
std.text.TextError.Allocation(AllocError.OutOfMemory)
join done
join allocate
join allocate
join refuse
join release
join release
std.text.TextError.Allocation(AllocError.OutOfMemory)
join done
join allocate
join allocate
join allocate
join release
join refuse
join release
join release
std.text.TextError.Bytes(std.bytes.BytesError.Allocation(AllocError.OutOfMemory))
join done
tiny allocate
tiny allocate
tiny release
tiny release
tiny done
a-b
deny done
"#,
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn selected_builder_and_join_need_no_system_storage() {
    assert_stdout(
        r#"import std.text as text
import std.alloc as alloc

pub class Preallocated:
    blocks: list[alloc.ByteBlock]
    pub def allocate(self: &mut Preallocated, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        self.blocks.pop().ok_or(AllocError.OutOfMemory)
    pub def release(self: &mut Preallocated, storage: alloc.ByteBlock) -> ():
        drop(storage)

def main() -> Result[(), AllocError | IoError | text.TextError]:
    root = alloc.system()
    layout = alloc.layout(1024, 64).unwrap()
    mut blocks = list[alloc.ByteBlock]()?
    for i in range(20):
        blocks.append(root.block(&layout)?)?
    out = alloc.allocator(&root, Preallocated(blocks)).unwrap()
    parts = ["abcd", "efgh"]?
    print("__test_fail_allocations_after_0__")?
    print("__test_begin_no_allocations__")?
    mut b = with use(&out):
        text.builder(100)?
    b.append("é")?
    b.append("abcdefghijk")?
    saved = with use(&out):
        b.to_text()?
    final = with use(&out):
        b.finish()?
    joined = with use(&out):
        text.join(&parts, "-", 100)?
    print("__test_end_no_allocations__")?
    print("__test_restore_allocations__")?
    print(saved, final, joined)?
    Ok(())
"#,
        "__test_fail_allocations_after_0__\n__test_begin_no_allocations__\n__test_end_no_allocations__\n__test_restore_allocations__\néabcdefghijk éabcdefghijk abcd-efgh\n",
    );
}
