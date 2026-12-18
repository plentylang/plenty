# Scoped allocator experiment

This is a compiler experiment for B13. Start with the
[proposal](../../book/src/proposals/scoped-allocators.md)
and [evidence](../../book/src/proposals/scoped-allocators/evidence.md).
The ordinary compiler does not enable these rules. Only the opt-in driver
runs the extra pass over Plenty's typed ownership operations. It covers
closed programs with a small set of audited library contracts.

## Run a case

From the repository root, build the opt-in driver and run a native example.

```sh
cargo build --locked --example scoped_alloc --features scoped-alloc-spike
driver=${CARGO_TARGET_DIR:-target}/debug/examples/scoped_alloc
inputs=experiments/scoped-allocators/cases
"$driver" --check "$inputs/basic.arena"
"$driver" "$inputs/basic.arena" -o target/scoped-basic
target/scoped-basic
"$driver" --package-graph "$inputs/packages/graph.toml" \
    "$inputs/packages/app/main.arena" -o target/scoped-package
target/scoped-package
```

`"$driver" --check "$inputs/escapes.arena"` should fail. The error payload
would outlive its provider. Compare `diagnostic.arena`, which first captures
the caller's policy for the diagnostic.

Run the proof, native output, grant balance and diagnostic assertions together.

```sh
cargo test --locked --features scoped-alloc-spike --lib --test integration \
    -- scoped_alloc ownership::scoped::
```

`just test` includes these checks through `--all-features` and injects a
failed worker start. The driver accepts `--fast-compile` for debugging.
Pass `--shared` to share the same body between callers at the root
and under a selected allocator.

The verification script checks and builds each example in all three modes,
then compares native output. It removes cleanup operations or changes
inputs in a temporary directory, including the package graph. Each edited
case must produce the same lifetime diagnostic in all six checks and builds
and leave no executable. On Linux, add `--memcheck` to check optimized
and fast-compile binaries under Valgrind for errors, definite leaks and
indirect leaks. Each example has its own temporary directory. The
default is one example at a time. Use `--jobs` to check several at once.

```sh
cargo build --locked --release --example scoped_alloc --features scoped-alloc-spike
python3 -B experiments/scoped-allocators/verify.py --memcheck --jobs 4
```

## Follow an allocation

- `loader.rs` checks the entry and its dependencies for uses of the
  experiment. It loads `support.inc` in its own module when needed.
  `bump`, `budget`, `pool`, `trace` and `spare` introduce controlled owners. Compare
  `tracked_share.arena` and `retained.arena` for shares of a controlled
  owner and ordinary B13 handles. `nested_copy.arena` rebuilds two rows
  and exercises every refusal during detachment.
- `provider_state.arena` separates the source of a child's label from
  its registration parent. Move `drop(names)` or `drop(parent)` just
  above `drop(child)`. The checker follows the setup code in `support.inc`
  to identify what the child retains on that path.
- `packages/app/pipeline.arena` captures the caller's policy across two
  scratch scopes. Run it with the package graph above. Change
  `names[0][:]?` to `names[0]` in `packages/helper/lib.plenty` to see
  the caller's early drop fail on `report.value.title`. The verification
  script also moves `process` across the package boundary and repeats
  both field edits. The complete trace must match after the move.
- `report.arena` runs URL parsing, Counter ranking and JSON encoding
  under one provider. Change `Result[bool,` to `Result[str,` and
  `Ok(correct)` to `Ok(encoded)` to keep a dependency in `result.Ok`.
- `url_codec.arena` encodes and decodes bytes and text, normalizes
  query pairs and writes a URL. Remove `drop(result)` to retain the
  last string in `result.Ok.0`. Compare the independent errors in
  `url_errors.arena`.
- `url_storage.arena` separates temporary buffers, pairs and decoded
  fields. Change `destination.decode_text` to `self.rows.decode_text`
  to keep the list provider alive through `last.key`. The user helper
  and a library local both use the name `pairs`. The loader records
  which uses resolve to local bindings before the routing pass.
- `counter_storage.arena` sets separate providers for the dictionary,
  keys and ranking. Change `{7}` to `{8}` in the second insertion to
  retain both keys. In `counter_errors.arena` move `drop(keys)` above
  `match added` to see which error holds the submitted key.
- `counter_update.arena` retries from the first unapplied input. Move
  `drop(names)` just after `drop(input)` to see which key outlives the
  list. A failed update can keep that key in the table too.
- `ranking_storage.arena` supplies result storage and inherits sort
  workspace. Change `self.rows.list_with_capacity[T](capacity)` to
  `list[T].with_capacity(capacity)` to see `best` keep `scratch` alive.
- `sort_storage.arena` checks refusals and a string extracted after
  sorting. Compare `sort_error.arena` and `sort_callback.arena`. Removing
  `drop(result)` keeps the original name or a new message through the
  same `result.Err.str` field.
