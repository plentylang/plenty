# Optional verification of Plenty programs

**Status: Not implemented.** An unscheduled [tooling investigation](../backlog.md#tooling-investigations)
under B17. The [integer interval rules](../design/language/03-types/intervals.md)
and [arithmetic blocks](../design/language/03-types/numbers.md#unchecked-blocks)
define current behavior. All proof syntax, commands and diagnostics here are
illustrative. No solver or proof language has been chosen.

## What is left to prove?

A reviewer of a money transfer wants to know whether a rejected transfer
leaves both accounts untouched. A reviewer of a sorting routine wants to
know whether every input element survives, including duplicates. Plenty
can already answer many questions about both implementations. Only the
author knows which of these promises the program should make.

| Plenty can establish today | What an author might ask it to prove |
| --- | --- |
| [Ownership and borrowing](../design/language/05-ownership/index.md) prevent conflicting loans | Two accounts change by equal and opposite amounts |
| [Integer intervals](../design/language/03-types/intervals.md) establish that many operations fit | A running offset plus the reported progress fits, because the progress is bounded by the remaining length |
| [Bounded integers](../design/language/03-types/bounded.md) constrain individual values | The sum of the reservations never exceeds the budget |
| [Value parameters](../design/language/07-generics/values.md) can tie two fixed array lengths together | One array is a permutation of the other |
| A function handles or declares escaping arithmetic errors | Every error path restores the input state |

Let programmers state these properties alongside ordinary Plenty code.
An optional verifier would use the compiler's facts to establish them for
all inputs satisfying the stated conditions. A report should distinguish
three questions about a function.

| Claim | What the verifier must establish |
| --- | --- |
| Partial correctness | Whenever the function returns, its result and observable state satisfy the contract, including on error |
| Absence of traps | No reachable operation in the stated scope can trap under the listed assumptions |
| Termination | Every execution finishes under the stated assumptions about callees and the environment |

A proof about one arithmetic suite can answer a smaller question than any
of these whole-function claims.

## A transfer that conserves money

Consider two balances in cents. A successful transfer should debit one and
credit the other by exactly the requested amount. Failure should leave both
balances alone. Here is a first attempt at the contract.

```text
class Account:
    balance: u64

enum TransferError:
    InsufficientFunds
    CapacityExceeded

def transfer(source: &mut Account, destination: &mut Account,
             amount: u64) -> Result[(), TransferError]:
    ensures Ok(_):
        source.balance == old(source.balance) - amount
        destination.balance == old(destination.balance) + amount

    ensures Err(_):
        source.balance == old(source.balance)
        destination.balance == old(destination.balance)

    ensures:
        source.balance + destination.balance ==
            old(source.balance) + old(destination.balance)

    if amount > source.balance:
        return Err(TransferError.InsufficientFunds)

    proven:
        if amount > u64.MAX - destination.balance:
            return Err(TransferError.CapacityExceeded)
        source.balance -= amount
        destination.balance += amount

    Ok(())
```

The two exclusive borrows already rule out passing the same account twice.
The verifier can reason about the two balances separately. On the path to
the assignments it knows both that the source has enough money and that
the destination has enough space.

In a specification, `old(e)` denotes the value of `e` on entry. Specification
arithmetic uses mathematical integers so even the sum of two maximum
balances is meaningful. The implementation uses machine integers. Every
intermediate subtraction and addition in `proven:` must fit its type.

Change the credit to `destination.balance += 1`. A useful diagnostic would
show a concrete execution violating the postcondition.

```text
error: postcondition does not hold
    destination.balance == old(destination.balance) + amount

    entry     source.balance = 100, destination.balance = 20, amount = 5
    expected  destination.balance = 25
    actual    destination.balance = 21
```

Now replace the entire body with `Err(TransferError.InsufficientFunds)`.
**Every postcondition passes.** A function that refuses every transfer
conserves money. Add the missing promise to the contract.

```text
    ensures:
        result.is_ok() ==
            (amount <= old(source.balance) and
             amount <= u64.MAX - old(destination.balance))
```

For calls that return, this specifies which inputs succeed, including zero
and exact fits. To require the implementation's choice of error,
add these clauses alongside the existing failure guarantees.

```text
    ensures Err(TransferError.InsufficientFunds):
        amount > old(source.balance)
    ensures Err(TransferError.CapacityExceeded):
        amount <= old(source.balance)
        amount > u64.MAX - old(destination.balance)
```

All matching clauses apply. If both checks fail, only `InsufficientFunds`
satisfies the contract. The state guarantees matter even with typed errors.
Moving the debit above the capacity check would leave the source short on
failure. [Propagating an error](../design/language/03-types/numbers.md#checked-blocks)
does not roll back earlier assignments.

## Turning an English proof into a checked invariant

In `stdlib/std/io.plenty`, [`write_all`](../design/stdlib/io.md#helpers)
contains this comment above an `unchecked:` suite.

> Progress is checked before advancing, so 0 <= at <= len(source).

The helper retries short writes. It advances by the number of bytes accepted
and reports partial progress on failure. Here is the loop with that comment
expressed as a proof obligation.

```text
pub def write_all[W: Writer](writer: &mut W, source: &[u8]) -> Result[(), Partial]:
    proven:
        stop = len(source)
        mut at = 0
        while at < stop:
            invariant 0 <= at <= stop

            match writer.write(&source[at:]):
                case Ok(count):
                    if count == 0:
                        return Err(Partial(at, StreamError.WriteZero))
                    if count < 0 or count > stop - at:
                        return Err(Partial(at, StreamError.InvalidProgress))
                    at += count
                case Err(cause):
                    if not interrupted(&cause):
                        return Err(Partial(at, cause))
        Ok(())
```

The verifier checks the invariant on entry and every path back to the
loop head. Initially `at` is zero and the view length is nonnegative. An
interruption leaves `at` alone. Check each operation using only facts
available **before** it executes.

| Point | Known facts | Consequence |
| --- | --- | --- |
| Before evaluating `stop - at` | `0 <= at < stop <= i64.MAX` | The subtraction fits and is positive |
| Before `at += count` | The guards establish `0 < count <= stop - at` | `at < at + count <= stop`, so the addition fits and preserves the invariant |
| When the loop condition becomes false | `at >= stop` and `at <= stop` | `at == stop` |

For this proof, let the writer report any `i64`. Remove the upper-bound
guard and try a two-byte source. After a first count of one, a second
count of `i64.MAX` overflows the addition. Assuming a well-behaved writer
would hide the value of that defensive check.

### Did we write the right bytes?

Change `writer.write(&source[at:])` to `writer.write(source)`. A writer
accepting one byte per call can now accept `aa` for input `ab`. The offset
reaches two, the arithmetic proof passes and the function returns success.

To catch this, model the [stream contract](../design/stdlib/io.md#stream-contracts).
Give a writer a logical history of the bytes it has accepted. This
**ghost state** exists only during verification. A socket needs no history
buffer at run time.

```text
protocol Writer:
    ghost accepted: Seq[u8]

    def write(self: &mut Writer, source: &[u8]) -> Result[i64, StreamError]:
        ensures Ok(n):
            0 <= n <= len(source)
            self.accepted == old(self.accepted) + source[:n]
        ensures Err(_):
            self.accepted == old(self.accepted)
```

Here `+` concatenates mathematical sequences. Give `write_all` two return
conditions and one more loop invariant.

```text
    ensures Ok(_):
        writer.accepted == old(writer.accepted) + source
    ensures Err(partial):
        0 <= partial.completed <= len(source)
        writer.accepted == old(writer.accepted) + source[:partial.completed]

    # At the head of the loop, old still refers to function entry.
    invariant writer.accepted == old(writer.accepted) + source[:at]
```

Each short write extends the accepted prefix by exactly the next `count`
bytes. An interruption accepts nothing, so retrying the same suffix is safe.
On success the complete sequence was accepted, in order, without omissions
or duplication. On failure the reported count describes the accepted prefix
exactly.

These are **prefix guarantees**. A helper that immediately reports
`Err(Partial(0, StreamError.WriteZero))` without calling the writer also
satisfies them. To check the retry policy, record the calls and their
outcomes in a ghost history local to this invocation. Require the following
behavior for a conforming writer.

- An empty input succeeds without a call. For nonempty input, make at
  least one attempt. Offer the entire remaining suffix on each attempt.
- After `Interrupted`, retry the same suffix. After positive progress,
  advance by exactly that count and succeed as soon as the suffix is empty.
- Return an error exactly when an attempt yields `Ok(0)` or a
  non-interruption error. Stop immediately, reporting `WriteZero` for
  the former and the actual cause for the latter.

Each writer implementation must prove the stream contract or appear as a
trusted assumption. Keep the defensive arithmetic check independent of that
contract. Acceptance does not imply flushing or durable storage. Termination
additionally requires each call to return and interruptions eventually to
stop recurring on each suffix. Only positive progress decreases `stop - at`.

## A small vocabulary for contracts

| Proposed construct | Responsibility |
| --- | --- |
| `requires` | A verified caller establishes the condition at every reachable call |
| `ensures` | The implementation establishes a condition on every applicable return, including early returns through `?` |
| `old(e)` | Refer to an entry value without a runtime copy |
| `invariant` | Establish a fact initially and preserve it across iterations |
| `prove p` | Establish a proposition at this point before using it later |
| `proven:` | Prove that the integer operations covered by `unchecked:` cannot trap in this lexical suite |
| `decreases` | Show that a measure in a well-founded order decreases on every iteration or recursive step |
| `ghost` | Describe state erased before code generation |
| `lemma` | Name and prove a reusable mathematical fact |

For example, callers of `clamp` would have to establish that the bounds
are ordered. They could then use all four guarantees without inspecting
the implementation.

```text
def clamp(value: i64, low: i64, high: i64) -> i64:
    requires low <= high
    ensures low <= result <= high
    ensures value < low implies result == low
    ensures value > high implies result == high
    ensures low <= value <= high implies result == value

    if value < low:
        return low
    if value > high:
        return high
    value
```

Plenty already checks [static assertions](../design/language/07-generics/values.md#per-instance-static-assertions)
for each generic instantiation. A `prove` statement could also use facts
about runtime inputs known on the current path. A failed proof would leave
an open obligation. It could never introduce an assumption.

Specifications need pure, well-defined expressions. A verifier must check
that an index in a specification is valid and that a mathematical helper
terminates. It must track what a call can modify, including through mutable
borrows, and discard facts that the call may invalidate. For a mutable view,
`old(values)` denotes the entry sequence of elements. Saving the view
descriptor alone would observe later writes. Ghost values can inform a
proof but cannot affect executable branches, results or resource use.

### Algorithms, codecs and resources

A sorting routine needs two promises. Filling the slice with zeroes satisfies
the first one. A multiset records how many times each value occurs.

```text
def sort(values: &mut [i64]) -> ():
    ensures sorted(values)
    ensures multiset(values) == multiset(old(values))
    ...
```

A codec might promise a round trip on every successful encoding. Use a
pure decoding model here. Separately establish that the real decoder
implements that model when it has enough resources.

```text
def encode(value: Message) -> Result[Bytes, AllocError]:
    ensures Ok(data):
        decode_model(data) == Ok(old(value))
    ...
```

Plenty's emphasis on predictable memory use makes resource contracts
particularly interesting. A function could promise `ensures allocations() == 0`,
including on error paths. A bounded alternative might allow two allocations
and at most 4,096 bytes of additional live storage.

Define what counts before accepting such a proof. A useful first question
is whether any path attempts allocation, including through callees and
destructors. A failed allocation attempt counts. Peak live bytes require a
model of allocation, release, ownership transfer and the accounting boundary.
Stack usage and execution time need separate target-specific evidence.

## Where to start

Try proving the arithmetic in defensive loops like `write_all` with the
compiler's existing facts and a small set of explicit invariants. Measure
how many English justifications can become checked promises, then decide
whether to extend the language. The [verifier design and experiments](optional-verification/tooling.md)
cover the trust boundary, diagnostics, AI-assisted proofs and evaluation plan.
