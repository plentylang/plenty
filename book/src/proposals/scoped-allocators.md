# Scoped defaults and isolated scratch blocks

Can two parts of one program use different custom allocators while both
keep writing ordinary Plenty? The caller should be able to put a context
manager around a group of calls. A library should be free to add a helper,
write a comprehension or format a string without threading an allocator
parameter through its API.

**Pursue scoped selection independently of scratch.** Two workers can
use the same library under different providers. The [migration trials](scoped-allocators/migration.md)
led to retiring 54 public entry points whose main job was to pick storage.
Keep an explicit choice when one call needs several destinations or
the caller needs to retry with the original input.

The regular compiler supports [scoped selection](../design/stdlib/alloc.md#scoped-selection).
[Scratch and promotion](../design/stdlib/alloc.md#isolated-scratch-storage)
also work in normal builds. Example providers and comparisons with individual
cleanup use the driver in `experiments/scoped-allocators/`.

| | `with use(&provider)` | `with scratch(size)?` |
| --- | --- | --- |
| Who provides storage? | A caller-supplied retained handle | A fresh arena backed by the default active on entry |
| Can an outer owner be updated? | Yes, subject to ordinary borrows | No |
| What can leave? | Any value allowed by ordinary ownership | Allocation-independent data or one explicitly promoted result |
| What ends at exit? | Selection | Selection, local owners and the arena's claim on its parent |
| Where does allocation failure appear? | At each fallible operation | Also at arena setup and at promotion |

## Keep two allocators in use

A reading list application gives its catalog a 4 KiB budget and its
reporting code a 128 KiB pool. The library that parses, indexes and
formats the entries has no allocator parameters. The application chooses
where each part runs.

```text
root = alloc.system()
catalog = alloc.budget(&root, 4096)?
reports = alloc.pool(&root, 131072, 64)?

mut names = with use(&catalog):
    helper.parse(&lines)?
indexed = with use(&reports):
    order = helper.index(&names)?
    report = helper.publish(&names, &order)?
    (order, report)
mut order, report = indexed
```

The second block reads catalog data while producing a report. Afterward
the application can drop `catalog` and `reports` and keep using both
lists. The names charge the budget for later growth and the index
charges the pool. Each owner keeps its provider alive until release.

Try swapping the two `with` lines in `cases/packages/app/policies.arena`.
Reserving another 1,024 entries fails for whichever list uses the budget.
The other list grows and the report reads the same. The application has
two live providers and only one default for each fresh allocation.

### Run the same code in two workers

`cases/workers.arena` defines two custom providers in Plenty.
`Supply` recycles six preallocated 4 KiB blocks. `Limit` forwards
requests up to 128 KiB to its parent. Each worker uses the same
function. Choose its provider when starting the worker.

```text
completed = with use(&small), spawn(prepare, &lines, a, second).drop_job()? as x:
    with use(&large), spawn(prepare, &lines, b, first).drop_job()? as y:
        (x.join()?, y.join()?)
```

The worker receives no allocator parameter in the source. It builds a
list, tries to encode a sample, sends a message and waits for its peer
before repeating the same operation. Both lists must exist before
either worker can finish. The helper uses ordinary library calls.

```text
def fits(count: i64) -> Result[bool, AllocError]:
    sample = "oak".repeat(count)?
    Ok(encoding.hex_text(sample.as_bytes()).is_ok())
```

At `count = 1024` both workers can build the 3 KiB sample. Only the
second can allocate 6 KiB of hex text. The caller drops both handles
and asks the lists to grow by 1,024 entries. Only the second list can
grow. Swapping the two `use` clauses reverses all three outcomes for
each worker.

A worker started with `spawn` uses the selection active at launch. A
pool job can start after its caller leaves the scope. When `submit` or
`submit_nowait` accepts a job, it retains the provider until the work
runs or the pending job is discarded.

```text
future = with use(&reports):
    pool.submit(build, 3)?
```

A full queue returns the callable in `SubmitError.Full(job)`. Calling
`job()` uses the selection at that call. Resubmitting it uses the
selection where the pool accepts it. This applies to named functions
and closures alike.

## Choose a default

The innermost selection supplies fresh storage throughout synchronous calls,
including methods, generic helpers and package dependencies. The system is
the initial default. `current()` takes a handle to the current choice.
`with system()` explicitly selects the system. A selection ends on normal
completion, `return`, `?`, `break` and `continue`. No reset happens at a
selection boundary.

Calling a closure uses the caller's selection, just like calling a
named function. Captured values keep their own storage. To choose a
specific provider for the closure's fresh allocations, capture its
handle and use `with use(&handle)` inside the closure. A generator
resumes with the selection it had at creation. Its consumer can collect
the results under another provider. See the
[callback comparison](scoped-allocators/evidence.md#when-does-work-choose-its-allocator).

Use `with use(&provider)` to borrow a handle that should stay available.
If the scope owns the handle, construct it in the selection.

```text
root = alloc.system()
with use(alloc.pool(&root, 65536, 64)?):
    rows = [1, 2, 3]?
    print(rows)?
```

The constructor runs under the surrounding default. A failed constructor
leaves that choice in effect. Ordinary cleanup releases the new handle at
scope exit, including an early exit. No manual `drop` is required.
A value returned from the block can keep the provider alive.
Choose `scratch` when temporary storage must return to its parent before
the caller resumes.

An explicit allocator wins for the role it names. A comprehension can
require a list, a formatting workspace and a string per element. Choosing
a list provider alone says nothing about where the strings come from.
A configured JSON encoder keeps its buffer policy across `take()`, and a
writer can grow a different buffer. A refusal must reach the operation's
normal error path.

### Can a collection have more than one allocator?

Yes. The collection chooses storage for its own rows and later growth.
An element keeps the storage it already owns. For example, `make()` can
return a long string allocated by a different provider.

```text
mut names = with use(&rows):
    label = with use(&text):
        make()?
    [label, label]?
names.reserve(100)?
names.clear()
```

The two entries share one string. Reserving rows charges `rows`. Clearing
the list releases the last references to the string and returns its bytes
to `text`. A dictionary can also share a key with a set. Clearing the
dictionary then releases its values while the set keeps the key alive.

A single-provider rule would have to reject some moves or copy the
contents. In [one experiment](scoped-allocators/evidence.md#what-the-scratch-tests-establish),
a list has a spare slot but its provider refuses a copy of a boxed list
from another provider. Moving the box into that slot succeeds without
an allocation. In a scratch scope, the compiler can
[skip individual cleanup](#when-can-cleanup-skip-the-elements) when
it proves that everything can be discarded together.

Some empty values need an explicit construction step. The infallible
`clist[Row]()` holds no storage, so it cannot remember a choice for its
first append. Under selection the driver asks for
`clist[Row].with_capacity(0)?`. That form can report a failed allocation
and keeps the selected provider for later growth.

The strongest test is a library with a single implementation. In
`cases/libraries.arena` the application formats a page with `text.fill`
and renders a revision with `diff.lines` and `edits.unified`. Each part
uses a separate provider. The compiler follows the ordinary Plenty
implementations down to operations such as list construction and string
joining. A native operation that allocates needs a way to accept the
selected provider. The [evidence](scoped-allocators/evidence.md) distinguishes
that work from adding an allocator-specific entry point to each library.
For example, the same test of 29 codec operations works with the ordinary
library both before and after the addition of explicit storage parameters.
The [standard library audit](scoped-allocators/evidence.md#which-calls-actually-use-the-selected-provider)
also shows where the runtime needs system storage and when the costs
of an ordinary and an explicit call differ. The
[library migration trials](scoped-allocators/migration.md) test which
public entry points can go away while preserving those choices.

This experiment tests a different default from the two related proposals.
[Package-declared allocators](package-allocators.md) would choose at the
definition site. Here a parser called twice can inherit two different
budgets. [Choosing storage for library results](result-storage.md) keeps
ordinary expressions on the system. Here the same comprehension inside a
selection can charge both the list and each formatted string to the caller.
Configured destinations retain their explicit policy in all three designs.

## Give temporary work a boundary

Think of the body as a function with read-only inputs and a restricted
result. It creates a private bump arena, does the work, finishes any copy
that must survive, cleans up the locals and returns the arena to its parent.
Only then can the caller observe the outcome.

```text
def count(text: &strview) -> Result[i64, AllocError]:
    bounds = json.limits()
    n = with scratch(65536)?:
        match json.parse_text(text, &bounds):
            case Ok(json.Json.Array(items)):
                len(items)
            case _:
                0
    Ok(n)
```

This example deliberately treats invalid input and other JSON values as an
empty array. The parser can own a recursive tree, buffers and many strings.
The result is an integer. The caller needs no arena handle and makes no
cleanup decision. The `?` on `scratch` makes the fallible setup visible.

A size is the byte capacity of a fresh arena. The entry allocator
supplies one block for that capacity and its bookkeeping. Padding,
growth and discarded temporaries consume capacity until the end of the
block. A promotion needs room for its output while the arena is live.
The parent may cache returned storage, so process memory need not fall.

### Reusing storage across batches

When the same job repeats, reserve enough room for one batch. The outer
context gets one block from the current allocator. It leaves the default
allocator alone. Each size-less `scratch()` starts with the full capacity.

```text
with scratch_space(8192)?:
    for batch in range(32):
        count = with scratch()?:
            rows = build(48)?
            len(rows)
        print(batch, count)?
```

Each inner scope has the same capture, cleanup and exit rules as a
fresh scratch scope. Custom destructors finish before the next batch
can reuse the bytes. Reentry rewinds the cursor in constant time.
Boxes, collection headers, list rows, byte buffers and text initialize
the storage they use. A request for a public byte block clears its range.
The outer context returns the block once, including on early return
or error. An exhausted batch reports allocation failure.

The prototype accepts one workspace at a time in a lexical block.
Open each batch directly within that workspace or its loops and
branches. A helper called inside a batch inherits the selection.
Promotion targets the allocator selected just before the batch began,
which can differ from the allocator that provided the workspace.

Between batches the reservation still counts against its provider's
budget. A list created there uses the surrounding selection, just like
a list built by an imported helper. It can outlive the workspace without
promotion. `cases/packages/app/batches.arena` exercises both rules in
two workers with different budgets.

### When can cleanup skip the elements?

```text
count = with scratch(65536)?:
    rows = [Box(i)? for i in range(512)]?
    len(rows)
```

All the boxes and the list can die together. The driver can release
the region without visiting each box. The same applies to a tree of
ordinary records, strings, lists, sets and dictionaries created entirely
inside the region. A final `promote(value)?` can rebuild the part that
must survive before the region goes away.

The compiler makes one decision for the block, including its helpers.
It can skip element cleanup when reading a shared slice of integers.
When a value has a custom `__del__`, holds another resource, or could
retain storage from outside, the driver keeps ordinary cleanup. This
also covers a list containing a string shared with its caller. The
destructors run while their fields are live and the parent gets the
scratch block back after cleanup. The same rule applies to early exits.

An object can be created under one selection and destroyed under
another. Fresh allocations in `__del__` use the selection active when
the destructor runs. Its fields keep their original storage and stay
live until it returns. A destructor can select a stored provider with
`with use(&self.owner)` or choose `with system()` explicitly.

### Let values in through shared access

A block can read `text` and `bounds`, pass a shared borrow to a helper and
freely change new locals. It cannot consume an outer owner, reassign an
outer scalar or take a mutable loan of enclosing state. A prior `&mut`,
shared mutable handle or captured callback could provide another path
out and is rejected too.

```text
mut results: list[str] = []?
with scratch(8192)?:
    label = ("a long " + "temporary label")?
    results.append(label)?                 # rejected
```

Checking only the final expression would miss that write. The same rule
applies if a method stores the string in a field, a helper takes `&mut results`
or an operation could leave work running elsewhere. The compiler need not
know what `append` stores, how an insertion handles duplicates or whether
the caller would later clear the list. Even a harmless change to an outer
counter is rejected. Return the new count and assign it outside.

### Decide by type

| Type at the boundary | Can leave directly? | Reason |
| --- | --- | --- |
| `bool`, numbers, unit, immutable byte literals | Yes | No owned allocation |
| `(i64, bool)`, `Option[i64]`, a record of counts | Yes | All fields of every variant qualify |
| `str`, `list[i64]`, `dict[str, i64]`, `Box[i64]` | No | The type can retain storage |
| Record containing a list, `Option[str]` | No | One possible field is enough |
| Borrow or view | No | Its referent may be local |
| Allocator, shared handle, custom cleanup or suspended work | No | The scope cannot make an independent copy |

Apply the rule recursively. The empty list, a literal string, `Nothing`
of type `Option[str]` and an owned value built under `with system()` receive
the same answer as any other value of their type. This deliberately gives
up valid programs to make the answer predictable without following a
particular path through the body.

### Pay explicitly for a durable result

```text
def process(lines: &list[str], size: i64) -> Result[Box[helper.Report], AllocError]:
    report = with scratch(size)?:
        names = helper.parse(lines)?
        order = helper.index(&names)?
        draft = helper.publish(&names, &order)?
        promote(draft)?
    Ok(report)
```

The copy rebuilds the box, report, list and every string in the allocator
active **on entry**. It works even if a dependency changes from formatting
a title to sharing a string from the input. An ordinary `copy` may retain
text. Copying just the outer container or selecting a different default
around a move cannot establish independence.

`promote(value)?` is an exit operation. It can be the block's final
expression or the entire operand of a direct `return`. Binding the copy
inside the block would allow appending more scratch values to it. A nested
promotion goes to the immediately enclosing default. Finish the inner
block, then promote again to leave the outer one. A single early return
cannot promote through two live scratch scopes.

Rebuilding can duplicate the same string several times. Refusal discards
the incomplete output, releases the input and cleans up the block before
propagating `AllocError`. Unsupported types require a different result,
such as selected fields of a recursive tree.

Even an empty promoted list remembers the enclosing allocator. Its first
append can fail against that allocator's budget after the caller has
selected a different default. Retrying growth uses the same allocator.

### Check the error too

```text
def normalize(text: &strview) -> Result[str, json.JsonError]:
    bounds = json.limits()
    tree = json.parse_text(text, &bounds)?
    json.encode_text(&tree, &bounds)

def publish(text: &strview) -> Result[str, json.JsonError | AllocError]:
    with scratch(65536)?:
        promote(normalize(text))?
```

An allocation-independent error such as `AllocError` can cross directly.
`json.JsonError` can carry a serialization fault containing a string.
Writing `normalize(text)?` inside the block would let a failure bypass
promotion. Passing the complete `Result` to `promote` copies whichever
payload is present. The final `?` handles the cost of the copy itself.
A direct `return promote(Err(message))?` works the same way.

The compiler checks the error type of each `?` that leaves the block.
A helper's internal `?` returns to that helper's caller, so a caller inside
scratch can match, translate or promote its outcome. An ordinary `return`
from the block must meet the same result rule as a normal exit.

## Why this is smaller

Ownership determines who releases a value. Borrowing determines who can
access it, and for how long. Neither fact alone tells us which allocator
must remain live. A perfectly valid owner of one string can keep a 100 MiB
region alive.

The first prototype tried to certify arbitrary `drop(arena)` calls. A
single string could move through a helper, join another branch, survive a
collection edit or be saved by a callback before an error. JSON combined
all these difficulties with a recursive tree and a decoder that could
consume several input chunks before producing one token. Following the
actual last dependency required a model of each such operation.

| Compiler question | Arbitrary arena destruction | Isolated scratch |
| --- | --- | --- |
| Which inputs can be written? | Follow aliases and writes through calls | Forbid outward writes |
| What does a helper return? | Reconstruct origins, including error paths | Inspect the type at the boundary |
| Which rows survive a branch, deletion or sort? | Merge per-value and per-collection facts | No row history needed |
| Does copying detach nested text? | Infer which storage survives each operation | Require a dedicated deep copy at exit |
| Can a callback publish work? | Trace where values go and when work finishes | Reject effects the checker cannot isolate |
| Which requests use the caller's policy? | Route each supported allocation site | Same routing obligation |
| When can the parent reuse its blocks? | Prove a given destruction is final | Check every exit and finish local cleanup first |

The restriction removes most operation-specific reasoning from the
reclamation check. Routing still requires compiler and library support.
The [implementation evidence and limits](scoped-allocators/evidence.md)
explain why the experiment stays separate from the public allocator API.
