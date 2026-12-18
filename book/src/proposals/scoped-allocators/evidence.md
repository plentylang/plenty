# Scoped allocator evidence

The [design decision](../scoped-allocators.md) rests on a compiler experiment
in `experiments/scoped-allocators/`. Its README gives commands and inputs.
The feature `scoped-alloc-spike` builds a separate driver. The ordinary
compiler and the standard library expose no new allocator operations.

## What the proof sees

The opt-in frontend reads the module graph once. It checks user
functions, defaults and methods for uses of the experiment, including
inside dependencies. Only those programs load the support module.
Ordinary imports and explicit calls to `std.alloc.budget` need none of
its definitions. After resolving names the frontend computes which
calls need a policy and lowers the program.

Ordinary type, ownership, borrow and worker checks
run first. `src/ownership/scoped.rs` then starts at `main` and follows the
typed operations used for native code generation, including hidden slots
and cleanup. The earlier prototype walked user syntax before typing.

### What changes each fact

- A construction introduces an identity and the right to destroy it. A move
  transfers that right. Storage, handles, child providers and active selections
  can each require the identity. The facts exist only in the compiler.
- The checker follows the setup code for `bump`, `budget`, `pool`, `trace`
  and `spare`. A successful constructor must return a fresh registration.
  The provider retains both the storage used for registration and every
  dependency of its state. Failed registration returns that state to the
  constructor for cleanup. Returning `parent.share()` as a fresh owner
  fails even though the Plenty return type matches.
- Calls renumber identities according to argument order, preserving aliases.
  Equivalent inputs share a summary across callers. Generated argument
  wrappers also distinguish call sites so an acquisition points to the
  expression that requested it. The checker binds the summary back to
  the caller's identities and creates distinct identities for
  newly returned arenas. Each storage fact also has a position among the
  arguments. In `same_arena.arena` the second argument survives two calls.
  Swapping arguments moves the acquisition note to the other allocation
  even though both lists use A.
- A summary records possible releases, yielded items, returned payloads and
  writes to mutable arguments and captures. A success and an error can have
  different writes. Matching a result preserves that distinction. Discarding
  it can require the union of both outcomes. If two branches return
  different owners or replace a field with different owners, the checker
  keeps separate paths until the rights agree or leave the frame.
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

A list separates its buffer from its contents. Up to eight items at the
end have individual facts. Earlier records with the same layout share
one set of possible providers per top-level field. Other items share
one set for the whole item. When the length is known, removing the last
item in the prefix transfers those dependencies to the result. Clearing
the list releases its contents and keeps its provider.

A copying slice rebuilds nested lists and boxes through the destination.
An extracted row can therefore need the destination after the new outer
list goes away. Text and `Shared` can retain backing from the source.
The checker follows individual fields, variants, keys and values.
For a summarized row it uses the element type to rule out sharing only
when it can inspect the complete, nonrecursive structure. A consuming
`.slice` moves the selected rows and preserves their dependencies.

The checker and runtime use the same calculation for slice positions.
Given a known length and bounds, the checker finds the last eight
selected positions directly. If a reverse slice moves items from the
tracked end into the summarized prefix, their dependencies move with
them. Selecting an item from a summarized prefix may retain the whole
prefix's dependencies. Unknown bounds may keep every source row live.

An indexed read from a shared view and a successful `get_ref` keep the
selected element's origin. In `view_reads.arena` both operations select
the second string. Its provider must outlive both copies. The first
string, list and byte buffer can go before printing the copies and a
byte read from the buffer. An out-of-range lookup returns an independent
fallback. Changing the index from `-3` to `-2` selects the first string.

For up to eight iterations, the checker follows a range countdown or a
list or view cursor. Every path back to the test must advance the cursor
one place toward the same limit. For longer ranges the checker verifies
that each path back to the condition decrements the countdown once.
It can recover the final length when every such path adds the same
number of items to the original list.

When growth varies, the checker tracks up to four comparisons per path
against fixed integers. The quantity tested can be the `i64` range index
or the length of a local list. It records the length when read, including
any writes earlier in that iteration. A test on one list can control
writes to another. If a length becomes uncertain its tests allow both
outcomes on later iterations.

The checker verifies the index advance and visits comparison boundaries
in execution order. It skips ahead only while every possible path agrees
on growth. A `break` counts its own final writes once. If some paths can
break while others continue, the checker gives up the count. It checks
ownership on every path throughout. Increasing the count from nine to one
million required no extra visits to typed operations in the position tests.

A dictionary tracks up to eight entries by integer, Boolean or short text
key. Each entry separates the key's backing, the value and whether the
entry must be present. Unknown keys and overflow share a summary that
also separates keys from values. Replacing an equal key retains the
original key. Removing the entry releases the key and transfers only
the value. A set's `pop` transfers the stored member itself.

