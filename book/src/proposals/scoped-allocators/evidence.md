# Scoped allocator evidence

**A caller can give the same unmodified helper two different custom
allocators, even in overlapping workers.** The [experiment](../scoped-allocators.md)
makes selection a credible way to keep one ordinary library API for
fresh results. This works independently of the stricter scratch rules.

## What changes in the application

| Case | What the caller chooses | What the test observes |
| --- | --- | --- |
| `packages/app/policies` | A budget for parsing and a pool for indexing and publishing | Both lists outlive their handles. Swapping the two `with` lines swaps the growth refusal. The unmodified package produces the same data with the ordinary compiler. |
| `workers` | Two instances of a custom Plenty provider, each limiting the size of one request | Both workers hold their lists at a rendezvous. Encoding a 3 KiB sample as hex fails on the 4 KiB side and succeeds on the 128 KiB side, before and after the exchange. Growth after joining follows each list. |
| `libraries` | One provider for `text.fill` and another for `diff.lines` and `edits.unified` | Refusing any of 47 page or 67 revision requests reports an allocation error. On success each provider lives until its own string is dropped. Moving the revision helper to a package preserves the trace. |
| `native_text` | One provider around a function that builds headings | Fourteen results match the ordinary compiler. All 48 individual refusals release the partial results. The borrowed lines and author remain readable. |
| `native_owners` | One provider for values and columns, another for a key union and a shared counter | After both handles are gone the list and columns grow through the first provider. The last share and the last column owner release their providers independently. Swapping the two scopes swaps the traces. |

The workers test a direct `spawn` with a named function, with both tasks
joined inside their selections. Each receives the caller's choice as a
hidden input. There is no process-wide default to race over. Moving the
worker and its helper to a package preserves all six allocation decisions.
Scratch rejects spawning work.

### When does work choose its allocator?

The prototype distinguishes a function value from a computation that
already has its own state.

| Case | Choose A, then call under B | Who supplies fresh storage? |
| --- | --- | --- |
| `callback` | Take a named function as a value, then call it through a generic helper | B, the caller's current default |
| `closure` | Create a closure with a captured input, then call it | A, retained by the closure |
| `generator_list` | Create a generator of lists, then collect it with `list(it)?` | A for the yielded lists, B for the outer list |

This is useful for suspended producers. It also makes replacing a named
callback with a closure observable. A library that takes either kind of
callback cannot promise to redirect every fresh allocation inside it.
Whether all synchronous callbacks should instead inherit at invocation
is an open design question.

## What changes in the library and compiler

The parsing, reporting and worker functions have ordinary signatures.
A library author can extract another allocating helper without adding an
allocator parameter or a compiler rule for its name. The driver follows
calls into Plenty bodies in dependencies and the standard library. In
particular, the two report libraries need no allocator overloads. For
libraries that already provide explicit entry points, the ordinary body
may itself share code with those entry points.

The compiler must recognize where storage is actually created. Selected
text operations use the ordinary argument checks, loans and cleanup. For
example, `join` measures a list, set, dictionary's keys or text before
allocating one result. A generator runs once and also needs a growable
buffer. Both the buffer and the result use the selected provider.
Native byte constructors and SQLite column reads use specific adapters.
A native interface that allocates internally needs its own support.

### Which calls actually use the selected provider?

On Linux x86-64, `audit_std.py` runs **185 ordinary expressions** in 26
groups. These are allocating examples chosen to exercise different routes
through the compiler. They include controls for 54 `Allocator` methods
and 25 explicit library overloads on this branch. The counts describe
these inputs. They give no coverage percentage for the standard library.

| Where a call needs storage | At `228b25f40` | With the native operations below |
| --- | ---: | ---: |
| Selected provider alone | 115 | 182 |
| System alone | 63 | 2 |
| Both | 2 | 1 |
| Rejected by the experimental compiler | 5 | 0 |

All 185 expressions pass with the ordinary compiler. To isolate one call,
the test prepares its inputs, gives the provider preallocated blocks and
disables system allocation around the call. A second run counts successful
system allocations, including temporary runtime buffers. The same call
without selection must fail when the system refuses. The test also refuses
each selected request in turn, checks the error and counts releases. It
drops the allocator handle before checking a successful result.

Of the 182 calls served entirely by the provider, 61 previously used
only the system and one used both.
For example, `regex.compile("tree")` sent 122 requests to the provider
but needed the system to create a `Shared` owner. All 123 requests now
go to the selected provider. The change works for other users of `Shared`
without naming any regex function. Four copies of fixed collections and
a column slice account for the five earlier rejections.

