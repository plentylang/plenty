# Scoped allocator evidence

The [design decision](../scoped-allocators.md) rests on a compiler experiment
in `experiments/scoped-allocators/`. Its README gives commands and inputs.
The feature `scoped-alloc-spike` builds a separate driver. The ordinary
compiler and the standard library expose no new allocator operations.

## What the proof sees

The opt-in frontend resolves packages, computes which calls need a policy
and lowers the program. Ordinary type, ownership, borrow and worker checks
run first. `src/ownership/scoped.rs` then starts at `main` and follows the
typed operations used for native code generation, including hidden slots
and cleanup. The earlier prototype walked user syntax before typing.

### What changes each fact

- A construction introduces an identity and the right to destroy it. A move
  transfers that right. Storage, handles, child providers and active selections
  can each require the identity. The facts exist only in the compiler.
- Calls renumber identities according to argument order, preserving aliases.
  Equivalent inputs share a summary across callers. The checker binds the
  summary back to the caller's identities and creates distinct identities for
  newly returned arenas. Diagnostic sites travel separately.
- A summary records possible releases, yielded items, returned payloads and
  writes to mutable arguments and captures. A success and an error can have
  different writes. Matching a result preserves that distinction. Discarding
  it can require the union of both outcomes.
- The callee checks each destruction against its own live values, including
  the current contents of exclusive arguments. The caller checks the rest
  of its frame. In `finish.arena` the callee clears `both.xs` and then drops
  the allocator. Reversing the operations fails inside the helper. Putting
  another dependent list in `both.live` fails at the call.
- Class and tuple fields release in declaration order. Pending operands,
  locals and closure captures release in reverse order. A failure during
  construction can therefore require a different proof from a completed
  record. An error crossing `?` counts as an escaping value during cleanup.

The checker joins loop back edges and computes recursive effects until
stable. It keeps at most 64 cached input shapes per function. It rejects a
proof exceeding 48 active calls, 32 recursive passes, 64 loop passes, 64
simultaneous alternatives at a join or 500,000 operation visits. Reaching a
limit gives no permission to destroy the arena.

The `independent.arena` example reselects scratch to build an index after
parsing. Returning `source[index[0]]` in place of independently formatting
the name changes the proof even with the same signature.

```text
cannot destroy allocator `scratch` during explicit drop: `result.name` depends on it
  … allocator selected here
  … storage acquired here
  … `transform` returned this backing
  drop the dependent owner first or construct independent output
```

### What the compiler can discharge

A list separates its buffer from its contents. The last eight items have
individual facts. Earlier items share a dependency set and a count when
known. Removing the last item in the prefix transfers its dependencies to
the result. Clearing the list releases its contents and keeps its provider.

For a range of up to eight iterations, the checker follows the compiler's
countdown while every path back to the loop decrements it. It keeps early
exits separate. A longer loop can lose the count, but an item appended
after it can be removed or replaced using a position relative to the end.

A dictionary tracks up to eight dependent values by integer, Boolean or
short literal text key. Equal text in separate instructions can have
different literal IDs, so the proof compares contents. It keeps the backing
of keys, unknown entries and overflow together. Replacing an equal key
releases the old value and retains the original key. A lookup or removal
must also consider the combined dependencies, since an unknown key could
match the query. A text literal up to 64 bytes also has a known scalar
count for `len` and a byte count for `byte_len`.

| Independent check | Cases | What was compared |
| --- | ---: | --- |
| Small lists | 1,296 | Typed edits on three nested lists with three choices of backing per list and two choices of early drop. All 436 valid drops passed and all 860 invalid drops failed. |
| Unknown prefix | 31,752 | Concrete lists with different prefix lengths, mixed backing, known and unknown indices and out-of-range pops. The proof must cover every surviving and transferred dependency. |
| Counted prefix | 4,218 | Split a list of up to 17 distinct identities at every position and extend the first half with the second. Compare removal, reinsertion and replacement against a vector, including both index directions. |
| Dictionary values | 512 | Compare two inserts and a pop with a concrete ordered map. Retain the table or the popped item. Known keys must be exact. For unknown keys the proof must cover every possible equality pattern. |
| Range count | 3,468 | Compare direct iteration with the inferred count or the decision to widen, using both directions, empty and non-divisible ranges. Separate tests cover integer extremes. |

