--------------------------- MODULE MailboxRestart ---------------------------
EXTENDS Naturals, FiniteSets

CONSTANT Mutation
ASSUME Mutation \in {"none", "addressOnly", "stealFreshCredit", "rollbackFreshHeap",
                      "ignorePins", "omitLastWake"}
Producers == {"A", "B"}
Heaps == {"old", "fresh"}
Capacity == 1
CreditStages == {"reserved", "partial", "copied", "failed", "trapped", "trapClean"}
PinStages == CreditStages \cup {"resolved", "clean"}

VARIABLES current, oldHeap, stage, target, result, credits, pins, private, inbox, wake
vars == <<current, oldHeap, stage, target, result, credits, pins, private, inbox, wake>>

Init ==
    /\ current = "old" /\ oldHeap = "open" /\ wake = FALSE
    /\ stage = [p \in Producers |-> "idle"]
    /\ target = [p \in Producers |-> "none"]
    /\ result = [p \in Producers |-> "pending"]
    /\ credits = [h \in Heaps |-> 0] /\ pins = [h \in Heaps |-> 0]
    /\ private = [h \in Heaps |-> {}] /\ inbox = [h \in Heaps |-> {}]

\* Accepted admission, under the directory lock. Each producer attempts at
\* most one copy and keeps its captured physical incarnation until it ends.
Begin(p) ==
    /\ stage[p] = "idle" /\ current \in Heaps
    /\ Cardinality(inbox[current]) + credits[current] < Capacity
    /\ stage' = [stage EXCEPT ![p] = "reserved"]
    /\ target' = [target EXCEPT ![p] = current]
    /\ credits' = [credits EXCEPT ![current] = @ + 1]
    /\ pins' = [pins EXCEPT ![current] = @ + 1]
    /\ UNCHANGED <<current, oldHeap, result, private, inbox, wake>>

\* One journaled allocation represents the producer's unpublished block(s).
Allocate(p) ==
    /\ stage[p] = "reserved"
    /\ stage' = [stage EXCEPT ![p] = "partial"]
    /\ private' = [private EXCEPT ![target[p]] = @ \cup {p}]
    /\ UNCHANGED <<current, oldHeap, target, result, credits, pins, inbox, wake>>

FinishCopy(p) ==
    /\ stage[p] = "partial"
    /\ \E outcome \in {"copied", "failed", "trapped"} :
        /\ stage' = [stage EXCEPT ![p] = outcome]
        /\ result' = [result EXCEPT ![p] = IF outcome = "trapped" THEN "trap" ELSE @]
    /\ UNCHANGED <<current, oldHeap, target, credits, pins, private, inbox, wake>>

\* Atomic decision under the directory mutex after restoring the producer's
\* allocation route. Both a complete copy and a refusal must recheck the key.
Resolve(p) ==
    /\ stage[p] \in {"copied", "failed"}
    /\ LET h == target[p]
           live == current = h \/ (Mutation = "addressOnly" /\ current \in Heaps)
           publish == live /\ stage[p] = "copied"
           creditHeap == IF Mutation = "stealFreshCredit" /\ current = "fresh"
                            /\ h = "old" /\ credits["fresh"] > 0
                         THEN "fresh" ELSE h
       IN /\ result' = [result EXCEPT ![p] =
                   IF publish THEN "ok" ELSE IF live THEN "full" ELSE "gone"]
          /\ inbox' = IF publish THEN [inbox EXCEPT ![current] = @ \cup {p}] ELSE inbox
          /\ private' = IF publish THEN [private EXCEPT ![h] = @ \ {p}] ELSE private
          /\ credits' = [credits EXCEPT ![creditHeap] = @ - 1]
    /\ stage' = [stage EXCEPT ![p] = "resolved"]
    /\ UNCHANGED <<current, oldHeap, target, pins, wake>>

\* Drop unpublished data against the producer's original journal while the
\* pin still belongs to it. A trapped producer skips Resolve altogether.
Cleanup(p) ==
    /\ stage[p] \in {"resolved", "trapped"}
    /\ LET h == IF Mutation = "rollbackFreshHeap" /\ current = "fresh"
                THEN current ELSE target[p]
       IN private' = [private EXCEPT ![h] = @ \ {p}]
    /\ stage' = [stage EXCEPT ![p] = IF @ = "trapped" THEN "trapClean" ELSE "clean"]
    /\ UNCHANGED <<current, oldHeap, target, result, credits, pins, inbox, wake>>

