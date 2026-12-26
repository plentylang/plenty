# Verifier design and experiments

Part of [Optional verification of Plenty programs](../optional-verification.md).
All commands, output and syntax are hypothetical.

## Keep ordinary compilation predictable

Plenty's [interval analysis](../../design/language/03-types/intervals.md)
can prove that `(n % 10) * 10` lies in `0..90` for an `i64` input. It can
therefore construct a `Bounded[i64, 0, 100]` from the expression. Now consider
a subtraction.

```text
def difference(a: u64, b: u64) -> u64:
    requires a >= b
    proven:
        a - b
```

Each operand can span the whole `u64` interval. The relation between them
establishes that the subtraction fits.

The [value-dependent types proposal](../value-dependent-types.md) argues
against making solver-based refinement typing part of ordinary compilation.
Cost, predictability and diagnostics matter even for a programmer who never
writes a specification. Give verification its own command and allow projects
to require it in CI.

```text
plenty verify --function transfer
plenty verify --module std.io
plenty verify --all
```

A focused run should list the implementations checked and the contracts
taken on trust. Verifying one caller against a declaration does not certify
the callee. A project run should follow those dependencies and report any
remaining assumptions. For generic functions, distinguish a proof using
only protocol guarantees from checks of selected concrete instantiations.
Checking one writer cannot establish a claim about every `W: Writer`.