The checker compares text by contents up to 64 bytes. It can reconstruct
simple interpolations of known integers, Booleans and strings, including
`!s`, `!r` and `!a` without a format specification. It recognizes decimal
integers padded with spaces or zeros to a fixed width. It also
follows slices of known text by Unicode scalar position. The spelling
and the result's backing are separate facts. It distinguishes the scalar count
for `len` from the byte count for `byte_len`. Known membership can rule
out the fallback in `get`. A local `get_mut` or `get_ref` at a known
position tracks the original place through `match`, `?` and `unwrap`.

The first eight items a generator yields have separate facts. Later items
share a summary. For each borrowed destination the checker records the
original contents, the writes visible at each suspension and the writes
on normal return. After eight yields the later suspensions share a position.
Completion stays distinct, even for long loops. A helper can return a
position through a mutable argument or report that it consumed the frame.
If the checker loses track of the frame or the caller accesses the
destination, it keeps the possible writes. Dropping the frame can never
undo a later edit by the caller.

Copies of a local enum share a known tag when a match has identified
the variant. Each copy keeps its own payload and cleanup. An assignment
or a write through a loan severs the link. At a join the checker keeps
only links that survived both paths. If several variants can retain
the provider, the diagnostic names the possible variants.

The independent comparisons below cover 148,455 cases.

| Independent check | Cases | What was compared |
| --- | ---: | --- |
| Provider state | 8 | Independently vary the registration parent, the share kept for future requests and the label stored in the provider. Check the dependencies of both success and failure. |
| Copied variants | 8,640 | Start with the five ways three copies can share origins. Vary replacements on two paths, the copy tested, its tag and the copy observed. Compare the tag and both providers after the join. |
| Small lists | 1,296 | Typed edits on three nested lists with three choices of backing per list and two choices of early drop. All 436 valid drops passed and all 860 invalid drops failed. |
| Unknown prefix | 31,752 | Concrete lists with different prefix lengths, mixed backing, known and unknown indices and out-of-range pops. The proof must cover every surviving and transferred dependency. |
| Counted prefix | 4,218 | Split a list of up to 17 distinct identities at every position and extend the first half with the second. Compare removal, reinsertion and replacement against a vector, including both index directions. |
| Slice positions | 20,736 | Enumerate positions for 18 lengths, 12 choices per bound and eight steps. Check each removal and the empty result. Compare all possible sources of each position after permuting the selection. |
| Exchanges and reversals | 8,436 | For 18 lengths compare every index pair in both directions, including one past each end. Check every row before and after reversing the result. |
| Record fields | 17,442 | Join two list lengths up to 17. Check positive, negative and unknown indices before and after reversal or loss of order. Every pop must preserve the providers of the name and blob separately while the ID remains independent. |
| Nested copies | 1,536 | Vary the providers of the outer list, inner row, payload and destination independently. Compare copy and reverse slicing for numbers, strings and shared handles. |
| Dictionary values | 512 | Compare two inserts and a pop with a concrete ordered map. Retain the table or the popped item. Known keys must be exact. For unknown keys the proof must cover every possible equality pattern. |
| Quoted keys | 264 | Compare ordinary native `!r` and `!a` spellings with lookups using a selected provider. Include the first 256 scalars, UTF-8 boundaries and the largest Unicode scalar. |
| Stored keys and values | 24,576 | Compare storage retained by a concrete map and returned by a lookup or pop after a branch, insert or bulk update. Include unknown equalities and missing entries. |
| Range count | 3,468 | Compare direct iteration with the inferred count, using both directions, empty and non-divisible ranges. Separate tests cover integer extremes. |
| Final list position | 1,980 | Compare the inferred last position with ordinary list arithmetic for 11 loop bodies, four initial lengths, nine counts and five indices. |
| Filtered growth | 23,519 | Compare 29 loop bodies with direct iteration. Include descending ranges, tests before and after a write, skipped values, multiple exits and both `i64` extremes. |
| Yielded lists | 33 | Resume through a helper at 11 positions, with an extra step always taken, never taken or uncertain. Check the possible origins of the returned list. |
| Borrowed writes | 39 | Check the original list, ten suspensions, completion and repeated calls after completion, with the same three choices of extra step. |

All ten safe controls rejected by the syntax prototype now pass both
ordinary checking and the experiment. They cover recursion, a function
value, a callback, a closure, a generator, a joined worker, safe field
order, relocation, a final insertion after a loop and a dead conditional.

Further controls pass. They cover removing the first of nine items, a
dead branch tested against an empty list's length, `xs.pop(len(""))` and
four positions after a loop and a final append. Skipping 22 in `range(40)`
permits `xs.pop(39)`. Stopping at `len(xs) == 22` permits `xs.pop(22)`,
with either `break` or `continue`. Dictionary cases remove the only entry
with `table.pop(7)` or find `"item7"` with `f"item{7}"`, `f"item{7:01d}"`
and `f"item{7!r}"`. The conversion can add a scratch request even when
the spelling matches.
These controls say little about rejection rates in applications. Two
small variations show where the checker loses precision.

