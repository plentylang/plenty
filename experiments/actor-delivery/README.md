# A copied message racing actor retirement

This experiment asks whether a synchronous sender can get its message back when the receiver runs out of space or restarts during the copy. It has a compiled Plenty control for the current single-thread stage and a separate two-thread Rust model for the proposed publication protocol.

## Run

From the repository root on x86-64 GNU/Linux, use a Plenty compiler built from the checkout. The native model needs only the Rust standard library.

```sh
plenty --check experiments/actor-delivery/serial.plenty
PLENTY_CACHE=off plenty experiments/actor-delivery/serial.plenty
rustc --edition 2024 -D warnings --test experiments/actor-delivery/probe.rs -o /tmp/plenty-delivery-probe
/tmp/plenty-delivery-probe
```

## Current actor behavior

The control gives two otherwise idle receivers 8,192-byte heaps and one mailbox entry apiece. It first sends one a nested list of 40 lists of 32 integers. It checks every returned integer against an independently held copy. On source revision `726a4f1f6`, a freshly built compiler produced:

```text
committed bytes before/after failed copy 0 8192
live bytes before/after failed copy 0 0
fresh: large accepted; after rollback: large refused, ten 32-element lists accepted
```

Both receivers then have empty mailboxes and zero live heap bytes. A nested message containing one list of 256 integers fits the fresh receiver. The same shape returns `Full(original)` on the previously pressured receiver, which can still accept ten lists of 32 integers. These sizes distinguish the current implementation on this host. They are experimental inputs, not public thresholds.

[`StageState.send` and `copy_into`](../../stdlib/std/actor.plenty) switch the allocation target for the duration of a deep copy. The [aggregate copier](../../plenty-runtime/src/aggregates.rs) releases partially initialized collections after a fallible return. [`Heap::give`](../../plenty-runtime/src/actor_heap.rs) returns each released block to a size-specific free list. Freed live charges do not rewind the bump offset, merge blocks, or undo writable page commitments. Specify rollback of the logical mailbox, live charges and sender ownership. A comparison of `heap_used` alone cannot establish that an arbitrary subsequent request will fit.

## Cross-thread schedules

The Rust harness has one public actor address, a one-entry mailbox and a two-leaf copy. Each 32-byte leaf consumes half a simulated destination budget. Source and copied bytes have separate storage. Channel checkpoints select interleavings deterministically, without sleeps. This is a safe model of allocation accounting and publication; host allocations, thread startup, and test synchronization lie outside the modeled budget.

| Forced interleaving | Observed outcome |
|---|---|
| A producer copies the first leaf. The home worker closes and replaces the receiver at the same address and reserves the replacement's mailbox. The old producer finishes its second leaf. | The original sender gets `Gone` with both original buffers and contents intact. No stale message arrives. The new reservation stays occupied. Old live charges reach zero before the pin is released. Only then can the home worker reclaim the old heap. |
| The same replacement also consumes the last block of the old heap before the producer tries its second leaf. | Stale destination wins even when the copy fails for space. The result is `Gone(original)`, and both incarnations clean up independently. |
| A second sender sees a full reserved mailbox, then the still-live receiver allocates the last block midway through the original copy. | Both refusals yield `Full`. Rollback leaves only the receiver's own block charged. After the receiver releases it, resending the returned message succeeds. A later retirement drains the committed message before reclaiming its heap. |

Both test cases passed in 100 repetitions on x86-64 GNU/Linux with rustc 1.100.1. As negative controls, ignoring incarnation identity and allowing a stale abort to clear the replacement reservation each caused the restart test to fail.

## Changes to carry into the design

1. Bind the reservation to the physical heap lifetime and the destination incarnation. A failed transfer can be stale even with a valid public address. Revalidate under the stage lock **on copy failure as well as success**. Rollback must never release the replacement mailbox's reservation.
2. Keep the heap pinned through destruction of every unpublished leaf. Releasing mailbox capacity, finishing copy cleanup and letting the home worker reclaim its heap are distinct events. If the replacement opens before old producers finish, account for both physical slots against the process heap limit. Defer or refuse restart under the existing policy if a fresh slot is unavailable. The current serial restart already tries to admit the fresh heap before discarding the old one.
3. Give copy operations an explicit authorized allocation destination. The production router assumes one owner throughout `SWITCH`, `heap_alloc`, `heap_free` and `discard`. Its cross-thread free path leaves actor blocks in place. Its foreign reallocation path can copy to the system heap. Neither implements a receiver-charged transfer. The production copy path also uses the current allocation target to decide whether text must be duplicated. A lock on mailbox metadata alone cannot fix any of these paths.
4. Distinguish exclusivity of the executing node from access to its allocator. The receiver may allocate between the producer's two allocations. Preserve the actual free-list rules and permit ordinary `Full` even with sufficient *total* free bytes. Measure rejections and committed high-water memory under repeated sends of mixed sizes.

The concurrent model uses reference-counted heap identities, host-allocated byte arrays and mutexes. It does not enter the current actor router from a foreign thread. It does not prove a bounded production pin table, typed deep-copy provenance, native trap rollback or pause/shutdown liveness. The real copy/retire gate must force this schedule inside a generated handler with a parallel-safe allocator and exercise receiver cleanup and source-actor abandonment. A production transport also needs request, reply, timer and supervision arbitration.
