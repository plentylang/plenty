# Scoped allocator experiment

The [proposal](../../book/src/proposals/scoped-allocators.md) separates
choosing a default from reclaiming a scratch arena. The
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
"$driver" --check "$inputs/selection.arena"
"$driver" "$inputs/selection.arena" -o "$out/selection"
"$out/selection"
"$driver" "$inputs/scratch_promote.arena" -o "$out/promote"
"$out/promote"
"$driver" --package-graph "$inputs/packages/graph.toml" \
    "$inputs/packages/app/pipeline.arena" -o "$out/pipeline"
"$out/pipeline"
```

In `selection.arena`, look for a grant **after** `outside`. The list
continues to use its original provider even after the explicit handle
is gone. In `scratch_promote.arena` and `packages/app/pipeline.arena`,
look for the first three parent grants to be released **before**
`outside`. The output owns the remaining blocks. The runs that refuse a
request check setup, partially built results and final cleanup.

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
moves definitions into a separate package, changes the pipeline to share
text and checks intentional errors in temporary copies. Each rejected
input must give the same diagnostic in all check and build modes and
leave no executable. On Linux, `--memcheck` also runs the optimized and
fast builds under Valgrind, checking errors and definite or indirect
leaks. Omit that option to run without Valgrind.

## Follow the implementation

- `loader.rs` loads `support.inc` in a private module when the application
  or a package needs the experiment. `plan.rs` finds calls that need the
  current default. `rewrite.rs` threads a borrowed provider through these
  calls and adapts supported operations. Compare `basic.arena`,
  `methods.arena`, `packages/app/defaults.arena` and `protocol.arena`.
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
  `scratch_budget.arena` keeps eight titles under a single byte limit.
  `scratch_growth.arena` retries the first append to an empty promoted list.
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
the extra copy operation available to the experiment. Only `scoped_alloc`
installs the experimental frontend.

```sh
cargo build --locked --release --features scoped-alloc-spike \
    --bin plenty --example scoped_alloc
bench=experiments/scoped-allocators/bench.py
python3 -B "$bench" --scratch --cpu 4 --iterations 50000 --rounds 24 --trace-slabs
python3 -B "$bench" --cpu 4 --iterations 500000 --rounds 24 --trace-slabs
python3 -B "$bench" --report --cpu 4 --iterations 20000 --rounds 24 --trace-slabs
python3 -B "$bench" --check-helpers --rounds 24
```

- [Scratch](measurements/scratch.jsonl) counts four rows, then compares
  retaining the list, rebuilding it by hand and promoting it. The rows
  share one non-inline string.
- [Factories](measurements/factories.jsonl) isolates the cost of passing
  a policy through a helper. [Reports](measurements/report.jsonl) uses
  URL parsing, Counter ranking and JSON encoding. The two drivers must
  emit byte-identical executables for the same ordinary and explicit
  control sources in each workload.
- [Helper checks](measurements/helpers.jsonl) run `--check` on a linear
  sequence of functions, each calling its predecessor twice. To include
  the earlier checker, add `--previous PATH` with a release driver built
  at `20debbbf3`. The programs are never executed.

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