| Rejected edit | What remains unknown | Accepted equivalent in this example |
| --- | --- | --- |
| `xs.pop(35)` after skipping five separate indices in `range(40)` and appending once more | The fifth comparison exceeds the bound for a single path | `xs.pop()` |
| Removing `"item7"` with `table.pop(f"item{7.0:.0f}"?)` | The spelling of a floating-point field | `table.pop("item7")`, which also avoids allocating the query |

The proof rejects a merge that would erase a destruction right. It also
excludes uncertain borrowed positions for managed elements, mutable access
to an owner from a suspended generator, arbitrary destructor effects, foreign calls and
unresolved indirect targets. It checks the bodies of `current`, the selected
`Box` adapter and `detached_copy`. A shallow string copy in `detached_copy`
breaks the proof at the caller. Registration, provider callbacks, byte
buffer primitives, JSON emission, field conversions,
SQLite statement primitives and writes to a reserved slot use trusted
contracts. The checker follows the generated code that fills, publishes
or discards each slot. There is no independently checked interface for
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
- In `key_transfer.arena` the original key uses A, its equal replacement B
  and the new value C. The duplicate can be released with B immediately
  after the update. A can go after `pop`, while the result keeps C live.
  In `borrowed_rows.arena` a helper can remove the last A-backed row
  through `get_mut` without disturbing a B-backed row at another key.
- `hook.arena` prints the node count before a completed document releases
  its nodes and arena. The hook runs on neither failed constructor path.
  In `documents.arena` replacing one entry releases that document before
  the next statement. Clearing the dictionary leaves a popped document
  usable.
- In `box_error.arena` a local arena backs a list passed to `Box(rows)?`.
  Refusal drops the list before propagating `AllocError`. Changing the
  operation to `out.box(rows)?` and widening the error type makes the
  list escape. The diagnostic identifies `BoxError.Allocation.original`.
- In `box_owner.arena` an arena pays for a box that contains the arena
  itself. Taking the owner out releases the box first. Dropping the whole
  box would destroy the owner while its storage was needed for cleanup.
- A list display and `list[i64]()` used to take different paths. Displays,
  constructors and collectors now select at the same point, including
  empty owners first grown after selection. `str.repr` and `str.from` use
  selected formatting. Fourteen comparisons with ordinary conversions
  reproduced the same text.
- The checker follows generated formatting helpers through writer
  construction, specification checks, final decoding and error conversion.
  A test redirects only the helper's final call to independent storage.
  The caller can then release its provider with the string live, even
  though the template and helper signature are identical.
- A JSON encoder starts with zero bytes written. Emission can change the
  count on either exit. Keeping the initial zero would skip an error
  branch that saves a label at offset one. The checker forgets the
  count and follows `take` through replacement and error construction.
  The saved label prevents early release of its provider.
- An explicit borrowed method receiver can delay teardown even when all
  grants balance. With the ordinary compiler, `(&a).list_with_capacity`
  lost 280 bytes including indirect storage in a reduced Valgrind case.
  Calling the method on `a` released everything. The experiment preserves
  the receiver place and rejects materialising a dependent class through
  such a borrow. The underlying compiler defect is tracked separately as
  issue #1108.

The module resolver distinguishes local uses from global function
references before the experiment rewrites calls. In `url_storage.arena`
the user function `pairs` used to change how the compiler interpreted a
list called `pairs` inside the library. The test also renames the helper
and compares the traces. In a separate check, `make = make` takes a
function as a value and subsequent calls use the local binding. Both
the local and a same-named callable parameter inherit the selection.

Selected byte constructors keep their declarations. The experiment
replaces the native allocation step in a separate body. This preserves
`from_list(values=...)` and prevents `from_bytes` from accepting the
extra bounds of `Allocator.slice_bytes`. Argument diagnostics omit the
hidden policy parameter. `Bytes.slice` checks its range before taking a
view, so a negative start still traps instead of clamping.

## Native results

All 147 runnable cases passed `--check` and produced identical output in
the default, `--fast-compile` and `--shared` builds. The harness also
tries `escapes.arena` and 102 edits that request premature release.
These include moving the reading list pipeline, a decoder helper, a writer
and two storage callbacks across packages before making the edits.
Each diagnostic agreed across the six check and build combinations.
None of the 618 attempts produced a binary.
Valgrind Memcheck found no errors or definite or indirect leaks in
294 default and fast-compile runs. These checks cover
only the tested inputs.

The counting parent logs its grants and releases. It pads extents to encode
the low six bits of a sequence number. The harness requires a unique live
extent per label and matches every release, maintaining both outstanding
block and byte counts. The zero baseline is taken after parent setup. A
trace collision fails the test. At each baseline the harness also checks
which providers remain alive. Creation and destruction events must pair
even for a provider with no successful requests.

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
- In `provider_state.arena` one provider supplies a formatted label and
  another pays for registration. After the caller drops the label, the
  child retains its own copy until its destructor prints the name. Both
  registration refusals and all three later list refusals returned each
  provider to baseline. Dropping either provider before the child points
  to the corresponding acquisition and the call that retained it.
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
- In `nested_copy.arena`, rebuilding two lists with two strings each
  required 13 requests. All 13 refusal points left the last source string
  readable. After success, the program destroyed the source arena before
  printing the new rows. In `tracked_share.arena` the program dropped a
  share, cleared a list of shares and grew the surviving list through
  its original provider before destroying it.