- `sort_subset.arena` permutes the middle two rows. Change `pop(0)`
  to `pop(2)` to retain a possible dependency. In `sorted_copy.arena`
  remove `drop(result)` to see where `sorted` acquired the new buffer.
- `borrowed_variant.arena` matches a row after swapping with an unknown
  index. Removing `drop(kept)` keeps a possible share of the label.
- `sqlite_values.arena` compares fresh reads and buffer reuse. Remove
  `drop(result)` to keep a copied blob alive or `drop(image)` to keep
  the destination across a failed append and retry.
- `sqlite_rows.arena` decodes two rows through a generic list factory.
  Remove `drop(photo)` to keep the extracted blob alive. Put `list[T]()`
  inside `with system():` to make that blob independent of the caller.
- `kv_storage.arena` chooses the provider by byte count. The verification
  script moves the storage method into another package. Retaining the
  value after the scan points to the second branch in that method.
- `json_chunks.arena` splits a Unicode escape across two calls to
  `feed`. Remove `drop(row)` to see how the original tuple keeps
  copies of all three events. `json_progress.arena` contrasts a
  retryable buffer refusal with failure while publishing a number.
  In `event_copies.arena` remove `second = first` after the call to
  `put` to keep a possible string in the second event.
- `json_roundtrip.arena` refuses all 29 parser and eight encoder
  requests in turn. `json_extract.arena` moves a string out of an
  array in an object. Replace `saved[:]?` with `saved` to see the
  shared backing prevent release. In `json_scalars.arena` replace
  `Json.Int(value)` with `Json.Text(value)` to keep a string alive.
- `json_storage.arena` puts encoder buffers and text in separate
  providers. Change `self.strings.decode_text` to `self.buffers.decode_text`
  to make the workspace escape. Remove `drop(first)` or `drop(last)`
  to see which chunk outlives the encoder.
- `channels.arena` uses the same storage adapter with JSON, formatting
  and URL parsing. Reverse `count == 0` to exchange the formatter's two
  buffer providers. Remove `drop(path)` to see which decoder supplied it.
- `json_writer.arena` delivers one byte, fails and retries the remaining
  three. Remove `writer.saved = ""` to see how `json.write_pending`
  can leave the destination holding a share even on failure.
- `writer_receipt.arena` selects storage across a generic writer call.
  The verification script moves the writer into a package and compares
  the whole trace. Removing `drop(receipt)` identifies both the call in
  the application and the allocation in the dependency.
- `format_roles.arena` gives a writer, its field conversions and its
  final string separate providers. Select `workspace` in place of
  `destination` to see `text` prevent the early drop. Removing
  `drop(output)` keeps `output.writer.data` live instead.
- `format_spec.arena` renders a Unicode label with a dynamic fill,
  alignment and width. On success both `result.Ok` and the matched
  `text` keep the output alive. On an invalid specification the
  caller can release the provider before printing the error.
- `quoted_key.arena` compares a live-byte budget with a bump region.
  The same 48-byte key fits a 976-byte budget twice. A 3,680-byte
  region can build it once. Change `record 7/True` in the lookup to
  `record 7/False` to keep the stored key live.
  Compare the exact budget with the one-byte-short budget.
- Compare `nested_slice.arena` and `shared_slice.arena`. Removing a
  copied numeric row transfers its destination policy. Removing a
  shared string can release both outer lists and keep a third provider
  live. `byte_slice.arena` follows a byte buffer through refused growth
  and retry under another selection.
- In `byte_owners.arena` remove `drop(next)` to see that `empty_like`
  retains the original provider. Removing `drop(data)` or `drop(text)`
  identifies the provider selected for the list or string. Compare
  `byte_converter.arena` and `byte_errors.arena` for strict and lossy
  decoding and the order of validation and allocation.
- In `trim.arena` change `lines[1:-1]` to `lines[1:]` to keep a separator
  alive. In `copied_record.arena` move `drop(keys)` above `pop`, then
  try moving `drop(text)` there instead. The paths in the two diagnostics
  distinguish the stored key from the label inside the boxed row.
- `view_reads.arena` indexes a shared view and uses `get_ref` on a
  second view. Change `-3` to `-2` to select the first string in place
  of the independent fallback.
- `plan.rs` finds paths to fresh allocations, including cycles. `rewrite.rs`
  routes policies through ordinary calls, function values, closures, workers
  and generators. The frontend resolves the receiver before adapting a
  method. Try `methods.arena` and `packages/app/defaults.arena` for
  receiver writes and allocation in omitted arguments. `protocol.arena`
  covers ordinary and generic methods with declared protocol signatures.
