# Scoped defaults and owned arenas

**Decision for issue #1107 — keep explicit B13 storage selection.**
The experiment can pass a caller's choice through a package, including
constructors, methods and omitted arguments. It can check the release of
an arena that travels with its data, even through a suspended generator.
That proof requires the complete program, a bounded analysis and trusted
contracts for selected operations. The [tests and measurements](scoped-allocators/evidence.md)
support keeping general adoption unscheduled.

## Three separate operations

A controlled arena would own a provider. Selecting it would temporarily change
where fresh storage comes from. Destroying it would return all its backing,
including registration metadata, to its parent **before the destruction
finishes**. A parent can cache those bytes. The process's resident size need
not fall.

The examples use the experimental driver in `experiments/scoped-allocators/`.
They are proposals for the language.

```text
a = bump(8192)?
mut regular = [1, 2]?
mut rows = with use(&a):
    regular.append(3)?
    [4, 5]?
rows.append(6)?
drop(rows)
drop(a)
regular.append(7)?
```

`regular` grows through the system throughout. `rows` keeps A after selection
ends, including if it started empty and first grew outside the scope. Reversing
the two drops is an error. For purely temporary work, `with bump(8192)? as a:`
would also destroy A on leaving the body. Its result must be independent of A.
Separate construction lets several scopes reuse one arena.

