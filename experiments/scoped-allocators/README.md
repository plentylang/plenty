# Scoped allocator experiment

Can two parts of one program use different custom allocators while
sharing ordinary Plenty code? The [proposal](../../book/src/proposals/scoped-allocators.md)
separates choosing a default from reclaiming a scratch arena. The
[evidence](../../book/src/proposals/scoped-allocators/evidence.md) records
the supported cases, conservative rejections and measured costs. Only the
developer driver enables these rules. The public B13 API keeps its
retained handles and explicit storage choices.

## Try both guarantees

Run these commands from the repository root.

```sh
cargo build --locked --example scoped_alloc --features scoped-alloc-spike
out=${CARGO_TARGET_DIR:-target}/debug
driver="$out/examples/scoped_alloc"
inputs=experiments/scoped-allocators/cases
"$driver" "$inputs/workers.arena" -o "$out/workers"
"$out/workers"
"$driver" --package-graph "$inputs/packages/graph.toml" \
    "$inputs/packages/app/policies.arena" -o "$out/policies"
"$out/policies"
"$driver" --check "$inputs/selection.arena"
"$driver" "$inputs/selection.arena" -o "$out/selection"
"$out/selection"
"$driver" "$inputs/scratch_promote.arena" -o "$out/promote"
"$out/promote"
"$driver" "$inputs/scratch_reuse.arena" -o "$out/reuse"
"$out/reuse"
"$driver" --package-graph "$inputs/packages/graph.toml" \
    "$inputs/packages/app/pipeline.arena" -o "$out/pipeline"
"$out/pipeline"
```

Start with `workers.arena`. Two live workers run the same `prepare`
function. The output begins with `first False False False` and
`second True True True`. Each row shows two attempts to encode a 3 KiB
sample as 6 KiB of hex text, one on each side of a message exchange,
then growth of the returned list after the original handles are gone.
Swap `small` and `large` in just the `with use` lines. All six answers
should flip. The data and the caller's final `True` should stay the
same. Removing `use(&small),` and `use(&large),` gives the ordinary
compiler control.

In `packages/app/policies.arena`, swap the catalog budget and reporting
pool in the same way. The output changes from `growth False True` to
`growth True False`. The dependency in `packages/helper/lib.plenty` uses
ordinary expressions and has no allocator parameters.

In `selection.arena`, look for a grant **after** `outside`. The list
continues to use its original provider after the explicit handle is gone.
`owned_selection.arena` checks which allocator pays for a factory's own
temporaries, including early exit and failures in setup or in the body.
`mixed_owners.arena` constructs handles directly in `use`. The list grows
through one provider and clearing it releases the provider of the string
shared by both entries. A dictionary and a set also share a key. Clearing
the dictionary releases the value, but the set keeps the key alive.
The final example refuses a copy of a boxed list into another provider.
Moving that box into a spare slot succeeds without a request.

In `scratch_promote.arena` and `packages/app/pipeline.arena`, look for
the first parent grant to be released **before** `outside`. The output
owns the remaining blocks. The runs that refuse a request check setup,
partially built results and final cleanup.

`"$driver" --check "$inputs/escapes.arena"` should fail at `?`. Compare
`scratch_errors.arena`, which promotes both a successful list and a
text-bearing error, and `scratch_json.arena`, which passes the complete
`Result` to `promote`. Try removing promotion, substituting `copy` or
saving the promoted value into a local first. All three are rejected.

Run `packages/app/diagnostic.arena` with the same package graph. If the
reading list is empty, the library returns its parsed title as an error.
`promote(helper.read_report(lines))?` preserves that title. Adding `?`
to the inner call would return the title before the copy can run.

## Run the checks

```sh
cargo test --locked --features scoped-alloc-spike --lib --test integration \
    -- scoped_alloc test_type_laws::scratch::
cargo build --locked --release --example scoped_alloc --features scoped-alloc-spike
python3 -B experiments/scoped-allocators/verify.py --memcheck --jobs 4
```

`just test` includes the Rust checks. The integration harness in
`tests/test_scoped_alloc.rs` matches grants to releases by provider and
live block extent. It checks bytes, refusal order, destructor events and
points at which the caller must be back at baseline. The generated cases
in `tests/type_laws/scratch.rs` apply the same table of field types to
normal results, direct returns, propagated errors and promoted exits.

`verify.py` checks, builds and compares programs in optimized,
`--fast-compile` and `--shared` modes. The last mode shares a function
body between callers using the root and a selected provider. The script
repeats each scratch example with `--retain-scratch` in all three modes.
The output must agree, including the order of destructor calls.
It also moves definitions into a separate package, changes the pipeline to share
text and checks intentional errors in temporary copies. Each rejected
input must give the same diagnostic in all check and build modes and
leave no executable. On Linux, `--memcheck` also runs the optimized and
fast builds under Valgrind, checking errors and definite or indirect
leaks. Omit that option to run without Valgrind.

### Audit ordinary calls against explicit controls

