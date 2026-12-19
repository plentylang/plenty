# Scoped allocator evidence

**A caller can give the same unmodified helper two different custom
allocators, even in overlapping workers.** The [experiment](../scoped-allocators.md)
makes selection a credible way to keep one ordinary library API for
fresh results. This works independently of the stricter scratch rules.

## What changes in the application

| Case | What the caller chooses | What the test observes |
| --- | --- | --- |
| `packages/app/policies` | A budget for parsing and a pool for indexing and publishing | Both lists outlive their handles. Swapping the two `with` lines swaps the growth refusal. The unmodified package produces the same data with the ordinary compiler. |
| `workers` | A provider recycling six 4 KiB blocks and another forwarding requests up to 128 KiB | Both workers hold their lists at a rendezvous. Encoding a 3 KiB sample as hex fails on the 4 KiB side and succeeds on the 128 KiB side, before and after the exchange. Growth after joining follows each list. |
| `packages/app/batches` | An 8 KiB budget and a 128 KiB budget, each backing a 4 KiB workspace | Both workers promote a list from the first batch and reuse the storage. The small budget can reserve 512 integers only after releasing the workspace. Swapping the budgets swaps the refusal and the later growth result. |
| `libraries` | One provider for `text.fill` and another for `diff.lines` and `edits.unified` | Refusing any of 47 page or 63 revision requests reports an allocation error. On success each provider lives until its own string is dropped. Moving the revision helper to a package preserves the trace. |
| `native_text` | One provider around a function that builds headings | Fourteen results match the ordinary compiler. All 48 individual refusals release the partial results. The borrowed lines and author remain readable. |
| `native_owners` | One provider for values and columns, another for a key union and a shared counter | After both handles are gone the list and columns grow through the first provider. The last share and the last column owner release their providers independently. Swapping the two scopes swaps the traces. |

The workers test a direct `spawn` with a named function, with both tasks
joined inside their selections. Each receives the caller's choice as a
hidden input. There is no process-wide default to race over. Moving the
worker and its helper to a package preserves all six allocation decisions.
The small provider gives a block back to its supply each time the
worker releases one. Discarding returned blocks instead exhausts the
supply before the worker finishes. Two instances of the forwarding
provider with different limits gave the same decisions as two different
implementations. Scratch rejects spawning work.

### When does work choose its allocator?

A named function and a closure follow the same rule. Creating a callable
doesn't choose storage for future calls. Starting work does.

| Case | Choose A, then run under B | Who supplies fresh storage? |
| --- | --- | --- |
| `callback` | Take a named function as a value and invoke it through a generic helper | B |
| `closure` | Capture an input and invoke the closure later | B, unless the body selects a captured provider |
| `queued` | Submit a job under A and let the pool start it later | A, retained on acceptance |
| `queued` | Receive the job back from a full queue and invoke it under B | B |
| `generator_list` | Create a generator of lists and collect it with `list(it)?` | A for each yielded list, B for the outer list |
| Cleanup | Construct an object under A and run `__del__` under B | B for new allocations, each field's original provider for its release |

In `queued.arena` a busy worker holds two jobs in the queue until both
selections end. One provider refuses the list request and one accepts it.
Cancelling pending work releases both handles without running either job.
A third job returns in `SubmitError.Full`. Its caller can release the
provider immediately and choose a different one for the retry. Named
jobs, reusable closures and consuming closures gave the same decisions.

Two workers also called the same helper through function values before
and after exchanging messages. Both refusals followed the smaller
provider. Replacing the helper with a capturing closure gave the same
result. A suspended producer called a function value on its first resume
and constructed a list directly on its second. Both lists used A, while
the consumer's intervening call used B.

### Can adding a selection change a callback's type?

The earlier prototype added a hidden input to callable signatures. A
single allocating callback could change the expected types of unrelated
functions. The driver now leaves those signatures alone. Direct calls
can pass a borrowed provider. When a callback needs a default, it borrows
the active selection on its thread for the call. Nested selections save
and restore the previous handle, including on an error exit. A pool worker
restores its previous selection before reporting the job complete.

`experiments/scoped-allocators/compare_callbacks.py` extracted
253 distinct complete programs from 25 test modules. The 215 accepted
without changes form the control group. Each row makes one independent
edit to each control program.

