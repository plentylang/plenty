# Specialization and native emission

Generic declarations produce cached concrete specializations. Names, types, and
operations are resolved before Cranelift receives IR; runtime metadata describes
known storage and operations, not dynamic inference.
[Value parameters](../../language/07-generics/values.md) enter the same instance
keys as typed integer or boolean constants, distinct from type arguments.
Equal resolved constants share an instance even when spelled through different
module constants; different values consume separate instances. Substitution
turns body reads into typed literals and adds no runtime parameter.

Placeholder identities and queued concrete signatures break recursive checking
dependencies. Each generic function or method allows 16,384 instances. A
dependency chain of newly required instances may be 256 steps longer than the
number of generic functions and methods declared plus generator consumers
specialized. A program has finitely many generic declarations, so expansion
without end must grow the instances of one of them without end. A chain in
which no declaration repeats is no longer than that number, so only repeats
can exceed the depth limit: a finite chain through distinct generic functions,
however long, does not reach it (issue #435). Independent calls start at depth one, even when they specialize
the same template with different arguments. A new instance inherits its first
requiring caller's depth plus one; lifted closures and generated call wrappers
preserve that depth. Repeated calls, ordinary recursion, and alias-equivalent
arguments reuse cached specializations without spending any limit. The depth
check guards expansion, rather than counting the unrelated generics in a
library. It is a conservative implementation bound, not a proof of infinite
recursion. The per-template limit bounds expansion that branches within the
depth limit, such as `f[T]` requiring both `f[list[T]]` and `f[Box[T]]`. A
separate budget of 262,144 instances per compilation bounds the resources of
expansion that drags other generic functions along, and reports a
resource-budget diagnostic (issue #428).

Generic data and generator consumers follow the same scheme (issue #430). Each
generic class or enum allows 16,384 instances, with definitions nested at most
64 deep, and a compilation allows 65,536 generic data instances; `Option`
instances do not count. Each function with a `Generator` parameter allows
16,384 concrete frame specializations, which share the dependency depth limit
of generic functions, and a compilation allows 65,536. Type nesting is still
bounded separately.

A generic class or enum instance records its methods without lowering them
(issue #515). Lowering a body queues each instance method it names through a
call, function address, callable adapter, worker, or destructor, which is the
set native reachability follows. A protocol bound queues the methods it
matched, and `__del__` is queued with the instance. Methods never queued are
neither checked nor emitted, so they create no instances, strings, or cache
entries. `--check-all-methods`, accepted only by check modes, queues every
method still unqueued of a type declared outside `std` and dependencies once
the queue empties, repeating while those bodies
create instances (issue #517).

Before native preparation, emission removes unreachable definitions from the
embedded standard library (issue #400). It keeps every user definition, C export
and generator as a root, then follows direct/tail calls, function
addresses, closure and boxed-callable adapters, thread/executor workers and sort
key adapters through nested operations. A standard class's `__del__` is retained
when a retained body arms the class after construction (issue #506). Release runs
the hook only for an armed instance, so this covers values dropped through
fields, containers, payloads, captures and queues; a descriptor of a class that
no retained body arms has no hook. Standard-library provenance comes from
the embedded-module loader, not a filename or symbol prefix. Generated foreign-call
wrappers preserve that provenance too (issue #688): an unused standard-library
engine import must not leave native references for the COFF linker to resolve.
Executable builds on every target use a narrower root set for their temporary
object: entry operations and C exports, followed through the same function
references and concrete generator types in live signatures and locals. This
happens before native stack budgeting: a list factory in an unused helper
cannot add allocator callbacks to a reachable SQLite decoder.
Unreachable user helpers and generators are omitted together with the native
imports only they need. On Windows this also avoids unresolved COFF imports
from discarded sections (issue #690). A
reached foreign call keeps its real import; no fallback definition is generated.
All bodies still receive frontend and ownership checks. This applies in both
fast-compile and optimized executable builds, so an unreachable user function has no
executable symbol or breakpoint location. Explicit `--emit-object`,
library objects and `--dump` preserve their existing user-definition and generator
roots for inspection and external linking. External COFF consumers of such an
object must provide its native imports, including those in unused helpers.

Retained definitions keep their declaration order. All frontend and ownership checks run before this
step, including checks of bodies subsequently omitted. This saves native work
and object space; it does not avoid parsing or lowering imported modules.
See the [edit-build measurements](../../../development/module-edits-emission-results.md).

Each function's trap records are merged into one read-only source-site table.
On AArch64, functions after the table's first record address their own base
through a local symbol alias into that same table. Their GOT relocations have
zero addends: an ARM GOT relocation selects a GOT slot, so a placement-time
offset on that relocation would not add to the pointer loaded from the slot.
Aliases are finalized before object emission, preserving the same source records
for cold, cached, and cache-disabled compilation without runtime pointer fixups.

Native emission builds and compiles each retained function on any available core. The
main thread places finished functions in the object in declaration order,
preserving byte-for-byte output across core counts. There is no worker-count
flag. Tests compare one, two, and eight workers. A function compiled before,
by this or any other program, is taken from the
[compiled-function cache](cache.md) instead; the object is the same either
way.

For ordinary user functions, each worker reuses the previous compilation's
cleared Cranelift `Function` buffers as well as its builder and compilation
contexts. Function names, signatures, instructions, source locations and symbol
references are rebuilt; only storage survives. Both cache hits and misses clear
the function before reuse. Storage lasts until the worker finishes, and a large
function can leave larger buffers for later small functions. Generator bodies
and generated adapters still construct fresh IR. See the
[allocation measurements](../../../development/profiling-allocation-results.md#reusing-function-storage).

Workers claim one job at a time to balance functions of different sizes, but
send completed results in batches of up to 32 jobs. This reduces result-channel
wakeups on warm-cache builds. A partial batch is sent when a worker finishes or
stops after an error; the main thread still places each job in declaration order.
Batching can delay placement until the worker fills its batch and retains up to
31 additional completed jobs per worker before sending them.

With the cache enabled, a result keeps a shared owner of the cache's immutable
machine-code bytes until placement, avoiding a separate allocation and copy for
each job. The object builder still copies those bytes into its own sections.
Relocations remain specific to each function and are resolved independently.
This adds no cache retention: decoded stencils already live until the compilation
ends. With caching disabled, each result owns its machine-code buffer.

The `plenty` and `plentyc` executables allocate with mimalloc (version 2,
without transparent huge pages) instead of glibc malloc (issue #315). Workers
free operations the main thread allocated and grow IR buffers at a high rate;
glibc serializes such frees and growth on per-arena locks, so threads slept on
each other. Emitting 1,000 units from a warm cache on 16 hardware threads made
about 86,000 voluntary context switches with glibc and 480 with mimalloc. The
compiler library does not choose an allocator, so tests and other programs
that call it in-process keep their own.

A command-line check (`--check`, `--check-module`, and `--package-graph
--check`) leaks the checked program instead of freeing it, since the process
exits next (issue #321). On the 1,000-unit benchmark this saves 2.0% of
instructions and about 4% of cycles; peak memory is unchanged. Only the
single-file compiler interface enables it, through
`CheckOptions::skip_teardown`: `plenty lsp`, project commands, tests and
library callers free every program. Other allocation strategies
were measured on 2026-10-20 and not adopted:

- Leaking the operation tables and object at the end of emission saved 0.02%
  of `--emit-object` instructions: workers already free each function's
  operations once its code is built.
- A never-freeing bump allocator, the upper bound for arenas, saved 10.5% of
  checking instructions and 2.7% of emission instructions, but took 30–45%
  more task time from page faults, and raised peak memory from 88 MB to
  354 MB for checking and from 97 MB to 1.9 GB for emission.
- The allocator itself takes 8% of checking cycles and 6% of emission cycles.
  The largest sources in checking are lexer tokens and type clones in the
  frontend, tracked by issue #302; most emission allocation is inside
  Cranelift, whose per-function register allocator context Plenty cannot
  reuse without patching it (issue #153).

A body can need symbols that are declared on first use: type descriptors, its
trap-site table, foreign imports. Their order decides the object's bytes, so a
worker building IR does not declare them. It names each in a placeholder
namespace, and the main thread declares them in declaration order as it places
the function, then points the function's relocations at them. If any function
fails, emission reports the error of the first failing function in that order.

## Match dispatch

Integer literal and lowered enum-tag dispatch uses a jump table when at least
256 distinct keys form one contiguous range (issue #395). Other sets retain
source-order comparison chains. This conservative threshold follows the
[dense-match measurements](../../../development/profiling-match-results.md#dense-match-dispatch);
small tables regressed for some input distributions.

The lowerer sorts keys with their original arm blocks, checks contiguity and
rejects duplicates or an early wildcard before selecting a table. It subtracts
the minimum key with wrapping arithmetic at the scrutinee's width, then checks
the unsigned index against the last valid entry **before** reducing to the
32-bit index Cranelift's `br_table` takes. This preserves negative ranges,
ranges crossing zero, unsigned maxima, and full 256-value byte ranges without
letting distant 64-bit values alias an entry. Storage is proportional to the
number of cases, never an unbounded sparse key span.

The default edge remains the wildcard or the defensive invalid-tag trap. Only
dispatch changes: arm bodies, payload loads, ownership cleanup, source-order
payload subpatterns, joins and tail exits use their existing lowering paths.
No source syntax, allocation behavior or target CPU requirement changes.

A `str` match whose arms before the fallback are at least 16 distinct literals
searches one table instead of comparing each literal (issue #565). Codegen
sorts the literals by byte length and then bytes, keeping the first source arm
of any repeated literal, and emits a read-only data object of `n + 1` 32-bit
offsets followed by the bytes. `plenty_str_match` binary-searches it and
returns the entry index, or `n` for no match; `br_table` maps the index to the
arm block, with `n` going to the wildcard. The scrutinee is released once
before the branch. Other `str` matches keep their `plenty_str_eq` chain; see
the [string match measurements](../../../development/profiling-match-results.md#string-match-dispatch).

A match on a [standard sum](values.md#standard-sums) whose arms test only tags
0 and 1, with any other arm a wildcard, reads a one-bit tag field. It tests
that bit and branches, with no compare against each tag and no invalid-tag
trap (issue #757).

When the scrutinee of a sum match is a local held in a register, each tag arm
records the local's tag for its body:

- An arm that rebuilds the matched variant around its own payload, in a sum
  of the same width, reuses the matched value instead of splitting and
  re-tagging it. `case Ok(value): Ok(value)` in a generic helper that changes
  only the error type is the common case.
- In the arm of a managed sum's field-free variant 0, such as `Nothing`, the
  local holds zero, so lowering writes the shared empty slot and the local's
  later release emits nothing.

Splitting a sum built from two words, or widened from one, reuses those words
instead of emitting `isplit`, which Cranelift's optimizer does not look
through, so a tag shifted out and back in folds away.

## Symbol references

Code is compiled position-independent (Cranelift's `is_pic`), so the object
links into a PIE or a shared library. How code refers to a symbol depends on
where the symbol is defined (issue #372):

| Target | Reference | Relocation |
|---|---|---|
| Program function, runtime helper | `call rel32` | `R_X86_64_PLT32` |
| Data the object defines locally (literals, trap-site tables, type metadata, coverage counters) | `lea sym(%rip)` | `R_X86_64_PC32` |
| [Trusted C declaration](../../facilities/04-interop/trusted-declarations.md), `memmove`, `memset` | load from the GOT, indirect call | `R_X86_64_GOTPCREL` |
| Address of a program function | load from the GOT | `R_X86_64_GOTPCREL` |

Runtime helpers are marked colocated: the runtime archive is linked into
every executable and shared library made from the object, and a shared
library's version script makes the runtime's symbols local, so the linker
resolves the call directly, without a PLT entry. A C library may be shared,
so its functions stay behind the GOT.

Under `is_pic`, Cranelift loads every symbol address from the GOT, even a
colocated one, and the object's plain `R_X86_64_GOTPCREL` relocations are not
relaxed by the linker. After compiling a function, the compiler therefore
rewrites each GOT load of colocated data into a `lea` with a PC-relative
relocation (`src/codegen/relax.rs`), the rewrite a linker applies to
`R_X86_64_REX_GOTPCRELX`. Only data no other module can preempt is
colocated. The rewrite depends only on the code and the function's IR, so it
applies equally to [cached](cache.md) code, and the cache key, which covers
the IR, still identifies the result. Function addresses, taken for function
values, closures, generators, and runtime callbacks, are not rewritten.

On `examples/http_server_bench.plenty` with the standard library (779
functions, release), this removed 42,389 of 42,760 GOT loads and 35,220 of
35,590 indirect calls, and reduced machine code from 1,888,952 to 1,730,245
bytes (8.4%).

The worker count is the number of processors the process may run on. Restricting
its CPU affinity, for example with `taskset`, restricts the workers.

A function's operations are released once its IR is built, and the object is
written to its file one section at a time. Emission therefore holds neither
every function's operations nor a second copy of the object (issue #54).

Cranelift's verifier checks compiler-generated IR, not source programs. It runs
in debug compiler builds, including tests; release builds omit it.

The compiler uses Cranelift's backtracking register allocator. Its time grows
with the square of a function's branch arguments, the values its branches pass
to block parameters: two for each variable assigned in a conditional arm, for
example. A function with more than 2,048 branch arguments is compiled with
Cranelift's single-pass allocator instead, whose time is linear (issue #56).
The largest function in the test suite has 156. Generated code reaches the
limit: about a thousand conditional assignments, two thousand `match` arms, or
a thousand-element collection literal in one function. In measurement such a
function's machine code was 60% to 135% larger and took 1.1 to 3.6 times the
CPU cycles to run. Applied to whole programs, the single-pass allocator reduced
emission CPU time but increased code size and slowed native workloads, so no
other function uses it. The choice depends on the function alone, so it is the
same for every core count. `tests/test_large_functions.rs` runs functions over
the limit.

## Identical code folding

A local function whose placed code equals an earlier function's shares that
function's code instead of getting its own copy. Code is equal when its bytes,
relocations, requested symbols, trap-site records and checks are equal; calls
compare by callee after folding, so a caller of folded functions folds too
when its callees were placed first. Quantity instances that differ only in
dimension are the common case, since
[dimensions are erased](../../language/03-types/quantities.md#representation-and-current-limits):
`sum[Length]` and `sum[Time]` in [`std.units`](../../stdlib/units.md) compile
to one body. An instance that formats a value or builds a collection keeps its
own body, because its type descriptor names the dimension.

A folded function is defined empty, and once the object module is finished its
symbol is moved to the shared code, so every call and table entry reaches it.
On Mach-O the moved symbol is marked `N_ALT_ENTRY`, keeping the code one
linker atom. Exported functions and coverage builds keep every body. So does
every function used as a value: [function values](../../language/06-functions/02-function-values.md)
compare code addresses, so two distinct functions never compare equal. Other
functions may still fold into one. In `--dump asm`, a folded function lists
`; shares the code of SYMBOL` instead of instructions.

## Call-site substitution

Before any body is lowered, `src/codegen/small_calls.rs` replaces two kinds of
call with the callee's operations (issue #363):

- **Constants.** A read of a module `const` becomes a literal of the
  constant's declared type, so width, sign and float bits are those of the
  declaration. An integer domain constant such as `Positive[i64]` becomes
  its literal and the domain's constructor call, as a literal argument
  lowers. This happens in every build, and the constant has no function in
  the object.
- **Leaf predicates**, in optimized builds only. A function whose parameters
  and result are numbers or `bool`, with no locals, and whose body is at most
  12 operations drawn from parameter reads, literals, constants, comparisons,
  `not`, `and`, `or`, and matches on `bool` or integer literals. Nothing in
  such a body can trap, call, allocate, or touch memory. The caller stores
  the arguments in new local slots and runs the body; calls to one predicate
  in a body share its slots. The definition is still emitted, since a
  function value may name it.

Arithmetic, which can overflow, any call, and recursion keep the call.
Generator bodies keep predicate calls, since their frame layout is fixed by
then, as does `plenty_main`.

The substituted operations report no source position, so a later trap or
call in the caller reports the same position and call chain as before. They
become part of the caller's IR, so the [compiled-function cache](cache.md)
key changes when a constant's value or a predicate's body does.

## Call-site inlining

In optimized builds, `src/codegen/inline_calls.rs` lowers some calls by
lowering the callee's typed body in the caller (issues #548 and #722). The
body keeps its own locals, source position, trap sites and cleanup, so traps
and `?` failures behave as the call would; only its final return becomes a
jump. A callee is inlined when it is not recursive, not a generator, defines
no function and its operations, counting the callees inlined into it, stay
within a bound. A terminal direct call is allowed when the enclosing callee
has no managed inputs or locals and that terminal target is itself inlined
(scalar leaf or bounded call-site body). If expansion exceeds the bound, a
cleanup-free wrapper can instead retain callees whose complete graph is proven
independent of caller context (issue #948). A retained terminal callee uses an
ordinary call followed by the inline return: it returns into the containing
frame, including through the normal result-storage ABI. The wrapper's own
traps retain their original call-site notes. Trapping direct terminal callees
still require full substitution; unknown and indirect terminal calls keep the
wrapper native (issue #958). The operation bounds are unchanged:

| Callee | Bound |
|---|---|
| A class's `new` or `__init__` | 64 operations |
| Any function with one direct call site | 160 operations |
| Any other function | 16 operations, or 24 while its call sites times its operations stay within 256 |

Type-only reborrows and reference-forwarding markers emit no instructions and
do not count toward these bounds. The planner first tries full expansion; its
bounded fallback retains context-independent ordinary calls as well as terminal
ones, so the expanded callees do not consume the wrapper's budget.

The larger shared bound (issue #770) covers bounds-checked accessors such as
`Bytes.get` and `Bytes.set` and short arithmetic helpers called in hot loops,
whose call would otherwise also keep the loop around it from being versioned.
The product bound keeps a helper called from dozens of places, as in the
regular-expression parser, a call, so code size and compile time grow little.

Immutable by-value scalar closure captures stay in SSA variables through local
assignments and joins. Both scalar leaf substitution and general call-site
inlining can reuse those snapshots (issue #891), including conditional callback
bodies. General inlining retains the real capture references for calls and
identity, substituting only their direct value reads. Mutable, borrowed and
one-shot captures keep their memory reads; exclusively borrowing a closure local
also disables its snapshots because an alias could replace the environment.
The callback's control flow, effects, arithmetic and trap locations are unchanged.

An immediate `map_or` mapper that reads its immutable numeric or boolean
captures in a scalar expression can receive the snapshots as value parameters.
The compiler evaluates the receiver, the eager default and the captures in
that order, then dispatches directly to the mapper from the success arm.
This applies to unmanaged receivers and return values.

A tail call is inlined only when the caller has no managed locals or has just
one tail-call site; otherwise it retains the shared tail-exit cleanup, keeping
code growth linear in the number of owned locals and exits. C string adapter failures also return through
the inlined callee's exit, so the caller can handle the error.

An inlined function's own body is built only if placed code or data still
refers to it, for example a call from a generator, a function value, a
protocol table or a thread adapter; exported functions are always built.
Otherwise the copy at its call site is its only code, so inlining a function
called once costs no extra compile time. The symbol of a body not built
stays in the object as a single trap instruction, so code outside Plenty
that calls it, such as C linked against the object, stops with `SIGILL`
rather than running into the next function. `--dump` builds keep every body.

Small numerical list loops can also receive [guarded scalar state and bounded
inner-loop expansion](numerical-loops.md) before last-use analysis.

## Known returns

An inlined callee's returns or the arms of a `match` producing an unmanaged
sum join at a block that takes the constructed sum. When `?` consumes it and its
success payload fits one word, `src/codegen/known_returns.rs` redirects each
edge that built the success variant to the code after `?`, passing the
payload (issues #936 and #1019). A known failure still reaches the caller's
failure handling. An unknown variant still runs the tag test. When all
variants are known, failure handling is cold. A successful boolean can feed
an enclosing condition directly.

The error exits of a `Result`-returning callee's checked arithmetic are
returns that build `Err`, and a nested inlined call's return block forwards
to the outer one; both are followed, up to three blocks deep. In

```plenty fragment
class Rng:
    seed: i64

    def next(self: &mut Rng) -> Result[i64, OverflowError[i64] | ZeroDivisionError]:
        self.seed = (self.seed * IA + IC) % IM
        Ok(self.seed)
```

`rng.next()?` in a loop runs no tag test and no jump for the `Ok`: the two
overflow exits go to the caller's error return in cold code. Traps, error
values, cleanup and source positions are unchanged; only the jumps' targets
differ.

The frontend can retarget only jumps into unsealed blocks. An eligible
return, checked-body exit or match join stays unsealed until `?` consumes
its value or another operation starts lowering real work.

## Last-use moves

After substitution, `src/codegen/last_use.rs` turns the last read of a local
into a move (issue #388). A read of a local counts a new owner, and the
local's own owner is released later, when it is reassigned or the function
returns. When no later operation can read the local, the read takes its value
and leaves an empty slot. A `match` on an owned parameter and a payload binding
read once are the common cases.

An empty slot holds zero, and the release of a value known to be zero emits
nothing (issue #391). Every write of an empty slot in a function uses the same
one-word and two-word zero constants from its entry block, so where all paths
into a join leave a slot empty, the slot's value there is that constant and its
later release emits nothing. A slot moved from on only some paths keeps its
release, which tests for zero before calling the runtime. In user code the
test also skips the call-chain bookkeeping that names the release site, so an
empty slot costs a compare and branch.

A local whose address is taken lives in a stack slot, and lowering reads it
back with a load, so it cannot see the zero there. Before compiling a
function, `src/codegen/empty_slots.rs` finds stack slots whose address is only
loaded from or stored to, and tracks which of their bytes hold zero on every
path; a call does not change them. A zero test or one-word release that reads
such bytes is removed (issue #549). A constructed value whose fields have all
been moved out is the common case.

A backward liveness pass over each function finds these reads. Loops are
solved to a fixed point; `break`, `continue`, early returns and the error path
of `?` are followed. Only managed copyable types qualify: they have no
destructor, so ending the last owner earlier changes no output. Generator
bodies are skipped. A borrowed local moves only at a read after which none of
its loans is live, by the loan liveness of the ownership checker in
`src/ownership.rs` (issue #755). Reading a key after its `get_mut` lookup has
ended moves it into `insert`; a read followed by a use of a reference to the
local still copies. A local with any borrow that records no loan is never
moved. A one-word read that feeds a collection query keeps the borrowed read
from issue #379, which costs less than a move.

When a `match` reads the tag of a local it has just copied, the copy's counting
is removed, so testing an owned scrutinee costs no runtime call. The pass runs
after the ownership checker, so diagnostics are unchanged.

## Constants in loops

In optimized builds Cranelift rematerializes an integer or float constant in each
block that uses it rather than keeping it in a register across a loop: this
saves a register for the loop's lifetime at the cost of one instruction per use.
On x86-64 a constant that is the right operand of a float operation is read from
the constant pool. A left float operand, or a 64-bit integer constant in a
`wrapping_add`, is built with `movabs` (plus `movq` for a float) each time it is
used (issue #370).

Lowering therefore moves a non-NaN constant to the right of float `+` and `*`,
which gives the same bits: only the choice between two NaN operands depends on
order. `2.0 * x` and `x * 2.0` become `x + x`, which rounds, overflows, and
propagates signed zero, infinities and NaN identically. No other float
operation is rewritten; there is no reassociation, fusion, or fast-math mode.

A non-zero constant on the left of `-` or `/`, which cannot move, is emitted as
lane 0 of a `vconst` vector constant (issue #380). Cranelift does not
rematerialize a `vconst`, and x86-64 loads it from the constant pool with one
`movupd`, so `1.5 - x` reads its constant without a general-purpose register.
The operation and its operand bits are unchanged. Zero keeps its `f64const`,
which lowers to a register-clearing `xorpd`, and a constant whose other operand
is also constant is left for Cranelift to fold. In a throughput-bound loop with
four `c - x` terms (`taskset`, `perf stat`, 10⁹ iterations, Ryzen 7 7840HS) the
change lowers cycles from 8.8 to 5.4 billion, matching the same loop with the
constants passed as arguments; in a loop bounded by a dependency chain the
`movabs` was off the chain and the cycles do not change.

An ordered comparison has the same register operand. x86-64 `ucomisd` keeps
one operand in a register and reads the other from memory, and Cranelift swaps
the operands of `<` and `<=`, so the register holds the right operand of `<`
and `<=` and the left operand of `>` and `>=`. A non-zero constant in that
position is a `vconst` lane too (`float_compare` in `src/codegen/numeric.rs`):
`tr + ti <= 4.0` in a loop condition keeps `4.0` in a register for the whole
loop. The lowerer folds a comparison of two constants, which Cranelift leaves
as an `fcmp` and a rotated loop's entry test often is.

`x.fabs()` and `x.copysign(y)` are bit masks rather than runtime calls: `band`
with the magnitude mask, and `bor` of that with `band(y, sign mask)`. Each
mask is lane 0 of a `vconst`, loaded from the constant pool with one `movupd`;
Cranelift's own `fabs` and `fcopysign` build their masks with `movabs` + `movq`.
Since Cranelift 0.137 the x86-64 backend keeps both operands of a scalar float
`band`, `bor` or `bxor` in registers, because a memory operand reads 128 bits,
so an `f64const` mask would also be built with `movabs` (issue #439).
Like Rust's `abs` and `copysign`, they keep a NaN payload. A constant receiver
or sign argument is folded into the masks while lowering.

Float negation `-x` is `bxor` with the pooled sign mask rather than Cranelift's
`fneg`, whose x86-64 lowering builds the mask with `movabs` + `movq` at each
use (issue #385). Both flip only the sign bit, NaN payload included. Lowering
folds a constant operand and `-(-x)`; Cranelift's other `fneg` rewrites, such
as `(-x) * (-y)` to `x * y`, no longer apply. In a throughput-bound loop with
four `s + -(x * a)` terms the change lowers cycles from 7.7 to 4.4 billion and
instructions per iteration from 30 to 22.

Integer constants are left as Cranelift places them. In the
`examples/cpu_codegen_audit` `mix` kernel the per-iteration `movabs` is off the
loop's dependency chain: passing the constant as an argument instead removes
the instruction but not a cycle (7.05 billion cycles either way for 10⁹
iterations). Removing the rematerialization would need a Cranelift change.

## Float rounding

`x.floor()`, `x.ceil()`, `x.trunc()` and `x.round()` are inline SSE2
sequences, equal bit for bit to Rust's `floor`, `ceil`, `trunc` and
`round_ties_even` (issue #386). Generated code targets the
[SSE2 baseline](../01-building/linking.md#reproducible-artifacts), where
Cranelift's `floor`, `ceil`, `trunc` and `nearest` are library calls rather
than SSE4.1 `roundsd`.

For a magnitude `a` below 2⁵² (2²³ for `f32`), `(a + 2⁵²) - 2⁵²` is `a`
rounded to a whole number, ties to even, because numbers in `[2⁵², 2⁵³)` are
spaced 1 apart. `round` uses that directly. `trunc` steps back one when the
rounded magnitude exceeds `a`; `floor` and `ceil` apply the sign of `x` and step
one down or up when the rounded value lies past `x`. The step is a vector
compare (`cmppd`) whose lane mask selects the constant 1, so no branch depends
on the fraction. ORing in the sign bit of `x` gives `-0.0` for a negative `x`
whose result is zero. A larger magnitude or an infinity is already whole and is
returned unchanged, behind the one branch; a NaN passes through the arithmetic,
which quiets it and keeps its sign and payload. A constant receiver is folded
while lowering.

The calls went through `plenty_f64_math` to Rust's `libm`, which rounds with
integer operations and data-dependent branches, and forced live float registers
onto the stack. With `--release`, `taskset` on one core, `perf stat`, Ryzen 7
7840HS, best of five:

| Loop (2×10⁸ iterations) | call (G cycles) | inline (G cycles) |
| --- | ---: | ---: |
| Two `floor` terms, steady step | 4.0–4.9 | 1.8–2.0 |
| One `floor` of a random value | 5.2 | 2.0 |
| One `round` of a random value | 6.8 | 1.8 |
| Dependency chain `y - y.floor()` | 7.3 | 5.0 |
| Dependency chain `y - y.round()` | 10.4 | 3.4 |

`ceil` and `trunc` match `floor`. A chain whose rounding the call's branches
predict exactly, such as `floor` of values always in `[0, 1)`, can be faster as
a call, because the prediction takes the call off the chain. Each use adds
about fifteen Cranelift instructions to compile: a file of 2,000 one-line
functions with four rounding calls each takes 55% (release) to 85% (debug)
more compiler instructions.

## Loop layout

A loop header whose condition ends in a compare branches to the exit on the
complemented compare, so the exit is the branch's first successor (issue #767,
`lower_loop_copy` in `src/codegen/collections.rs`). Cranelift orders blocks by
a depth-first search that visits the first successor first, then emits them in
reverse postorder. With the body as the first successor, every loop body lands
after all code reachable from its exit, at the end of the enclosing loop. A
value used after an inner loop and live across it then sits in a register
through the out-of-line body, while the header keeps it on the stack: regalloc2
reloads it at the start of each pass. With the exit first, the body follows its
header. In `fannkuch-redux` this removes reloads from three hot inner loops.

A condition that is not a compare, such as the join of a short-circuit `and`,
keeps the body as the first successor: inverting it would cost a compare and a
second branch on each pass.

Loops are also rotated into do-while form (issue #726). The header becomes a
guard that tests the condition once and branches to the exit or the body. The
body ends in a latch that tests the condition again and branches back to the
body or to the exit, so a pass ends in one conditional branch instead of a jump
to the header and the header's branch. `continue` goes to the latch. Each copy
of a versioned loop is rotated on its own; the guard keeps the exit-first
branch above.

The condition is lowered twice, so rotation is limited to conditions whose
second copy adds no observable work: reads of scalar, `bool` and view locals,
arithmetic, compares, casts, `not`, short-circuit `and`/`or`, module
constants, a view's length and items, and a scalar list row read through the
loop's cached length and rows, as in `while limits[k] < r:` (`rotatable`;
issue #932). Both copies carry the condition's source
position, so a failing index or overflow reports the same error and location
from either copy, and they evaluate in the same order. A condition with a call,
a list's length, a collection method or a managed value keeps the header test.

A loop's own index facts (the `lo < hi` relation and in-range counters in
`src/codegen/induction.rs`) describe values read in the body. Neither copy of
the condition records them, since the guard's values also reach the exit when
the loop does not run (issue #816). An unrotated loop records none: its body
reads the header's values, which reach the exit too.

A body that never falls through and has no `continue` gets no latch.

In optimized x86-64 code, the final body block can hold the latch test when it
contains one scalar load–multiply–add reduction into a loop-carried sum
(issue #980). Sharing the block lets Cranelift use the load as the multiply's
memory operand. Loops with multiple matching reductions or a `continue`
targeting that loop keep the separate latch. The rotation guard still runs
before the first pass, and the arithmetic and its rounding order are preserved.

For an integer-tested backedge, the Cranelift fork elaborates its successor
arguments before the condition (issue #977). A backedge argument can still
consume the old induction value while the condition consumes its increment;
finishing the old uses first avoids a register copy and split-edge jump.
Operand positions and the instruction skeleton stay unchanged, so this does
not reorder effects or remove arithmetic checks. Floating comparisons and
forward branches retain their existing elaboration order.

Rotation removes one instruction per pass from tight loops: the `reverse`
kernel's swap loop matches C's eight instructions. In loops that make calls,
regalloc2 can place a split's moves on the latch's back edge instead; `fasta`
gains about 0.7% instructions this way.

## Values carried to shared exits

A function's `?` failures, returns and tail calls share their cleanup and
release code: each exit jumps into a chain of shared blocks, passing the
values it carries (`src/codegen/exits.rs`). regalloc2 merges a block
parameter with the arguments passed to it when their live ranges do not
overlap. Parameters that every exit passes to join each exit's values, and
the values those share registers with, into one bundle spanning the
function. regalloc2 splits such a bundle a few times, then cuts it into
minimal pieces whose spill choice ignores loop depth, so a loop's counter or
total ended up stored and reloaded on every pass.

In a function with a loop, counting loops of callees inlined into it, an exit
therefore stores its carried values in a stack slot and jumps to a reload
block, which loads them and enters the shared blocks (issues #771 and #811).
The loads address the slot from a different base than the stores, so
Cranelift's alias analysis cannot replace a lone exit's loads with the stored
values and reform the merge. A loop-free function passes parameters: it has
no hot loop to protect, and a hot return path, such as a constructor called
in a loop, would pay a store and a load. `break` and `continue` pass
parameters too. Staging returns removes 4.4% of `n-body`'s instructions and
1.6% of `fannkuch-redux`'s.

## Loop counter checks

Integer arithmetic keeps its overflow and division checks, and Cranelift does
not remove them, since it does not track value ranges. The lowerer drops two
kinds that a `while` loop's own condition makes impossible (issue #369,
`src/codegen/induction.rs`). Both apply to a counter kept in a CLIF variable
whose condition compares it with another local or a literal, as in
`while i < n` or `while i >= 0`. The comparison may be the left operand of
`and`, as in `while i < LIMIT and x <= 4.0`: the body still runs only after
it held, and the rest of the condition must not write the counter:

- **Step overflow.** The first write to the counter in the body, if it is a
  top-level `i = i + k` or `i = i - k` with a literal `k`, runs at most once
  per pass, with the condition still true. `i < n` puts `i` at least one below
  the type's maximum, so `i + 1` cannot overflow; a literal bound also admits
  larger steps that stay in range, and `i > n` admits `i - 1`. Such a step is
  a plain add. Later writes, steps inside nested loops, and steps such as
  `i <= n` with a variable `n` keep their check. When the bound is also a
  local, its own first step is proven the same way, so in `while lo < hi`
  both `lo += 1` and `hi -= 1` are plain (issue #720).
- **Signed division.** A signed counter that enters the loop holding a
  nonnegative literal, and whose every write in the loop adds a nonnegative
  literal, is never negative, since each add is checked or proven. `//` and
  `%` of such a counter by a nonnegative literal or counter use unsigned
  division, with no floor correction or `MIN // -1` check. The zero-divisor
  check stays.

A `for` loop over a `range(start, stop)` call with step 1 and an `i64` or
`u64` element gets both facts from the range instead of a condition: every
value of the loop variable `i` is below `stop`, so a top-level `i + 1` in the
body is a plain add, and a nonnegative `start` keeps `i` nonnegative. The
lowerer accepts the loop only when its hidden counters start from that
range's computed length, start, and step, and nothing in the body writes them
except the loop's own step before `continue`. Reversed ranges, other steps,
narrower elements, and range values in locals keep every check.

Such a loop also tests `i < stop` instead of the frontend's trip countdown
`remaining > 0` when only the condition and the step read the countdown and
the body reads the variable (`Facts::counted`; issue #933). The two tests
agree on every pass: the variable starts at `start`, the countdown at
`stop - start` or zero, and each pass moves both by one. The countdown's
stores are then not lowered, so a pass ends in `add; cmp; jl`.

For the same recognized direct 64-bit unit-step ranges, when the body
neither reads nor borrows the element, as in `for _ in range(n)`, the
lowerer instead omits the element's stores and updates and keeps only the
countdown (issue #973). The length, start and step must match the validated
range-entry facts; this distinguishes the scoped range slots from a manual
`while` counter that could be read after the loop. Stored ranges, reversed
ranges, narrower elements and other steps retain their existing lowering.
The iterable is still evaluated once, the count is computed and validated
before entry, and `break` and `continue` retain their usual behavior. A range
longer than `i64.MAX` fails before the loop with either lowering.

Counters in memory, borrowed locals and generator frames, are not analyzed.
`for` loops over ranges step with wrapping arithmetic. A range over
an integer type narrower than `i64`, or one with a positive literal step and
a start known nonnegative, cannot have more than `i64.MAX` elements, so its
length needs no overflow check (issue #721).

## Value bounds

Two mechanisms remove arithmetic checks. The checker's
[intervals](../../language/03-types/intervals.md) decide which operations are
infallible in the language: such an operation arrives as `Op::Proved` (or a
division with a `Divisor` proof) and is lowered as the plain instruction. Code
generation does not recompute the interval, so it cannot disagree with the
error contract. A proved operation's nonnegative interval also seeds the
bounds below, when it is within the signed range of the value's width. A
cast between types of one width returns its operand, which is also used
where an `if` has not narrowed it, so such a cast's bound is recorded on a
copy of the value (issue #976).

The operation validator (`src/op/check.rs`) checks a proof as far as the
sequence shows its operands:

- Every `Op::Proved` wraps `Add`, `Sub`, `Mul`, a shift or a checked cast on an
  integer type, and its interval lies inside that type.
- It tracks the interval of a stack value that is an integer literal, the
  result of a `Proved` operation, or a cast, `//`, `%` or `&` of such values,
  within one straight-line sequence. `LoadLocal` and source-site markers keep
  the tracked values; any other operation forgets them.
- When every operand of a `Proved` operation is tracked, the validator
  recomputes the operation with `Interval::operation` (or `Interval::cast`)
  and rejects a claimed interval that the operands do not prove, or that does
  not contain the computed one. A `Divisor` proof is compared with the
  tracked divisor in the same way, and the `MIN // -1` claim also needs a
  tracked dividend.
- An operand it does not track (a local, `get()`, `len()`) is not
  recomputed: that proof has the shape check alone. The validator does not
  know which locals are immutable or what a call returns.

The interval rules themselves are tested against `interval::exact`, the
reference semantics of each operator, for every pair of values of the 8-bit
types; `tests/test_intervals.rs` runs compiled programs against the same
function for all 8-bit pairs and the edge values of the wider types.

Separately, the lowerer records an upper bound for some nonnegative signed
values (`Facts::at_most` in `src/codegen/induction.rs`) and drops the overflow
check of signed arithmetic that the bounds keep in range, in trapping and
`Result`-returning functions alike. A bound describes a value's bits read as
a signed integer, so an unsigned value has one only within the signed range
of its width; there it serves
[division by a constant](#division-by-a-constant). These bounds see what the
interval rules do not, such as loop counters and locals written in a loop.
They remove instructions only: the operation's error stays in the function's
contract.

- A view of numeric items holds at most `i64.MAX / item size` of them, so
  `len(xs)` of a `&[f64]` is at most `i64.MAX / 8`.
- A nonnegative loop counter below a bounded stop is at most the stop's bound
  minus one. A read of a local the loop never writes has its entry value's
  bound.
- `a + b` and `a * b` whose bounds' sum or product fits the type are a plain
  add or multiply, and the result gets that bound. Unsigned division of a
  bounded value by a positive constant divides the bound.
- `a - b` of two nonnegative values and a nonnegative value plus a negative
  constant cannot overflow.
- A signed `%` by a positive divisor is nonnegative; by a positive constant
  `M` it is at most `M - 1`, so `x % 1000 * 3877 + 29573` has no check.
  An unsigned `%` by a constant `M` is at most `M - 1` likewise
  (issue #961), so `(x % 100000u32) // 7u32` has a one-word reciprocal; an
  `M` above `2**(N - 1)` for an `N`-bit type records nothing.
- A local the loop writes keeps a bound when every write in the loop's
  condition and body, nested blocks included, stores a `%` by a positive
  constant and the entry value is nonnegative and bounded: a read is at most
  the larger of the entry bound and the largest divisor minus one
  (`remainder_locals`; issue #940). Each read sees either the entry value or
  the latest store, and every store is such a remainder whichever path ran.
  A local that is borrowed, moved, dropped or iterated in the loop, or has
  its address taken, keeps its checks, as does one with any other write.
- The integer `get` returns from a
  [`Bounded[T, lo, hi]`](../../language/03-types/bounded.md) with `lo >= 0`
  and `hi` within the signed range of `T`'s width is nonnegative and at most `hi` (issue #937). The frontend
  constructs a `Bounded` only from an in-range literal, after `try_from`'s
  test, or from a range `from` proved, and its field cannot be assigned. The
  bound is recorded on a copy of the value, since after `try_from(x)` the
  field is `x` itself, which the failed test's path also uses. An interval
  with `lo < 0` records nothing: the facts describe nonnegative values.

In `spectral-norm`, `(i + j) * (i + j + 1) // 2 + i + 1` with `i` and `j`
below the length of a `&[f64]` keeps one check, for the product: the sums and
the final additions are bounded by `i64.MAX / 4`. Counters below the length
of a `&[u8]` or a list get no bound from it, so their sums keep the check.

### Division by a constant

Cranelift replaces a division by a constant with a multiplication by a
reciprocal chosen from the divisor alone. For an unsigned 64-bit dividend
some divisors, `1000` and `7` among them, need a 65-bit reciprocal, which
costs `mulq; mov; sub; shr; add; shr`. In an optimized build the lowerer
chooses the reciprocal itself for an unsigned 32- or 64-bit `//` or `%` by a
constant that is not a power of two (`src/codegen/bounded_division.rs`;
issue #953). The dividend is of an unsigned type, or a signed value proved
nonnegative, and its bound is the one recorded above or its type's maximum:

- With `N` the width, the multiplier is `m = ceil(2**(N + s) / d)` for the
  smallest shift `s` such that `m` fits in `N` bits and
  `bound * (m * d - 2**(N + s)) < 2**(N + s)`. Then
  `(x * m) >> (N + s)` is `x // d` for every `0 <= x <= bound`; the module
  comment has the proof, and its tests check every 8-bit divisor, bound and
  dividend.
- A dividend below `2**(N - 1)`, which every nonnegative signed value is,
  always has such a multiplier: `mulq; shr`. A smaller bound often needs no
  shift.
- When the whole product fits in 64 bits, an ordinary multiply and one shift
  replace the high product (issue #960). The multiplier is
  `m = ceil(2**k / d)` for the smallest `k` such that
  `bound * (m * d - 2**k) < 2**k`; it is used when `bound * m < 2**64`, and
  then `(x * m) >> k` is `x // d`. That is `imul; shr` in any registers,
  where `mulq` needs `%rax` and `%rdx` and takes a cycle longer for the high
  half. fasta's `(seed * 3877 + 29573) % 139968` with `seed` below `139968`
  divides by `imul $0x1df75681; shr $46`. A 32-bit dividend is zero-extended
  and multiplied in 64 bits, which covers every 32-bit case. A 64-bit
  dividend needs a bound near `2**64 / m`: a nonnegative `i64` with no
  smaller bound keeps the high product.
- Without a proved one-word multiplier (`x // 1000` of an unbounded `u64`)
  the division instruction stays, and Cranelift expands it as before. 8- and
  16-bit divisions, signed divisions of a value that may be negative, and
  `--fast-compile` builds are unchanged.

The remainder is `x - q * d`, or `q * (-d) + x` when `x` is not itself a sum
with a constant. x86-64's subtract overwrites its first operand, so after a
high product, whose `mulq` also reads the dividend from `%rax`, the register
allocator copies the dividend before it and the result after it (issue #954);
the add has no such copies. For a dividend such as
`seed * 3877 + 29573`, Cranelift would fold the constant into the add as a
three-component `lea`, one cycle slower than `sub` on the generator's
dependency chain, while the two copies are eliminated at register renaming.
The lowerer therefore subtracts there. See
`experiments/kernels/field-rng/README.md` for the measurements.

A unit step that follows a successful index check of the same value, as in
`while limits[k] < r: k += 1`, is below the row count and needs no check.
In an unrotated loop the check runs in the header, and the body continues
its dominance chain. A loop whose condition indexes a view or a cached list
with an `i64` local at its top level also treats that local as its counter
(`analyze_indexed`): the first unit step of each pass has no check, and an
index that only grows from a nonnegative start needs no negative-index
normalization.
The index check of a `bytes` value counts as well, and the chain continues
through the in-range arm of a cached `Bytes.get` or `Bytes.set` guard, whose
other arm is a cold method call: in `block.set(i, ALU[position])` followed by
`position += 1`, the step is a plain add.

## Floor division by a positive divisor

Signed `//` and `%` round toward negative infinity, which the truncating
`sdiv` and `srem` do not. The general lowering compares signs and selects.
A divisor known to be positive, by its literal, constant or `Positive[T]`
type, needs less (`floored` and `floored_remainder` in
`src/codegen/checked.rs`):

- A power of two is an arithmetic shift for `//` and a mask for `%`.
- Otherwise the truncated quotient is one too high exactly when the remainder
  is negative, so the quotient adds the remainder's sign word (`r >> 63` for
  `i64`), and the remainder adds `divisor & (r >> 63)`.

## Reference parameters

A reference is two words, an address and a tag shift, taken apart by `isplit`
at each access. Cranelift numbers no multi-result instruction, so two accesses
through one reference had two address values, and its store-to-load
forwarding, which compares addresses by value, did not apply: after
`self.seed = x`, `self.seed` read memory again (issue #937). A reference
parameter is now split once, in the entry block, and every access uses those
words (`split_reference` in `src/codegen/references.rs`). Inside a loop a
local's read is a new value until the loop's header is sealed, so a reference
local that the loop never writes and that held a parameter on entry is
recorded on entry (`Bounds::parameter_locals`) and its reads use the
parameter's words, in inlined callees as well. A reference built in view from
an address uses that address. References that are neither, such as a local
assigned in a branch, are split at each access as before.

## Short circuits in conditions

`a or b` lowers to a `match` on `a` whose arms push `True` or evaluate `b`; the
arms meet in a join block that takes the `bool` as a parameter. Cranelift does
not thread branches through block parameters, so an `if`, `while`, `match`, or
enclosing `and`/`or` that consumes the result would test the join parameter
again, even on edges where an arm passed a constant.

Before Cranelift runs, `src/codegen/threading.rs` retargets each edge into a
block that only passes its parameters on or branches on them, when no other
block uses its values and it has no instruction that traps, touches memory, or
calls. An edge whose arguments decide the block's `brif` goes straight to the
chosen target; a `jump` whose argument is the unknown condition, or its `not`, becomes that
`brif`, with the targets swapped for `not` (issue #377). Only branches move, so
operands still run in order, only when needed, with their traps and `?`
propagation. A short-circuit result stored in a variable and read after the
condition keeps its join block.

## Extending loads

A byte read lowers to `load.i8`, and widening it with `i64(*byte)` to
`uextend`. Cranelift's x64 backend zero-extends the narrow load and then
extends its result again; it emits one `movzbq` only when the IR names the
extending load. `src/codegen/extending_loads.rs` rewrites a `uextend` or
`sextend` of an `i8`, `i16` or `i32` load into `uload8`, `sload16` and the
like when the load cannot trap, the extension is its only use, and nothing
between them in the block stores, calls or has other side effects (issue
#760). The unused narrow load is not lowered.

## `bytes` values

Every `bytes` value is the address of a literal in read-only data: the byte
count at offset 16 and the bytes from offset 32. `len`, indexing and
iteration read them inline with `readonly` loads, so repeated reads of one
value share a load and no runtime call is made. A failing index reports the
same trap, position and message as before.

- `len` of a literal, or of a constant whose value is a literal, is an
  integer constant in the operation stream. In codegen, the length of a
  value known to be a particular literal (`Facts::byte_literals`) is a
  constant, so `ALU[position]` compares `position` with an immediate.
- `for byte in value` reads the length once before the loop and compares its
  index with that local. The index is then an ordinary counter: its step has
  no overflow check and the loop is rotated.
- Reading a `bytes` value does not end a loop's cached list or `Bytes`
  header, since the data is not a list.

Kernels and counts are in `experiments/kernels/bytes-literals/`.

## Measuring compilation

A local run of [compiler-benchmark](https://github.com/nordlow/compiler-benchmark)
used 40,000 functions, three requested runs, and disabled caches. The machine
and run date were not recorded, so these numbers are not independently
reproducible:

| Compiler | Build + run (µs/function) |
| --- | ---: |
| Clang 22.1.8 | 172 |
| Plenty 0.2.4 | 233 |
| Zig 0.16.0 | 269 |
| GCC 16.2.1 | 367 |
| Go 1.26.10 | 440 |

Plenty's build took approximately 9.3 seconds, with 176 MB peak RSS. Generated-code
optimization was off; only the non-generic Plenty workload was implemented.
All four adapter tests passed, including native-result verification.

`examples/compile_bench.rs` generates units containing a protocol, class, enum,
and three functions. It reports median checking time, optionally full AOT/linking,
and a fourfold-input scaling ratio. Functions and methods independently declare
precise arithmetic errors, use explicit successful `Ok` returns and propagate
fallible callees without wrapping each operator. The current template generates
40,003/160,003 lines for 1000/4000 units; see its
[functional validation and controlled comparison](../../../completed-work/checked-default-validation.md).
Historical measurements retain their original source shapes.
`tests/test_compile_scaling.rs` guards against
superlinear checking of classes, functions, protocols, enum variants, and
`match` cases.

For time and allocations per compiler phase in one run, build with the
`profile` feature; see [Profiling the compiler](../../../development/profiling.md).

For the 2026-10-10 release measurement on an AMD Ryzen 7 7840HS, x86_64 Linux,
16 hardware threads: 4,000 units / 156,003 lines checked in 1.61 s and 16,000
units / 624,003 lines in 6.69 s. Parallel emission and omitting release-build
verification reduced full AOT of 1,000
units / 39,003 lines from 3.25 s to 0.87 s, and object emission of 5,000
units / 195,003 lines from 16.9 s to 4.35 s (2.6 s checking). With one core the
latter took 13.2 s, isolating verifier removal. These are workload
measurements, not general latency guarantees.

The 2026-10-12 release measurement used the same machine restricted to its
eight physical cores, and 5,000 units / 195,003 lines. Checking function bodies
on all cores reduced the independent check from 0.48 s to 0.09 s and `--check`
from 1.81 s to 1.44 s (five runs each). Object emission then spends, in seconds:

| Phase | Threads | Time |
|---|---|---|
| Parsing and name resolution | 1 | 0.31 |
| Type resolution, class expansion, generic preparation, signatures | 1 | 0.35 |
| Lowering bodies to operations | 1 | 0.41 |
| Layout, operation validation, rest of the frontend | 1 | 0.13 |
| Independent check | 8 | 0.09 |
| Tail-call preparation; declaring functions, strings, adapters | 1 | 0.19 |
| Building IR and compiling it | 8 | 2.1 |
| Serializing and writing the object | 1 | 0.22 |

On one core, building IR takes 0.95 s and compiling it 13.1 s. On eight, the
compile step holds every core: the main thread spends 0.05 s defining compiled
functions and otherwise builds IR or compiles.

With all 16 hardware threads the same emission took 9.9 s, against 4.2 s on
the eight cores. The instruction count was the same; above about ten busy
threads this machine ran at 1.1 GHz instead of 3.9 GHz. Measure on a fixed set
of cores, for example `taskset -c 0,2,4,6,8,10,12,14`. The 2026-10-20
measurement below did not reproduce the slowdown.

The 2026-10-15 release measurement used the same eight cores while other
builds loaded the machine, with paired runs of the compiler before and after
building IR on worker threads. Object emission of 5,000 units took 6.0 to 6.5 s
before and 5.7 to 5.9 s after (three runs each); 20,000 units took 25.8 to
26.7 s and 23.2 to 24.4 s (two each). CPU time and peak memory were unchanged.
The per-function trap-site tables added 0.4 MB of read-only data to the
5,000-unit object (66.6 MB) and 0.2% to a linked 1,000-unit program's code
and data. The remaining serial work is the frontend, about 1.9 s of the
5,000-unit emission.

The 2026-10-16 release measurement used the same eight cores, again beside
other builds, with paired runs before and after resolving names, validating
frames, preparing tail calls, and finding thread and executor adapters on all
cores. For 5,000 units these phases took 48, 19, 35, and 20 ms instead of 99,
85, 47, and 35 ms. `--check` took 1.77 to 2.02 s before and 1.62 to 1.84 s
after, and object emission 6.1 to 7.9 s before and 6.0 to 6.3 s after (five
runs each).
Peak memory was unchanged. On 1,000 units the difference was within noise.

The 2026-10-20 release measurement compared glibc malloc with mimalloc in
paired, alternating runs of `--emit-object` (no linking), with a load average
of 4 to 7 from other builds. Medians of three runs for 5,000 units, wall time
with user and system CPU time in seconds:

| Cache | Cores | glibc | mimalloc |
|---|---|---|---|
| Off | 8 physical | 2.26 (7.7 + 0.41) | 1.98 (7.2 + 0.37) |
| Off | 16 hardware threads | 2.07 (10.7 + 0.61) | 1.74 (9.9 + 0.45) |
| Warm | 8 physical | 2.11 (3.7 + 1.55) | 1.42 (2.4 + 0.49) |
| Warm | 16 hardware threads | 2.13 (4.8 + 3.16) | 1.39 (2.9 + 0.57) |

With mimalloc, voluntary context switches fell from 556,000 to 1,200 for the
warm 16-thread build, and peak memory was 375 MB against 388 to 414 MB. For
1,000 units the warm build took 0.26 s instead of 0.37 s on 16 threads, and
peak memory rose from 92 to 110 MB. Sixteen threads were as fast as eight or
faster, so the worker count stays one per available processor. In this run the
clock stayed near 4 GHz on 16 threads; sixteen threads executed the same
instructions as eight in 31% more cycles, from sharing cores.
Parsing, type resolution, class expansion, generic preparation, signatures,
and lowering remain on one thread, about 0.75 s of the 5,000-unit frontend,
as do declaring functions (0.1 s) and writing the object.

The 2026-10-17 release measurement used eight logical processors on four
cores (`taskset -c 0-7`), beside other builds, before and after resolving each
declaration once: class templates are copied without method bodies, concrete
types are defined without copying their declarations, and signatures are
registered from the types generic preparation resolved. Checking 5,000 units
spent, in milliseconds (medians of nine runs each):

| Phase | Threads | Before | After |
|---|---|---|---|
| Parsing | 1 | 279 | 279 |
| Name resolution | 1 and all | 53 | 53 |
| Type resolution | 1 | 107 | 86 |
| Public API check and class expansion | 1 | 63 | 64 |
| Generic preparation | 1 | 140 | 149 |
| Signature registration | 1 | 85 | 28 |
| Lowering bodies to operations | 1 | 465 | 462 |
| Frame validation | all | 24 | 25 |
| Independent check | all | 128 | 134 |
| Freeing the program | 1 | 121 | 124 |

`--check` took 1.51 s before and 1.46 s after (eight runs each); 1,000 units
took 0.30 s and 0.28 s (ten runs each), and a program whose imports load 21
standard modules 119 ms and 112 ms (twenty runs each). Peak memory fell from
406 MB to 404 MB at 5,000 units. Object emission of 5,000 units took 5.25 s
and 5.21 s (medians of six runs each), within noise.

Running the declaration phases, from type resolution to signature
registration, on several threads could save about 0.1 s of their 0.33 s at
most. Type resolution creates nominal identities and generic instances in
program order, and registration fills the signature table; only resolving
signatures and expanding classes read the tables without changing them, and
they would need thread-safe type tables. The parallel designs measured for
parsing and lowering are in [Frontend and checking](frontend.md). Freeing the
program after the independent check costs 0.12 s, which a process about to
exit could leave to the operating system.

Report build mode, machine, input size, repetitions, and included phases with
new results. Measure checking, IR construction, native emission, runtime
extraction, and linking separately when assessing compiler changes.