Use the instrumented runtime for this check. The ordinary compiler is
a separate control for each expression. Run from the repository root.

```sh
cargo build --locked --release --bin plenty
cargo build --locked --release --example scoped_alloc --features scoped-alloc-spike,runtime-checks
out=${CARGO_TARGET_DIR:-target}/release
python3 -B experiments/scoped-allocators/audit_std.py --plain "$out/plenty" --memcheck --jobs 4
python3 -B -m unittest discover -s experiments/scoped-allocators -p 'test_audit_std.py'
```

For a quick run use `--fast` in place of `--memcheck` and optionally
name groups such as `maps iterables db.kv`. To compare a previous
instrumented executable, pass `--driver PATH --fast --report`. The
script isolates rejected expressions in that mode and reports routing
changes. A wrong value, missing refusal or unbalanced trace fails even
in report mode. Rebuild without `runtime-checks` for timing runs.

`std_cases.py` lists inputs, expressions, result checks and any explicit
control. The inventory checks the `Allocator` interface except `block`
and `share`, which operate directly on an allocator. It also checks
public `_in` overloads in `collections`, `fmt`, `json`, `url`, `db.kv`,
`db.sqlite` and `db.sqlite.rows` on this branch.

`observer.plenty` prepares 128 blocks of 4 KiB before the call. The
driver first checks that the runtime can refuse a system request. It
runs each ordinary call without selection, under system refusal and
under selection with system refusal. A separate counter checks for
successful temporary system allocations. Finally the observer refuses
each selected request in turn. The explicit control uses the same
observer inside a different selection that refuses every request.