| Where the choice must reach | What the prototype needs |
| --- | --- |
| Plenty bodies | Follow calls through type functions, collection helpers and the fixed and static collections' implementations, including their copy methods. |
| Native result construction | Apply the choice after checking the ordinary operands. Reuse the selected copy, set algebra and box operations. Supply storage for dictionary transfers, column construction, UTF-8 conversion and lexical path operations. |
| Later growth and cleanup | Record the provider on the new owner. An empty `clist[Row]()` is a null word with no owner. The driver rejects it under selection and suggests `clist[Row].with_capacity(0)?`. |

**The three exceptions all prepare a SQLite statement.** One system
allocation suffices for the runtime's statement owner. A missing key
requires it too. On a hit, both `get` and `get_in` use the chosen
provider for two requests for the returned bytes. Five column reads
on an already prepared statement, a scan step and row collection
succeed with system allocation disabled. The test does not measure
SQLite's internal C allocations.

Of 96 pairs, 93 agree on the route and the ordered request sizes.
The three different pairs illustrate the cost of the algorithm.
Each cell gives the number of requests and the sum of bytes requested
from the chosen provider. Released storage counts towards that sum.

| Input | Ordinary call under selection | Explicit control | Why they differ |
| --- | ---: | ---: | --- |
| Join two generated words | 3 / 216 B | 4 / 360 B | `join_text_stream` also creates a byte buffer owner. |
| Quote `"Maple Tree"` | 16 / 1,080 B | 1 / 112 B | `str.repr` uses a formatter. `quote_text` sizes the result before filling it. |
| Escape `"Café au lait"` as ASCII | 19 / 1,280 B | 5 / 544 B | `ascii_string_in` reserves room for the escaped spelling. |

The audit checks 1,178 individual refusals for ordinary calls and 308 for
explicit calls. An enclosing provider refuses any incidental request
during each explicit control. The caller can often pick one default for
a library. Matching a tuned implementation's allocation cost can also
require changing how the ordinary library builds its result.

### Would the ordinary library have been enough?

For the tested codecs, yes. Run `compare_codecs.py` with two builds of
the same driver. The first uses `std.encoding` from `0558a16e2`, before
the module had explicit allocator APIs. The second uses that one module
from `252938ede`, with those APIs. The client calls the ordinary functions
inside one `with use(&provider)` per round trip.

The test calls 29 operations across hex, Base32, Base32hex, three Base64
variants and a custom alphabet. It encodes and decodes bytes, then uses
the text forms. Six inputs include an empty string and both sides of a
MIME line break. Each round trip checks both decoded values and compares
the text with an independently computed answer.

Checking answers alone would have missed the problem. The earlier driver
at `f25851304` returned all 42 correct answers, but the selected provider
received **zero requests**. That driver redirected a list of known
library calls. It had no rule for these codecs.

All 42 round trips and 406 individual refusals produced identical results,
requests and releases with both versions of the library. Calling the
explicit functions in the second build gave the same trace. Surrounding
those explicit calls with a selection that would refuse the first request
sent no requests to that outer provider. The original implementation
needed no new public entry points to inherit a single caller choice.

## Where an explicit choice helps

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

One default solves the common case of choosing a provider for a whole
operation. Independent roles can need different choices within one call.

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
arena cannot fit. With promotion each job releases its scratch block
before the next one starts. The parent observes eight string blocks and
two budget blocks when the caller inspects the saved titles. All ten
return when the list is dropped.

This is why counting live blocks at program termination alone is
insufficient. Both runs finish at zero.

## How the compiler checks scratch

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
lines of internal tests. The boundary checks in `scratch.rs` take about
360 lines. The optional cleanup decision in `bulk.rs` takes about 260.
This comparison excludes selection, lowering, native code and tests.
The smaller checker gives up decisions about arbitrary `drop(arena)`,
ownership transfers between arenas and the precise contents of collections.

### One parent block, two cleanup paths

The private arena requests one aligned block. Its first 64 bytes hold
the provider header, cursor and backing owner. The rest holds the requested
capacity. A 4 KiB arena charges its parent 4,224 bytes including the
parent's backing header. Each allocation takes a disjoint range from the
end. Growth can leave earlier ranges unused until the scope ends.