- In `nested_slice.arena`, both `copy(groups)` and `groups[::-1]` rebuilt
  two numeric rows in B. Each took nine grants. After destroying A and
  removing a row, the program dropped the new outer list. Growing the
  row took a tenth grant from B even inside a scope that would refuse
  its first request. In `shared_slice.arena` the row was a string.
  The program could release both list buffers before printing the string,
  but its third provider had to stay live.
- In `byte_slice.arena` two successive crops of a byte literal produced
  a `Bytes` value with eight bytes. Reversing it used B. With A selected,
  B refused the first extension, leaving eight bytes. Retry grew it to
  16. Clearing the result left B responsible for the buffer.
- In `byte_owners.arena` the original buffer and `empty_like` used four
  grants from the source provider, including growth under another
  selection. A copy and a list used five grants from a second provider.
  Decoding the copy took one grant from a third. The program released
  the source before decoding, then released both copies before printing
  the text. Keeping the empty-like buffer, either copy or the text live
  identified the corresponding provider.
- In `byte_converter.arena` thirteen operations matched all 671 lines
  of the explicit trace. Three refusals surfaced as `BytesError.Allocation`
  and twenty as `AllocError`. Lossy decoding replaced each malformed
  prefix with U+FFFD. In `byte_errors.arena` all three strict conversions
  of truncated UTF-8 reported `InvalidUtf8` without requesting storage.
  A valid subrange reached the provider's first refusal. All four errors
  outlived it.
- In `trim.arena` the discarded separators and the original list used
  one provider. After `lines[1:-1]` the program destroyed that provider
  before reading either selected string. Each string then outlived a
  different set of buffers. Extending the slice to the last separator
  identified `rows[2]`. An unknown starting index retained `rows[..]`.
- In `copied_record.arena` a dictionary held an optional boxed row.
  A copy rebuilt the table, box and numeric list in nine requests. Each
  refusal left the source usable. A pop released the stored key, leaving
  the label shared with the source and the list in the destination.
  `repeat_copy.arena` exercises two copies separated by an insertion
  at an unknown key. The second copy must retain the inserted string.
- In `padded_key.arena`, a literal query removed an entry with a formatted
  key. The key's arena was destroyed before the returned list was printed.
  Removing one space from the query kept the stored key live. The diagnostic
  named that key. Keeping the returned list instead blocked release of
  the list's provider.
- In `capped.arena`, a descending loop paused at eight rows, resumed
  at index 50 and stopped after keeping 22 inputs. An initial row and
  a second write on one iteration brought the length to 24. Removing
  the last, separately allocated row with `xs.pop(24)` allowed immediate
  destruction. Resuming at index 20 instead left that row at `xs[19]`.
- In `boxed.arena` an ordinary generic helper returns the same
  `Result[Box[T], AllocError]` inside and outside selection. On refusal
  the document releases its list and destroys its arena before the caller
  handles the error. In `retry_box.arena` the explicit operation returns
  the document. The caller drops the refusing provider, prints the original
  list and retries through another provider.
- `shared.arena` puts a selected list in a system-allocated `Shared`.
  The second handle keeps the list live after the first is dropped. Giving
  a shared value control of an arena would require proving which handle
  is last. The experiment declines that case.

### Calls, suspension and cancellation

- In `packages/app/pipeline.arena` a helper captured the caller's output
  policy before selecting scratch. An imported package parsed a reading
  list, built an index in a second scratch scope and published a boxed
  report under the captured policy. The package used ordinary slices,
  comprehensions, formatting and `Box`. Scratch supplied nine grants and
  output supplied 21. At peak 19 blocks held 2,560 requested bytes
  (3,355 with trace padding). After scratch destruction seven output
  blocks held 976 requested bytes. The caller printed the report and
  dropped it before destroying output.
- Replacing the title slice or the row formatting with a borrowed input's
  string prevented scratch destruction. The diagnostic named
  `report.value.title` or `report.value.rows[0]` and traced the selection
  in the application, the slice in the dependency and the call to
  `publish`. Forcing `system()` instead of reselecting the captured policy
  bypassed all 21 output refusal points.
- Moving `process` into the dependency preserved all 1,146 trace lines,
  including the 30 refusals. The helper now captures the caller's
  selection, creates scratch and enters both scopes inside the package.
  Sharing either field points to the new drop in `lib.plenty`.
- In `packages/app/defaults.arena`, the application's `make` would return
  `[999]`. The library's constructor default calls its own `make` and
  returns `[17]`. That call and a generic method's empty list default
  cost six requests in the application's provider. Supplying a list to
  the method makes zero requests there, even when it grows to `[8, 9]`.
- In `protocol.arena`, `Builder` satisfies both a concrete and a generic
  method requirement. Adding an allocator parameter to `make` would
  invalidate the declaration. The compiler preserves its signature and
  selects a second body at the call. A refusal reached the caller. The
  retry and the generic `pack` used three grants each. A nested system
  override made no requests to that provider.