Each output row gives the source of storage, the number of selected
requests and their cumulative bytes. The explicit control follows
`/` when available. `mixed` means at least one request reached the
provider and the call also needed the system. The [measured cases](../../book/src/proposals/scoped-allocators/evidence.md#which-calls-actually-use-the-selected-provider)
explain the SQLite allowance and three different request sequences.

### Compare library versions

`compare_codecs.py` exercises 29 ordinary `std.encoding` operations
under selection. It checks 42 round trips against independent answers
and refuses each request in turn. Run it with the release build above.

```sh
python3 -B experiments/scoped-allocators/compare_codecs.py --memcheck
```

For the B13 comparison, add `--explicit-driver PATH` with a second
`scoped_alloc` executable built with the explicit codecs. The recorded
comparison changed only `stdlib/std/encoding.plenty` in the build inputs,
from `0558a16e2` to `252938ede`. The script compares the original trace
with the newer library's ordinary and explicit calls, then repeats the
explicit calls under a different provider that refuses its first request.
All four runs must agree on every grant, error, release and result.
To reproduce the earlier failure, point `--ordinary-driver` at the
`scoped_alloc` executable from `f25851304`. Every answer is correct,
but the provider gets no requests and the refusal check fails.

## Follow the implementation

- `loader.rs` loads `support.inc` in a private module when the application
  or a package needs the experiment. `plan.rs` finds calls that need the
  current default. `rewrite.rs` threads a borrowed provider through these
  calls, including a direct `spawn` of a named worker. Ordinary callers
  that need no prelude skip the plan and rewrite. Compare `basic.arena`,
  `methods.arena`, `packages/app/defaults.arena` and `protocol.arena`.
- `libraries.arena` selects separate providers around ordinary `std.text`
  and `std.diff` calls. The planner follows the Plenty implementations.
  `native.rs` associates a checked operation with its selected entry.
  Follow `CollectionOp::Selected` through `src/codegen/collections.rs`
  and `plenty-runtime/src/aggregates.rs`. `native_text.arena` exercises
  replayable and one-shot joins. `native_owners.arena`, `shared_owner.arena`
  and `storage_copy.arena` check distinct providers, refusal and later
  growth. `scratch_native.arena` exercises promotion on a direct return.
- `with use(&a)` temporarily selects a retained provider. `with system()`
  selects the root and `current()` takes a handle. Follow the allocator
  roles in `report.arena`, `format_roles.arena`, `json_reader.arena`,
  `sqlite_rows.arena` and `kv_storage.arena`. The selection tests also
  cover closures and suspended producers.
- `with scratch(bytes)?` introduces a fresh owner before the body locals.
  `scratch.rs` checks captures and exits on typed operations and examines
  reachable helpers for effects that could publish data. See
  `scratch_exits.arena` for cleanup order, `partial.arena` for repeated
  refusals and `scratch_nested.arena` for the parent of a promotion.
  `scratch_reuse.arena` uses `with scratch_space(bytes)?:` to reserve
  once and `with scratch()?:` to start each isolated batch. The trace
  parent refuses a second grant. The test switches cleanup modes,
  promotes under a different selection and overwrites the scratch data.
  `scratch_budget.arena` keeps eight titles under a single byte limit.
  `scratch_growth.arena` retries the first append to an empty promoted list.
- `bulk.rs` checks whether a scope and its helpers can build only local
  data without observable destruction. The private region lives in
  `plenty-runtime/src/allocator/scratch.rs`. Compare `scratch_bulk.arena`
  with `scratch_cleanup.arena`. Pass `--retain-scratch` to the driver to
  keep ordinary destruction in the same one-block region. This control
  can exhaust a tight budget sooner because it needs per-object storage.
- `promote(value)?` consumes the output at a single exit. The private
  operation reaches `plenty-runtime/src/aggregates/allocator_owners.rs`
  and the structural copy walker in `plenty-runtime/src/aggregates.rs`.
  Compare `scratch_promote.arena` with ordinary selected copies. Even
  set members and immutable strings nested inside otherwise shareable
  records must be rebuilt. `scratch_shapes.arena` compares 20 nested
  variants with fresh controls and refuses every request for each one.

## Reproduce the measurements

On Linux x86-64 use `taskset`, `perf`, Valgrind and GNU binutils. Pick an
allowed logical CPU or omit `--cpu 4` for the first available CPU. The
optional `--trace-slabs` requires `strace` and permission to trace a child.
Build both drivers with the same embedded runtime. The feature makes
the extra operations available to the experiment. Only `scoped_alloc`
installs the experimental frontend.

```sh
cargo build --locked --release --features scoped-alloc-spike \
    --bin plenty --example scoped_alloc
bench=experiments/scoped-allocators/bench.py
python3 -B "$bench" --cleanup --cpu 4 --iterations 4000 --rounds 24
python3 -B experiments/scoped-allocators/one_region.py --cpu 4 --rounds 24
python3 -B experiments/scoped-allocators/one_region.py --profile
python3 -B experiments/scoped-allocators/one_region.py --reuse --cpu 4 --rounds 24
python3 -B "$bench" --scratch --cpu 4 --iterations 50000 --rounds 24 --trace-slabs
python3 -B "$bench" --cpu 4 --iterations 500000 --rounds 24 --trace-slabs
python3 -B "$bench" --report --cpu 4 --iterations 20000 --rounds 24 --trace-slabs
python3 -B "$bench" --check-helpers --rounds 24
```

- [Cleanup](measurements/cleanup.jsonl) compares retained ranges with
  bulk cleanup for 512 boxes per list. The timing includes allocation
  and construction. Independent profiles count calls to the release
  routines for one and 512 entries in a list of boxes, a dictionary
  of boxed lists and a set of keys sharing a string. The list capacity
  probe checks zero up to 96 KiB in 16-byte steps. For the `previous`
  control add `--previous PATH` with the release driver from `1386e1d73`.
- [One region](measurements/one_region.jsonl) times setup, the loop and
  exit inside the program. GNU `/usr/bin/time` supplies peak RSS. Batch
  rows report only total time and peak RSS. `equal` matches the retained
  capacity and `fixed` reserves the full 4,000-list bulk capacity.
  [Release profiles](measurements/one_region_calls.jsonl) use separate
  Memcheck and Callgrind runs with symbols.
- [Reusable scratch](measurements/reuse.jsonl) compares 4,000 lists in
  equal batches with fresh and reused capacity. The `-spare` cases
  reserve for 100 lists and use 16. Every timing includes setup and exit.
- [Rewind](measurements/rewind.jsonl) uses the same `reuse-N` workloads.
  `clear_ns` records the original restart at `8aaa21e91`. `rewind_ns`
  uses per-grant clearing with the original `begin_reserved` call in
  `init_reserved_row`. `full_write_ns` also skips the clear for rows
  written in full. The 24 samples per series are paired by round.
- [Scratch](measurements/scratch.jsonl) counts four rows, then compares
  retaining the list, rebuilding it by hand and promoting it. The rows
  share one non-inline string.
- [Factories](measurements/factories.jsonl) isolates the cost of passing
  a policy through a helper. [Reports](measurements/report.jsonl) uses
  URL parsing, Counter ranking and JSON encoding. The two drivers must
  emit byte-identical executables for the same ordinary and explicit
  control sources in each workload.
- [Helper checks](measurements/helpers.jsonl) run `--check` on a linear
  sequence of functions, each calling its predecessor twice. For the
  recorded `previous_selection` column, add `--previous PATH` with the
  release driver from `f25851304`. The programs are never executed.

The script rotates case order, skips one warmup, disables the Plenty
function cache and prints a JSON line per case. Find generated sources,
binaries and profiles in `$CARGO_TARGET_DIR/scoped-alloc-bench/` (default
`target/scoped-alloc-bench/`). Inspect `.loops` and `.sites` to check
atomic instruction attribution. Allocation and instruction rates use
the difference between runs of 200 and 100 iterations divided by 100.
Massif measures requested heap separately from mapped slabs. Recheck
the instruction patterns and `.maps` traces after changes to the platform,
provider layout or small-pool implementation.

The recorded runs used Linux 7.3.8 on an AMD Ryzen 7 7840HS, Rust
1.100.1, Python 3.15.3, perf 7.3.9, Valgrind 3.28.1, GNU binutils 2.47
and strace 7.3. The release builds disabled Cargo incremental compilation.