End(p) ==
    /\ stage[p] \in {"clean", "trapClean"}
    /\ LET h == target[p]
       IN /\ pins' = [pins EXCEPT ![h] = @ - 1]
          /\ credits' = IF stage[p] = "trapClean" THEN [credits EXCEPT ![h] = @ - 1]
                        ELSE credits
          /\ wake' = (wake \/ (Mutation # "omitLastWake" /\ h = "old"
                               /\ oldHeap = "deferred" /\ pins[h] = 1))
    /\ stage' = [stage EXCEPT ![p] = "done"]
    /\ UNCHANGED <<current, oldHeap, target, result, private, inbox>>

\* Logical retirement or same-address restart. A fresh empty inbox is already
\* available to producers on return; the old owner has yet to drain or retire.
Detach ==
    /\ current = "old" /\ current' \in {"none", "fresh"}
    /\ UNCHANGED <<oldHeap, stage, target, result, credits, pins, private, inbox, wake>>

\* The owner drains detached committed mail, then attempts physical discard.
Discard ==
    /\ current # "old" /\ oldHeap = "open"
    /\ inbox' = [inbox EXCEPT !["old"] = {}]
    /\ oldHeap' = IF pins["old"] = 0 \/ Mutation = "ignorePins" THEN "free" ELSE "deferred"
    /\ UNCHANGED <<current, stage, target, result, credits, pins, private, wake>>

\* In the quiet-owner schedule there may be no other work to wake this
\* thread. A posted eventfd signal persists even before the owner waits.
Reap ==
    /\ oldHeap = "deferred" /\ wake /\ pins["old"] = 0
    /\ oldHeap' = "free" /\ wake' = FALSE
    /\ UNCHANGED <<current, stage, target, result, credits, pins, private, inbox>>

Transfer(p) == Allocate(p) \/ FinishCopy(p) \/ Resolve(p) \/ Cleanup(p) \/ End(p)
Next == Detach \/ Discard \/ Reap \/ (\E p \in Producers : Begin(p) \/ Transfer(p))
Spec == Init /\ [][Next]_vars /\ WF_vars(Discard) /\ WF_vars(Reap)
             /\ (\A p \in Producers : WF_vars(Transfer(p)))

TypeOK ==
    /\ current \in Heaps \cup {"none"} /\ oldHeap \in {"open", "deferred", "free"}
    /\ stage \in [Producers -> PinStages \cup {"idle", "done"}]
    /\ target \in [Producers -> Heaps \cup {"none"}]
    /\ result \in [Producers -> {"pending", "ok", "gone", "full", "trap"}]
    /\ credits \in [Heaps -> 0..Capacity] /\ pins \in [Heaps -> 0..Cardinality(Producers)]
    /\ private \in [Heaps -> SUBSET Producers] /\ inbox \in [Heaps -> SUBSET Producers]
    /\ wake \in BOOLEAN
Holding(h, stages) == {p \in Producers : target[p] = h /\ stage[p] \in stages}
CreditsOwned == \A h \in Heaps : credits[h] = Cardinality(Holding(h, CreditStages))
Bounded == \A h \in Heaps : Cardinality(inbox[h]) + credits[h] <= Capacity
PinsOwned == \A h \in Heaps : pins[h] = Cardinality(Holding(h, PinStages))
PayloadIncarnation == \A h \in Heaps : \A p \in inbox[h] : target[p] = h /\ result[p] = "ok"
HeapProtected == oldHeap = "free" => (pins["old"] = 0 /\ private["old"] = {})
\* The journal tracks exactly the unpublished blocks still needing cleanup.
JournalOwned ==
    \A h \in Heaps : private[h] =
        {p \in Producers : target[p] = h /\
            (stage[p] \in {"partial", "copied", "failed", "trapped"} \/
             (stage[p] = "resolved" /\ result[p] # "ok"))}
\* The original directory key at the linearization point determines the
\* API result, even if the old allocation had already failed before restart.
CorrectResult ==
    [][\A p \in Producers :
        (stage[p] \in {"copied", "failed"} /\ stage'[p] = "resolved") =>
          result'[p] = (IF target[p] # current THEN "gone"
                        ELSE IF stage[p] = "copied" THEN "ok" ELSE "full")]_vars
CopiesFinish == \A p \in Producers : stage[p] \in PinStages ~> stage[p] = "done"
OwnerReclaims == current # "old" ~> oldHeap = "free"
=============================================================================
