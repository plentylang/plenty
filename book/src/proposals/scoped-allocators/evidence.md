# Scoped allocator evidence

**Keep the public B13 APIs.** The [two-scope design](../scoped-allocators.md)
is a better candidate for further experiments than proving the last release
of any movable arena. Scratch makes a useful guarantee in a narrower set of
programs. Selection also works on its own.

## One small string can decide whether the next job fits

`scratch_budget.arena` runs eight jobs with an 8 KiB budget. Each needs a
4 KiB bump arena and keeps a 21-byte title taken from a list. The outer
list that saves titles lives outside the budget.

| How the title leaves | What stays charged between calls | Jobs completed |
| --- | --- | ---: |
| Return the string under `with use(&arena)` | Region, state and registration | 1 |
| `return promote(title())?` inside scratch | One copy of the title per job | 8 |

The first title is a valid owner. Dropping the list and the explicit
arena handle leaves that title holding the entire arena live. The second
arena cannot fit. With promotion each job releases all three setup blocks
before the next one starts. The parent observes eight string blocks and
two budget blocks when the caller inspects the saved titles. All ten
return when the list is dropped.

This is why counting live blocks at program termination alone is
insufficient. Both runs finish at zero.

## What the compiler checks

The driver passes a hidden allocator argument along synchronous calls
that need the caller's policy. A root-only call can use ordinary code.
A mixed caller can have two versions of a helper. Lexical bindings make
restoration automatic. The compiler constructs no runtime sets of
allocator identities.

Scratch introduces an owner before any of the user's locals. It uses
ordinary reverse cleanup on every edge. The checker has three tasks.

1. For each access to a slot declared outside the block, reject a move,
   write or mutable loan. Reject captures whose type could provide a
   second path to mutable state. A read of an ordinary shared input works.
2. Check the type of the final result, each direct return and the error
   payload of every propagating `?`. Inspect all fields and variants,
   including inactive ones. Only a direct, fallible promotion can exempt
   a value that might own storage.
3. Inspect the operations inside the block and the functions they can
   reach. Visit each reachable helper once, including explicit function
   addresses, closure bodies, sort keys and armed destructors. Reject
   effects that could publish data or suspend execution.

At `20debbbf3` the old checker occupied 6,458 lines of Rust plus 1,570
lines of internal tests. The new boundary checks fit in roughly 350
lines in `experiments/scoped-allocators/scratch.rs`. This comparison
excludes selection, lowering, native copying and integration tests.
The smaller checker gives up decisions about arbitrary `drop(arena)`,
ownership transfers between arenas and the precise contents of collections.

## Where the prototype draws the line

| Program | Driver behavior | Practical alternative |
| --- | --- | --- |
| Read an input list, sort a local copy, return a count | Accepted | Use the count directly |
| Change an outer counter or append to an outer list | Rejected, even if later undone | Return a summary or promote a batch |
| Use a reader declared outside the block by mutable borrow | Rejected | Keep input immutable, or use selection for incremental work |
| Return `Nothing` as `Option[str]` or a list constructed under `with system()` | Rejected | Promote the whole value or return an index |
| Return an error with a possible text field via `?` | Rejected | Handle it locally or promote the complete `Result` |
| Promote a recursive JSON tree, a resource with custom cleanup or an array of managed elements | Rejected | Pick the fields to keep or encode the tree |
| Promote from two nested blocks with one `return` | Rejected | Promote at each boundary |

A borrow or view may refer to a local, so it cannot leave. A captured
function value could call unknown code. A known function used inside
scratch can run if the driver can check its effects. Shared mutable
handles, opaque dispatch, foreign calls, suspended generators and worker
operations are outside this model. The driver also rejects materializing a
borrowed managed class inside scratch because that lowering can omit the
receiver's cleanup. Calling a method directly on its owner works.

These choices require a closed program. The checker relies on ordinary
ownership and borrowing, the coverage of the effect checks, correct
cleanup on every edge and the runtime's implementation of structural
copying. The prototype supplies evidence for the exercised operations.
A general language guarantee would require a complete account of native
effects, callbacks, compiler-generated temporaries and new operations.

## What the native tests establish

The tracing parent records each request, grant, refusal, release and
destruction. Live grants have distinguishable extents. At a scratch
exit the driver tests look for removal of the specific setup blocks
before reading the outcome. A promoted result can own other blocks at
that point. The tests also check final bytes, block counts and provider
destruction, including providers with no grants.

| Cases in `experiments/scoped-allocators/cases/` | Observation |
| --- | --- |
| `reclaim` and `partial` | 1,000 normal exits and 6,000 attempts spanning three setup refusals, early return, normal completion and exhaustion inside the body reach the expected baseline. |
| `scratch_exits` | A local destructor runs before the first arena release on completion, `return`, `?`, `break` and `continue`. A later list uses the restored parent. |
| `scratch_promote` | Seven appearances of one shared string in a record, option, list, dictionary, box and set survive. Three of 24 parent blocks return before the caller reads the report. The output owns the other 21. Refusing each request in turn releases the entire successful prefix. |
| `scratch_errors` and `scratch_json` | Explicit success and error returns survive promotion. The parser can also reduce a recursive tree to an integer, or publish encoded text and structured errors. |
| `scratch_nested` | A first promotion goes to the enclosing scratch arena. A second goes to its parent. A nested `with system()` cannot redirect the exit copy. |
| `scratch_growth` | The first append to an empty promoted list fails through the entry parent. Retrying uses that same parent. A new list uses the later selection. |
| `packages/app/pipeline` | Moving the block to a dependency preserves the trace. Changing that package to share the title and rows preserves reclamation. An ordinary `copy` of the boxed report fails the check. |