1. **Ordinary cleanup** gives each range a share of the backing block.
   Local owners release their children as usual. This preserves the order
   of `__del__` calls, releases external resources and balances references
   to data borrowed or copied from the caller. The parent sees one release.
2. **Bulk cleanup** lets the region own all ranges. Boxes, text and
   collections can omit the prefix used for individual release. An inert
   header keeps a drop from scheduling work for children. Growing a list
   borrows its allocator from the region. Once all local uses finish,
   releasing the scope's handle returns the whole block.

The second path needs more than a common allocator. A list can hold
objects with observable cleanup even if every byte came from one region.
The compiler requires allocation-independent inputs, checks the structural
types of new owners and follows direct calls through their specialized
bodies. It accepts known local storage operations and a dedicated
promotion at the exit. A custom destructor, a captured string, another
provider or an unsupported operation keeps the first path for that
scope. An inner scope can qualify independently while its parent keeps
ordinary cleanup. No per-element allocator identifier or insertion check
is needed.

The experiment removes the recursive release walk for eligible trees.
It can still issue a release for a top-level value, run the parent
callback and clear a returned byte range. The cost of the parent's
release policy can depend on the block size.

## Where scratch draws the line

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

## What the scratch tests establish

The tracing parent records each request, grant, refusal, release and
destruction. Live grants have distinguishable extents. At a scratch
exit the driver tests look for removal of the specific arena block
before reading the outcome. A promoted result can own other blocks at
that point. The tests also check final bytes, block counts and provider
destruction, including providers with no grants.

| Cases in `experiments/scoped-allocators/cases/` | Observation |
| --- | --- |
| `reclaim` and `partial` | 1,000 normal exits and 4,000 attempts spanning setup refusal, early return, normal completion and exhaustion inside the body reach the expected baseline. |
| `scratch_bulk` | Nested boxes, a growing list, a dictionary and a set use one parent block. Normal completion, early return, exhaustion, `break` and `continue` give identical traces with either cleanup path. |
| `scratch_cleanup` and `scratch_exits` | Destructors can read their fields before the grant returns on every exit. Captured text and text from another provider retain ordinary cleanup. |
| `mixed_owners` | A list grows under one provider and shares a string from another. A dictionary releases a value while a set retains the key. A third test refuses a copy of a boxed list, then moves the box into a spare slot without a request. |
| `scratch_native` | A report keeps values, a key union, decoded text and integers read from columns and a shared owner. The parent recovers the region before the report is read, on all 10 parent refusals and on exhaustion inside the body. The shared handle itself cannot be promoted. |
| `scratch_promote` | Seven appearances of one shared string in a record, option, list, dictionary, box and set survive. One of 22 parent blocks returns before the caller reads the report. The output owns the other 21. Refusing each request in turn releases the entire successful prefix. |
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
request in turn. All 237 refusals released the successful prefix before
the caller saw the error. All 20 successes matched their controls.

## Measured costs

These are local Linux x86-64 measurements on a Ryzen 7 7840HS. The
ordinary and experimental drivers used the same runtime. Compilation
includes linking with the function cache disabled. Times are medians of
24 rotated runs after warmup. Execution was pinned to logical CPU 4.
The experiment README gives the commands and raw sample paths. Heap
calls include provider overhead. A request in the tracing examples
counts the storage requested from the provider.

### Does cleanup visit each element?

An ordinary helper builds `[Box(i)? for i in range(n)]`. The caller
checks the length inside a fresh 96 KiB scratch scope per list. All three builds use
the same source. Times include constructing 4,000 lists of 512 boxes.
An independent run increases capacity in 16-byte steps until one list
fits. The two right columns count calls to `release_collection_content`
for one list under Callgrind.

| Cleanup | Run ms | User instructions | First fit in bytes | 1 box | 512 boxes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Plenty bump provider at `1386e1d73` | 478.65 | 5.52 billion | 74,416 | 2 | 513 |
| One block with retained ranges | 119.59 | 2.26 billion | 49,376 | 2 | 513 |
| One block with bulk cleanup | 76.26 | 1.41 billion | 32,944 | 0 | 0 |

Most of the gain comes from using one private block and carving ranges
directly. The middle row isolates that change. Removing individual
owner prefixes and the cleanup walk saves another 36% of elapsed time
on this input. The two top-level `plenty_release` calls remain. With 512
boxes the runtime's `release_next` calls fall from 1,536 to zero.

