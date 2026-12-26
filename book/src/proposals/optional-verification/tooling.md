# Verifier design and experiments

Part of [Optional verification of Plenty programs](../optional-verification.md).
All commands, output and syntax are hypothetical.

## Keep ordinary compilation predictable

The [value-dependent types proposal](../value-dependent-types.md) identifies
cost and predictability problems with solver calls during ordinary type
checking. Try a separate command on one function. Use the same source,
compiler checks and generated code whether or not verification runs.

The first experiment has one job. For every integer operation governed by
`unchecked:` in that function, could its arithmetic trap be reached?
An unsupported operation stays visible as **unknown**. A run that proves
nothing must say so. If CI requests proof of all selected operations,
both unknown and disproved results fail that request.

Compare the [two subtractions in `copy_within`](../optional-verification.md#start-with-a-question-the-code-already-asks)
with the addition in [`Bytes.ascii_run`](../../design/stdlib/bytes.md#scanning).
Without a model of the native scanner, a useful diagnostic might read

```text
Bytes.ascii_run    could not prove that this addition fits i64
    start + __bytes_run(&self[start:stop], 0u8)
    The range check establishes 0 <= start <= stop.
    A bound on the result of __bytes_run is missing.
    A result at most stop - start would suffice.
```

The maintainer can inspect the scanner's contract. The tool must never
silently assume a bound from the comment beside the call. If the project
accepts a trusted native contract, list it with every proof that uses it.

### If function contracts prove worthwhile

[Prusti](https://pm.inf.ethz.ch/publications/AstrauskasMuellerPoliSummers19b.pdf)
uses the Rust compiler's ownership information to automate reasoning about
memory. Try the same principle in Plenty. In the transfer example, derive
the separation of the two balances from the exclusive borrows. Asking the
programmer to restate it would duplicate the borrow checker's work.

```text
def difference(a: u64, b: u64) -> u64:
    requires a >= b
    unchecked:
        a - b
```

Both operands span the whole `u64` range. Their relationship makes the
subtraction safe. In an ordinary build, `difference(2, 3)` traps. In a
verified caller, the call fails verification because `2 >= 3` is false.
A public wrapper could check the inputs and return a typed error instead.

A focused run should list the implementations checked and the contracts
taken on trust. Verifying one caller against a declaration does not certify
the callee. Distinguish a proof relying only on protocol guarantees from
checks of selected instantiations. Checking one writer cannot establish a
claim about every `W: Writer`.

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

Start with a fixed sample of `unchecked:` suites from `std.bytes`, `std.io`,
collections, codecs and numeric routines. Record the operations in scope
before running the tool. Keep unsupported cases in the denominator.

| Question | Experiment |
| --- | --- |
| What works without edits? | Count operations proved by existing interval facts, then by following guards and small helpers. Record unresolved cases, elapsed time, peak memory and any cost to ordinary builds. |
| Is a hint worth a language change? | For loops like `write_all`, compare automatic inference with one explicit invariant. Count additional proofs and lines the maintainer must read. |
| Can a programmer act on a failure? | Remove a necessary guard. Ask a maintainer unfamiliar with the verifier to explain the diagnostic and repair the code. Repeat with a missing native contract. |
| Will the proof survive maintenance? | Rename locals, extract a predicate and edit an unrelated function. Record changed verdicts, timeouts and time spent repairing proofs. |

For inference, try simple bounds suggested by the loop guard. Check each
candidate on entry and every path back to the guard. If a candidate fails,
show the step that lost the bound. [ExplainHoudini](https://www.microsoft.com/en-us/research/publication/explainhoudini-making-houdini-inference-transparent/)
explores explaining why an inference tool discarded a proposed annotation.

The maintenance test matters. In [interviews with 14 experienced Dafny users](https://doi.org/10.1145/3763181),
some reported substantial work stabilizing proofs after small changes.
Participants also described using specifications to assess the impact of
optimizations. Measure both costs and benefits on Plenty code, including
proofs initially written by an agent.

**Stop at the simplest useful version.** If the tool can check existing
guards reliably, consider it on its own merits. If a common case
needs solver tuning, extra assertions after a rename or a rewrite of clear
code, narrow the supported cases or improve the analysis before asking
programmers for more notation.

### Later experiments

- **Test the promise itself.** [IronSpec](https://www.usenix.org/conference/osdi24/presentation/goldweber)
  found ten specification bugs across six verified systems. Can a transfer
  of one cent between two accounts holding one cent each return an error?
  Ask this of the contract alone. The initial transfer contract permits
  rejection. Either strengthening should rule it out. A correct
  implementation can mask a weak promise in ordinary tests.
- **Test richer models separately.** Try sequences for short writes,
  multisets for sorting and allocation effects for cleanup. Check whether
  each catches a real mistake that the simpler tool misses.
- **Revisit proof assistants only for recurring needs.** If important
  cases require induction or reusable lemmas, evaluate exporting goals to
  Lean or checking solver certificates. Keep the translation from Plenty
  in the trust assessment.
