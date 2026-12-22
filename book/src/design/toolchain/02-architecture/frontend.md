# Frontend and checking

`frontend.rs` handles name resolution, local inference, mutability, and
lowering to typed operations. Tokens and the lexer (`frontend/lexer.rs`), the
syntax tree (`frontend/syntax.rs`) and the core parser (`frontend/parser.rs`)
read no lowering state; feature modules add their own parsing beside their
lowering.
Type references retain source positions. Aliases resolve through an iterative,
cached dependency walk before signatures are collected; alias-only cycles are
rejected without recursive traversal of long chains.

Nominal definitions reserve identities before resolving fields:

- **Cycle-free type graphs:** Weak stored edges and table-owning handles represent recursive types without compiler memory cycles; concrete type facts and native metadata use finite walks. `Nominal<T>` is a single 8-byte `Arc`-backed handle (`size_of::<Ty>() == 24`), and parameterless builtin error sums (`AllocError`, `IoError`, `ParseError`, etc.) are cached in `OnceLock` so callers reuse their `EnumType` and fact/layout caches. Structural children (`TyArc`, `CallableSig`, `ProtocolType`) record whether their subtree holds any weak edge, so cloning strong types shares storage in O(1) without scanning subtrees; only paths containing a weak edge promote and copy when escaping a nominal table while keeping stored definitions weak. Complete classes and enums cache their facts; collections and boxes combine their contents' facts.
- **Aliases, values, and bounds:** Aliases normalize to `Ty` with no runtime ops. Generic arguments separate `Type(Ty)` from typed constants (which never become storage types); the constant evaluator resolves value arguments before ordinary module-constant folding, and quantity constant output types resolve lazily with cycle detection. The [`Bounded` checker](../../language/03-types/bounded.md) validates concrete intervals and lowers admitted literals, checked conversions, and `from` on a [proved range](../../language/03-types/bounded.md#proved-ranges) (comparing the argument's [interval](../../language/03-types/intervals.md)) to a retyping (`ClassOp::WrapBounded`) rather than a constructor call.

The checker computes intervals while lowering (`src/frontend/intervals.rs`,
with the arithmetic in `src/interval.rs`). Lowering an integer expression
leaves its interval in a one-entry register keyed by the expression's syntax
node; the operator that lowered it as an operand reads the register, and any
other consumer finds a different node and gets the type's full range. An
immutable local's interval is stored by slot when its binding is lowered.
Bounds are `i128`, and a bound that does not fit proves nothing. An operation
proved infallible is emitted as `Op::Proved`, or as a division with a
`Divisor` proof, and adds nothing to the function's error set: one
decision both drops the error and selects the unchecked instruction. A
`checked:` block records the errors its operators have without interval proofs
(`block_errors`), so its type is the same whether or not an operation is
proved.

The compiler's own hash tables (`src/hash.rs`) use FxHash rather than std's
SipHash. Their keys are names and types from the program being compiled, so
flood resistance buys nothing, and SipHash was about 11% of checking
instructions (issue #302). Iteration order stays unspecified.

Module loading canonicalizes qualified names and checks imported modules together
before producing one application object. Import traversal is bounded to depth
128 and 4,096 modules. This is not separate module compilation.

A module is lexed one top-level item at a time. The parser holds the tokens of
the item it is parsing and of the next one, so a module's tokens never all exist
beside its syntax tree (issue #54). A lexical error anywhere in a module is still
reported before any syntax error in it.

The whole syntax tree is live when lowering starts, so its layout sets much of
checking's peak memory. Blocks, call arguments and parameters are collected on
parser scratch stacks and stored at their exact length. Every node holds a
40-byte token that names its module by an interned file number, not a
reference-counted path (issue #422).

`op.rs` defines backend-neutral structured operations and an independent checker.
Its compile-time operand stack is private compiler machinery. `CompiledFn` carries
a signature, documentation, body, and typed local slots. Unit produces zero stack
values. Loads and stores address slots; exhaustive branches produce conditional values.

The checker collects every signature on one thread, then checks function bodies
on all available cores: a body reads only the signature table. It reports the
first error in program order whichever body failed first, so diagnostics do not
depend on the core count. Operations, types, and signatures are shared between
threads without copying.

Name resolution of a module's functions, and of its classes' fields and
methods, runs on all cores when the module has at least 256 functions or 64
classes: each reads only the module's scope. Frame layout and generator
operation validation after lowering also run on all cores. Both report the
first error in source or program order, as a serial pass would.
Threads share generator, closure, and nominal layout caches. A cached layout
records how deep its frames and environments nest, and is reused only where it
cannot hide the nesting limit of 64; otherwise the type is measured again. Each
function's layout error is therefore the same whichever thread measured a type
first (issue #126).

Imported modules are read and parsed in breadth-first waves on up to four
worker threads (scheduling known-large standard modules first and reading
embedded standard sources without copying), while the serial depth-first walk
consumes pre-parsed modules in source order. Module order, program-cache
inputs, cycle and limit checks, and diagnostics are therefore identical for
any worker count; editor analysis (`ide::active()`) stays serial. Capping
parsing at four workers avoids per-thread allocator RSS and cross-heap AST
locality overhead on high-core-count machines (issue #1114).

Single-module parsing, the rest of name resolution, type resolution, class
expansion, generic preparation, signatures, and lowering bodies to operations
run on one thread (issue #59). Type resolution can create generic data
instances in a table shared by every module, and lowering interns strings,
records generic instances, and infers returned fields in tables shared by
every body. Generic preparation resolves each concrete function's parameter
and return types once; registering the function's signature reuses them.

Concrete functions and concrete class or enum methods from embedded `std`
sources are registered up front (signatures, defaults, ceilings, constants,
foreign boundary checks, and AST-derived `returned_fields`), then parked rather
than queued for lowering (issue #1112). Lowering queues a parked `std` body on
demand whenever a compiled body references it through any reachability edge
(calls, addresses, closures, callable or protocol adapters, workers, sort keys,
format hooks, armed destructors, or concrete generator types) or ahead of the
queue when a caller resolves an inferred generator return. After the lowering
queue drains, compiled definitions are restored to declaration order before
frame validation, tail-call validation, and ownership/borrow checking. The
compiler test suite eagerly lowers and checks all concrete bodies across every
embedded `std` module so unused standard-library definitions cannot regress.

Two other ways to run frontend phases on several threads were measured and not
adopted:

- Parsing one module in pieces: under glibc malloc for 5,000 units, parsing
  took 0.09 s instead of 0.21 s, lowering took 0.06 s longer, and peak memory
  rose from 417 MB to 538 MB.
- Lowering bodies speculatively on all cores and keeping them in queue order:
  under glibc malloc, checking 5,000 units was about 9% faster and object
  emission no faster, with peak memory +12–14% and no gain on closure-heavy
  programs. Re-evaluating after `mimalloc` and lazy `std` lowering (issue
  #1114) kept it unadopted: `frontend::lower_function` is only 0.2–4.6% of
  `std`-heavy and incremental multi-module builds, while synchronizing the
  frontend's shared mutable tables (`DataTypes`, `TypeAliases`, `Functions`,
  `consts`, `operand_probe`) would add lock overhead on the serial path and
  still abandon on closures, generics, and lazy `std` demand.

[Measuring compilation](emission.md#measuring-compilation) gives the time each
phase takes.

## Control flow and access

`Return`, `TailCall`, `Break`, and `Continue` terminate paths. The checker joins
only continuing branches, validates transfers against signatures or loop entry
stacks, and rejects operations after guaranteed exits. Loops lower to headers,
bodies, and exits; the `for` increment precedes each `continue`.

An `if` statement lowers to one operation holding its `elif` arms in a list,
keeping `elif` chains linear in time and stack. Every pass (plus AST clone and
drop) recurses once per level of block or expression nesting, so the parser
[caps nesting depth at 64](../../language/04-expressions/index.md#nesting) and
later passes rely on that bound without rechecking.

Every shape at depth 64 compiles on a 2 MiB Rust thread stack even in
unoptimized compiler builds:

- Lowering walks the left spine of `and`/`or` chains iteratively, and per-level recursive functions (`expr`, calls, methods, operand observation, expected-type lowering) keep only dispatch in their frames by outlining match arms into separate functions.
- The parser is therefore the deepest pass (~28 KiB per nested `match`, including 21 KiB in `Parser::statement`; ~22 KiB per nested call, including 19 KiB in `Parser::expr_inner`).

Ownership checking tracks definite slot availability through branches and loop
backedges. Borrow checking flattens typed access facts into a separate source-level
CFG with branch successors, early exits, loop edges, and stable binding-place IDs.
Each CFG node stores up to two successors inline; only matches with more than
two arms allocate a separate successor slice. Edges retain source branch order,
including duplicate successors when empty arms join the same continuation.
Loan liveness reaches a fixed point before native lowering. Functions without
loan facts skip this analysis. It never runs on Cranelift IR and needs no
whole-program alias analysis or per-call inspection of function bodies.

Native lowering still consumes structured operations. Cranelift SSA variables
represent slots; stores define variables and sealed joins reconcile paths.
Only slots whose address is taken (`&x`, `&mut x`) or whose values have inline
storage live in the function's stack frame; the frame holds those slots alone.
Augmented assignment of a local (`x += 1`) takes no address, and starting a
thread adds no slot: task storage has its own frame space and a worker reaches
parent slots only through borrowed arguments. Generators keep every slot in
memory.
Source spans and marker operations carry diagnostic provenance without changing
move or loan rules. A generic instance also records the use that first required
it, so that lowering and ownership errors in its body are
[reported at that use](../../language/07-generics/index.md#diagnostics-from-instances).

## Std ceiling checking

`frontend/ceilings.rs` checks fixed upper bounds without introducing value
generics or another integer type. Embedded std source can append
`__max(1024)` to a parameter or field declared `Positive[i64]` or
`NonNegative[i64]`. The decimal non-negative bound is metadata on its
`TypeRef`; resolved types, layout, equality and callable signatures are
unchanged. The marker is rejected in user declarations and is hidden in public
editor signatures.

Direct function, method and generated class-constructor calls check their
supplied arguments before named/default wrappers replace expressions with local
names. Defaults are checked at their declaration. Direct field assignments and
`replace(owner.field, value)` use the same check, including through borrowed or
boxed owners. The module-constant evaluator handles literals, module constants
(including integer-domain and Quantity constants), and supported constant
operators/casts. Constant folding runs after type resolution so quantities
retain normalized dimensions and storage types during evaluation.
Ordinary local bindings, arbitrary function calls and explicit fallible domain
conversions are not constant evaluation. Indirect callable invocations and
writes through a separately borrowed field do not retain this metadata.
Existing std runtime guards cover values that reach operations through those
paths; this mechanism does not claim a proof-carrying bounded integer type.

The annotations cover the fixed ceilings enforced by the std limit-domain
migration: format/JSON/TOML/XML/template/regex nesting, fs/tempfile cleanup depth
and attempts, sketch construction limits, unicode scalar limits, JWT token size,
HKDF output size, image dimensions, actor heaps and procfs read sizes. Decoded sketch
`max_capacity` has no ceiling. General bounded integers and lower bounds above
one remain [B96](../../../backlog.md).

The same mechanism checks open modes. `__open_mode` after a `str`, `&str`, or `&strview`
parameter or field requires an argument the module-constant evaluator can fold
(a literal, a module constant or a constant expression) to pass the runtime's
`OpenMode::parse`, the check builtin `open` applies to its mode.
`std.io.open_file` and `open_path` use it, so their invalid literal modes are
compile errors with the builtin's diagnostic. Like `__max`, it is reserved for
std declarations and hidden from public signatures.

## Std storage classes and type functions

`frontend/storage.rs` implements `@storage`, a class marker accepted only in
std source. Field 0 of a `@storage` class holds its elements:
`std.bytes.Bytes` stores `ByteStorage`; `std.alloc.FixedList[T]`,
`FixedSet[T]` and `FixedDict[K, V]` store a `list[T]`, `set[T]` and
`dict[K, V]`; and `FixedBytes` stores a `Bytes`. The marker replaces name
checks for `Bytes`. A list-backed class is projected to its field at the
expression level: `xs[i]`, `xs[a:b]`, `&xs`, `for x in &xs`, `x in xs` and
`xs == ys` lower as the same expressions on `xs._items`, so list lowering,
loans and checks apply unchanged. Borrow
diagnostics name such places `xs[0]`, without the private field. Native
metadata marks the class, so the runtime prints field 0 as the value. `Bytes`
keeps its own lowering, because its storage is not a list. User code has no
index or iteration hooks, and the projection bypasses field privacy, so the
marker is std-only.

The same projection applies to set, dictionary and byte storage: `d[k]`,
`k in d`, `for k in &d`, `b[i]`, `&b` and `==` lower on the field. A builtin
method the class does not declare, such as `keys()` or `union`, is forwarded
to the field when it cannot grow it. Dictionary and set views are local-only,
so a std wrapper method could not return them; forwarding keeps their loans on
the class value. Builtin methods that grow without a capacity check are not
provided.
`len` of a dictionary or set reference uses `CollectionOp::HashLenRef`, which
reads the shared runtime collection without retaining the receiver.

`copy(xs)` of a list-backed class calls its private `_copy` method, which keeps
the reserved capacity; `copy(&xs)` and `copy(r)` copy the referent the same
way. A structural copy would size the new storage to the length, so these
classes are not structurally copyable: a value that contains one is rejected
by `copy` and by `Allocator.copy`. `StaticList[T, N]` stores a
[slot store](values.md#static-slot-stores), whose capacity is in its type, so
it and values containing it copy structurally.

A std method without a `self` receiver is a *type function*, called on the
class: `FixedList[T].with_capacity(n)`. It resolves like a static method of the
generic instance. User classes still require a receiver for every method.

The list method `__push_within` lowers to `CollectionOp::ListPushWithin`, which
appends within reserved capacity without the growth path and traps if the list
is full; it is std-only and is what `FixedList.append` uses. The set and
dictionary method `__insert_within` lowers to `CollectionOp::HashInsertWithin`:
it stores into the table reserved at construction without the builtin growth
check, after the class has checked `remaining()` for a new key, and traps if
the table is full. `__bytes_push_within(storage, value, limit)` is
`BytesOp::PushWithin`, one call to the runtime's `plenty_bytes_push_within`,
which returns false at `limit` and otherwise appends into reserved storage.
Both are std-only.

`__Slots[T, const N: i64]` is the std-only store behind `StaticList`; the
parser rejects the name outside std. `__push(value)` lowers to
`CollectionOp::SlotsGrow`, `__pop()` to `SlotsShrink`, and `&s[:]` to a view
of the live slots, so indexing and iteration reuse view lowering. Its layout
is in [static slot stores](values.md#static-slot-stores).

`StaticSet`, `StaticDict` and `StaticBytes` keep their rows in slot stores
(`_items`; `_keys` and `_values`; `_bytes`). A set or dictionary adds
`_index: __Buckets[N]`, the std-only name for `array[u32, B]`, where `B` is
the least power of two of at least `2N` (one when `N` is 0). A bucket is 0
when empty, otherwise the top 16 bits of the key's hash above the row number
plus one. `__key_hash(&key) -> u64` (`CollectionOp::KeyHash`) and
`__key_equal(&a, &b) -> bool` (`KeyEqual`) give the builtin collections' hash
and key equality; integer and boolean equality is inline, other keys call the
runtime. The frontend recognises these classes as a storage class whose first
field is a slot store and which has more fields: `x in s` calls the private
`_contains`, `d[k]` reads `_values[_row(&k)]`, `for` over a borrow iterates
the first store, `keys()` and `values()` are views of the stores, and
`items()` in a `for` is a `zip` of both. Comparing two different static
types is a compile error. The runtime type descriptor's `keyed` byte marks
the three classes so that printing and equality treat the rows as a set,
dictionary or byte string, with order-insensitive equality for the first
two.

## Embedding APIs

Source-string checking and compilation accept Plenty source and reject imports.
File APIs (`check_file`, `check_module_file`, and file compilation) resolve imports
from an explicit optional root. Checking performs no execution or native emission.

## Editor queries

`ide::analyze`, behind `plenty lsp`, runs the same load, resolution, and
lowering with a per-thread recorder switched on (`src/frontend/ide.rs`).
Module loading records modules and imports; name resolution records
declarations, module-level names, and locals with their binding positions;
lowering records what needs types: methods resolved through the receiver,
fields, enum variants, and the types of locals. An ordinary compilation
records nothing. Expressions keep only the position of their first token, so
member expressions also carry the position of the member name. In this mode an
error in one function's resolution or lowering is recorded and checking moves
to the next function. See the [language server](../01-building/language-server.md).