Separate profiles of 512 entries count `release_collection_content`
calls for two hash collections. A dictionary mapping integers to boxed
lists drops from 1,025 calls to zero. A set of integer and string pairs
sharing one string drops from 513 to zero. Construction still costs
work per entry. For example, the dictionary loop calls `plenty_release`
after each insertion on both paths. These measurements do not predict
how often a real application will qualify.

### One scratch scope around the loop

The same helper builds 4,000 lists of 512 boxes. Only one list is live
at a time. A bump allocator keeps the space for all 4,000 until exit.
The timer starts before setup and stops after the provider is released.
The loop includes each local drop. Exit includes returning from the
helper and releasing the backing block. Columns are independent medians.

| Provider | Reserved MiB | Setup ms | Loop ms | Exit ms | Total ms | Peak RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Ordinary Plenty | — | <0.01 | 103.78 | <0.01 | 103.78 | 2.53 |
| Plenty bump via `use` | 296.88 | 121.58 | 491.28 | 19.75 | 631.46 | 299.28 |
| Retained ranges | 203.13 | 82.31 | 119.69 | 13.76 | 216.02 | 205.50 |
| Bulk, same capacity | 203.13 | 82.13 | 75.99 | 13.73 | 171.78 | 205.51 |
| Bulk, 36 KiB per list | 140.63 | 56.61 | 75.65 | 9.40 | 141.76 | 143.01 |

With eight lists, Callgrind counted 4,104 calls to
`release_collection_content` and 12,288 to `release_next` for ordinary
Plenty, the bump provider and retained ranges. Bulk cleanup made zero
calls to either function. All four made 16 top-level `plenty_release`
calls. A provider can ignore individual frees while Plenty still walks
every element. Skipping that walk requires proof that destruction has
no other effects.

The system parent supplies one zeroed block and takes it back in one
call. The cost depends on the size of the block. With a fixed 140.63 MiB
reservation, exit took 8.30, 8.41, 8.86 and 9.40 ms for 1, 100, 1,000
and 4,000 lists. Reserving 36 KiB per list instead gave 0.004, 0.19,
2.25 and 9.40 ms respectively.

Shorter lifetimes helped on this machine. A fresh bulk scope per
1, 2, 4, 16 or 100 lists took 73–77 ms total, including two clock
reads per batch inside the helper. At 16 lists per scope, 250 releases
gave 73.02 ms and 3.10 MiB peak RSS. The small differences between
batches give little reason to prefer a particular batch size.

### Reusing one reservation

The same 4,000-list job runs in batches. The fresh version opens
`scratch(bytes)` per batch. The reusable version puts `scratch_space(bytes)`
around the loop and opens `scratch()` per batch. Total time includes
reservation and final release. Both use bulk cleanup. In this run ordinary
Plenty took 103.78 ms and one 140.63 MiB scratch scope took 143.75 ms.

| Lists per batch | Capacity KiB | Fresh grants | Fresh ms | Reused ms | Reused peak RSS MiB |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 36 | 4,000 | 73.70 | 72.97 | 2.57 |
| 16 | 576 | 250 | 73.32 | 72.84 | 2.89 |
| 100 | 3,600 | 40 | 76.14 | 75.01 | 5.89 |
| 1,000 | 36,000 | 4 | 144.85 | 94.16 | 37.52 |
| 16 | 3,600 | 250 | 82.47 | 73.91 | 5.89 |

Reuse takes one parent grant in every row. At 16 lists with a tight
budget the middle halves of the timing samples overlap. At 1,000 lists
reuse cut total time by 35%. The last row reserves room for a burst
of 100 lists and uses 16. Reuse saved 10% there. These measurements
include clearing the previous batch's used bytes at each restart.

An independent trace uses a parent that refuses a second grant.
It completes 32 batches, runs custom destructors on `continue` and
`break`, promotes a list under a different selection and reads it after
the next batch overwrites scratch. Separate early-return and exhaustion
cases run the local destructor before the parent receives its block.

### Which bytes need clearing?

Rewinding the cursor leaves old contents in place. A byte request
clears its own range, even if a shorter intervening batch left those
bytes untouched. Hash buffers also keep zeroed grants. Private box,
collection, dense row and text constructors can write directly before
publishing their results. The parent can still clear the block on return.

Dense list append has a separate initialization step. A packed scalar
or a single 16-byte value word fills its slot. Larger rows keep their
initial clear so padding stays initialized. This applies to ordinary
lists built with the experimental runtime too.