All ten safe controls rejected by the syntax prototype now pass both
ordinary checking and the experiment. They cover recursion, a function
value, a callback, a closure, a generator, a joined worker, safe field
order, relocation, a final insertion after a loop and a dead conditional.

All five follow-up controls now pass. They cover removing the first of
nine items, a dead branch tested against an empty list's length,
`xs.pop(8)` after a loop and a final append, `table.pop(7)` on the only
entry and `xs.pop(len(""))`. These particular controls say little about
rejection rates in applications. Two variations show where the same
operations need a rewrite.

| Rejected edit | What remains unknown | Accepted equivalent in this example |
| --- | --- | --- |
| `xs.pop(40)` after 40 loop iterations and one final append | The final count after widening | `xs.pop()` |
| Removing `"item7"` with `table.pop(f"item{7}"?)` | Equality between formatted text and a literal | `table.pop("item7")`, which also avoids allocating the query |

The proof rejects a merge that would erase a destruction right. It also
excludes user-defined methods and destructors, unknown library effects,
foreign calls, unresolved indirect targets, mutable generator arguments
and transferring an arena in a yield. A closed set of adapters supplies
trusted facts for the prelude, generated formatting and selected library
operations. Those facts have no independently checked interface for
separate compilation.

### Why checking the lowered program matters

- A refused reservation for `[values]` skips the move of `values`. Dropping
  the failed result leaves the source responsible for cleanup. A later
  failure in an element has a different live prefix. In a three-name
  comprehension, refusal at request ten exposed two hidden display
  handles missing from context cleanup. The experimental lowering now
  reserves both slots before generating the element's error exit. The
  inner provider is destroyed before the outer one.
- A dictionary's `get(key, fallback)` and a store's `get(table, key)` have
  the same arity. The frontend resolves the receiver before changing the
  method. A dictionary can return shared backing from the stored value
  or the fallback. A store can make an independent copy.
- In `table.arena` a helper removes the first value, allowing its provider
  to be destroyed with a second entry live. Replacing that entry permits
  release of the second provider. In `stored_key.arena` the original text
  key survives replacement by an equal literal. Its final grant is released
  only when the dictionary is cleared.
- A list display and `list[i64]()` used to take different paths. Displays,
  constructors and collectors now select at the same point, including
  empty owners first grown after selection. `str.repr` and `str.from` use
  selected formatting. Fourteen comparisons with ordinary conversions
  reproduced the same text.
- An explicit borrowed method receiver can delay teardown even when all
  grants balance. With the ordinary compiler, `(&a).list_with_capacity`
  lost 280 bytes including indirect storage in a reduced Valgrind case.
  Calling the method on `a` released everything. The experiment preserves
  the receiver place and rejects materialising a dependent class through
  such a borrow. The underlying compiler defect is tracked separately as
  issue #1108.

## Native results

The 64 runnable cases produced identical output in the default,
`--fast-compile` and `--shared` builds. The remaining case, `escapes.arena`,
produced the same diagnostic in all three. Valgrind Memcheck found no
errors or definite or indirect leaks in the 128 default and fast-compile
runs. These checks cover only the tested inputs.

The counting parent logs its grants and releases. It pads extents to encode
the low six bits of a sequence number. The harness requires a unique live
extent per label and matches every release, maintaining both outstanding
block and byte counts. The zero baseline is taken after parent setup. A
trace collision fails the test. The tests also require a destructor event
for every provider that granted storage.

- Across 1,000 explicit drops each bump arena receives three parent grants
  covering its region and provider registration. All three are returned by
  the next statement. Six other paths run 1,000 times each, covering ordinary
  scope exit, early return, refusal at each of the three setup requests and
  failure during subsequent work. The caller checks after propagation.
- A nested tracing provider releases the children's storage and runs its
  destructor before its arena returns the backing. Moving a local arena and
  forcing growth works with cleanup on both outcomes. A retained budget
  survives relocation of its handle in a growing list, destruction of that
  list and further growth of the dependent value.
- A 1 MiB bump arena completed 117 iterations making and dropping a 512-element
  `i64` comprehension before refusal. Its old growth buffers remain charged.
  An 8 KiB pool with 32 block slots reused storage for 500 small literals
  after nine parent setup grants.