- `method_generator.arena` creates an iterator through an enum method
  under A and advances it under B. The yielded list uses A. A class
  method with the same name returns a scalar and makes no requests.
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
- In `yield_order.arena` a helper returns a list from A, then one from B.
  The caller can drop the iterator, the second list and B before reading
  the first list. `resume_writes.arena` stops three frames at different
  positions. Only one leaves an allocated row in its destination.
- In `resume_branch.arena` the second call can return early, leaving
  `[[1]]` in the caller's list. A second item means the generator cleared
  the list. Matching the result lets the caller clear only on `Nothing`.
  `consume.arena` moves two frames through helpers. The caller must handle
  a failed print before assuming a field or a dictionary entry is empty.
- In `exhaustion.arena` a generator clears its borrowed list after yielding
  40 items. A `break` after item 40 skips the clear. Collecting all items
  takes seven requests in B. Refusing either of the first two leaves the
  producer unstarted. Refusing any later request leaves `[[7]]` in the
  caller's list. Handling the error with `clear` releases that row in A.
- In `yield_owner.arena` each resume returns a different document with
  its own arena. The consumer drops the iterator and the second document,
  reads the first and then releases it. The parent stays live throughout.
  The checker verifies that the frame can be dropped at each suspension
  and that the caller can immediately destroy the newly yielded value.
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

The sweeps below refuse each successive request. All 463 attempts
reported the error. A caller can retain earlier published writes.
Unpublished storage was released. Explicit selection matched the
traces for byte conversion, URL, Counter ranking, JSON, SQLite and formatting.

| Refused operation | Attempts |
| --- | ---: |
| Child registration and list construction through the same parent | 2 + 3 |
| URL parsing, Counter ranking and JSON text encoding | 3 + 7 + 7 |
| JSON decoder workspace, key, text and number events | 8 + 1 + 1 + 1 |
| Parsing a nested object and encoding the resulting tree | 29 + 8 |
| URL bytes, text, query pairs and final string | 29 |
| Query pairs with separate buffers, list and string providers | 6 + 3 + 4 |
| Counter construction and the first insertion | 2 + 3 |
| Counter updates after construction | 8 |
| Ranking with a separate stable sort workspace | 1 |
| Stable sort workspace and cached key storage | 1 + 3 |
| List copy inside `sorted` | 3 |
| SQLite column reads and growth during a blob append | 7 + 1 |
| Two SQLite rows with optional text and blobs | 9 |
| Key-value scan with separate providers for key and value | 2 |
| Error formatting in a named key for both sorts | 7 + 7 |
| All three operations in one helper with overlapping lifetimes | 17 |
| JSON encoding with separate workspace and string storage | 6 + 1 |
| JSON delivery with a writer receipt, then delivery from a configured encoder | 11 + 7 |
| Comprehension formatting three names | 21 |
| Empty, sized and range-based lists and two text conversions | 9 + 22 |
| Generic initializer and omitted argument expressions | 10 + 10 |
| Outer dictionary construction and insertion of an owning document | 5 |
| Detachment of two rows with shared text | 13 |
| Collection of 40 yielded items | 7 |
| Formatting a key with two padded integers | 13 |
| Formatter buffers, input list, field spelling and publication | 5 + 3 + 4 + 1 |
| Formatting a key with escaped Unicode text | 46 |
| Reading list in a separate package, scratch then output | 9 + 21 |
| Copy and reversed slice of two numeric rows | 9 + 9 |
| Successive byte slices and reversal | 4 + 2 |
| Byte construction, copies and strict or lossy decoding | 23 |
| Copying a dictionary of optional boxed rows | 9 |

In `counter_storage.arena` a generic factory selects the dictionary.
Adding a key from a different provider grows the original table.
Adding equal text from a third provider changes the count from two
to five. That third provider can be destroyed immediately. The first
key outlives removal and destruction of the table through the ranking.
A zero limit keeps only the result list's provider.

The checker follows the initializer, `add`, `update`, `total` and `remove`
through their dictionary operations. A mutable loan of a number at an unknown key
discards the old counts before a helper can change one. Otherwise two
unknown values at the call boundary could hide a write and leave a
stale branch condition. An exact key preserves the other counts.

In `counter_errors.arena` the caller releases the table before reading
the submitted key from `Allocation` or `Overflow`. Moving the key
provider's drop above the match identifies `added.Err.Allocation.0`.
After overflow the original count was `i64.MAX`.

In `counter_update.arena` the dictionary grew through its original
provider. Copying a string key shared its backing and made no request
through the caller's scratch provider. Refusing each growth request
left zero, five or nine inputs applied. Starting with an empty counter
and adding one per input made `total()` the retry offset. Each retry
finished with 14 inputs and 13 distinct keys. The input list's provider
was destroyed before the final count. Destroying the first key's provider
on the failure path identifies the write to `counts._counts[..]`.