| Arithmetic suite | Behavior |
| --- | --- |
| [`checked:`](../../design/language/03-types/numbers.md#checked-blocks) | Return a recoverable error on failure |
| [`unchecked:`](../../design/language/03-types/numbers.md#unchecked-blocks) | Trap on failure |
| Proposed `proven:` | Require a proof during verification and retain runtime traps in ordinary builds |

For the first experiment, compile `proven:` exactly like `unchecked:`.
Keep its lexical scope, ordinary result type and traps. Indexing, casts,
nested `checked:` blocks and calls retain their own rules. A proof about
arithmetic in `write_all` gives no guarantee that a writer cannot trap.

Treat `requires` as a logical premise. In an ordinary build, calling
`difference(2, 3)` reaches a subtraction that traps. In a verified caller
the call itself fails verification because `2 >= 3` is false. A public
wrapper can check `a >= b` and return a typed error before calling
`difference`. This lets unverified clients use a total operation.

A failed or skipped verification must never authorize an optimization.
If a future build removes checks based on proofs, it must establish all
preconditions at each call, including unverified and foreign entry points.
Where a precondition cannot be established statically or enforced at
runtime, retain the checks or reject the optimization.
Any reused proof must match the code, contracts, dependencies and target
semantics it relied on.

## From Plenty code to a proof obligation

Share the compiler's resolved, typed representation through ownership
checking. One path goes to Cranelift. The other generates propositions
describing the actual operations, branch conditions, mutations and exits.

1. Start with parameter types, borrow facts and explicit preconditions.
2. Follow each branch, recording facts and new values after assignments.
   Model the actual failure behavior of operations, including intermediate
   overflow, early returns, cleanup and traps.
3. At a call, prove the callee's preconditions and apply its guarantees.
   Treat any effects outside the supported model as unresolved.
4. At a loop, prove the invariant on entry. Forget prior facts about
   locations the loop can change. Assume the invariant at an arbitrary
   iteration and split on the guard. Every path back to the head, including
   `continue`, must restore the invariant. Check a decreasing measure
   separately for termination.
5. For a pure loop guard, normal exit gives the invariant and the negated
   guard. Model any effects of evaluating the guard before using exit facts.
   A `break` carries the facts at that statement. For example, breaking
   early from the loop in `write_all` could reach `Ok(())` with `at < stop`.
6. Check every applicable postcondition on each return path, including
   propagated errors. Check absence of traps separately.

Start with linear integer arithmetic. A decision procedure or an SMT solver
such as Z3 or cvc5 could check whether the path facts and the negation of
each goal can hold together. For the transfer, one query asks whether

```text
0 <= amount <= a <= u64.MAX
0 <= b <= u64.MAX - amount
a_after == a - amount
b_after == b + amount
a_after + b_after != a + b
```

has any solution. Generate the two `_after` equations from the assignments
in the implementation. Taking them from the postconditions would assume
part of the very contract under test. Mathematical integers with explicit
range checks work here. Wrapping operations, bit shifts and floored division
need faithful models of their own.

| Outcome | What the tool can say |
| --- | --- |
| Proved | The goal follows from the listed facts and assumptions |
| Disproved | A concrete counterexample violates the claim |
| Unknown | Evidence is insufficient, an operation is unsupported or the solver reached a limit |

A failed invariant check can produce a state allowed by a weak invariant
that no execution reaches. Show that state as a hint for strengthening the
invariant. Reserve program counterexamples for realizable executions, ideally
with a replayable input.

A prototype trusts the compiler front end, translation to logic, solver
and any assumed library or foreign contracts. Its result concerns the
modeled Plenty program. Extending that guarantee to a native executable
would require evidence about lowering, Cranelift, the runtime and the
environment. Keep those assumptions visible in the report.

## A workflow for AI-assisted proofs

A programmer could supply this contract and ask an agent to implement the
function and establish the postcondition without changing the specification.

```text
def reverse(items: &mut [i64]) -> ():
    ensures:
        for all i in range(len(items)):
            items[i] == old(items)[len(items) - 1 - i]
    ...
```

The agent runs the verifier, adds loop invariants or intermediate lemmas,
and repairs the implementation when a counterexample exposes a bug.
A companion file such as `reverse.proof.plenty` could hold long derivations.
Keep the public promise beside the function so a reviewer can read it
without following every proof step.

Consider the [slice reversal example](../../design/language/04-expressions/slices.md#slice-views).
It uses inclusive endpoints, initially `lo = 0` and `hi = len(items) - 1`.
While `lo < hi`, it swaps the endpoints and moves both inward. If an
agent suggests `lo <= hi` as an invariant, `plenty verify --json` could
report a concrete failure.

```text
{
  "function": "reverse",
  "claim": "loop_invariant_preservation",
  "status": "disproved",
  "goal": "lo <= hi",
  "input": {"items": [7, 9]},
  "before": {"lo": 0, "hi": 1},
  "after": {"lo": 1, "hi": 0}
}
```

The swap produced the correct answer. The invariant was too strong.
Even an empty view starts with `hi == -1`. For `n = len(items)`, try

```text
invariant 0 <= lo <= hi + 1 <= n
invariant lo + hi == n - 1
decreases hi + 1 - lo
```

These establish safe endpoints under the guard and allow them to cross
by one. To prove the contents, track two more facts for each valid index.
Outside the inclusive interval, the element already equals its mirror
in the entry sequence. Inside, it retains its entry value. The sum of the
endpoints makes each swap a swap of mirrors. At exit the interval is empty
or contains only the middle element, which is its own mirror.

**Review the proposition as carefully as the proof.** A passing proof
can conceal an impossible precondition, an unreachable success case or a
new assumption. Show changes to public contracts, trusted calls and proof
dependencies separately. Flag inconsistent assumptions and vacuous claims
where detectable. Keep the [always-rejecting transfer](../optional-verification.md#a-transfer-that-conserves-money)
as a test of specification quality. An agent's explanation alone provides
no evidence that the program satisfies a claim.

## Related approaches

| Approach | What Plenty could learn |
| --- | --- |
| [Rattle and AnTT](https://rattlelang.ai/) | Connect implementation contracts to checked proofs, identify trusted components and distinguish source verification from verified compilation |
| [Lean](https://lean-lang.org/doc/reference/latest/Tactic-Proofs/) | Let sophisticated tactics or agents construct proof terms that a smaller kernel checks independently |
| [TLA+ and its tools](https://lamport.azurewebsites.net/pubs/toolbox.pdf) | Explore protocol histories with TLC on finite instances or use TLAPS for deductive proofs |

For actors, a question such as “Can shutdown lose an accepted job?” depends
on histories of admission, completion, cancellation and failure. The
[transition model checking proposal](../transition-model-checking.md)
explores finite event orderings using application code. A function proof
could establish that one transition preserves an invariant for every legal
input. The model still needs to account for every relevant event and the
driver must honor its assumptions. Eventual completion also depends on
scheduling and environmental progress.

## Experiments and decision points

1. **Check arithmetic justifications.** Sample `unchecked:` suites in
   `std.bytes`, `std.io`, collections, codecs and numeric routines. Record
   the sample size, how many obligations existing facts settle, how many
   need annotations and which remain unresolved. Remove guards deliberately
   and check that the verifier catches the regressions. Measure verification
   time, peak memory and any cost to ordinary compilation.
2. **Verify function contracts.** Try the transfer and `clamp`. Test every
   return path, including `?`, and mutations before failure. Check that the
   strengthened transfer contract rejects an implementation that always
   fails. Measure how much callers can establish using contracts alone.
3. **Add mathematical models.** Try sequences for short writes, multisets
   for sorting and allocation effects for allocation-free routines. Require
   the verifier to catch duplicate bytes, lost elements and allocations in
   error cleanup. Report which assumptions each result depends on.
4. **Investigate independent proof checking.** For goals needing induction
   or reusable lemmas, evaluate exporting obligations to Lean or checking
   solver certificates. Account for the trusted translation from Plenty
   before deciding whether a dedicated proof language is justified.

The first experiment can stand alone. Its value depends on how often it
catches a broken justification, how clearly it explains the failure and
how much work it takes to maintain the annotations.