- `src/ownership/scoped.rs` starts the proof at `main` after ordinary
  certification. In `src/ownership/scoped/`, `control.rs` follows typed
  branches and cleanup. `memory.rs` checks releases against live places,
  including pending operands. Compare `initializer.arena` and `hook.arena`
  for partial construction and destructor order.
- `facts.rs` and `lists.rs` model destruction rights, backing and ordered
  suffixes. `copies.rs` follows slices and structural copies. `ranges.rs`
  recovers the length after a counted loop. Compare
  `long_range.arena` with the two filters in `filtered.arena`. Change
  `i == 22` to `i == 21` and the last position moves from 40 to 41.
  In `capped.arena` one list limits the growth of another. Replacing
  `break` with `continue` keeps the same trace. Changing `i > 50` to
  `i > 20` moves the last position from 24 to 19.
- `tables.rs` distinguishes stored keys, values and membership. See
  `key_transfer.arena`, `borrowed_rows.arena` and `set_transfer.arena`.
  In `padded_key.arena` a successful lookup releases the stored key.
  Removing a space in the query leaves that key in the table.
- `calls.rs` infers reusable effects relative to argument identities.
  `contracts.rs` is the explicit library boundary.
- Compare `boxed.arena` and `retry_box.arena` for refusal during ordinary
  and explicit box construction. `box_error.arena` tests propagation,
  `box_owner.arena` exercises cleanup order and `shared.arena` keeps
  selected contents alive through a second handle.
- `generators.rs` tracks yielded items and writes to borrowed destinations.
  Compare `yield_order.arena`, `resume_branch.arena` and `consume.arena`.
  In `exhaustion.arena`, insert `break` just after `print(i)?`. Receiving
  the last item leaves a row that completion would have removed.
- `suspension.rs` covers closure captures, worker start failure, explicit
  join and automatic finish. See `worker_start.arena` and `cancellation.arena`.
- `cases/` contains executable inputs. `tests/test_scoped_alloc.rs` also
  checks premature releases, conservative rejections and the order of native
  events. The tracing provider encodes request identity in the size of
  each block so the harness can check matching releases and bytes at
  every reclamation point. It also checks creation and destruction even
  for providers without grants. Balanced block counts alone can miss a
  retained handle.

## Reproduce the cost comparison

On Linux x86-64, install `taskset`, `perf`, Valgrind and GNU binutils.
Use an allowed logical CPU on an idle machine. Omit `--cpu 4` to select
the first available CPU. The optional `--trace-slabs` requires `strace`
and permission to trace a child process.

```sh
cargo build --locked --release --bin plenty
cargo build --locked --release --features scoped-alloc-spike --example scoped_alloc
python3 -B experiments/scoped-allocators/bench.py \
    --cpu 4 --iterations 500000 --rounds 24 --trace-slabs
python3 -B experiments/scoped-allocators/bench.py \
    --report --cpu 4 --iterations 20000 --rounds 24 --trace-slabs
python3 -B experiments/scoped-allocators/bench.py --check-helpers --rounds 24
```

Each JSON line records one case, including all measured compile and run
times. The script disables the function cache, rotates the order after
each round and discards a warmup. The `threaded` and `inherited` cases
use the same literal and budget. They differ in who passes the policy
and where selection occurs. The `shared` and `mixed` cases run the same
source with and without specialization. Both compilers read the same
two B13 control files during timing. The script checks the resulting
executables byte for byte.
Inspect generated programs and profiles
in `target/scoped-alloc-bench/`. The `.loops` and `.sites` files show loop
bodies and executed atomic instructions. The allocation and atomic rates
subtract counts for 100 iterations from counts for 200 and divide by 100.
Check the instruction patterns and `.maps` traces again if the architecture,
provider layout or small-pool implementation changes. Massif measures
requested heap separately from mapped slabs.

`--report` uses the input setup and result checks in `report.arena`.
It replaces the refusal sweep with repeated calls, including both
ordinary and explicit controls. The explicit form passes the budget
to all three `*_in` operations. The inherited form selects it around
the helper call. The programs exit with status 1 on a wrong result.
Inspect the sources and profiles under `target/scoped-alloc-bench/report/`.

`--check-helpers` isolates the proof's handling of repeated calls.
Each generated function applies its predecessor twice to a number.
The benchmark runs only the two compilers' `--check` paths. It never
executes the exponentially large call tree.

The [factory runs](measurements/factories.jsonl),
[report runs](measurements/report.jsonl) and
[helper checks](measurements/helpers.jsonl)
are the raw samples for the published measurements. The host ran Linux
7.3.8 on an AMD Ryzen 7 7840HS with Rust 1.100.1, Python 3.15.3, perf 7.3.9,
Valgrind 3.28.1, GNU binutils 2.47 and strace 7.3. The compiler builds
disabled Cargo incremental compilation. The timed Plenty builds disabled
the function cache. The script collected mapping traces on the same
200-iteration executables after profiling.
