# std.serial

`std.serial` defines a JSON-shaped, format-neutral codec boundary. The compiler
specializes `encode[T, E, S](value: &T, out: &mut S)` and
`decode[T, E, D](source: &mut D)` into ordinary checked Plenty calls. Both
return `Result[..., SerialError[E]]`; `S` satisfies `Encoder[E]` and `D`
satisfies `Decoder[E]`. Format algorithms are Plenty code.

Use the [JSON typed entry points](json-codecs.md) or
[TOML typed entry points](toml-codecs.md) for complete documents or direct
owning tree conversion. [Declare `@serial`](serial-derive.md) on a class or
enum to generate ordinary checked hooks, or supply either hook yourself. The
[serialization proposal](https://github.com/plentylang/completed-proposals/blob/main/derived-serialization.md) records the
staged design and rationale.

## Built-in representations

| Plenty type | Representation |
|---|---|
| `bool`, `str` | Boolean, text |
| Signed and unsigned integers | Integer, with checked decoding into the requested width |
| `f32`, `f64` | Decimal; each format controls finite-number support |
| `list[T]`, `set[T]` | Array; duplicate set elements are rejected |
| `dict[str, T]` | Object; duplicate keys are rejected |
| Tuple | Fixed-length array |
| `Option[T]` | `Nothing` is null; `Some` uses `T`'s representation |
| `Box[T]` | `T`'s representation |
| `std.bytes.Bytes` | Canonical, padded base64 text by default; decoding can use a format-native byte value |
| `bytes` | Base64 encoding only; decode into owning `Bytes` |
| Class or enum | Derived or handwritten hooks |

Nested `Option[Option[T]]`, including through transparent `Box` wrappers, is
rejected because two levels of `Nothing` would
both encode as null. `Result`, unions, dictionary keys other than
strings, and classes or enums without hooks have no automatic representation.
Collection ordering follows the collection's iteration order.

`bytes` denotes read-only static literal storage, which cannot be created from
runtime input. For an owned `Bytes` field, a concrete decoder can supply the public, non-generic method `decode_owned_bytes(self: &mut D) -> Result[Bytes, SerialError[E]]`. Derived and built-in decoding statically dispatch to this method instead of decoding text. A decoder without the method retains the default text representation. Inside an adapter, `std.serial.decode_bytes[E, D](source)` explicitly uses the Base64 text path and does not redispatch. Encoding is unchanged.

`Bytes` is the runtime-owned representation. Invalid base64
returns `Fault.InvalidBase64(EncodingError)` with the precise cause; allocation
failures remain in the adapter's allocation-error domain. Both forms use the
existing [`std.encoding`](encoding.md) implementation, including canonical
padding and unused-bit checks.

## Handwritten hooks

Declare private methods in the type's own module with these fixed shapes
(replace `Owner` with the class or enum name):

```text
def __encode__[E, S: std.serial.Encoder[E]](self, out: &mut S) -> Result[(), std.serial.SerialError[E]]
def __decode__[E, D: std.serial.Decoder[E]](source: &mut D) -> Result[Owner, std.serial.SerialError[E]]
```

The encode receiver is shared; decoding has no `self` receiver. Only
`std.serial.encode` and `std.serial.decode` dispatch these hooks. They may
cross module privacy boundaries just as automatic destruction does. They
never expose private fields or bypass a constructor: the decode hook must
construct the value through the type's normal validated constructor.

For a class, encode `start_object`, each `field` followed by one encoded
value, then `end_object`. Mapping codecs use `key` instead: TOML may omit a
null class field but rejects a null map value, preserving dictionary entries.
Decode `start_object`, call `next_key` until
`Nothing`, and decode one value for each returned key. Keep an `Option` slot
per field to detect duplicates and missing fields. Supply intentional defaults
after reading the object and before construction. Call `unknown_key` for
unrecognized fields so the adapter's reject/ignore policy applies. A missing
field and an explicitly encoded null are different cases.

`wrap(result)` lifts a format error into a `SerialError`. `at(result, step)`
adds context only when the operation failed. Use `Step.Field(name)` for a
class field and `Step.Variant(name)` for an enum payload. Built-in collections
add `Index` and `Key` steps themselves. `allocated(result, source)` maps an
allocation failure through the decoder's error type.

## Errors and costs

`SerialError[E]` retains the original typed `cause`, a `path: Option[list[Step]]`, and
`complete: bool`. Paths run **innermost first**: reverse them for display from
the root. Appending a step can allocate. If allocation fails, or the path
already contains 1024 steps, `complete` becomes false and the original cause
and collected prefix remain intact. A root error needs no backing allocation.
`Nothing` represents a path with no collected steps; this avoids allocating
an empty list while constructing the error. Success does not allocate path entries.

`Fault.KindMismatch(expected, found)` retains `Kind` values without copying
rejected scalar contents. Legacy `UnexpectedKind` remains usable in custom
hooks. [Bounded diagnostics](serial-diagnostics.md) render causes and root-first
paths through `std.report`; source excerpts are opt-in.

`Fault` distinguishes unexpected kinds, missing/duplicate/unknown fields,
unknown variants, range failures, wrong tuple lengths, duplicate set elements,
values a format cannot represent, invalid base64, and native `StackLimit`.
Both adapters' `reject(fault)` methods turn semantic or native-budget failures
into their concrete error type. `Decoder.allocation(cause)`
preserves format context for container allocation failures. `Encoder.allocation`
does the same for base64 scratch storage.

`read_field(slot, source, name)` detects duplicates and decodes into a mutable
`Option[T]` slot, preserving `Step.Field(name)`. `require_field` takes the
decoded value or calls compiler-specialized `absent`: missing `Option` fields
become `Nothing`, including aliases and generic instances; other missing fields
fail. A tuple of slots keeps wide records within the compiler's local-slot
budget without heap allocation. `constructed` maps `Result[T, Fault]` from a
validated constructor into the decoder's concrete error domain;
`allocated` maps `Result[T, AllocError]` through `allocation`, and
`constructed_or_allocated` maps `Result[T, AllocError | Fault]` by member.
Compiler-specialized `constructed_in[X, ...]` selects one of these three for a
generic constructor's domain `X` once it is known, and rejects any other.
Constructors with other error types need an explicit decoding hook to choose
that mapping.

The protocols use scalar operations and explicit container boundaries.
`Decoder.null()` consumes a null and returns true, or leaves a non-null value
available and returns false. `next_element()` selects one array element, or
closes the array and returns false. `next_key()` selects an object's value,
or closes the object and returns `Nothing`. Consume the selected value before
advancing. `unknown_key()` consumes one complete selected value when ignoring
it. An encoder writes exactly one root value. After any failure, discard the
adapter; recovery and reuse are not supported. Format adapters own depth,
input, output, and tree budgets.

Checked codec calls also enforce a native stack budget before entering a
callee. Wide inline fields can consume substantial stack even at a modest
document depth. `Fault.StackLimit` reports insufficient stack, unavailable
thread bounds, or a call segment whose stack use cannot be bounded. It can
occur before the format's configured depth limit. Opaque callbacks and
unguarded recursive call segments are conservatively rejected; rejection
helpers must themselves have a bounded reporting path. A rejection path that
cannot be budgeted is a compile error: `cannot safely report serialization
stack exhaustion`. The diagnostic names the function where the proof stopped
and gives the reason. For example, an unknown callback means the compiler
cannot bound what the operation calls; an unavailable frame budget means it
lacks a native stack measurement for the named function. Neither is a report
of how much stack remained at run time. Hosts embedding compiled Plenty code
must keep the executing thread's stack mapping and stack resource limit
unchanged; Unix stack bounds are cached per thread.

If an emitted program both creates [`Bytes` in selected storage](alloc.md#copy-a-byte-slice-into-packed-storage)
**and** registers a compiled allocator provider, a checked segment that may
grow or destroy a byte owner has no finite stack budget. For example, `push`
on an encoder's borrowed output can call the provider even if the caller
created that buffer before encoding. Cleanup can also reach a buffer inside a
record or collection. The caller reports `Fault.StackLimit` instead of entering
such a segment; if reporting the fault may itself call a provider, compilation
fails. This is a type-based check, not a test of the actual allocator or spare
capacity. In a mixed program even an ordinary buffer may be refused. Borrowed
indexing and scans of a byte view do not themselves grow or destroy an owner.
This rule applies independently to [selected text slices](alloc.md#copy-a-text-slice-with-an-output-allocator).
If both `slice_text` and compiled provider registration are emitted, cleanup of
an owned `str` (including inside a sum, record or collection) may invoke the
provider. Reading the length of a borrowed string or `&strview` does not itself
release an owner. However, the rejection bridge takes `Fault` by value, and
several variants, including `UnknownField(str)`, own text. The type-based check
therefore cannot bound that bridge even for an adapter that just returns its
fault. Such a checked codec call fails to compile in the mixed program; it
does not call the adapter on an unknown stack budget. Calling `slice_text` with
only a system allocator in the emitted program, or registering a provider
without emitting `slice_text`, does not enable this text restriction.

In a checked codec with a proven spare-block provider, reversing or swapping rows
in a selected list does not need a budget for the provider’s allocation callback.
Growing that list still does. Cleanup of the list and its fields is budgeted separately.

A checked SQLite field decoder can call [`Statement.text_in`](sqlite.md) when only the system allocator is present in the emitted program. That operation has no Plenty provider callback to budget. A closed executable with no C exports can also use a compiled spare-block provider in this path. The current proof recognizes direct setup calls of the form `alloc.system().block(request)` with a borrowed layout parameter and `alloc.allocator(&alloc.system(), state)` with moved state. All block creation and registrations must qualify. The state can hold system-backed blocks, ordinary lists of those blocks, booleans and `i64` counters, with no user destructor. Other selected-storage operations, indirect factory calls and more complex origins do not qualify. The compiler checks the emitted allocate and release wrappers and last-handle cleanup; it does not infer a bound from block size or remaining capacity.

A proven callback can refuse normally. An unknown or recursive allocation segment still returns `Fault.StackLimit` before entry; an unbounded rejection path still fails compilation. This exception selects neither the typed reader's result list nor SQLite's internal workspace.

The same rule applies independently to [`clist` slices in selected storage](alloc.md#copy-a-columnar-list-slice).
In a program that emits `Allocator.slice_clist` and registers a compiled
provider, `reserve` or `append` on a borrowed clist can call that provider.
Destroying or replacing an owner, including one nested in an adapter field,
can call its release method. A checked segment with such effects reports
`Fault.StackLimit`; a rejection helper with them cannot safely report the
fault. Borrowed row counts and indexed field reads do not themselves invoke
the provider. Creating selected bytes does not turn on the clist rule, or vice versa.

Call `encode` and `decode` directly. To pass codec work as a function value,
write an ordinary wrapper with concrete adapter types, keeping the checked
codec call inside that wrapper.

`Decoder.variant()` consumes a text tag and returns `(tag, False)`, or starts
an object and selects its first tagged payload, returning `(tag, True)`.
Consume the payload and check `next_key()` returns `Nothing` to enforce exactly
one tag. An empty tagged object is rejected. This operation avoids consuming
the first event while guessing whether an enum uses text or an object.

All dispatch is static. Containers allocate their decoded storage; adapters
may allocate parsing/output buffers and traversal stacks. The implementation
does not promise allocation-free strings or a performance improvement over a
specialized handwritten event loop. See the
[serialization measurements](../../development/serialization-measurements.md)
for cold compile time, object size, throughput and the costs of static
specialization. Runtime reflection and user macros are not required.

## Acknowledgements

- [Swift Codable](https://www.swift.org/documentation/) informed the
  compiler-dispatched, format-neutral hook design recorded in the proposal;
  no Swift code or data ships in this module.
- [Kotlin serialization](https://kotlinlang.org/docs/serialization.html)
  informed the compiler-generated serializer design recorded in the proposal;
  no Kotlin code or data ships in this module.
