# Scoped defaults and isolated scratch blocks

A caller may want to choose where a library allocates, or to get every byte
of a temporary arena back before proceeding. Give those requests separate
constructs. Keep [explicit B13 storage selection](../design/stdlib/alloc.md)
available while evaluating them. The examples below use the experimental
driver in `experiments/scoped-allocators/`.

| | `with use(&provider)` | `with scratch(size)?` |
| --- | --- | --- |
| Who provides storage? | A caller-supplied retained handle | A fresh arena backed by the default active on entry |
| Can an outer owner be updated? | Yes, subject to ordinary borrows | No |
| What can leave? | Any value allowed by ordinary ownership | Allocation-independent data or one explicitly promoted result |
| What ends at exit? | Selection | Selection, local owners and the arena's claim on its parent |
| Where does allocation failure appear? | At each fallible operation | Also at arena setup and at promotion |

## Choose a default

```text
def make() -> Result[list[i64], AllocError]:
    [1, 2, 3]

chosen = trace("chosen", 0)?
mut ordinary = make()?
mut kept = with use(&chosen):
    ordinary.reserve(100)?
    make()?
drop(chosen)
kept.reserve(100)?
drop(kept)
```

The first list grows through the system. The second keeps the selected
provider even after its original handle is dropped. Dropping the last owner
releases the provider. A subsequent call to `make()` sees the earlier default.

The innermost selection supplies fresh storage throughout synchronous calls,
including methods, generic helpers and package dependencies. The system is
the initial default. `current()` takes a handle to the current choice.
`with system()` explicitly selects the system. A selection ends on normal
completion, `return`, `?`, `break` and `continue`. No reset happens at a
selection boundary.

An explicit allocator wins for the role it names. Each existing owner keeps
its growth and cleanup policy. A list comprehension can require a list,
a formatting workspace and a string per element. Choosing a list provider
alone says nothing about where the strings come from. A configured JSON
encoder keeps its buffer policy across `take()`, and a writer can grow a
different buffer. These distinctions also matter on refusal. A failed
allocation must reach the operation's normal error path.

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

A size is a byte capacity for the arena. Alignment and discarded intermediate
allocations can consume that capacity. The parent also pays for registration
and provider state. A promotion can require both the region and the new
output to be live at once. Returning blocks to a parent allows it to cache
them. Process memory need not fall by the same amount.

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
