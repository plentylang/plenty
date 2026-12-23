# Scoped allocator experiment

Can two parts of one program use different custom allocators while
sharing ordinary Plenty code? The [proposal](https://github.com/plentylang/completed-proposals/blob/main/scoped-allocators.md)
separates choosing a default from reclaiming a scratch arena. The
[evidence](https://github.com/plentylang/completed-proposals/blob/main/scoped-allocators/evidence.md) records
the supported cases, conservative rejections and measured costs. The regular compiler supports
`use`, `system`, `current`, `scratch`, `scratch_space` and `promote`.
The developer driver adds example providers and permits comparisons
with individual cleanup.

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
"$driver" --package-graph "$inputs/packages/graph.toml" \
    "$inputs/packages/app/batches.arena" -o "$out/batches"
"$out/batches"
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
function. One borrows a provider that recycles six 4 KiB blocks. The
other uses a provider that forwards requests of at most 128 KiB to its
parent. The output begins with `first False False False` and
`second True True True`. Each row shows two attempts to encode a 3 KiB
sample as 6 KiB of hex text, one on each side of a message exchange,
then growth of the returned list after the original handles are gone.
Swap `small` and `large` in just the `with use` lines. All six answers
should flip. The data and the caller's final `True` should stay the
same. Removing `use(&small),` and `use(&large),` gives the ordinary
compiler control.

In `queued.arena`, one worker waits while the caller submits two jobs
under different providers. Both selections end before the jobs run.
The first provider refuses the list and the second allows it. A full
queue returns a third job. Look for `destroy retry` **before** `queued`.
Running that job outside the selection uses the system and prints
`retry False`. A second pass cancels both queued jobs. Compare
`callback.arena` and `closure.arena`. Invoking either callable under
B uses B even if the callable was created under A.

In `packages/app/policies.arena`, swap the catalog budget and reporting
pool in the same way. The output changes from `growth False True` to
`growth True False`. The dependency in `packages/helper/lib.plenty` uses
ordinary expressions and has no allocator parameters.

`packages/app/batches.arena` combines both cases with scratch reuse.
The workers promote two lists, meet at a rendezvous and overwrite their
workspaces. In `first False True False`, the smaller budget refuses a
reservation while the workspace is idle, accepts it after release, then
refuses growth of the promoted list. The larger budget gives
`second True True True`. Swapping the two `use` clauses swaps those
outcomes. Both lists must contain the first batch's names.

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
Each case runs once with a direct call and once through a function value.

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

`observer.plenty` prepares 128 blocks with room for a 4 KiB request.
Each has a distinct length, so the observer can identify a released
block even if several requests had the same size. Older compilers can
reject this length check in the SQLite row provider. The driver
first checks that the runtime can refuse a system request. It
runs each ordinary call without selection, under system refusal and
under selection with system refusal. A separate counter checks for
successful temporary system allocations. Finally the observer refuses
each selected request in turn. Explicit controls use the same observer
inside a selection that refuses every request. For `store.get_in`, the
observer pays for both the temporary statement and the result. The
`kv_get_in_can_refuse_statement_and_result_allocations_independently`
test checks each role separately.

Each output row gives the source of storage, the number of selected
requests and their cumulative bytes. The explicit control follows
`/` when available. `mixed` means at least one request reached the
provider and the call also needed the system. The [measured cases](https://github.com/plentylang/completed-proposals/blob/main/scoped-allocators/evidence.md#which-calls-actually-use-the-selected-provider)
explain how the SQLite owners work and why three request sequences differ.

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

### Test a smaller public API

Run the [migration trials](https://github.com/plentylang/completed-proposals/blob/main/scoped-allocators/migration.md)
from revision `1d50aea02`, before the APIs and their frontend rules
were removed. The historical comparison scripts require both sets of calls. Allow space for a separate
release build under `$CARGO_TARGET_DIR/scoped-alloc-removal`.

```sh
python3 -B experiments/scoped-allocators/removal.py --diff simple
python3 -B experiments/scoped-allocators/removal.py --diff trimmed
python3 -B experiments/scoped-allocators/removal.py --client-diff simple
python3 -B experiments/scoped-allocators/removal.py --jobs 4 --memcheck --regular
```

The first three commands skip compilation. Compare the library diff,
the combined library and compiler diff, and the grouped edits in the
extracted Plenty programs. Paths in the client diff name the extracted
programs. Use it as a guide to editing the Rust tests and examples.

To try the smaller interface in a program, build just the `trimmed`
driver. This skips the comparison suite. The example uses two providers
and checks allocation failures in each one.

```sh
python3 -B experiments/scoped-allocators/removal.py --build-only trimmed
out=${CARGO_TARGET_DIR:-target}
"$out/scoped-alloc-removal/trimmed" experiments/scoped-allocators/migration/report.arena -o "$out/report"
"$out/report"
```

The script copies sources into temporary directories, using `git show`
to supply `std.alloc`, `std.encoding`, `std.shlex`, tests and book
examples from that revision. All seven builds use one runtime. Only
`trimmed` changes the compiler. The optional `--regular` flag repeats
`control`, `simple`, `trimmed` and `focused` with the regular driver.
This checks ordinary expressions and identifies clients that need edits.
The experiment leaves the shipping APIs in place.

1. `control` keeps every explicit operation. `first` drops 37 allocator
   methods. `simple` keeps `list`, drops the other 36 and retires 18
   byte-producing codec overloads. `trimmed` uses that library and
   `migration_frontend.py` to remove the front-end rules specific to
   those methods. `focused` drops all 37 methods and
   24 codec overloads. `recent` drops 11 more entries for codecs, shell
   words and the text methods that support them. `broad` attempts all
   101 removals.
2. One caller per declaration must compile exactly when that name is
   public. `migration_clients.py` compares each ordinary call with the
   control, including full error values and the order of releases.
   `migration_edges.py` adds short and empty outputs, Unicode, custom
   byte sets, equal sets and zero-capacity containers.
3. Replay nine B13 library programs and the independent codec comparison.
   `migration_methods.py` translates 74 allocator test programs and
   two runnable examples from the book. Check empty separators and
   the restrictions on borrowing dictionary keys separately.
   In each build, edit only calls to declarations that went away. These
   replacements only cover the source shapes in the tests. Compare
   putting a selection around each statement with grouping adjacent
   calls, moving selection out of helpers and putting temporary handles
   directly in `use` in place of an explicit `drop`. Check both versions
   against the original program, including logged cleanup.
   Run every positive example with all seven builds. Swap just the
   choices in the worker, package and batch examples. Growth and refusal must
   follow the provider while the data stays the same. The broad trial
   checks the cases that need editing or lose a behavior.
4. `migration_roles.py` checks one selection around six calls in
   `migration/collections.arena` and separate providers for a report,
   encoding, formatting and splitting. Try `migration/report.arena` and
   `migration/arguments.arena` with the normal experiment driver. In
   `migration/limit.arena` the caller takes over an adapter's length
   check. Compare the independent requests in
   `migration/stages.arena` using `focused`. The formatter and splitter
   programs need the workspace interfaces in `broad`.

After the checks, run the splitter or time the report with the saved
drivers. Replace `4` with an allowed CPU. The timing command checks the
title and export on every iteration. It rotates the explicit control
and the scoped spelling with `control`, `simple`, `trimmed` and `focused`.
Pass `--regular` to both commands to include the explicit program built
without the experimental feature.

```sh
out=${CARGO_TARGET_DIR:-target}
inputs=experiments/scoped-allocators/migration
"$out/scoped-alloc-removal/broad" "$inputs/reuse.arena" -o "$out/reuse"
"$out/reuse"
python3 -B experiments/scoped-allocators/removal.py --time-report 4 --regular
```

## Follow the implementation

- `src/frontend/modules/scoped.rs` loads `src/frontend/scoped_alloc/selection.inc`
  on demand. The experimental driver also loads `support.inc`. `plan.rs` finds calls that need the
  current default. `rewrite.rs` threads a borrowed provider through these
  direct calls, including a direct `spawn` of a named worker. The planner
  includes just the example providers the program uses. Ordinary callers
  that need no prelude skip the plan and rewrite. Compare `basic.arena`,
  `methods.arena`, `packages/app/defaults.arena` and `protocol.arena`.
- When a callback or implicit hook needs the default, a private context
  manager saves and restores the active handle on that thread. The call
  borrows a read-only view. Follow `ALLOCATOR_READ`, `ALLOCATOR_ENTER` and
  `ALLOCATOR_RESTORE` through `src/frontend/retained_allocator.rs`,
  `src/codegen/foreign.rs` and `plenty-runtime/src/allocator/bindings.rs`.
  Native workers and accepted pool jobs take a handle into the worker.
  A generator swaps its saved handle with the consumer's choice during
  each resume. The callable's type does not change.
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
  `src/frontend/scoped_alloc/scratch.rs` checks captures and exits on typed operations and examines
  reachable helpers for effects that could publish data. See
  `scratch_exits.arena` for cleanup order, `partial.arena` for repeated
  refusals and `scratch_nested.arena` for the parent of a promotion.
  `scratch_reuse.arena` uses `with scratch_space(bytes)?:` to reserve
  once and `with scratch()?:` to start each isolated batch. The trace
  parent refuses a second grant. The test switches cleanup modes,
  promotes under a different selection and overwrites the scratch data.
  `scratch_budget.arena` keeps eight titles under a single byte limit.
  `scratch_growth.arena` retries the first append to an empty promoted list.
- `src/frontend/scoped_alloc/bulk.rs` checks whether a scope and its helpers can build only local
  data without observable destruction. A shared slice of plain values
  can supply inputs. Compare `jobs/readings.plenty` with the closure
  reached by `jobs/parse.plenty`, which keeps ordinary drops.
  The private region lives in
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

## Check callback compatibility

From the repository root, use the `driver` built above. To compare a
prior version, add `--previous /path/to/old/scoped_alloc`. The comparison
selects complete programs accepted by that executable and reruns the same
sources on both drivers. Without `--previous` it uses the current driver
for both the control and the two edits.

```sh
python3 -B experiments/scoped-allocators/compare_callbacks.py --driver "$driver" --build
```

Repeat with `--shared` or `--fast-compile` to check each mode. Omit
`--build` for type checking alone. The program fails on a new rejection
after adding the unrelated callback. When wrapping all of `main` it also
allows the documented exclusion for borrowed or hidden task and channel
ownership. It never runs the extracted test programs.

After `removal.py --build-only trimmed`, repeat with
`--driver "${CARGO_TARGET_DIR:-target}/scoped-alloc-removal/trimmed"`
to check the smaller compiler and library. To reproduce the separate
`system()` trial, select `trace("outer", 0).unwrap()` around `main`
and put each affected list, shared handle or `Completions` construction
in its own `with system()` block.

For an execution check, add a silent allocating callback to each runnable
example under `cases/`. The following command compares the original
output with each of the three edited builds. Scratch examples also run
with individual cleanup. Memcheck covers optimized and fast builds.

```sh
python3 -B experiments/scoped-allocators/compare_callbacks.py \
    --driver "$driver" --run-examples --memcheck
```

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

### Compare collections and complete jobs

Use the ordinary compiler without the experiment feature for this
comparison. Save it before building the scoped driver. The fixed-layout
box comparison also uses GCC. Pick an allowed CPU for both scripts.

```sh
out=${CARGO_TARGET_DIR:-target}/release
cargo build --locked --release --bin plenty
cp "$out/plenty" "$out/plenty-ordinary"
cargo build --locked --release --features scoped-alloc-spike --example scoped_alloc
regular="$out/plenty-ordinary"
spike="$out/examples/scoped_alloc"
scripts=experiments/scoped-allocators
python3 -B "$scripts/batch_cost.py" --regular "$regular" --spike "$spike" --profile
python3 -B "$scripts/batch_cost.py" --regular "$regular" --spike "$spike" --cpu 4 --rounds 20
python3 -B "$scripts/batch_cost.py" --spike "$spike" --policies system budget pool --kernels box --count 1000
python3 -B "$scripts/batch_cost.py" --regular "$regular" --spike "$spike" \
    --kernels empty literal single multi --policies reuse budget --count 200000 --rounds 24
python3 -B "$scripts/applications.py" --regular "$regular" --spike "$spike" --explicit --check --memcheck
python3 -B "$scripts/applications.py" --spike "$spike" --collections
python3 -B "$scripts/applications.py" --regular "$regular" --spike "$spike" --explicit --profile --trace-slabs
python3 -B "$scripts/applications.py" --regular "$regular" --spike "$spike" --explicit --cpu 4 --rounds 24
```

`applications.py --explicit` compiles each B13 budget and pool control
twice. The `explicit-` cases use the regular compiler. The
`spike-explicit-` cases run the same source through the experimental
driver. Compare those with the scoped calls to hold the compiler fixed.
For rows and readings use the `loop-` cases to preserve the original
loops. Compare these with the comprehensions separately. The migration
suite also compares the release order at every refusal in all four
jobs. For these larger requests the observer accepts up to 32 KiB.

`batch_cost.py` takes repeated `--regular` and `--spike` paths in
comparison order. Each group numbers builds starting at zero. Use
`--kernels box boxes list` to select inputs or `--compile-rounds 5` for
compiler timings. By default the scoped driver uses reusable scratch.
`--policies system budget pool` tests selection of retained providers.
Use `--policies fresh reuse --space 16384` to compare fresh and reusable
scratch with 16 KiB reserved. `--width` sets the number of items in
variable-size jobs. The C control runs only at 4,000 × 512 boxes.

The four short jobs isolate construction and disposal. `empty` creates
an empty list and dictionary. `literal` puts two entries in each.
`single` and `multi` each build a four-item list, using one loop and
two nested loops respectively. `--profile` runs eight jobs for each
case and counts locked instructions on object data and release calls.
Compare two builds with the same script and inputs.

In application profiles, `retains` counts locked compare-and-exchange
instructions at register-indirect sites and `releases` counts locked
64-bit decrements. These are patterns in the emitted code. They can
include shared references unrelated to allocator handles. `locks` counts
locked compare-and-exchange inside the allocator's access routine.
Inspect the `.sites` files to see the addresses, instructions and counts.

For each `box` case, `--profile` also lists instructions executed at least
4,096 times in the executable over eight jobs of 512 boxes. The `.hot`
files beside the binaries contain counts by address. The JSON groups
them by function and divides by the number of boxes. This excludes
infrequent work such as setting up the arena.

### Compare callback costs

Set `previous` to the path of a saved release example from
`2f5e6c885` and `spike` to the release example with call-time
selection. Supply each path twice to check repeatability.

```sh
python3 -B experiments/scoped-allocators/callback_cost.py \
    --spike "$previous" --spike "$spike" --spike "$spike" --spike "$previous" \
    --cpu 4 --rounds 12 --count 120000
```

Before timing each case the script runs three calls under a tracing
provider and checks for three grants and three releases on each driver.
Each timed call constructs a box and checks its contents.
`direct`, `named`, `closure` and `generator` select once per batch.
`each` enters a scope for every call to an existing function value.
`recreate` also constructs a capturing closure inside each scope.
The order rotates after each round, including the warmup. Pool the
samples for builds 0 and 3, then for 1 and 2, to compare medians.

### Measure touching spare capacity

`--resident` runs a new process per sample. GNU time reports peak
resident KiB and minor page faults. Supply two driver paths in
comparison order. For the box run, repeat with `--space 16384` and
`--space 8388608` to vary headroom without changing the amount of work.

```sh
python3 -B "$scripts/batch_cost.py" --spike "$before" --spike "$after" \
    --resident --rounds 9 --count 1 --policies fresh reuse --space 67108864 --kernels box
```

For the [payload probes](measurements/reserved-payload.jsonl), set
`--space 67109888`. This leaves 1 KiB for bookkeeping after reserving
64 MiB inside the arena. Use `--kernels bytes --width 67108864` for
a buffer holding five bytes, or `--kernels columns --width 8388608`
for one row with a single `i64` field.

### Recorded builds

The `*-times.jsonl` and `*-profiles.jsonl` files in
`measurements/` use these release builds.

| Prefix | Ordinary | Scoped |
| --- | --- | --- |
| `row` | `6553f2c94` → `a6681176d` | `6553f2c94` → `a6681176d` |
| `cursor` | | `a6681176d` → `5d05bae7b` |
| `reserve` | `a6681176d` → `72588f2d5` | `5d05bae7b` → `72588f2d5` |
| `object` (timings) | | `72588f2d5` → `ff500f32b` |
| `collector` | | `ff500f32b` → `74c4c4913` |
| `application` | `72588f2d5` | `42468f6f6` |
| `word` | `203d4e0b6` → `457f827e9` | `7f1acda10` → `457f827e9` |
| `retained` (timings) | | `7f1acda10` → `457f827e9` |
| `retained-repeat` (timings) | | `457f827e9` → `7f1acda10` |
| `overwrite` (profiles), [resident](measurements/resident.jsonl) | | `0370b7581` → `5aaad0529` |
| `fresh` (timings) | | `0370b7581` → `999d10c2b` → `5aaad0529` |
| `retained-control` (timings) | | `7f1acda10` → `0370b7581` → `5aaad0529`, then in reverse |
| [reserved-payload](measurements/reserved-payload.jsonl) | | `5aaad0529` → `f5aa35b35` |
| [region-final](measurements/region-final.jsonl) | `0370b7581` | `5aaad0529` |
| `input` | `f5aa35b35` → `646509cbe` | `f5aa35b35` → `280bdcb4d` |
| `block` | | `f5aa35b35` → `280bdcb4d` |
| `short` | `646509cbe` → `193af7aae` | `280bdcb4d` → `193af7aae` |
| [callback](measurements/callback-times.jsonl) | | `2f5e6c885` → call-time selection, then in reverse |
| [nested](measurements/nested-times.jsonl) | | SQLite handles → constant range products |
| [take](measurements/take-times.jsonl) and [profiles](measurements/take-profiles.jsonl) | | Constant range products → direct box cleanup |
| `application-control` (46 cases) | `193af7aae` | `193af7aae` |
| `application-pairs` (also compiles explicit calls with the prototype, 54 cases) | `193af7aae` | `193af7aae` |
| `report` (timings) | `347602823` with `control` | `347602823` with `control`, `simple`, `trimmed` and `focused` |

For `input`, `block` and `short`, profiles compare two builds. Timing
runs repeat them in reverse order, so builds 0 and 3 use the earlier
revision and builds 1 and 2 use the later one. For `report`, all six
builds use `runtime-checks` and the pinned B13 library sources from
the migration trials.

`nested` starts with `347602823` plus selected SQLite handles.
Builds 1 and 2 also reserve the product of constant range lengths.
Builds 0 and 3 use the first version. Run `--policies reuse budget
--kernels multi single --count 200000 --rounds 24`.

`take` starts from that reservation change. Four builds compare
the base, a separate one-word box constructor, both constructor and
cleanup changes, and just the cleanup change. Profiles label them
0 to 3. Timings repeat the builds in reverse order as 4 to 7, with
`C` and `C-repeat` for the C control. Compare 0 and 7 with 3 and 4 for
the retained change. Only the two intermediate variants need the
discarded constructor experiment. Run `--policies reuse --kernels
box boxes --count 4000 --rounds 32` and `--policies system budget
pool fresh --kernels box --count 1000 --rounds 20`. For profiles use
`--policies reuse budget --kernels box boxes --profile`.

The recorded runs used Linux 7.3.8 on an AMD Ryzen 7 7840HS, Rust
1.100.1, Python 3.15.3, perf 7.3.9, Valgrind 3.28.1, GNU binutils 2.47
and strace 7.3. The release builds disabled Cargo incremental compilation.