In `ranking_storage.arena` the checker follows the cutoff heap,
dictionary iteration, key copies and final sort. A custom ranking
policy used six requests for the heap and result. The caller supplied
the 528-byte merge workspace. Refusing that request released the
unpublished rows. On retry the table and workspace were destroyed
before the first and last of 20 rows were read. Explicit and inherited
workspace choices produced identical 209-line traces.

In `sort_storage.arena` the corresponding list and slice calls produced
identical traces to their explicit forms across 132 lines. All four
workspace refusals preserved the input. The checker tests the stable
sort key on an arbitrary row. The key can return an error but must
leave the caller's storage facts intact.

In `sort_subset.arena` only the middle two strings can trade places
through the exclusive view. After an exchange and a reversal, extracting
either endpoint lets the names provider go. Either middle position can
keep it live. Unknown bounds can lose order for the entire list.

In `sorted_copy.arena` a generic `sorted` call matched the 91-line trace
of an explicit copy followed by an in-place sort. Refusing each of the
three copy requests preserved the source. On success `result.Ok` kept
the new list provider and `result.Ok[..]` retained the shared text.

In `sort_error.arena` the rejected string outlived its input list in
`result.Err.str`. In `sort_callback.arena` the key formatted a new
message instead. A stored function, a named function and an explicit
workspace call reproduced all 494 lines. Each error message used
seven requests and outlived the input and separate workspace.

In `report.arena` the parsed URL and ranking remain live while the
helper encodes JSON. The 17 requests totalled 3,488 bytes. Peak live
storage was 2,280 bytes during ranking. The number of live blocks
peaked later at 11 during encoding. A budget of 2,279 bytes refused
the operation twice. The exact budget succeeded twice.

The explicit and inherited helpers produced identical traces for
success and all 17 refusals. Each failure preserved the operation's
error type, including the JSON offset. The provider was destroyed
before the caller inspected the boolean or error. Returning the
encoded string instead left `result.Ok` dependent on the provider.

In `json_chunks.arena` three input chunks split a Unicode escape and a
string. The input window, nesting stack and unfinished token used eight
grants from the decoder's provider. The key, string and 30-digit number
each used one grant from the caller of `next()` that completed the token.
The decoder released its workspace before the caller printed the key.
Each event then outlived the previous provider. Unpacking the tuple
kept copies in the original tuple until `drop(row)`. Moving `read` to
a separate package reproduced all 265 lines. Retaining the number
identified the `next()` call in the dependency.

In `json_progress.arena` a refused `feed` left the offset at zero.
Retry consumed 30 bytes and returned `Pending` without publishing a
number. After `finish` the provider refused the number's string.
Both later `next` and `feed` calls reported `InvalidState` at byte 30.
All four errors outlived the decoder's provider.

In `json_roundtrip.arena` a helper selected scratch for parsing and
inherited the caller's provider for encoding. The caller released
scratch before inspecting the result and both providers before printing
a failure. Using `parse` on a byte view and `encode_text_in` with the
captured caller choice reproduced all 1,671 lines.

The checker follows the parser's stack of partly built arrays and
objects. When a loop join has discarded their layout, a move recovers
one level from the field type. Each possible owner retains the whole
set of providers. A scalar or empty variant retains none. In
`json_scalars.arena` four scalar results and three errors outlived
scratch, including a duplicate key at byte nine. In `json_extract.arena`
the input provider went away before the caller popped an object member.
Moving its key or the last string of its array kept scratch live.
An owning slice released that dependency once the original was dropped.

In `event_copies.arena` a helper overwrote one copy of a Boolean event
with a string. Copying the Boolean back released the string. Matching
either copy then allowed the provider to be destroyed before printing
both copies. Omitting that assignment identified the write through the
helper's mutable argument.

In `json_storage.arena` one argument supplies two providers. Six grants
held the encoding workspace. One held the final text. The checker follows
`encode_text_in` through both user methods, so the caller can destroy the
workspace before printing the text. Decoding through the buffer provider
instead keeps it live through `result.Ok`. On each refusal both providers
were destroyed before the caller printed the error.

In `channels.arena` three libraries use the same storage adapter.
Initially empty buffers use its configured provider. A reserve with
positive capacity and a call to `decode_text` use the current selection.

| Operation | Observed requests |
| --- | --- |
| `json.encode_text_in` | The configured provider paid six times per attempt. The caller refused the first final string and supplied the second. |
| `fmt.string_formatter_in` and `finish_in` | Three scratch grants, two data grants and one final string came from three providers. Reversing the adapter's capacity test exchanged the scratch and data providers. |
| `url.parse_in` | No requests reached the configured buffer provider. Three grants from the caller held the host, path and query. The path outlived the input and the parsed URL. |

The checker follows component construction through `parse_in`, `optional`
and `text_of` to the adapter's decoder. A dependency on the returned path
points to that decoder and the application's `parse_in` call.

In `json_writer.arena` a writer accepted `[`, saved a label and returned
an error on its second call. The checker follows `write_pending` through
`write_all` into the resolved writer. Clearing the source label alone
leaves `writer.saved` live. Clearing both releases the label before retry.
Only `42]` remained pending. The writer held `[42]` after the encoder
and its workspace were gone.

