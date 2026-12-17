# Scoped defaults and owned arenas

**Decision for issue #1107 — keep explicit B13 storage selection.** The
experimental compiler can follow a caller's choice into ordinary generic
helpers in another package. It also found failure paths on which an apparently
safe move would delay reclamation. Its proof covers a restricted language and
a short list of library contracts. Keep this design unscheduled. See the
[tests and measurements](scoped-allocators/evidence.md).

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

A `Document` with fields `arena` then `nodes` destroys the arena first.
Reversing the fields fixes ordinary whole-value teardown. It leaves questions
about constructing nodes after the arena, cleanup after partial initialization,
moving the whole document, returning it, taking either field and replacing the
arena while old nodes survive. Supporting this needs an identity that moves
with the aggregate and checked sibling obligations on each operation. The
prototype rejects either layout at the transfer of the controlled owner.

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
creates a tracked share. An unrestricted conversion of a controlled owner to
a retained handle would defeat the proof. A normal copy can share immutable
text. The experimental `detached_copy` borrows a `list[str]` and builds a new
list and each text value through the requested allocator. Failure destroys
the prefix and leaves the source usable.

Independent scalars and inline data can be reused. A general operation would
need a structural rule for every nested field and explicit contracts for
opaque resources. A non-copyable resource needs a separate transfer or
reconstruction operation. Do not infer independence from a new outer buffer.
An error payload is also an output. A diagnostic made in scratch cannot cross
`?` while its arena is destroyed. Build the diagnostic in the caller's
allocator, or return an independent variant.

## Calling and concurrency boundaries

The experiment passes a borrowed policy only along direct call paths to an
inherited factory. A helper that installs its own default can cut that path.
Separate ordinary and selected bodies keep the ordinary fast path in mixed
call trees. The reference naturally disappears on `return`, `?`, `break` and
`continue`. A thread-local alternative would need a restoration guard on
every exit and a rule for callbacks re-entering on a different task. It hides
a dependency from the calling convention while leaving the proof necessary.

- Indirect calls need an effect contract for the callee and its captures.
  Recursive functions need converged summaries. Generated helpers and native
  adapters must declare the same storage roles.
- A lazy generator could select at each advance. Previously built values and
  captures would retain their original identities across suspension, including
  destruction without another advance. Creation-site selection would instead
  require retaining the policy until the generator dies.
- Structured workers could borrow a policy until every exit joins them.
  Account for the returned value and cleanup on the worker. An independent
  task must own its policy or use an independent root. Task migration must
  carry the policy and respect provider affinity.
- Keep worker certification, provider locks, reentrancy traps and the
  whole-program retained-allocator/actor exclusion. Abandoning an actor may
  skip cleanup. [Thread-confined experimental arenas](../design/stdlib/experimental-alloc.md)
  cannot follow migrating work.

These are requirements for a broader design. The driver rejects unsupported
calls, workers and suspended computations.

## Compatibility and adoption

The experiment routes nine ordinary operations through their explicit
counterparts. They cover URL parsing, three JSON factories, two Counter
rankings, SQLite row collection and two key-value reads. One selection can
replace provider arguments throughout a caller's helper chain. It removes
none of the 18 library entry points or their implementation work. The
experiment adds four conveniences (`use`, `system`, `current` and
`detached_copy`), a controlled owner distinction and a compiler contract
for each operation. Removing nine variants would be an upper bound even
within this sample.

Keep `*_into`, append operations such as `blob_append`, configured producers,
low-level factories and separate output, workspace and writer choices.
They express reuse, partial progress and retry points a default cannot
supply. A caller may also need to select one role inside a library where
it cannot place a scope.

A future compiler would need proof over resolved, typed operations and the
actual cleanup graph, complete library effects and independently checked
contracts at separate compilation boundaries. Revisit opt-in inheritance
only after proving the common cases across those boundaries and measuring
larger programs. Keep existing binaries, signatures and explicit operations
compatible through any transition. Elide a reference count only for a proven
closed lifetime with no retained aliases. For retained providers a fallible
`try_destroy` or `try_reset` could return the owner on refusal for retry. A
runtime test alone cannot give a compile-time reclamation guarantee.
