------------------------ MODULE BlockingCompletion ------------------------
EXTENDS Naturals, FiniteSets

CONSTANTS Jobs, Busy, Lifecycle, Fault
NoOwner == <<0, 0>>
Owners == {<<i, a>> : i \in 1..2, a \in 1..2}
VARIABLES jobs, inc, attach, epoch, signal, pc, sample, seen, rescan, full
vars == <<jobs, inc, attach, epoch, signal, pc, sample, seen, rescan, full>>
home == <<inc, attach>>
empty == [phase |-> "free", owner |-> NoOwner, running |-> FALSE,
          result |-> "none", first |-> "none", deliveries |-> 0, takes |-> 0]
live == {"running", "terminal", "noticed", "delivered"}
Init ==
    /\ jobs = [j \in Jobs |-> empty]
    /\ inc = 1 /\ attach = 1
    /\ epoch = 0 /\ signal = FALSE
    /\ pc = "checkpoint" /\ sample = 0 /\ seen = 0
    /\ rescan = TRUE /\ full = FALSE

Prepare(j) ==
    /\ jobs[j].phase = "free" /\ attach # 0
    /\ jobs' = [jobs EXCEPT ![j].phase = "preparing", ![j].owner = home]
    /\ UNCHANGED <<inc, attach, epoch, signal, pc, sample, seen, rescan, full>>

Commit(j) ==
    /\ jobs[j].phase = "preparing"
    /\ LET accepted == jobs[j].owner = home \/ Fault = "staleCommit"
       IN jobs' = [jobs EXCEPT ![j].phase = IF accepted THEN "running" ELSE "retired",
                               ![j].running = accepted]
    /\ UNCHANGED <<inc, attach, epoch, signal, pc, sample, seen, rescan, full>>

Invalidate ==
    /\ Lifecycle
    /\ \/ /\ inc = 1 /\ inc' = 2 /\ UNCHANGED attach
       \/ /\ attach = 1 /\ attach' = 0 /\ UNCHANGED inc
    /\ jobs' = [j \in Jobs |->
           IF jobs[j].phase \in live THEN [jobs[j] EXCEPT !.phase = "retired"]
           ELSE jobs[j]]
    /\ UNCHANGED <<epoch, signal, pc, sample, seen, rescan, full>>

Reattach ==
    /\ attach = 0 /\ attach' = 2
    /\ UNCHANGED <<jobs, inc, epoch, signal, pc, sample, seen, rescan, full>>

Publish(j, outcome) ==
    /\ jobs[j].phase = "running"
    /\ jobs' = [jobs EXCEPT ![j].phase = "terminal", ![j].result = outcome,
                    ![j].first = outcome, ![j].running = (outcome = "timeout")]
    /\ epoch' = IF Fault = "noEpoch" THEN epoch ELSE epoch + 1
    /\ signal' = (Fault # "noSignal" \/ signal)
    /\ UNCHANGED <<inc, attach, pc, sample, seen, rescan, full>>

FinishLate(j) ==
    /\ jobs[j].running /\ jobs[j].phase # "running"
    /\ jobs' = [jobs EXCEPT ![j].running = FALSE,
                ![j].result = IF Fault = "overwrite" /\ @ = "timeout" THEN "ok" ELSE @]
    /\ UNCHANGED <<inc, attach, epoch, signal, pc, sample, seen, rescan, full>>

Checkpoint ==
    /\ pc = "checkpoint"
    /\ sample' = epoch
    /\ pc' = IF rescan \/ epoch # seen THEN "scan" ELSE "dispatch"
    /\ UNCHANGED <<jobs, inc, attach, epoch, signal, seen, rescan, full>>

Scan ==
    /\ pc = "scan"
    /\ LET ready == {j \in Jobs : jobs[j].phase = "terminal" /\ jobs[j].owner = home}
       IN /\ full' = (ready # {})
          /\ IF ready = {} THEN jobs' = jobs
             ELSE \E j \in ready : jobs' = [jobs EXCEPT ![j].phase = "noticed"]
    /\ pc' = "record"
    /\ UNCHANGED <<inc, attach, epoch, signal, sample, seen, rescan>>

Record ==
    /\ pc = "record"
    /\ seen' = IF Fault = "lateSample" THEN epoch ELSE sample
    /\ rescan' = (full /\ Fault # "dropBatch")
    /\ pc' = "dispatch"
    /\ UNCHANGED <<jobs, inc, attach, epoch, signal, sample, full>>

Dispatch ==
    /\ pc = "dispatch"
    /\ pc' = IF Busy \/ rescan THEN "checkpoint" ELSE "wait"
    /\ UNCHANGED <<jobs, inc, attach, epoch, signal, sample, seen, rescan, full>>

Wake ==
    /\ pc = "wait" /\ signal
    /\ signal' = FALSE /\ pc' = "checkpoint"
    /\ UNCHANGED <<jobs, inc, attach, epoch, sample, seen, rescan, full>>

Mail(j) ==
    /\ (jobs[j].phase = "noticed" \/ (Fault = "repeatMail" /\ jobs[j].phase = "delivered"))
    /\ jobs[j].owner = home
    /\ jobs' = [jobs EXCEPT ![j].phase = "delivered", ![j].deliveries = @ + 1]
    /\ UNCHANGED <<inc, attach, epoch, signal, pc, sample, seen, rescan, full>>

Take(j) ==
    /\ jobs[j].phase = "delivered" /\ jobs[j].owner = home
    /\ jobs' = [jobs EXCEPT ![j].phase = IF Fault = "replay" THEN "delivered" ELSE "taken",
                            ![j].takes = @ + 1]
    /\ UNCHANGED <<inc, attach, epoch, signal, pc, sample, seen, rescan, full>>

Step == Checkpoint \/ Scan \/ Record \/ Dispatch \/ Wake
Next == Step \/ Invalidate \/ Reattach \/
        \E j \in Jobs : Prepare(j) \/ Commit(j) \/ FinishLate(j) \/ Mail(j) \/ Take(j) \/
                         (\E outcome \in {"ok", "timeout"} : Publish(j, outcome))
Spec == Init /\ [][Next]_vars /\ WF_vars(Step)
        /\ \A j \in Jobs : WF_vars(Mail(j)) /\ WF_vars(Take(j))

TypeOK == /\ inc \in 1..2 /\ attach \in 0..2
          /\ epoch \in 0..Cardinality(Jobs) /\ seen \in 0..epoch /\ sample \in 0..epoch
          /\ pc \in {"checkpoint", "scan", "record", "dispatch", "wait"}
          /\ {rescan, full, signal} \subseteq BOOLEAN
          /\ \A j \in Jobs : /\ jobs[j].owner \in Owners \cup {NoOwner}
                              /\ jobs[j].phase \in live \cup {"free", "preparing", "taken", "retired"}
                              /\ jobs[j].running \in BOOLEAN
                              /\ {jobs[j].first, jobs[j].result} \subseteq {"ok", "timeout", "none"}
LiveOwner == \A j \in Jobs : jobs[j].phase \in live => jobs[j].owner = home
StableResult == \A j \in Jobs : jobs[j].first = jobs[j].result
AtMostOnce == \A j \in Jobs : jobs[j].takes <= jobs[j].deliveries /\ jobs[j].deliveries <= 1
Observed == \A j \in Jobs : (jobs[j].phase = "terminal") ~> (jobs[j].phase \in {"taken", "retired"})
=============================================================================