[Plenty's retained handles](../design/stdlib/alloc.md) have a different
contract. A list can outlive `drop(handle)`, grow and release through its
provider. The final reference releases the provider. Keep that contract for
`std.alloc.Allocator`. Require a distinct owner for a reclamation guarantee.

## Which provider pays?

| Operation | Proposed rule |
| --- | --- |
| New owner, workspace or element construction | Inherit the innermost active default through synchronous calls. Start at the system root. |
| Move, loan or shared string | Carry the origin of the storage that survives. Moving a row into a table does not move its payload to another allocator. |
| Growth, replacement of internal buffers, destruction | Use the owner's policy. A configured encoder keeps it across `take()`. |
| Writing to a destination | Honour the operation's contract. A row collector decodes into the destination's policy. A writer grows its own buffer. |
| Explicit provider | It wins for the role named by the operation. Propagate refusal through that operation's error contract. |
| Provider setup, callbacks and teardown | Use a designated parent, with a system root. Never select the provider recursively to maintain itself. |

The choice is made at each allocation site. A comprehension may have an outer
list, formatting workspace and an independently stored string per iteration.
Manually choosing the outer list alone cannot route the other requests.
Compiler-generated storage needs the same audit as library code. The scope
does not bound native SQLite pages or execution workspace, process metadata,
foreign allocations or arbitrary I/O internals.

For example, `fmt.string_formatter` selects the provider for a writer's
buffers. A later `output.format(f"rows={rows!r}")` can use another
provider for the field spelling. The writer keeps its own policy when it
grows. A third selection around `fmt.finish(&output)` supplies the final
string. If publication fails, the caller can retry with the same writer.

A generic storage argument can make several choices. For instance, an
adapter can supply its own buffer to `json.encode_text_in` and ask
`current()` for the final string. The buffer may disappear before the
caller reads the string. The proof needs the adapter's actual methods to
identify which provider must survive.

An override must preserve the operation's failure contract. `Box(value)`
consumes `value` on refusal and returns `AllocError`. The explicit
`out.box(value)` returns the original value alongside the cause so the
caller can retry. In either case, taking the contents with `*boxed`
releases only the outer storage. A document inside keeps its own arena.

The experiment has no selected constructor for `Shared`. Use an explicit
`with system():` for that allocation inside a selection. Each share retains
the storage dependencies of its contents.

[Package declarations](package-allocators.md) would choose at the definition
site. For a combined design, use a declaration only when a call has no active
override. An explicit `with system():` must mask that declaration and an outer
override. [Result storage](result-storage.md) describes fixed system shorthand.
Reinterpreting that shorthand inside a scope would change where a dependency
can fail. Require explicit adoption across package and ABI boundaries before
promising transitive control. A dependency with an unknown policy must be
reported as a boundary.

## What must be proved

Give every arena construction its own identity. For each value, take the
union of dependencies from its own storage, future growth, retained handles,
nested values, shared backing and pending cleanup. Types stay ordinary
`list[str]` and `dict[str, list[str]]`. Dependency sets exist only in the
compiler. A selection itself keeps the selected owner live.

At every destruction, check the value escaping the scope and every slot whose
cleanup is still pending. This includes replacement, explicit returns,
propagated errors and caller-owned destinations. Follow
[lexical destruction order](../design/language/05-ownership/07-destruction.md).
Transfer the block result first, destroy inner locals, then end selection and
run the [manager exit](../design/language/08-errors/03-resource-scopes.md).
An outer manager resumes with its own policy. A last read can end a loan
while a later destructor still needs storage. Fatal traps do not unwind.

```text
a = bump(8192)?
mut xs = with use(&a):
    [1, 2]?
other = a
xs.reserve(512)?      # Failure cleans up other before xs
drop(xs)
drop(other)
```

A stable address makes the growth valid. The new binding changes who cleans
up first. Match the reserve result and drop `xs` before `other` on **both**
paths, or keep the original declaration order. Moving the provider inline
would also leave pointers into its former slot. A blanket ban on moves would
reject the safe match. A proof of stable placement could permit inline state
in fixed locations, but relocation in a growing list needs another solution.
The experiment uses B13's allocated provider state. Registration can fail and
handles and blocks retain atomic counts.

A child provider can depend on several arenas. Its registration may use
one parent, its future allocations another, and a stored label a third.
Each must outlive the child. Failed registration returns the state to the
constructor, which must release its fields or carry them in the error.

### Moving an arena with its data

The experiment represents the right to destroy an arena separately from
the set of identities its data needs. Returning the same record type twice
creates two independent identities. Moving a record transfers its right.
Replacing a field must first permit destruction of its old contents.
`replace` can instead give the old right to the caller, which must keep
it until the old nodes are gone.

`Document` must destroy `nodes` before `arena`. With these fields in
declaration order, this construction also has safe failure cleanup.

```text
class Document:
    nodes: list[i64]
    ok: i64
    arena: alloc.Allocator

Ok(Document(nodes, last()?, a))
```

If `last()` fails, `nodes` is pending on the operand stack and `a` is
still a local. Unwinding drops the nodes first. Moving `arena` ahead of
`ok` and calling `Document(nodes, a, last()?)` preserves whole-record
destruction order and changes the failure path. The pending operands unwind
in reverse evaluation order and would destroy `a` first. The checker
rejects that construction.

An initializer can fail before or after taking `arena`. Its initialized
fields need cleanup on both paths. A user destructor runs only on a
completed object, ahead of the fields. The experiment admits a small set
of observations such as printing a field's length. Mutation or a call
with unknown cleanup effects prevents the proof.

A list or dictionary can also hold a `Document`. Growth moves the handle
while the provider stays at its registered address. Replacing an entry
destroys the old document. Removing it with `pop` transfers the right to
the result. Clearing the collection then destroys only the remaining
documents. The checker must be able to identify each owner on every path.
It rejects moves that would lose an identity in a list prefix or among
unknown keys.

With `Counter[str]` the dictionary, the stored keys and the returned
ranking can each use a different provider. Adding an equal key updates
the count and keeps the first key. Destroying the Counter releases its
dictionary. A ranked row can keep the first key alive. A refused
insertion or an overflow returns the submitted key in the error.

## How to escape safely

```text
out = current()
scratch = bump(8192)?
names = with use(&scratch):
    [f"long temporary name {i}"? for i in range(3)]?
durable = with use(&out):
    detached_copy(&names)?
drop(names)
drop(scratch)
```

Capturing the caller's choice preserves an enclosing budget. `current()`
and `a.share()` both create tracked handles. Dropping every share is
necessary but insufficient. A list made through a share can grow after
the share goes away, so the list must finish with A too.

A normal `copy` or copying slice of `list[list[i64]]` rebuilds the rows
in the destination. You can destroy scratch once the source is gone.
A row removed from the copy can grow through the destination even after
the outer list is dropped.

Copying a `list[str]` can share immutable text. A slice like `lines[1:-1]`
can release the two excluded strings with the original list. The strings
it keeps can outlive both list buffers. Unknown bounds may prevent the
checker from proving which strings were excluded.

`sorted(words)?` builds its copy in the current selection. Its strings
can keep the original backing alive. Sorting a borrowed slice changes
which string a later `pop` can return. With known bounds the checker
preserves tracked positions outside that slice. It can also follow
swaps and reversals of individually tracked items.

The experimental `detached_copy`
borrows a `list[str]` and builds a new list and each text value through
the requested allocator. A helper taking `groups: &list[list[str]]` can
apply that operation at each level that holds shared text.

```text
def transform(groups: &list[list[str]]) -> Result[list[list[str]], AllocError]:
    [detached_copy(row)? for row in groups]
```

Failure destroys the completed rows and any partial row. The source
remains usable. Replacing `detached_copy(row)` with `copy(row)` retains
the original text and prevents early destruction of scratch.

For a single string, `name[:]?` also builds independent output. In the
[reading list example](scoped-allocators/evidence.md#calls-suspension-and-cancellation),
the imported helper slices the title and formats the rows. Sharing just
the title would keep the caller's scratch arena live.

Independent scalars and inline data can be reused. A general operation would
need a structural rule for every nested field and explicit contracts for
opaque resources. A non-copyable resource needs a separate transfer or
reconstruction operation. Do not infer independence from a new outer buffer.
An error payload is also an output. A diagnostic made in scratch cannot cross
`?` while its arena is destroyed. Build the diagnostic in the caller's
allocator, or return an independent variant.

## Calling and concurrency boundaries

The driver propagates a hidden argument along paths to fresh allocations.
An inner override can cut the path. Separate ordinary and selected bodies
keep the ordinary fast path in mixed call trees. The borrowed parameter
disappears on `return`, `?`, `break` and `continue`. A thread-local design
would need a restoration guard on every exit and an explicit rule for
re-entry on another task. It would also hide the choice from the caller
without removing the need to check lifetime dependencies.

| Boundary | Policy and lifetime in the experiment |
| --- | --- |
| Direct and recursive calls | Borrow the caller's choice when needed. Infer results, writes and destruction against the actual inputs. Revisit recursive calls until the effects agree. |
| Constructors and methods | Resolve the receiver before supplying a policy. Fresh values can use the caller's choice while an existing field grows through its own provider. |
| Protocol methods | Check the declared signature. A selected call can use a separate body after resolving the implementation. A writer's fresh receipt inherits the selection while its destination retains its own provider. |
| Omitted arguments | Resolve names in the defining package and evaluate the default with the caller's selection. Explicit arguments skip the default. |
| Named function value | Select at invocation. Check every possible known target. The targets need a common calling convention, including ones that make no requests. |
| Capturing closure | Capture the choice when constructing a closure that needs it. A later call can write dependent values through mutable captures. Dropping the closure alone cannot release those values. |
| Lazy generator | Use the creation policy even when advanced under another policy. A yielded record can transfer its arena. Check cancellation before the first resume and at every yield. Receiving the last item can leave writes in a borrowed destination that a final resume would clear. |
| Structured worker | A named worker can inherit the selection at spawn. A closure job brings its captures. Check ownership on failed start and keep input storage and unpublished output live through explicit or automatic join. A cancellation request alone changes neither obligation. |

A failed start can return an unstarted job inside `SpawnError`. Propagating
it can carry an arena dependency into the caller, just like a diagnostic.
`drop_job()` discards the job and must release its captures in a safe order.
On a successful start the loan checker keeps borrowed destinations
inaccessible until join. Writes can remain after the worker finishes, even
if the caller discards the result.

The experiment retains worker certification, provider locks, reentrancy
traps and the whole-program retained-allocator/actor exclusion. Independent
tasks, migration and actor abandonment need different guarantees. An
abandoned actor may skip cleanup entirely. [Thread-confined experimental
arenas](../design/stdlib/experimental-alloc.md) cannot follow migrating
work.

## Compatibility and adoption

The experiment compares 27 pairs of ordinary and explicit calls.
Of these, 26 route through explicit counterparts for eight URL operations,
three JSON factories, two Counter rankings, two sorts, SQLite row
collection, five SQLite column reads, two key-value reads and three
formatting operations. The remaining call,
`json.write_value`, inherits the choice through encoder construction and
the writer callback.
With `write_value_in` the explicit argument controls the encoder and a
separate selection can pay for fresh work in the writer.

All 54 call forms remain available. Thirteen further operations on
byte buffers and text use five allocator methods. For example, a fresh
copy and decoded text each follow the caller's choice. `empty_like`
chooses the source buffer's provider even under a different selection.
Growth stays with the owner in both cases.

The experiment adds four conveniences
(`use`, `system`, `current` and `detached_copy`), a controlled owner
distinction and compiler checks at each boundary.

Keep `*_into`, append operations such as `blob_append`, configured producers,
low-level factories and separate output, workspace and writer choices.
They express reuse, partial progress and retry points a default cannot
supply. A caller may also need to select one role inside a library where
it cannot place a scope.

A URL query can use three providers. Decoding escapes needs temporary
bytes. The list stores pairs, and the strings in each pair can outlive
both the list and the temporary bytes.

For an incremental JSON decoder, the input window, nesting stack and
partial token keep the provider selected at construction. A number,
key or text event gets a new string from the choice active when
`next()` completes it. Those events can outlive the decoder. A copy
of an event retains the same string. Matching a Boolean event proves
that neither it nor its surviving copies hold a string.

When parsing a whole document, the tree can outlive the input. Matching
a number, Boolean or `null` lets the caller release the tree's provider.
Moving a key or string out of the tree preserves its backing. An owning
slice under the output provider makes an independent copy. Encoding the
tree under that provider also produces independent output.

A SQLite statement can read a fresh blob using the caller's choice.
Appending that column to an existing buffer uses the buffer's provider.
For a derived row decoded directly into a reserved list slot, text and
blob fields follow the destination list. An extracted field can keep
that provider alive after the list is gone. A numeric ID is independent.
For key-value scans a custom storage method can route short keys to
a configured provider and longer values to the caller's choice.
The scan can outlive both per-read choices.

For example, `workspace.sort_by_cached_key(&mut rows, key)` places
the temporary order list in `workspace`. A named `key` function that
formats an error uses the caller's selection. The caller can release
`workspace` before inspecting the error. A key that returns a string
from the input can instead keep that string's provider alive.

The typed proof currently follows a closed executable after ordinary
ownership checks. A production design would need checked effects across
separate compilation, complete coverage of library and compiler-generated
storage, and an audit of every retained handle through native cleanup.
Revisit opt-in inheritance after proving those boundaries and measuring
larger programs. Keep existing binaries, signatures and explicit operations
compatible through any transition. Elide a reference count only for a proven
closed lifetime with no retained aliases. For retained providers a fallible
`try_destroy` or `try_reset` could return the owner on refusal for retry. A
runtime test alone cannot give a compile-time reclamation guarantee.