- Three interpolated names cost 21 requests in scratch, three for the outer
  list and six per name. An ordinary copy under output used three requests.
  The three scratch text blocks survived until the copy was destroyed.
  Detachment cost six requests in output. Refusing
  request five cleaned up the partial copy and left the original printable.
  A separate package's ordinary formatting and generic list helper used ten
  grants. Refusing request two released the first and propagated the error.

### Calls, suspension and cancellation

- `branch_callback.arena` chooses between an inheriting target and a target
  that explicitly selects the system. The first path makes three requests
  in A and three in B. The second makes none in either. The proof checks
  both possibilities. In `mixed_callback.arena` the same generic function
  invokes a named function under B and a closure created under A. The
  closure returns A-backed data.
- `capture_pair.arena` writes to two borrowed lists. Refusing request eight
  while producing the second string leaves the first write in the caller.
  Discarding the status does not discharge that dependency.
- `generator_list.arena` makes six requests for two yielded lists in A
  and three for the collector in B. After the last resume, clearing the
  collector permits destruction of A. The empty collector keeps B live.
  `row_collect.arena` also covers transferring nested owners from an
  ordinary list through the compiler's row cursor.
- `worker_start.arena` has a worker that releases the list before its
  provider. Injecting a failed start bypasses that code. The runtime
  releases the arguments in reverse order, so only one argument order
  works on both paths. In `cancellation.arena` the worker publishes a
  result *after* observing cancellation. Both forms of join preserve
  that write. The caller must clear the destination before reclamation.

### Library contracts

The tested ordinary and explicit routes produced identical provider traces
for the corresponding calls. The routing adapters call the audited B13
implementations. They do not establish coverage for all overloads or for
arbitrary library internals.

The refusal sweep failed each successive request in URL parsing (3), Counter
ranking (7), JSON text encoding (7) and a comprehension formatting three
names (21). All 38 attempts returned an error, released every successful
grant and reached the baseline before the next attempt. Explicit selection
matched the traces for the three library operations. A separate sweep
refused each of nine requests for empty, sized and range-based lists and
22 for two text conversions. All 31 errors propagated and all 267 grants
made before those refusals returned to the parent.

| Case | Observation |
| --- | --- |
| [URL](../../design/stdlib/url.md) | Two helper calls reached parsing. Three component grants succeeded. Refusal on the first request returned an error. |
| [Counter](../../design/stdlib/collections.md) | Ranking 40 keys down to 20 used three heap requests, three result requests and one stable-sort workspace request. Refusing the seventh cleaned up the result. A string key survived destruction of the Counter until the ranking was dropped. Construction under an override is unsupported. |
| [JSON](../../design/stdlib/json.md) | Encoding to bytes took six grants, text seven. Refusing the text conversion propagated an error. A separately configured encoder refused the replacement in `take` at request five, preserved one pending byte and succeeded at six. `write_pending` used a cursor with its own two writer grants. |
| [SQLite](../../design/stdlib/sqlite-rows.md) | Fresh collection of two TEXT/BLOB rows used nine grants. Existing-list refusal at six released the partial row. With a pre-existing A row in a B list, refusal at ten preserved that row and one complete new row. Retry appended only the pending row. Clearing discharged A while B remained live. A surviving name also blocks release. |
| [Key-value reads](../../design/stdlib/kv.md) | With a limit of one, A granted two key requests then refused the value. Both grants returned before A was dropped. B granted four requests for the same row. Either buffer blocks destruction of B. A successful lookup used two grants. A missing key and the exhausted scan made zero grants. |

SQLite serialization certification rejects a general tracing callback.
The row tests use a bounded adapter bootstrapped from system blocks. It logs
grants, refusals and releases using scalar labels. No certification, worker
or allocator admission rule was relaxed.

## Repeated direct calls

The first checker expanded every call independently. A synthetic program
defines `f0(x) = x`, then `fN(x) = fN-1(fN-1(x))`. The source grows linearly.
At depth 15, checking took 24.21 ms. At depth 16, just 692 source bytes
exhausted the 100,000-visit limit. These were release builds with seven
measured checks after warmup.