The same job ran in three versions, rotating their order and the batch
sizes for 24 measured rounds on CPU 4 after warmup. Each column gives
median total milliseconds. The middle column removes the restart clear.
The last also removes the redundant clear on each complete row write.
Ordinary Plenty took 102.60 ms in this run.

| Lists per batch | Clear on restart | Rewind | Rewind and skip row clear |
| ---: | ---: | ---: | ---: |
| 1 | 72.77 | 71.65 | 69.04 |
| 16 | 72.86 | 72.05 | 69.14 |
| 100 | 74.00 | 73.65 | 71.04 |
| 1,000 | 95.16 | 93.75 | 91.21 |

Most of the gain came from skipping row clears. In Callgrind, eight
lists of 512 boxes triggered 4,096 `memset` calls from append before
that change and none after. The initial allocation still cleared the
backing block once. Reset time is independent of the previous batch's
size, but construction and required destructors still scale with work.

### Keeping the result

Each of 50,000 iterations creates a fresh 4 KiB arena, a long string
and four list entries sharing that string. The first two kernels keep a
count. The others read the list outside the block and drop it within the
iteration. This measures the cost of the copy separately from the
longer lifetime in the budget example.

| Case | Compile ms | Run ms | Text bytes | Heap calls per job | Peak heap bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Count, manual arena | 84.15 | 84.58 | 211,174 | 3 | 4,440 |
| Count, scratch | 83.79 | 18.79 | 185,276 | 1 | 4,224 |
| Retain arena through list | 84.40 | 82.04 | 211,410 | 3 | 4,440 |
| Rebuild list and strings explicitly | 86.76 | 108.22 | 221,567 | 10 | 5,400 |
| Promote list | 83.40 | 39.21 | 204,945 | 8 | 5,184 |

Scratch saves two setup calls per iteration. Each copy adds seven
heap calls and 960 bytes over the corresponding count. Both rebuild
the list and duplicate the string four times. This comparison includes
the different arena implementations. It does not isolate the cost of
the copy algorithm. Sharing repeated fields in the new output would
require additional machinery.

### Selecting a default

| Workload | Compile ms | Run ms | Text bytes | Heap calls per iteration |
| --- | ---: | ---: | ---: | ---: |
| 500,000 lists, ordinary | 39.04 | 71.11 | 175,915 | 0 |
| Explicit B13 budget | 76.50 | 355.95 | 202,134 | 3 |
| Forward a budget, select inside the factory | 78.02 | 350.03 | 203,566 | 3 |
| Select around the call | 79.01 | 349.66 | 203,870 | 3 |
| Mixed callers, shared body | 79.23 | 97.32 | 205,758 | 3 |
| Mixed callers, specialized | 79.66 | 71.53 | 206,338 | 0 |
| 20,000 reports, ordinary | 123.12 | 152.80 | 411,383 | 2 |
| Explicit B13 reports | 134.85 | 224.81 | 451,126 | 17 |
| Inherited reports | 148.40 | 229.94 | 454,886 | 17 |

For each ordinary and explicit control the two drivers emitted identical
binaries. The mixed program calls the budget path once before repeatedly
using the system root. Specializing the two paths adds 580 text bytes and
avoids three heap calls per iteration. The ordinary list path also draws
from 128 KiB of mapped slabs.

The report with one surrounding selection uses the same 17 heap calls
and 4,208 heap bytes per iteration as the explicit version. It adds
3,760 text bytes and took 13.55 ms longer to compile in this run.
Execution times overlap across samples. Even identical list binaries
varied enough to make small timing differences hard to interpret.

A second run compared the broader native support with `228b25f40` on
identical inputs. With the same runtime, both frontends again produced
byte-identical binaries for each ordinary and explicit control. The heap
counts matched the table above. GNU `size` reported 455,082 text bytes
for the selected report and 451,130 for the explicit one. Of the 180
extra bytes over `228b25f40` in the selected report, 176 were machine
code, mainly in JSON encoder methods, and four were unwind data.
The timing table comes from the earlier run.

At depth 24 a synthetic helper chain applies each predecessor twice.
Checking took 36.45 ms for selection, 36.66 ms for scratch and 36.32 ms
for selection with the earlier library redirects (`f25851304`). The
plain control without the allocator prelude took 2.78 ms in the
experimental driver. Depths 8 through 24 stayed within a narrow range.
This tests repeated calls in a small graph. It gives little information
about the cost of analyzing large dependencies.
