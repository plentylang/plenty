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
all inputs satisfying the stated conditions. Start with the reasoning
programmers already write in comments.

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

This specifies exactly when a returned result must be successful, including
zero and exact fits. If callers depend on which error wins when both checks
fail, specify that too. A return contract alone says nothing about a loop
that never returns. Absence of traps and termination need their own checks.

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
interruption leaves `at` alone. At the addition the guards give

```text
0 <= at < stop <= i64.MAX
0 < count <= stop - at
```

It follows that `stop - at` fits, and `at < at + count <= stop`. The update
fits and preserves the invariant. At normal loop exit, `at == stop`.

This arithmetic proof should work even if a writer reports an arbitrary
`i64`. Removing the upper-bound guard should break the proof. Assuming a
well-behaved writer here would hide the value of that defensive check.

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

This stronger proof depends on the writer honoring its contract. Each
implementation must prove it or appear as a trusted assumption. Acceptance
does not imply flushing or durable storage. A writer can also return
`Interrupted` forever. Proving eventual completion would require a progress
assumption about the environment.

## A small vocabulary for contracts

| Proposed construct | Responsibility |
| --- | --- |
| `requires` | Each caller establishes a condition on entry |
| `ensures` | The implementation establishes a condition on every applicable return, including early returns through `?` |
| `old(e)` | Refer to an entry value without a runtime copy |
| `invariant` | Establish a fact initially and preserve it across iterations |
| `prove p` | Establish a proposition at this point before using it later |
| `proven:` | Establish safety of the covered operations in a suite |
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

Specifications need pure, well-defined expressions. A verifier must check
that an index in a specification is valid and that a mathematical helper
terminates. It must track what a call can modify, including through mutable
borrows, and discard facts that the call may invalidate.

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
