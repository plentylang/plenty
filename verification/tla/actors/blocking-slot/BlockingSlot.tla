---------------------------- MODULE BlockingSlot ----------------------------
EXTENDS Naturals
CONSTANTS Fault, Returning

(*
One slot, two successive generations, one owner and format throughout.
worker and copier are generation IDs held OUTSIDE the registry mutex.
0 denotes an unused ID. first is ghost history of the first published outcome.
*)
VARIABLES closed, last, slot, phase, worker, copier, waiter, result, first, badHandle
vars == <<closed, last, slot, phase, worker, copier, waiter, result, first, badHandle>>
Ids == 1..2
Outcomes == {"none", "return", "timeout", "cancelled"}
Init ==
    /\ closed = FALSE
    /\ last = 0 /\ slot = 0 /\ phase = "empty"
    /\ worker = 0 /\ copier = 0 /\ waiter = FALSE /\ result = "none"
    /\ first = [g \in Ids |-> "none"] /\ badHandle = FALSE

SetFree ==
    /\ slot' = 0 /\ phase' = "empty" /\ waiter' = FALSE /\ result' = "none"

Admit ==
    /\ ~closed /\ slot = 0 /\ last < 2
    /\ last' = last + 1 /\ slot' = last + 1 /\ phase' = "queued"
    /\ waiter' = TRUE /\ result' = "none"
    /\ UNCHANGED <<worker, copier, first, badHandle>>

Start ==
    /\ phase = "queued" /\ worker = 0
    /\ phase' = "running" /\ worker' = slot
    /\ UNCHANGED <<last, slot, copier, waiter, result, first, badHandle>>

Terminate(reason) ==
    /\ waiter /\ result = "none"
    /\ phase' = IF phase = "queued" THEN "finished" ELSE phase
    /\ result' = reason /\ first' = [first EXCEPT ![slot] = reason]
    /\ UNCHANGED <<last, slot, worker, copier, waiter, badHandle>>

Finish ==
    /\ worker # 0 /\ slot = worker
    /\ worker' = 0
    /\ IF ~waiter /\ (copier = 0 \/ Fault = "EarlyFinish") /\ Fault # "LeakFinish"
          THEN SetFree
          ELSE /\ phase' = "finished" /\ UNCHANGED <<slot, waiter>>
               /\ result' = IF waiter /\ (result = "none" \/ Fault = "LateOverwrite")
                               THEN "return" ELSE result
    /\ first' = IF waiter /\ first[worker] = "none"
                   THEN [first EXCEPT ![worker] = "return"] ELSE first
    /\ UNCHANGED <<last, copier, badHandle>>

Matches(g) == waiter /\ (g = slot \/ Fault = "IndexOnly")
Abandon(g) ==
    /\ Matches(g)
    /\ IF phase = "running" /\ Fault # "EarlyAbandon"
          THEN /\ waiter' = FALSE /\ result' = "none" /\ UNCHANGED <<slot, phase>>
          ELSE SetFree
    /\ badHandle' = (badHandle \/ g # slot)
    /\ UNCHANGED <<last, worker, copier, first>>

BeginTake(g) ==
    /\ Matches(g) /\ result # "none"
    /\ copier' = slot /\ waiter' = FALSE /\ result' = "none"
    /\ badHandle' = (badHandle \/ g # slot)
    /\ UNCHANGED <<last, slot, phase, worker, first>>

EndTake ==
    /\ copier # 0 /\ copier = slot
    /\ copier' = 0
    /\ IF phase = "finished" \/ Fault = "EarlyEnd"
          THEN SetFree ELSE UNCHANGED <<slot, phase, waiter, result>>
    /\ UNCHANGED <<last, worker, first, badHandle>>

CloseCancel ==
    /\ ~closed /\ closed' = TRUE
    /\ IF waiter /\ result = "none"
          THEN Terminate("cancelled")
          ELSE UNCHANGED <<last, slot, phase, worker, copier, waiter, result, first, badHandle>>

RegistryStep == Admit \/ Start \/ Terminate("timeout") \/ Finish \/ EndTake
                \/ (\E g \in 1..last : Abandon(g) \/ BeginTake(g))
Next == (RegistryStep /\ UNCHANGED closed) \/ CloseCancel
Spec == Init /\ [][Next]_vars /\ WF_vars(EndTake /\ UNCHANGED closed)
             /\ (Returning => WF_vars(Finish /\ UNCHANGED closed))

TypeOK == /\ closed \in BOOLEAN /\ last \in 0..2 /\ slot \in 0..last
          /\ worker \in 0..last /\ copier \in 0..last
          /\ phase \in {"empty", "queued", "running", "finished"}
          /\ waiter \in BOOLEAN /\ badHandle \in BOOLEAN
          /\ result \in Outcomes /\ first \in [Ids -> Outcomes]
          /\ ((slot = 0) = (phase = "empty"))
PinsOwned == (worker # 0 => worker = slot) /\ (copier # 0 => copier = slot)
HandleIsolation == ~badHandle
StableResult == result # "none" => IF slot = 0 THEN FALSE ELSE result = first[slot]

(* A departed waiter can no longer consume or abandon this job. Once its worker
   has returned, the remaining result copier, if any, must eventually finish. *)
AfterReturn == \A g \in Ids : (slot = g /\ ~waiter /\ worker # g) ~> (slot # g)
DepartedReclaimed == \A g \in Ids : (slot = g /\ ~waiter) ~> (slot # g)
=============================================================================
