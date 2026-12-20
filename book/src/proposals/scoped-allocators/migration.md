# Which allocator APIs can a scope replace?

Scoped selection replaces **36 allocator methods and 18 byte-producing
codec overloads**. Use ordinary operations inside [`with use(&out):`](../../design/stdlib/alloc.md#scoped-selection).
This page records the trials before adoption. Keep explicit adapters where
callers need additional behavior, such as a separate destination.

Seven more entries are plausible after checking generator cleanup
for one method and the choice of intermediate storage for six text
overloads. The `focused` trial includes those seven. The `first`
trial tests all 37 methods on their own.

| Trial | Public entries retired | Net library lines removed | Calls changed in 85 B13 programs | Examples that run unchanged |
| --- | ---: | ---: | ---: | ---: |
| `first` | 37 | 236 | 199 | 88 of 88 |
| `simple` | 54 | 263 | 225 | 88 of 88 |
| `focused` | 61 | 302 | 248 | 88 of 88 |
| `recent` | 72 | 352 | 308 | 88 of 88 |
| `broad` | 101 | 456 | 309 | 80 of 88 |

The 88 examples use ordinary operations extensively. The 85 programs
exercise explicit calls and show the cost of migrating callers. Neither
group covers every way an application can use several providers.
The line counts exclude caller edits and the implementation of selection.

## One choice for several calls

The advantage grows when several operations use one provider. In
`migration/report.arena` the caller selects one provider for a heading
and another for the export. The helper has no storage parameter.

```text
def heading(line: &strview) -> Result[str, AllocError | shlex.ShlexError]:
    words = shlex.split(line)?
    joined = " / ".join(&words)?
    joined.upper()

def prepare(labels: &alloc.Allocator, exports: &alloc.Allocator, input: &strview) -> Result[(str, str), AllocError | shlex.ShlexError | encoding.EncodingError]:
    title = with use(labels):
        heading(input)?
    data = with use(exports):
        encoding.hex_text(title.as_bytes())?
    Ok((title, data))
```

This replaces `split_in`, `join_text`, `upper_text` and `hex_text_in`
at the call sites. Both outputs survive dropping both original handles.
The ordinary calls match the explicit ones on success and at each of
11 refusals in the heading and three in the export.

The timing run uses an 8 KiB budget for labels and an 8 KiB pool
for exports. Each run prepares and checks 4,000 reports. The first
row uses the regular compiler. All six builds enable runtime checks.
The medians cover nine compilations with the function cache disabled
and 24 executions on one logical CPU. The last column uses the text
column of GNU `size`, which includes read-only data.

| Spelling and build | Compile ms | Run ms | Text bytes |
| --- | ---: | ---: | ---: |
| Explicit, regular | 82.95 | 21.59 | 283,493 |
| Explicit, control | 84.29 | 22.41 | 284,225 |
| Scoped, control | 87.40 | 21.88 | 281,341 |
| Scoped, simple | 85.68 | 22.11 | 281,341 |
| Scoped, trimmed | 85.46 | 21.83 | 281,341 |
| Scoped, focused | 83.80 | 22.35 | 281,133 |

In the control build, scoped calls used 2,884 fewer text bytes and
took 0.53 ms less to run. Removing 54 public declarations and their
extra compiler rules left the scoped program the same size. Execution
times for all six builds fell within 0.82 ms of each other. These
small differences are specific to this program and build.

### Does caller code get shorter?

An isolated call often gets longer. The test programs deliberately
switch providers and check individual errors. Compare a selection
around each affected statement with grouping calls, moving the choice
out of helpers and letting a selection own a temporary handle.

| Trial | Programs changed | Separate blocks | Grouped blocks | Extra lines with separate blocks | Extra lines with grouping |
| --- | ---: | ---: | ---: | ---: | ---: |
| `simple` | 63 | 201 | 129 | 249 | 109 |
| `focused` | 68 | 224 | 143 | 278 | 107 |

Of the 63 programs changed in `simple`, eight lose lines, four keep
their line count and 51 gain lines. Ignoring indentation, the net
increase is 783 characters. Three programs account for 766 of them.

- Two compare fixed collections across several providers. Replacing
  `pool.fixed_list[i64](4)` with `alloc.FixedList[i64].with_capacity(4)`
  lengthens the call even before adding a selection.
- One exercises codecs over preallocated storage and drops the
  provider before checking the results. Returning each family of
  results from a `with` block means naming them again to unpack the
  tuple outside.

The other 60 programs together add 17 characters. This total hides
differences in both directions. For example, 14 set operations can
share one selection and save 87 characters while adding a line.

A budget that serves one group of calls can go directly in `use`.
For example, one test checks three kinds of error with the same
budget. Each `match` can stay inside the block because its arms
only inspect the result and print diagnostics.

```text
with use(budget("none", 0, AllocError.CapacityOverflow)):
    match enc.base32_from_text("M======="):
        case Err(EncodingError.InvalidLength):
            pass
        case _:
            print("expected impossible symbol count")?
    # Check invalid padding and refusal with the same budget.
```

Here `budget` is a test helper that returns a custom allocator.
Putting a temporary handle in `use` removes 24 explicit `drop` calls
in `simple` and 32 in `focused`. The observed destructor order matches.
If an arm needs a different allocator, select only around the expression
that produces the result, then match it outside.

Consider a helper that fills fixed collections in a loop. The original
helper takes a pool and passes it to four constructors. The caller can
choose the pool once around all 20 iterations.

```text
total = with use(&pool):
    work()?
```

The helper now uses ordinary constructors such as
`alloc.FixedList[i64].with_capacity(64)?`. It no longer needs a pool
parameter. The test allows no system allocation during the call.
Two other examples remove allocator parameters from joined workers.
In a codec test, grouping by family takes 24 selections down to four.
Each block returns a tuple so the results can grow after the original
allocator handle is dropped. A long tuple can be awkward too.
The best places to start are boundaries like these, where the choice
belongs to the caller and several operations share it.

### Keep the algorithm while changing the storage

Four complete jobs count words, group integers, transform rows and
filter readings. With the original loops, the scoped versions match
the explicit calls on success and at all 77 refusal points. The
observer identifies each grant by giving it a distinct extent. Two
equal-size requests can then be distinguished on release.

The row and reading examples also work as comprehensions. Releasing
the partial result too early changed the order of releases on seven
failed appends in the first version. Giving the partial collection a
single owner before starting the loop lets the iterator finish first.
All 12 row refusals and eight reading refusals now match in both forms.

## Where to put the scope

The default also applies to allocating arguments, callbacks and helpers
evaluated inside the block. Consider `output.upper_text("maple ".repeat(4)?)`.
In `migration/arguments.arena` the caller wants its own provider to pay
for the input and `output` to pay for the result.

```text
name = "maple ".repeat(4)?
with use(output):
    name.upper()
```

Moving `repeat` inside `use` sends both requests to `output`. The
caller's provider can no longer refuse the first request. The destination
can now run out of space on the second.

Argument order also matters. One test calls `out.difference` with
`right=` before `left=`. Both expressions create temporary dictionaries
with observable destructors. Evaluate the right dictionary first, then
the left. Keep both owners alive until the result has been printed.

```text
right = source("right", 3)?
left = source("left", 1)?
with use(&out):
    show(left.keys().difference(right.keys())?)?
drop(left)
drop(right)
```

## A first group of 37 methods

The `first` trial removes the following public `Allocator` methods
and their unused private helpers. The `simple` trial keeps `list`
and removes the other 36. Both leave the library's generic storage
parameters available.

| Family | Methods to consider retiring after selection is supported |
| --- | --- |
| Conversion and set operations | `list`, `into_values`, `to_set`, `union`, `intersection`, `difference`, `symmetric_difference` |
| Views | `copy_view`, `share_view` |
| Construction and slicing | `empty_dict`, `empty_set`, `dict_with_capacity`, `set_with_capacity`, `fixed_list`, `fixed_dict`, `fixed_set`, `fixed_bytes`, `slice_clist` |
| Text | `lower_text`, `upper_text`, `strip_text`, `lstrip_text`, `rstrip_text`, `repeat_text`, `removeprefix_text`, `removesuffix_text`, `split_text`, `splitlines_text` |
| Bytes | `lower_bytes`, `upper_bytes`, `strip_bytes`, `lstrip_bytes`, `rstrip_bytes`, `replace_bytes`, `split_bytes`, `split_whitespace_bytes`, `join_bytes` |

All 88 example programs run without edits in this build. A separate
client for **each** removed method compiles against the control and
fails against this build. Removal would break callers using those names.
Offer replacements and migrate callers before retiring any declaration.

Inside `with use(&out)`, translate calls the same way as ordinary
Plenty code. For example, with `std.bytes` imported as `binary`,
these expressions keep the same results and error types.

| Explicit spelling | Inside the selection |
| --- | --- |
| `out.fixed_list[str](2)` | `alloc.FixedList[str].with_capacity(2)` |
| `out.copy_view(view)` or `out.share_view(view)` | `list(view)` |
| `out.into_values(source)` | `source.into_values()` |
| `out.to_set(players.keys())` | `players.keys().to_set()` |
| `out.union(&left, &right)` | `left.union(&right)` |
| `out.lower_text(&name)` | `name.lower()` |
| `out.strip_bytes(data, chars)` | `binary.strip(data, chars)` |

In `migration/collections.arena` one selection covers all six calls.
They matched the explicit versions on success and when refusing each
of the 19 requests in turn.

Materializing a view with `list(view)` follows the element type.
It copies owned boxes and retains shared handles. The explicit API
requires `share_view` for shared handles. Neither form can copy a value
with a custom destructor. A test copies a view
of boxes, drops the original list and provider handle, then prints
`[Box(20), Box(30)]` from the copy.
A temporary list can use an ordinary slice such as
`[counter.share()]?[:0]`. Borrowing the temporary for `list` would
require giving it a name first.

The test inputs show why a migration needs more than a change of spelling.
An ordinary byte join used to measure each part with `len(part)`. A shared
byte list can supply a view even though its handle has no length. Measuring
the view makes the ordinary join accept the same shared lists as
`join_bytes`.

When an append fails, `list(source)` can release the partial list before
destroying the generator's captures. The explicit collector's loop destroys
the frame first. A comprehension preserved that order on every tested
failure, including after several successful appends.

```text
items = with use(&out):
    [item for item in source]?
```

Use the ordinary constructor where cleanup order is immaterial. If the
order affects a resource, verify the migration with that resource's
destructor.

Of the 54 convenience methods tested, 17 remain in `first` and
`focused`. The `simple` trial also keeps `list`.

- Nine support construction, copying, slicing, text and byte operations,
  and sorting in the driver or library adapters. Some could become
  private if the adapters had no external callers.
- Generic storage adapters also use `empty_list`, `join_text`,
  `replace_text`, `slice_text` and `concat_text`. In particular,
  `shlex.quote_in` can use an allocator directly as its text adapter.
  Removing the last two methods breaks this call even though ordinary
  slicing and concatenation work. Preserve the adapter contract.
- `box` returns its input on refusal. Ordinary `Box(value)` consumes it.
  `quote_text` and `join_text_stream` use
  [different algorithms](evidence.md#which-calls-actually-use-the-selected-provider)
  from the ordinary operations.

## Which codec overloads can go?

The `simple` trial retires `encode_in`, `decode_in` and `from_text_in`
for six families. These are the functions prefixed with `hex_`,
`base32_`, `base32hex_`, `base64_` and `base64url_`, and the methods
of an already constructed `Encoding`. The six byte encoders become
private because their text overloads call them. A base64 decoder also
remains private. This trial removes 263 library lines in total.

The `focused` trial also retires `text_in` for these six families
and `Allocator.list`. Only two base64 helpers remain private among
the codec candidates. This takes 302 lines out of the trial library
without adding another public API.

If encoded bytes and the final text need different providers, split
the work at the byte buffer. These encoders produce ASCII, so the
conversion below can only fail on allocation. Translating that error
keeps the codec's result type.

```text
buffer = with use(&work):
    encoding.hex_encode(data)?
with use(&result):
    buffer.to_text_lossy().map_error(encoding.EncodingError.Allocation)
```

The two phases matched all 82 attempts across those families and
base64mime, including 40 refusals during encoding and 13 during text
construction. For arbitrary bytes, use `to_text()` and handle invalid
UTF-8.

### What else did the adapter do?

A generic storage argument can also implement an application rule.
In `migration/limit.arena` a label has a maximum number of characters.
The explicit adapter rejects a request for six characters when the
limit is five, before asking for any storage. The allocator sees the
size of a backing allocation, which can include bookkeeping or spare
capacity. It need not know the length of the label.

Replacing the call with `hex_encode` alone loses four limit errors in
12 attempts. Checking the limit at the caller restores all 12 results
and provider events. This works here because each byte produces two
characters. Keep an explicit option if moving a rule out would require
duplicating part of the encoding algorithm.

## Why stop at 61?

The next trial also removes `custom_in`, four `base64mime_` overloads,
`shlex.quote_in` and `shlex.split_in`. That frees `join_text`,
`replace_text`, `slice_text` and `concat_text` on `Allocator`.
All 88 examples work with these 72 declarations removed. They miss a
case where **a single call needs
different providers for different stages**.

In `migration/stages.arena` a policy puts the alphabet and its reverse
table in different providers. Other calls separate plain from wrapped
bytes and escaped from quoted text. Across one successful run of each
operation, the focused trial preserves five grants to the first provider
and eight to the second. A single selection sends all 13 to the second.
The output is correct on success, but the first provider can no longer
refuse any request.

`shlex.split` needs extra care. A policy can choose one provider for
the two lists and another for the words. A single selection charges all
11 requests in the split-and-grow example to the word provider. Ten
attempts to refuse a list allocation then have no effect. Keep
`split_in` for these callers until there is an alternative.

## What if we remove 101 public declarations?

The broadest trial leaves nine allocator methods used by the
implementation, alongside `share` and `block`. It removes all 56
public `_in` overloads in the nine modules tested. Seven implementations
remain private for native reads, formatting and codecs. The compiler
supplies the provider inside methods that read SQLite results, so
ordinary named arguments keep their meaning.

This trial also adds a reusable splitter and an optional formatter buffer.
The count of 101 refers to retired public allocator entry points. The
splitter adds a type, a constructor and a method of its own.

| Programs | Result after retiring 101 public entry points |
| ---: | --- |
| 80 | Same source, answers and observed provider events. |
| 4 | Same events after editing the caller. Collect SQLite rows directly, separate a JSON encoder from its writer, encode bytes before converting them to text, or supply a formatter buffer. The byte conversion also needs to rebuild a JSON error with the correct offset. |
| 3 | The URL, ranking and key-value examples lose independent choices for different parts of a single call. |
| 1 | The caller that retries a refused box with the original input no longer type-checks. |

Keep an explicit option for independent destinations, reuse, retry and
partial progress. For example, a single `query_pairs` call can need
separate providers for temporary bytes, the list and each string.
Nesting three selections around that call would just choose the innermost
one. This changes 9 of 13 expected failures into successes when the
tested provider goes unused. The ranking and key-value cases return
the expected answers but charge different providers.

Where a natural boundary exists, ordinary calls can express it. For
example, prepare JSON in one provider and write it into another.

```text
mut message = with use(&buffers):
    json.encoder(&bounds)?
message.value(&tree)?
with use(&output):
    json.write_pending(&mut message, &mut sink)?
```

## Could a reusable object replace the policy?

Build the splitter under one selection. Its lists keep that choice
for later growth. Run it under a second selection for the words.

```text
mut worker = with use(&rows):
    shlex.splitter()?
with use(&words):
    worker.split(input)?
```

Take `worker.words` to keep the result or read it before reusing the
worker. The trial matches all ten list requests and one word request,
including every refusal, cleanup and growth after dropping the original
handles. In a separate reuse test both a refused second word and an
unfinished quote leave zero visible words. A later successful split
uses the original lists with no further requests for their storage.

For formatting, rebuilding a writer from its parts made 53 requests to
the data provider for a string that previously took two. Letting the
caller supply a temporary buffer preserves the formatter's growth policy.

```text
temporary = with use(&scratch):
    binary.empty().map_error(fmt.FormatError.Allocation)?
mut output = with use(&data):
    fmt.string_formatter(1024, 8, workspace=Some(temporary))?
output.text(value)?
with use(&dest):
    fmt.finish(&output)
```

All 56 attempts matched, including 38 refusals and four limit errors.
Both workspace designs exist only in the broad trial. Prefer them when
callers also benefit from reuse. A new type for each operation would
undermine the goal of a smaller library.

## What disappears from the compiler?

The `trimmed` build pairs the `simple` library with a smaller compiler.
It removes 509 more lines, for a combined reduction of 772 lines
relative to the full experimental build. This measures the cost of
supporting both interfaces. It does not pay for the entire implementation
of selection and scratch.

Ordinary key views already support `to_set` and set algebra. Removing
the allocator methods lets the compiler drop a second path for borrowing
these views in generic calls. User functions cannot take or return a key
view, even under selection. The tests reject mutation while the view
is live and passing a view through a generic identity function. A
worker that copies a borrowed slice also keeps its loan until it joins.

The compiler also drops a special case for an omitted separator in
`Allocator.split_text` and several internal signatures used only by
the removed methods. The underlying operations remain available to
ordinary expressions. A literal empty text separator is rejected at
compile time. A computed empty separator in a text or byte split
traps before requesting storage. The diagnostic can move to the
ordinary call or the byte library.

## What the trials measure

`experiments/scoped-allocators/removal.py` compiles temporary copies
of the library against one runtime. It includes `std.alloc`, `std.encoding`
and `std.shlex` from `ba18fdb44`. The shipping library keeps its APIs.
Inspect the suggested changes without compiling or editing the library.

```sh
python3 -B experiments/scoped-allocators/removal.py --diff simple
python3 -B experiments/scoped-allocators/removal.py --diff trimmed
python3 -B experiments/scoped-allocators/removal.py --client-diff simple
```

The second command includes the compiler edits. The third shows the
grouped edits in extracted Plenty programs. Substitute `focused` to
inspect the larger group. Use `--build-only trimmed` to build just the
smaller driver for a program that uses selection.

Four builds of the regular compiler ran all 237 ordinary
expressions. Both `simple` and `trimmed` rejected exactly the 63 original
programs that called a retired name. The `focused` build rejected 68.

The migration tests replay 83 programs from regression tests and
two runnable book examples. The examples build fixed lists from a
budget and split lines in a helper. Across the 85 programs, 309 calls
cover 42 allocator methods, 29 codec overloads and two shell-word
overloads. One program combines `concat_text` and `join_text_stream`.
It migrates the concatenation in `recent` and the join in `broad`. In
both builds the generator releases its first piece before resuming.

The tests compare output, including logged refusals and destructor
events, before and after migrating the retired calls. For example,
a caller keeps `custom_in` for the tables and changes three operations
on the resulting codec. Other callers may need different edits.

Three programs swap only the `use` clauses around calls into a package,
simultaneous workers and workers that reuse scratch. Refusals during
execution and growth after the handles are gone follow each provider.
The data is identical in both orders.

Of 190 ordinary expressions, 100 have explicit controls. In the control
build, 96 pairs agree on results, ordered grants, releases and errors.
The differences are the three algorithms in the audit and the error
returned by `box`. All 190 ordinary traces match in the five trials
that retire up to 72 declarations.

In the broad trial `fmt.ascii_string` adopts the explicit reservation
and matches its control. The other 189 preserve the ordinary traces.
The broad trial checks 1,186 individual refusals. A further 47 pairs
cover all 41 candidate methods on `Allocator` with short results,
Unicode, empty inputs, equal sets and tiny capacities. They matched
through 107 refusals. The codec comparison also checks 42 round trips
and 406 refusals across 29 operations.

Matching request sizes alone missed a difference in `shlex.quote`.
The expression that surrounded an escaped string with single quotes
kept all three strings live at once. Releasing the escaped spelling
after adding the opening quote restored the original release order.