In `writer_receipt.arena` the caller's selection reached a generic
writer through `json.write_value`, `write_pending` and `io.write_all`.
Four requests built the encoder. Seven formatted the writer's receipt.
Refusals during encoding returned an allocation fault at offset zero.
Refusals in the writer returned a stream fault at offset four. Retrying
delivery from a configured encoder preserved all four bytes through
seven failures, then sent them once.

Calling `write_value_in` with the current provider reproduced all 331
trace lines. Moving the writer to another package did too. Passing an
independent provider to `write_value_in` released the encoder workspace
before the caller read the receipt. The diagnostic for early release of
the receipt's provider identifies the allocation in the dependency and
the call that wrote `receipt.saved`. The experiment follows these
specific library helpers. Other callbacks need their own coverage.

In `format_roles.arena` three ordinary helpers start a writer, render a
list and publish the text. Explicit selections under a one-byte ambient
budget reproduced all 269 trace lines. Each field refusal preserved
the writer's `rows=` prefix. The input and field providers were gone
before publication. The first publication failed. Retrying under a
different provider produced `rows=[123456789, 987654321]`, which was
printed after destroying the writer and its provider.

In `format_spec.arena` an invalid fill, alignment or width released both
providers before the caller printed `InvalidSpec`. A valid specification
produced `···é🙂···` after the input provider was gone. Both the matched
text and the original result kept the output storage live.

In `quoted_key.arena` a 48-byte key used 46 requests for 3,680 bytes.
Rendering `!a` grows the cursor as it writes the escaped text. Peak live
storage was 976 bytes. A budget of that size sufficed twice. A bump
region retained earlier buffers, so 3,680 bytes sufficed once. Taking
one byte away from either limit made the first attempt fail. Releasing
the input was valid before lookup. Releasing the key's provider required
removing the entry and dropping the local name.

| Case | Observation |
| --- | --- |
| [URL](../../design/stdlib/url.md) | Two helper calls reached parsing. Three component grants succeeded. Refusal on the first request returned an error. |
| [Counter](../../design/stdlib/collections.md) | Ranking 40 keys down to 20 used three heap requests, three result requests and one stable-sort workspace request. Refusing the seventh cleaned up the result. |
| [JSON](../../design/stdlib/json.md) | Encoding to bytes took six grants, text seven. Refusing the text conversion propagated an error. A separately configured encoder refused the replacement in `take` at request five, preserved one pending byte and succeeded at six. `write_pending` used a cursor with its own two writer grants. |
| [SQLite](../../design/stdlib/sqlite-rows.md) | Fresh collection of two TEXT/BLOB rows used nine grants. Existing-list refusal at six released the partial row. With a pre-existing A row in a B list, refusal at ten preserved that row and one complete new row. Retry appended only the pending row. Clearing discharged A while B remained live. A surviving name also blocks release. |
| [Key-value reads](../../design/stdlib/kv.md) | With a limit of one, A granted two key requests then refused the value. Both grants returned before A was dropped. B granted four requests for the same row. Either buffer blocks destruction of B. A successful lookup used two grants. A missing key and the exhausted scan made zero grants. |

In `url_codec.arena` the checker follows the URL grammar, percent
encoding and decoding, query conversion and final assembly. The seven
operations after parsing used 29 grants. Ordinary calls and explicit
B13 calls produced the same 1,019 lines across the refusal sweep and a
successful round trip. A literal plus in the query value became `%2B`.
Only the final string kept the result provider alive. In `url_errors.arena`
the caller printed escape offsets 10 and 28, an invalid UTF-8 error and
an invalid port at byte 21 after dropping the provider.

In `url_storage.arena` the query needed six requests for temporary bytes,
three for the list and four for strings. Every refusal released all
three providers before the caller printed the error. After success the
last key and value needed only the string provider. Moving the storage
factory into a package reproduced all 307 lines. Changing one method
to decode through the list provider made `last.key` keep it alive.
An empty query also retains the list provider for later growth.

In `sqlite_values.arena` reading a column name, two text values and
two blobs used seven requests. The explicit and inherited calls matched
across 112 lines. A refusal left the statement ready for another read.
Neither nullable read requested storage for SQL NULL. Appending a
blob used the destination's provider. Refusal left its original two
bytes intact. Retry grew the buffer to four bytes.

In `sqlite_rows.arena` a generic factory returns an empty list. Ordinary
`collect()`, explicit `collect_in(&a)` and the factory produced the same
121 lines. At each refusal every earlier grant returned before the
caller received the error. On success a helper extracted an ID and a
blob from the last row. Seven grants returned when the row and list
were dropped. The blob kept two grants. The ID outlived the provider.
Choosing `system()` inside the factory let the caller drop its provider
with the blob live. A NULL name and blob on the first row reduced the
request count from nine to six. Omitting both names reduced it to seven.