The set case caught a real implementation error. The ordinary copy path
could retain a set member that was implicitly copyable. The promoted set
printed correctly but kept the region alive. The promotion path now
rebuilds the member too. Refusal during a nested copy must also clear any
uninitialized destination slot before dropping a partial box or table.

`scratch_shapes.arena` compares 20 variants against freshly built values,
including tuple keys, optional text, nested boxes and tables after a
deletion. Each variant runs until the first success after refusing every
request in turn. All 277 refusals released the successful prefix before
the caller saw the error. All 20 successes matched their controls.

## What selection can replace

In `report.arena` a helper parses a URL, ranks 20 keys with Counter and
encodes JSON. Inherited selection and three explicit B13 calls produce
identical grants, refusals, errors and releases. There are 17 requests
for 3,488 bytes in total, peaking at 11 live blocks and 2,280 bytes.
A 2,279-byte budget refuses the job. A 2,280-byte budget runs it twice.

The same helper works in scratch when the caller promotes its entire
`Result`. With capacities of 256, 2,048 and 3,072 bytes, the caller sees
the allocation error from URL parsing, ranking and JSON encoding
respectively. At 4,096 bytes the report succeeds. In all four runs the
parent recovers the region before the caller reads the result. A bump
arena cannot reuse discarded workspace within a job, so a live-byte
budget and an arena of the same size need not fit the same program.

The experiment also follows package calls, default arguments, methods,
generic helpers, formatting and some collection expressions. The routing
work remains specific to each operation. These examples show why.

- A configured JSON decoder keeps its workspace. Its reader can allocate
  a message through the caller on each attempt. `json_reader.arena` checks
  interruption, retry, a closed stream and all 25 output refusals.
- A writer, an encoder and the final text can all use different providers.
  A database read can append to a destination that already has a policy.
  Keep explicit choices for these individual roles, for capacity reuse
  and for operations with partial-progress or retry contracts.
- Runtime metadata, native library internals and unrelated system
  allocations can be outside the chosen provider. The prototype cannot
  enforce a whole-process budget. It uses B13's retained representation
  and keeps provider bookkeeping on an explicit parent.

## Measured costs

These are local Linux x86-64 measurements on a Ryzen 7 7840HS. Both
release drivers used the same experimental runtime. Compilation includes
linking with the function cache disabled. Times are medians of 24 rotated
runs after warmup. Execution was pinned to logical CPU 4. The experiment
README gives the commands and raw sample paths.

### Keeping the result

Each of 50,000 iterations creates a fresh 4 KiB arena, a long string
and four list entries sharing that string. The first two kernels keep a
count. The others read the list outside the block and drop it within the
iteration. This measures the cost of the copy separately from the
longer lifetime in the budget example.

| Case | Compile ms | Run ms | Text bytes | Heap calls per job | Peak heap bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Count, manual arena | 74.04 | 76.69 | 211,274 | 3 | 4,440 |
| Count, scratch | 74.36 | 77.10 | 211,338 | 3 | 4,440 |
| Retain arena through list | 73.77 | 75.28 | 211,510 | 3 | 4,440 |
| Rebuild list and strings explicitly | 74.08 | 95.94 | 221,511 | 10 | 5,400 |
| Promote list | 73.11 | 96.74 | 230,790 | 10 | 5,400 |

The count kernels have identical allocation and reference-count traffic.
The copy kernels each add seven heap calls and 960 bytes per job. They
rebuild the list and duplicate the string four times. Promotion adds
9,279 text bytes over the hand-written copy. Sharing repeated fields in
the new output would require additional machinery.

### Selecting a default

| Workload | Compile ms | Run ms | Text bytes | Heap calls per iteration |
| --- | ---: | ---: | ---: | ---: |
| 500,000 lists, ordinary | 37.76 | 70.08 | 175,915 | 0 |
| Explicit B13 budget | 71.66 | 342.30 | 202,134 | 3 |
| Forward a budget, select inside the factory | 74.88 | 338.98 | 203,566 | 3 |
| Select around the call | 75.26 | 336.23 | 203,870 | 3 |
| Mixed callers, shared body | 76.00 | 95.54 | 205,758 | 3 |
| Mixed callers, specialized | 75.09 | 70.41 | 206,338 | 0 |
| 20,000 reports, ordinary | 123.34 | 145.69 | 411,383 | 2 |
| Explicit B13 reports | 135.53 | 214.04 | 451,126 | 17 |
| Inherited reports | 139.89 | 217.44 | 452,086 | 17 |

Both drivers emitted identical binaries for each pair of ordinary and
explicit controls. Small timing differences also occur between identical
binaries. The mixed program calls the budget path once before repeatedly
using the system root. Specializing the two paths adds 580 text bytes and
avoids three heap calls per iteration. The ordinary list path draws from
128 KiB of mapped slabs. Zero incremental system heap calls does not mean
zero memory use.

At depth 24 a synthetic helper chain applies each predecessor twice.
Checking took 33.84 ms for selection, 33.93 ms for scratch and 34.02 ms
for selection with the previous checker. The plain control without the
allocator prelude took 2.52 ms in the experimental driver. Depths 8 through
24 stayed within a narrow range. The gain here is a smaller rule to
maintain. These runs show no clear compile-time improvement.
