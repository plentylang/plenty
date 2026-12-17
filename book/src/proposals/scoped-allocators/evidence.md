# Scoped allocator evidence

The [design decision](../scoped-allocators.md) rests on a compiler experiment
in `experiments/scoped-allocators/`. Its README gives commands and inputs.
The feature `scoped-alloc-spike` builds a separate driver. The ordinary
compiler and the standard library expose no new allocator operations.

## What the proof sees

The driver resolves packages, interprets reachable user syntax abstractly
from `main`, then rewrites accepted programs for normal Plenty checking and
native code generation. It uses a closed set of library contracts. This is
a test of feasibility before typing, with no general soundness claim.

- Each construction creates an identity and a local cleanup obligation.
  A move transfers both to a different slot. A child keeps its parent live.
  Slots include active selections, match temporaries and captured policies.
- A value separates storage needed by the owner from what its fields and
  elements retain. Tuples, records and the two `Result` variants have separate
  paths. Small lists track up to eight elements exactly. Uncertain positions,
  longer lists and comprehensions use a union. `clear` discharges tracked
  elements while preserving the outer owner.
- Direct calls use the actual arguments and current policy. Each function
  caches its most recent summary, keyed by the full argument facts, policy
  and evidence sites. A hit also marks any new caller path needing the
  implicit argument. Summaries carry returned payloads and writes to mutable
  arguments on success and error separately. Branches join possible origins. Loop analysis
  includes zero iterations, back edges, `break` and `continue`. It stops
  conservatively at 64 iterations, 48 nested calls or 100,000 statement visits.
- Destruction checks run before states merge. Diagnostics name the owner,
  the dependent path, the allocation and selection sites and a propagation
  step when available. They distinguish known retention from a possible
  dependency. No runtime test of a reference count authorizes a drop.

The `independent.arena` example reselects scratch to build an index after
parsing. Changing the transform from formatting an independent name to
returning `source[index[0]]` changes the proof even with the same signature.

```text
cannot destroy allocator `scratch` during explicit drop: `result.name` depends on it
  … allocator selected here
  … storage acquired here
  … `transform` returned this backing
  drop the dependent owner first or construct independent output
```

Failure ordering mattered. In `[values]` a failed initial reservation skips
the move of `values`. Dropping the failed result leaves `values` responsible
for cleanup. An earlier analysis accepted the parent's destruction here.
A refusing native test demonstrated the delayed release. The checker now
includes the state before reservation and after each possible prefix.

Identical method names also hid different effects. A two-argument
`table.get(key, fallback)` can retain a stored string or the fallback.
Treating it as a fresh key-value store read let a string survive an
accepted drop. A native trace showed its final block returning after the
drop. The pass now follows the receiver from its constructor, joins both
dictionary alternatives and rewrites only verified store lookups. It
rejects an ambiguous receiver or conflicting uses of one generic call site.

A separate test enumerates three storage choices for a list and each of
three nested lists, eight edits and two possible early drops. The expected
answer comes directly from the positions left alive after each edit.
All 1,296 decisions agreed, with 436 accepted drops and 860 rejections.
This tests the static pass alone. Native cases cover the corresponding
operations and cleanup ordering.

### Where conservatism costs

The tests run ten deliberately difficult controls through ordinary Plenty
checking, substituting a retained budget for the controlled one where needed.
All ten are valid controls and rejected by the experiment. This sample measures
specific gaps, not their frequency in applications.

| Safe controls | Count | What would recover precision |
| --- | ---: | --- |
| Pure recursion, function value, callback, closure | 4 | Fixed points and checked effects for arguments and captures |
| Suspended producer, joined worker | 2 | Frame cleanup, advancement and join contracts |
| Safe field order, relocating an owner in a list | 2 | Movable sibling obligations and stable storage |
| A known last insert after a loop, an unreachable branch | 2 | A tracked suffix or a proven branch condition. Clearing or rebuilding the list also works. |

The pass rejects unsupported moves, user methods and destructors, unknown
effects, stored mutable aliases and unsupported iteration. It recognises
selected library producers, but some primitive effects still depend on
method names. Generic code is analysed in each distinct context and
checked by the real type system after rewriting. Production use would
need typed callee identities and shared summaries with the same cleanup
semantics as lowering.

## Native results

The counting parent logs its grants and releases. It pads extents to encode
the low six bits of a sequence number. The harness requires a unique live
extent per label and matches every release, maintaining both outstanding
block and byte counts. The zero baseline is taken after parent setup. A
trace collision fails the test.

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

### Library contracts

The tested ordinary and explicit routes produced identical provider traces
for the corresponding calls. The routing adapters call the audited B13
implementations. They do not establish coverage for all overloads or for
arbitrary library internals.

The refusal sweep failed each successive request in URL parsing (3), Counter
ranking (7), JSON text encoding (7) and a comprehension formatting three
names (21). All 38 attempts returned an error, released every successful
grant and reached the baseline before the next attempt. Explicit selection
matched the traces for the three library operations.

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

With summary reuse the same checks took 2.66 ms and 2.56 ms. Even depth
24 took 2.61 ms against 3.00 ms for ordinary checking. These are medians
of 24 interleaved checks from `bench.py --check-helpers` including process
startup. The compiler never executed the tree. Alternating distinct
contexts can evict each other, so the work bound remains necessary.

## Cost of a synchronous call tree

On an AMD Ryzen 7 7840HS, Linux x86-64, release compilers built from
`0558a16e2` plus the experiment compiled a helper chain producing a four-item
`list[i64]` 500,000 times. All executables checked the final value.
`bench.py` rotated the order for 24 measured batches after warmup.
Execution was pinned to logical CPU 4. Compilation included linking with
`PLENTY_CACHE=off`. Times are medians with minimum and maximum in milliseconds.
Given identical input paths, both compilers produced byte-identical
executables for the ordinary and explicit B13 controls.

| Case | Compile | Run | Text bytes | File bytes |
| --- | ---: | ---: | ---: | ---: |
| Ordinary B13 | 44.02 (38.81–51.78) | 75.19 (72.50–86.11) | 175,919 | 189,192 |
| Ordinary experimental driver | 44.30 (40.22–55.82) | 73.69 (71.52–89.52) | 175,919 | 189,192 |
| Explicit B13 budget | 83.36 (77.45–135.44) | 341.29 (334.48–415.17) | 202,138 | 217,488 |
| Same explicit source in driver | 85.78 (80.00–109.85) | 343.42 (337.75–417.65) | 202,138 | 217,488 |
| Explicit parameter and selected literal | 85.35 (80.44–108.16) | 348.67 (338.74–379.13) | 203,442 | 219,016 |
| Inherited budget | 85.73 (80.51–118.84) | 367.34 (363.39–424.54) | 203,730 | 219,320 |
| Mixed callers, shared body | 84.90 (78.36–99.00) | 101.38 (98.41–131.72) | 205,634 | 221,208 |
| Mixed callers, specialized | 86.00 (81.26–103.74) | 75.27 (73.60–81.20) | 206,214 | 221,824 |

The B13 budget version reserves a list and appends four items. The two
selected literal versions use the same controlled budget. One passes
the provider down explicitly and selects it inside the factory. The other
selects it in the loop and inherits it through both calls. Moving selection
out to the caller added 288 text bytes and about 5% to median execution
time in this run. Instruction counts differed by only three per iteration.
The measurement does not isolate a cause for the time difference.

The mixed cases call the same helper once under a budget, then repeatedly
from the system root. Splitting those paths added 580 text bytes and avoided
three per-iteration system heap calls. Here it brought median time back to
the ordinary range.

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