In `kv_storage.arena` the checker follows scan readiness, both blob
reads, the storage callback, entry construction and error conversion.
One-byte keys used the configured provider. Longer values used the
caller's selection. Refusing either value request released both key
grants. A new provider could then read the same row. The next scan
returned nothing. Moving the storage method into a package reproduced
all 60 lines. At compile time the length is unknown, so either field
can keep either provider alive.

The row proof covers the generated direct decoder. It rejects fallback
decoders that can run custom constructors. The native serialization
stack check also limits which providers can run. A factory that keeps
an allocator handle or obtains one with `current()` failed this check.
The working adapter starts with system blocks and logs grants, refusals
and releases using scalar labels.

## Repeated direct calls

The first checker expanded every call independently. A synthetic program
defines `f0(x) = x`, then `fN(x) = fN-1(fN-1(x))`. The source grows linearly.
At depth 15, checking took 24.21 ms. At depth 16, just 692 source bytes
exhausted the 100,000-visit limit. These were release builds with seven
measured checks after warmup.

The typed checker took 2.5115 ms and 2.5805 ms at those depths. Depth 24
took 2.7125 ms against 2.6455 ms for ordinary checking. These are medians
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
| Ordinary B13 | 38.27 (36.27–39.69) | 70.33 (69.34–72.91) | 175,919 | 189,192 |
| Ordinary experimental driver | 38.14 (36.70–50.47) | 70.12 (69.29–71.95) | 175,919 | 189,192 |
| Explicit B13 budget | 72.81 (70.34–78.07) | 337.43 (332.77–379.82) | 202,138 | 217,488 |
| Same explicit source in driver | 74.74 (71.26–77.59) | 333.88 (328.90–376.90) | 202,138 | 217,488 |
| Explicit parameter and selected literal | 76.83 (74.81–82.89) | 338.92 (333.91–343.30) | 203,570 | 219,144 |
| Inherited budget | 77.78 (73.92–90.19) | 341.25 (337.99–360.12) | 203,874 | 219,464 |
| Mixed callers, shared body | 77.07 (72.78–83.15) | 96.44 (95.15–104.75) | 205,762 | 221,336 |
| Mixed callers, specialized | 76.80 (73.71–87.23) | 70.78 (69.44–87.04) | 206,342 | 221,952 |

The B13 budget version reserves a list and appends four items. The two
selected literal versions use the same controlled budget. One passes
the provider down explicitly and selects it inside the factory. The other
selects it in the loop and inherits it through both calls. Moving selection
out to the caller added 304 text bytes. Inherited selection took 0.7%
longer at the median and won 3 of 24 pairs. At the earlier checkpoint
it took 0.5% less time. The two forms differ by only three instructions
per iteration. These runs give no consistent speed advantage to either form.

The mixed cases call the same helper once under a budget, then repeatedly
from the system root. Splitting those paths added 580 text bytes and avoided
three per-iteration system heap calls. Specialization reduced median time
by 26.6% and beat the shared body in all 24 paired batches.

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

## Cost of three library operations

The report comparison uses the same machine, controls and 24-batch
method. Each executable sets up a Counter and JSON tree once, then
checks the URL path, first and last ranked entries and encoded text
on each of 20,000 calls. The explicit helper accepts a budget and
passes it to three `*_in` operations. The inherited helper takes
ordinary inputs and the caller selects the budget around one call.

| Case | Compile (ms) | Run (ms) | Text bytes | File bytes |
| --- | ---: | ---: | ---: | ---: |
| Ordinary B13 | 123.18 (115.07–134.92) | 150.17 (146.84–168.99) | 409,739 | 445,304 |
| Ordinary experimental driver | 125.72 (112.87–135.22) | 149.41 (146.83–153.48) | 409,739 | 445,304 |
| Explicit B13 budget | 135.01 (124.14–144.26) | 221.66 (216.56–247.34) | 450,827 | 489,984 |
| Same explicit source in driver | 140.23 (122.36–161.03) | 222.16 (217.14–234.15) | 450,827 | 489,984 |
| Inherited budget | 139.56 (126.62–158.47) | 222.64 (217.99–227.05) | 451,787 | 490,960 |

Both control pairs were byte-identical across drivers. Inheritance
added 960 text bytes and 3.4% to median compilation time relative to
explicit B13. Runtime medians differed by 0.45%. Inheritance was
faster in 10 of 24 pairs against explicit B13 and 12 of 24 against
the explicit form in the same driver.

| Case | Heap calls / bytes per report | Retains / releases per report | Locks per report | Program peak heap bytes |
| --- | ---: | ---: | ---: | ---: |
| Ordinary in either driver | 2 / 1,440 | 84 / 84 | 0 | 4,416 |
| All three budgeted cases | 17 / 4,208 | 137 / 171 | 34 | 5,944 |

Instruction counts were about 135,600 per ordinary call and 173,000
per budgeted call. Heap peaks include setup and runtime storage.
Each program also retained sixteen 64 KiB pool slabs. The separate
2,280-byte budget threshold measures simultaneous requests to the
selected provider. The experiment simplifies how the caller selects
that budget and retains the cost of B13's allocation machinery.