The typed checker took 2.7025 ms and 2.572 ms at those depths. Depth 24
took 2.7625 ms against 2.893 ms for ordinary checking. These are medians
of 24 interleaved checks from `bench.py --check-helpers`, including process
startup. The compiler never executed the tree. A separate unit test passes
a list with a backing dependency through the same pattern at depth 20.
It checks that the 21 functions each need just one cached effect.

## Cost of a synchronous call tree

On an AMD Ryzen 7 7840HS, Linux x86-64, release compilers built from
`0558a16e2` plus the typed experiment compiled a helper chain producing a
four-item `list[i64]` 500,000 times. All executables checked the final value.
`bench.py` rotated the order for 24 measured batches after warmup.
Execution was pinned to logical CPU 4. Compilation included linking with
`PLENTY_CACHE=off`. Times are medians with minimum and maximum in milliseconds.
Given identical input paths, both compilers produced byte-identical
executables for the ordinary and explicit B13 controls.

| Case | Compile | Run | Text bytes | File bytes |
| --- | ---: | ---: | ---: | ---: |
| Ordinary B13 | 41.76 (38.85–44.99) | 76.26 (74.25–80.73) | 175,919 | 189,192 |
| Ordinary experimental driver | 41.01 (38.30–44.98) | 75.08 (71.70–79.35) | 175,919 | 189,192 |
| Explicit B13 budget | 79.58 (74.96–88.96) | 340.49 (332.41–403.80) | 202,138 | 217,488 |
| Same explicit source in driver | 82.93 (78.64–97.47) | 344.11 (335.27–443.60) | 202,138 | 217,488 |
| Explicit parameter and selected literal | 82.01 (75.68–105.86) | 364.43 (358.75–378.24) | 203,554 | 219,144 |
| Inherited budget | 82.62 (78.54–97.15) | 362.64 (353.41–383.70) | 203,858 | 219,432 |
| Mixed callers, shared body | 83.68 (77.67–91.95) | 101.75 (98.62–113.19) | 205,746 | 221,336 |
| Mixed callers, specialized | 83.11 (79.98–91.93) | 75.72 (72.20–82.72) | 206,326 | 221,920 |

The B13 budget version reserves a list and appends four items. The two
selected literal versions use the same controlled budget. One passes
the provider down explicitly and selects it inside the factory. The other
selects it in the loop and inherits it through both calls. Moving selection
out to the caller added 304 text bytes. Inherited selection took 0.5%
less time at the median and won 13 of 24 pairs. At the earlier checkpoint
it took about 5% longer. The two forms differ by only three instructions
per iteration. These runs give no consistent speed advantage to either form.

The mixed cases call the same helper once under a budget, then repeatedly
from the system root. Splitting those paths added 580 text bytes and avoided
three per-iteration system heap calls. Specialization reduced median time
by 25.6% and beat the shared body in all 24 paired batches.

| Case | User instructions / iteration | Heap calls / bytes | Retains / releases | Provider lock entries |
| --- | ---: | ---: | ---: | ---: |
| Ordinary in either driver | 3,038 | 0 / 0 | 1 / 1 | 0 |
| Explicit budget in either driver | 8,005 | 3 / 584 | 4 / 10 | 6 |
| Explicit parameter and selected literal | 8,217 | 3 / 584 | 5 / 11 | 6 |
| Inherited budget | 8,214 | 3 / 584 | 5 / 11 | 6 |
| Mixed shared | 3,731 | 3 / 448 | 1 / 4 | 0 |
| Mixed specialized | 3,043 | 0 / 0 | 1 / 1 | 0 |

`perf stat` counted the full program. The other rates subtract 100-iteration
from 200-iteration Memcheck and Callgrind runs. Matched x86-64 atomic sites
include collection, block and provider counts. Releasing an initial reference
has no matching retain. Both literal versions add one aggregate retain and
release relative to reserved appends. This experiment elides no reference
counting.

Massif observed peak requested heap of 1,056 bytes on the ordinary and mixed
specialized paths and 1,024 elsewhere, including a 1,024-byte runtime output
buffer at exit. Separate mapping traces found two retained 64 KiB pool slabs
on the ordinary and mixed specialized paths and none on the others. Those
slabs explain how repeated construction can avoid heap calls after setup.
These observations measure heap requests and mapped capacity separately.
They cannot predict RSS, larger package compilation costs or a workload's
maximum useful arena size.