| Edit | Earlier driver (`2f5e6c885`) | Call-time selection | Also retire 54 APIs |
| --- | ---: | ---: | ---: |
| Add one unrelated allocating function value and call it in a selection | 139 | 215 | 215 |
| Wrap the entire `main` body in a selection | 183 | 202 | 202 |

The last column uses the [smaller compiler and library](migration.md#what-disappears-from-the-compiler).
The first edit uses a tracing provider and the second uses `current()`.
One program defines its own `use` function, so both edits use `system()`
there. The 13 remaining rejections involve types excluded from selected
storage. Six programs put channel endpoints in collection elements,
four store futures directly or through `Completions`, two store boxed
callables and one shares a `Submitter`.

With a tracing provider around `main` and explicit system storage for
the affected operations, all 13 built in three modes on both versions
with call-time selection. For example, a completion collector reserves
a list of optional futures.

```text
mut done = with system():
    Completions[Outcome](capacity)?
```

Ten programs needed one exception, one needed two and two needed three.
These are compilation checks. The exceptions leave those operations
outside the chosen provider's budget.

A separate run adds a silent allocating callback inside `with system()`
to each of 88 runnable examples. All outputs, including grant and
release traces, match the originals in three compiler modes. The 19
scratch examples also match with individual cleanup. The 214 Memcheck
runs cover the optimized and fast builds.

The scratch checks apply 16 values to seven exit forms, both directly
and through a local function value. All 224 decisions agree with the
structural rules. In one execution, `promote(f(7)?)?` saves `[7]`
before a second batch constructs `[9]` in the same workspace. Removing
`promote` is rejected. The compiler looks through its own guard to see
the exit expression. A user-written nested block has a separate exit.
Refusing the workspace or any of the three output allocations releases
all earlier grants. The direct and indirect calls give identical traces.

### What does selection at the call cost?

Each program makes 120,000 calls. Each call creates one box, checks
its value and releases it. A short tracing run checks for one grant and
one release per call before timing. The first four cases select once
for the whole batch. The last two select inside the loop.

The table compares `2f5e6c885` with call-time selection. Each cell gives
median elapsed milliseconds including process startup. Each driver
built the program twice. The four executables ran in rotating order on
CPU 4, with one warmup and 12 measured runs per executable.

| Call | System, earlier | System, call time | Budget, earlier | Budget, call time |
| --- | ---: | ---: | ---: | ---: |
| Direct call | 5.06 | 5.03 | 32.57 | 32.10 |
| Named function value | 5.42 | 6.08 | 32.49 | 34.00 |
| Closure capturing an integer | 5.02 | 5.87 | 33.24 | 33.40 |
| Generator calling a function value | 6.88 | 7.81 | 34.06 | 35.89 |
| Select for each call to a function value | 5.79 | 7.45 | 34.25 | 33.72 |
| Select and create a closure for each call | 14.57 | 7.82 | 46.03 | 36.75 |

Direct calls used the same number of instructions per iteration to
the nearest instruction. The executable calls the box constructor
directly. A named function value added about 38 instructions per call.
Its body reads the thread's selection before constructing the box.
Moving the selection inside the loop added a further 86 instructions
on the system and 96 on the budget. Prefer one selection around a
group of calls that should share a provider.

When the program recreated the closure on each iteration, the new
driver saved over 700 instructions per iteration. The earlier executable
shared a handle at each construction. The new one reads the selection
when called. Inlining also changed, so the difference includes more
than the cost of sharing a handle.

Treat small time differences cautiously. For example, the new system
builds that recreate the closure had separate medians of 8.99 and
7.17 ms. These tiny jobs give callback overhead more weight than a
larger workload would.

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
allocating one result. A list and a view of strings share the same
two-pass join. It borrows the live rows, excluding a popped row even
when the list retains its storage. A generator runs once and also needs
a growable buffer. Both the buffer and the result use the selected provider.
The conversion of a byte view to text selects storage in the native
operation. That covers `std.markdown` as well as `std.bytes`. An invalid
sequence needs no text allocation. Byte constructors and SQLite column
reads use specific adapters.
A native interface that allocates internally needs its own support.

### Which calls actually use the selected provider?

On Linux x86-64, `audit_std.py` runs **188 ordinary expressions** in 27
groups. These are allocating examples chosen to exercise different routes
through the compiler. They include controls for 54 `Allocator` methods
and 25 explicit library overloads on this branch. The counts describe
these inputs. They give no coverage percentage for the standard library.

The first 186 inputs also ran against the earlier prototype.

| Where a call needs storage | At `228b25f40` | Current prototype, same inputs |
| --- | ---: | ---: |
| Selected provider alone | 115 | 186 |
| System alone | 63 | 0 |
| Both | 3 | 0 |
| Rejected by the experimental compiler | 5 | 0 |

The two additional cases open a database and start a transaction. All
188 expressions work with the ordinary compiler and use the selected
provider alone in the experiment. To isolate one call,
the test prepares its inputs, gives the provider preallocated blocks and
disables system allocation around the call. A second run counts successful
system allocations, including temporary runtime buffers. The same call
without selection must fail when the system refuses. The test also refuses
each selected request in turn, checks the error and counts releases. It
drops the allocator handle before checking a successful result.

The Markdown example puts all 54 requests through the selected provider.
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

**Database handles and results can have different owners.** A key
lookup needs a temporary SQLite statement even on a miss. In this
sample a miss requested 120 bytes, then returned them. A hit requested
144 and 48 more bytes for the result. With `store.get_in` the enclosing
selection supplies the statement and the argument supplies the result.
A test refuses each request independently. An exhausted scan with a
prepared statement needs no new storage.

Connections, transactions and statements keep their grants until
their last owner goes away. A statement can keep a connection alive.
A dropped transaction rolls back before returning its grant.
A provider can itself query a database, so failed requests preserve
the original error message through cleanup. If the provider refuses
the message itself, the wrapper returns the code with an empty string.
This measures Plenty's storage. SQLite manages its own internal C
allocations.

An unrelated callback that constructs `list[i64]` can coexist with
the row reader and a provider that stores spare blocks. A scalar list
cannot supply those blocks. The compiler counts calls to the provider
when selected list storage grows or is released. Reordering scalar
elements needs no growth. In the three row examples, refusing each
of the callback's requests in turn left the later row traces intact.

Of 96 pairs, 93 agree on the route and the ordered request sizes.
The three different pairs illustrate the cost of the algorithm.
Each cell gives the number of requests and the sum of bytes requested
from the chosen provider. Released storage counts towards that sum.

| Input | Ordinary call under selection | Explicit control | Why they differ |
| --- | ---: | ---: | --- |
| Join two generated words | 3 / 216 B | 4 / 360 B | `join_text_stream` also creates a byte buffer owner. |
| Quote `"Maple Tree"` | 16 / 1,080 B | 1 / 112 B | `str.repr` uses a formatter. `quote_text` sizes the result before filling it. |
| Escape `"Café au lait"` as ASCII | 19 / 1,280 B | 5 / 544 B | `ascii_string_in` reserves room for the escaped spelling. |

The audit checks 1,187 individual refusals for ordinary calls and 309 for
explicit calls. The `get_in` comparison funds the statement and the
result from one provider so both spellings perform the same work.
Other explicit controls run under a provider that refuses any incidental
request. The caller can often pick one default for
a library. Matching a tuned implementation's allocation cost can also
require changing how the ordinary library builds its result.

The [removal trials](migration.md) compile five smaller libraries. They
also compare full error values and the order in which storage is returned.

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
   borrows its allocator from the region. The compiler excludes concurrent
   use, so allocation can advance the cursor with a load and a store.
   A fresh scope releases the block on exit. A reusable batch borrows
   its workspace and leaves the block available for the next batch.

The second path needs more than a common allocator. A list can hold
objects with observable cleanup even if every byte came from one region.
Inputs can include shared borrows and slices of plain data. A slice of
integers supplies no managed owners. A slice of strings can supply a
reference to outside storage. The compiler checks the structural types
of new owners and follows direct calls through their specialized bodies.
It accepts known local storage operations and a dedicated
promotion at the exit. A custom destructor, a captured string, another
provider or an unsupported operation keeps the first path for that
scope. An inner scope can qualify independently while its parent keeps
ordinary cleanup. No per-element allocator identifier or insertion check
is needed.

An unrelated callback can require a guard around a scope. Saving and
restoring the default there does not add owners to the batch. A call
through a function value inside the batch keeps ordinary cleanup.
In a two-batch check, adding an unrelated callback preserved the first
fitting capacity for all five application jobs and all four collection
jobs. The list of 512 boxes needed 24,824 bytes with bulk cleanup and
41,240 with individual cleanup.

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
receiver's cleanup. Calling a method directly on its owner works. With
the receiver changes from `ba18fdb44`, `(&doc).size()` borrows in place
and matches `doc.size()` on every tested exit.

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
| `scratch_comprehension` | A failed element or filter drops every completed row with a destructor. A filter with few survivors can fit despite a long input. |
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

In this version the system supplied one zeroed block and took it back
in one call. The time depended on the size of the block. With a fixed 140.63 MiB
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
bytes untouched. Private box, collection, row and text constructors
write directly before publishing their results. Hash buffers copy
live entries into uninitialized storage. A new bucket table clears its
index once, and insertion writes each new link. The parent can still
clear the block on return.

Dense list append has a separate initialization step. A packed scalar
or a single 16-byte value word fills its slot. Larger rows keep their
initial clear so padding stays initialized. A dictionary or set row
that fits exactly two words writes both, including the unused zero
word for a set. These rules also apply without allocator selection.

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
that change and none after. That version cleared the whole backing
block once on acquisition. Reset time is independent of the previous
batch's size. Construction and required destructors scale with work.

### What matters inside a batch?

`batch_cost.py` builds 4,000 collections of 512 elements and checks
the length and a payload in each. The reusable case borrows a 128 KiB
workspace for one collection at a time. Each pair below gives median
elapsed milliseconds before and after the change, over 20 rounds
on the same logical CPU. Compare within each pair.

| Collection | Ordinary, skip redundant clears | Reuse, skip redundant clears | Reuse, borrow workspace and advance cursor directly |
| --- | ---: | ---: | ---: |
| List of integers | 44.57 → 44.24 | 41.31 → 41.47 | 41.30 → 41.46 |
| List of boxes | 106.60 → 106.19 | 70.39 → 70.43 | 71.38 → 70.11 |
| Dictionary | 98.88 → 90.46 | 81.67 → 69.94 | 70.11 → 68.96 |
| Set | 86.31 → 79.71 | 79.21 → 71.23 | 71.01 → 70.10 |

The dictionary and set benefit most from writing rows once. List
timings overlap. The scoped driver already skipped the dense row clear.
Over eight lists of boxes, borrowing and the direct cursor update
removed 4,176 locked cursor updates and eight handle increments and
decrements. One handle release and one backing release remained at
workspace exit. The small timing difference shows why counting those
instructions alone is a poor predictor of total time.

A larger cost was testing for growth on each insertion. A dense append
can use the next row if it fits. A hash insertion also needs room for
the link and enough buckets. On a miss, the normal reservation path
can grow the buffers or report failure. This change brings full list
reservations down from 4,104 to eight over eight ordinary integer lists.

| Collection | Ordinary, check spare capacity first | Reuse, same change | First fitting reusable space before → after reserving the comprehension once |
| --- | ---: | ---: | ---: |
| List of integers | 43.83 → 18.87 ms | 41.89 → 18.88 ms | 8,400 → 4,344 B |
| List of boxes | 107.73 → 82.63 ms | 70.14 → 42.76 ms | 32,944 → 24,824 B |
| Dictionary | 93.06 → 80.34 ms | 69.98 → 61.50 ms | 65,936 → 33,080 B |
| Set | 80.91 → 67.93 ms | 70.48 → 60.98 ms | 65,936 → 33,080 B |

The last column measures a separate compiler change. An unfiltered
comprehension with one known-length input can reserve its output once.
That matters for a bump allocator because old buffers occupy space
until reset. The selected path dropped from 72 full reservations to
eight for eight integer lists. A filter keeps incremental growth.
The capacity test runs two batches and checks that one byte less fails.

To isolate the bump itself, a loop creates a box, checks its payload
and consumes it, 512 times per batch. Returning an aligned range directly
to the constructor avoids building and dropping a general allocation
handle for each box. The median for 4,000 batches fell from 33.55 to
18.35 ms over 24 rounds. The corresponding list of boxes fell from
42.85 to 30.93 ms. A hand-written C loop took 3.27 ms. It performs
the alignment, bounds check, header and payload writes and readback
for one fixed layout. Plenty also dispatches the operation, handles
dynamic layouts and implements ownership transfer.

For a box that holds one word, the constructor can write the word
directly. A flat record of width zero has no word to write. A field
with inline data can need relocation. Both use the general path.

Callgrind recorded 169 instructions per box before this change and
118 after it at sites executed at least 4,096 times over 4,096 boxes.
The constructor fell from 114 instructions to 63. Of those 63, just
15 adjust and check the cursor and write the header and value. The
rest handle entry and operands (18), check the storage policy (6)
and layout (16), and return the result (8). Consuming the box takes
22 instructions and the generated loop takes 33. The C loop takes
15 instructions for the whole iteration with a fixed layout.

In another 24-round comparison, the one-word path reduced the reusable
box loop from 18.09 to 14.05 ms and the reusable list of boxes from
29.01 to 25.18 ms. The C loop took 3.00 ms. The ordinary box loop
(44.23 and 44.43 ms) and list of boxes (81.05 and 80.89 ms) had
overlapping middle halves of the samples. The reusable box executable
grew by 212 bytes of code and read-only data.

Retained providers follow a different path. In 32 rounds of 1,000
batches, a budget went from 99.13 to 103.69 ms. Reversing the builds
in a second run gave 104.68 to 98.86 ms. The pool went from 116.21
to 115.83 ms and then from 113.06 to 119.77 ms. Both providers
executed about four more instructions per box. These measurements
give no reliable timing advantage for retained providers.

### Does reserving a large workspace touch every page?

The private arena now requests space for overwrite. It writes the
header and cursor on acquisition. Fresh and reused ranges follow
one rule. Public byte blocks get zeros and typed writers initialize
the values they publish. A custom provider may initialize its own
block. The runtime clears the full grant before returning it to a
provider callback.

One job creating and consuming 512 boxes fits in 16,384 bytes.
Both fresh and reusable scratch report `OutOfMemory` at 16,383.
With a system parent, reserving extra space for this same job changed
peak resident memory as follows. Each cell gives the median of nine
separate Linux processes, in MiB.

| Reserved | Fresh, clear on entry | Fresh, write on demand | Reuse, clear on entry | Reuse, write on demand |
| ---: | ---: | ---: | ---: | ---: |
| 16 KiB | 2.5 | 2.5 | 2.4 | 2.4 |
| 8 MiB | 10.2 | 2.5 | 10.3 | 2.5 |
| 64 MiB | 66.1 | 2.5 | 66.2 | 2.4 |

At 64 MiB the median number of minor page faults fell from 16,486
to 106 for both policies. This change saves touching unused pages.
The address space reservation and the capacity limit are the same.

For 4,000 batches of 512 boxes, the median elapsed milliseconds were
nearly independent of capacity once fresh scratch stopped clearing
the whole reservation. Reuse already avoided most of that work.

| Reserved per batch | Fresh, clear on entry | Fresh, write on demand | Reuse, clear on entry | Reuse, write on demand |
| ---: | ---: | ---: | ---: | ---: |
| 16 KiB | 14.43 | 14.11 | 13.75 | 13.86 |
| 128 KiB | 17.94 | 14.18 | 13.93 | 14.02 |
| 1 MiB | 51.56 | 14.28 | 14.85 | 14.43 |

Batch size matters even with this change. Repeating the 4,000-list
experiment with all the construction improvements gave 77.97 ms for
ordinary Plenty and 66.89 ms for one 140.63 MiB scratch region.
Setup took under 0.01 ms, the loop took 59.78 ms and the single
release took 6.91 ms. Peak RSS reached 97 MiB. Reusing 576 KiB for
16 lists at a time took 23.66 ms total and peaked at 2.76 MiB.
The same batch size with a fresh grant each time took 24.87 ms.

Reserving almost the entire arena for one container revealed a second
cost. A byte buffer and a columnar list each cleared their full capacity
even when the caller used only five bytes or one row. The buffer now
exposes just its initialized prefix and fills new bytes before extending
it. A columnar list writes all fields before publishing the new length.
Growth copies only live cells. Stable sorting also uses uninitialized
workspace for rows that it writes before reading.

With 64 MiB reserved **inside** a reusable arena, peak resident memory
fell from 66.2 to 2.4 MiB for the five-byte buffer and from 66.1 to
2.5 MiB for the one-row list. Actual use of that space incurs the
cost of bringing the pages into memory.

In a separate profile of 4,096 boxes, both a budget and a pool
avoided 4,096 redundant clears of private storage. Both retained
all 4,096 clears before returning grants. The budget also used its
parent's initialized byte blocks. A selected system allocator used
`malloc` in place of `calloc` for those 4,096 requests.

### Which bookkeeping can the compiler and runtime skip?

For an ordinary block, the backing knows how many ranges are live.
Only a live range can split. A final range can therefore release the
backing after observing that it owns the only reference. Two or more
ranges use the shared decrement. This does not change how a provider
handle is retained or how often a provider receives a release.

The block profiles in `experiments/scoped-allocators/measurements/`
compare eight batches of 512 boxes before and after that change and
a reduction in the number of operands read at each allocation. The
table counts executed x86 locked instructions on data, excluding
instruction-pointer-relative sites. It includes setup and teardown.

| 4,096 boxes | Before | After |
| --- | ---: | ---: |
| Selected system | 4,097 | 1 |
| Selected budget | 24,580 | 16,386 |
| Selected pool | 20,493 | 16,388 |
| One fresh scratch per batch | 17 | 9 |
| One reusable workspace | 3 | 2 |

A budget and a pool also track usage and shared storage. Both continue
to clear all 4,096 returned grants. A cursor reset cannot take the place
of those actions. The reusable case already has only one backing block.

The ordinary box constructor can write a complete payload once. A
selected allocation also reads just the operands the caller supplied.
Counting instruction sites executed at least 4,096 times as in the
one-word experiment, the ordinary loop went from 458 to 442 instructions
per box and reuse from 118 to 112.

The block timing run used 1,000 batches of 512 boxes. The two builds
ran in both orders on one logical CPU. Each pair below gives the
median elapsed milliseconds over 64 samples per build. Fewer locked
instructions did not predict the size or direction of the time change.

| Storage | Before | After |
| --- | ---: | ---: |
| Selected system | 15.59 | 14.37 |
| Selected budget | 99.73 | 100.07 |
| Selected pool | 111.20 | 114.15 |
| Fresh scratch | 4.21 | 3.92 |
| Reusable workspace | 4.14 | 3.85 |

In a second run with 4,000 batches, ordinary boxes went from 44.70 to
43.21 ms and boxes in reusable scratch from 13.44 to 12.32 ms. Keeping
all 512 boxes in a list until the end of each batch gave 79.91 to
78.18 ms for ordinary allocation and 24.75 to 24.46 ms for reuse.
The small C loop with a bump cursor took 2.78 ms for the one-at-a-time
case.

Moving a value out of a box now goes straight to its cleanup routine.
This skips the range and string tests that other operations need. For
reusable scratch the hot loop went from 112 to 103 instructions per
box. The 4,000-batch median fell from 12.36 to 11.47 ms. A list
holding all the boxes until batch end took 24.24 and 24.33 ms.

A separate operation for constructing one-word boxes got the loop
down to 89 instructions and 11.19 ms in combination with the cleanup
change. The prototype keeps the general constructor. The extra
operation saved 0.28 ms across two million boxes and the selected
system case got slightly slower. These timings combine both run
orders in the same setup as the block timings.

A separate change gives list and dictionary expressions one owner
from construction through insertion. The compiler moves the finished
result to its destination. On failure it releases the current item,
iterator and partial collection in the same order as an explicit loop.
This also avoids retaining and releasing the collection at handoff.
Over eight jobs the ordinary empty list and dictionary went from
33 locked instructions to one. Two small literals went from 34 to
two, and a four-element comprehension went from 17 to one. With one
reusable arena those counts were already low. The comprehension went
from 16 calls to the generic release function to eight.

For short jobs the timing run used 200,000 repetitions and 48 samples
per build, again in both orders. Each cell gives the median milliseconds
before and after the changes to construction and cleanup.

| Job | Ordinary | Reusable scratch | Selected budget |
| --- | ---: | ---: | ---: |
| Empty list and dict | 17.03 → 13.35 | 30.48 → 28.68 | 165.23 → 162.52 |
| Two small literals | 50.75 → 47.44 | 60.28 → 58.60 | 356.23 → 337.23 |
| Four elements, one loop | 17.87 → 16.46 | 35.18 → 33.08 | 126.55 → 125.52 |
| Four elements, two loops | 18.17 → 17.16 | 29.89 → 39.35 | 130.08 → 132.45 |

The nested comprehension in reusable scratch got 32% slower, despite
executing fewer instructions. Its outer and inner loops are both
`range(2)`. A hand-written loop with space reserved for four elements
took 26.77 ms in a separate run. A list pushing into initially empty
storage took 29.26 ms in the same run.

An unfiltered list comprehension can reserve the product of constant
range lengths. This avoids growing the result while building it. The
compiler uses checked multiplication and falls back to growth when a
bound is dynamic or the product exceeds `i64`. It never evaluates an
inner bound before its loop. For two stepped ranges producing 48
entries, the selected provider saw three requests instead of seven,
matching `list[i64].with_capacity(48)`.

In the 200,000-job comparison with two copies of each build, that
reservation reduced the reusable two-loop median from 39.20 to
30.32 ms and the instruction count from 2,079 to 1,906 per job.
The faster copies had separate medians of 26.68 and 31.48 ms even
though the executables were byte-for-byte identical. The selected
budget went from 128.09 to 126.36 ms, within the variation between runs.
The single-loop control already reserved its result.

### Complete jobs

`applications.py` runs the same ordinary job with six storage policies.
Each cell is median elapsed milliseconds for 4,000 jobs, with a warmup
and 24 measured rounds on one logical CPU. The first column uses the
regular compiler. The budget and pool each live across the loop.
Fresh scratch gets one parent block per job. Both reusable columns
share a single block across the loop. The last forces ordinary drops.

| Job | Ordinary | Budget | Pool | Fresh scratch | Reuse | Reuse with individual drops |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Round-trip four JSON records | 47.07 | 102.45 | 108.38 | 51.39 | 51.13 | 51.61 |
| Split, normalize and count 22 words | 15.98 | 48.62 | 57.33 | 16.49 | 15.65 | 18.40 |
| Sum 512 inputs into 64 groups | 47.06 | 57.62 | 60.22 | 44.99 | 44.45 | 46.91 |
| Build 512 rows and transform half | 99.64 | 110.55 | 112.51 | 57.49 | 57.18 | 99.47 |
| Filter a borrowed slice of 512 readings | 25.59 | 40.65 | 42.40 | 23.69 | 23.43 | 34.71 |

On the row job, keeping the arena and changing only cleanup reduced
total time by **43%**. The reading filter saved 33% on the same
comparison, but only 8% against ordinary allocation. JSON uses a
closure outside the bulk check, so the two reuse modes do the same
cleanup. These times cover complete jobs on fixed inputs, including
building and checking each result.

Over eight row jobs, ordinary cleanup in the reusable arena executed
16 locked compare-and-exchange instructions at the profiled sites and
113 locked decrements. Bulk cleanup executed zero and one. The JSON
jobs executed 104 and 441 in either mode. These instruction counts
indicate the cost of shared ownership. They do not measure how many
objects the program allocated or destroyed.

The first fitting reusable capacities were 4,224, 4,056, 8,400,
29,128 and 12,336 bytes respectively. Timings use 8, 8, 16, 64 and
32 KiB. Heap profiles alone miss the ordinary allocator's mapped
slabs. For example, eight ordinary row jobs mapped 320 KiB of slabs
and peaked at 26,656 heap bytes. Reuse mapped no slabs and peaked at
65,664 heap bytes. Slab mappings measure reserved address space,
which can differ from resident memory.

#### How much does the syntax cost?

Four jobs also pass storage explicitly. This second run uses the
prototype compiler for both spellings and holds the inputs, loops
and allocator policies fixed. Rows and readings use loops for both
versions because the explicit calls need them. Times are medians in
milliseconds for 4,000 jobs, with the same warmup and 24 rounds.

| Job | Explicit budget | Scoped budget | Explicit pool | Scoped pool |
| --- | ---: | ---: | ---: | ---: |
| Words | 50.52 | 48.77 | 55.51 | 56.60 |
| Groups | 57.52 | 57.40 | 61.56 | 60.02 |
| Rows | 110.68 | 110.56 | 113.25 | 113.40 |
| Readings | 40.73 | 40.87 | 42.53 | 41.03 |

The two spellings made the same requests, refused the same 77 requests
in separate failure runs and returned the same blocks. All eight pairs
matched on measured memory use, locks, retains and releases. Scoped
times ranged from 3.5% lower to 2.0% higher. GNU `size` reported 301
to 576 extra text bytes for the scoped versions. In the first run,
compiling the explicit calls with the regular compiler widened the
range to 1.3% lower through 7.4% higher. That comparison includes
differences between compiler builds.

The allocator choice had a larger effect here. For example, on the
word job even the faster spelling with a budget took about three times
as long as ordinary allocation. A budget can be useful for limiting
memory even when it costs time. These comparisons do not predict
the cost of an arbitrary custom provider.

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
