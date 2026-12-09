------------------------------ MODULE HttpDirect ------------------------------
EXTENDS Integers, FiniteSets

CONSTANTS Fault, Deadline, Limit
Homes == {1, 2}
Tickets == {1, 2, 3}

VARIABLES phase, generation, observed, flushed, published, reused, value,
          registry, stop, shutdown, parked, joined, report
vars == <<phase, generation, observed, flushed, published, reused, value,
          registry, stop, shutdown, parked, joined, report>>

Ticket(h) == IF h = 2 THEN 3 ELSE generation

Init ==
    /\ phase = [h \in Homes |-> "serving"] /\ generation = 1
    /\ observed = [h \in Homes |-> 0] /\ value = 0
    /\ flushed = {} /\ published = {} /\ reused = {} /\ registry = Homes
    /\ stop = FALSE /\ shutdown = "running" /\ parked = {} /\ joined = {}
    /\ report = -1

FinishWire(h) ==
    /\ phase[h] = "serving"
    /\ flushed' = flushed \cup {Ticket(h)}
    /\ phase' = [phase EXCEPT ![h] = "flushed"]
    /\ UNCHANGED <<generation, observed, published, reused, value, registry,
                   stop, shutdown, parked, joined, report>>

ReadCounter(h) ==
    /\ phase[h] = "flushed" \/ (Fault = "BeforeFlush" /\ phase[h] = "serving")
    /\ observed' = [observed EXCEPT ![h] = value]
    /\ phase' = [phase EXCEPT ![h] = "publishing"]
    /\ UNCHANGED <<generation, flushed, published, reused, value, registry,
                   stop, shutdown, parked, joined, report>>

\* Failed compare-exchange returns the new observed value to this worker.
Publish(h) ==
    /\ phase[h] = "publishing" \/ (Fault = "DoubleCount" /\ phase[h] = "counted")
    /\ IF observed[h] = value \/ Fault = "LostUpdate"
       THEN /\ value' = IF observed[h] = Limit THEN Limit ELSE observed[h] + 1
            /\ published' = published \cup {Ticket(h)}
            /\ phase' = [phase EXCEPT ![h] = "counted"]
            /\ observed' = [observed EXCEPT ![h] = value']
       ELSE /\ observed' = [observed EXCEPT ![h] = value]
            /\ UNCHANGED <<value, published, phase>>
    /\ UNCHANGED <<generation, flushed, reused, registry, stop, shutdown, parked, joined, report>>

Reuse(h) ==
    /\ h = 1 /\ generation = 1
    /\ phase[h] = "counted" \/ (Fault = "EarlyReuse" /\ phase[h] = "flushed")
    /\ reused' = reused \cup {Ticket(h)} /\ generation' = 2
    /\ phase' = [phase EXCEPT ![h] = "serving"]
    /\ UNCHANGED <<observed, flushed, published, value, registry, stop, shutdown, parked, joined, report>>

Retire(h) ==
    /\ phase[h] = "counted" \/ (Fault = "EarlyRetire" /\ phase[h] = "flushed")
    /\ phase' = [phase EXCEPT ![h] = "retired"]
    /\ UNCHANGED <<generation, observed, flushed, published, reused, value, registry,
                   stop, shutdown, parked, joined, report>>

Down(h) ==
    /\ phase[h] = "retired" /\ h \in registry /\ registry' = registry \ {h}
    /\ UNCHANGED <<phase, generation, observed, flushed, published, reused, value,
                   stop, shutdown, parked, joined, report>>

Work(h) ==
    /\ h \notin parked
    /\ FinishWire(h) \/ ReadCounter(h) \/ Publish(h) \/ Reuse(h) \/ Retire(h) \/ Down(h)

RequestStop ==
    /\ ~stop /\ stop' = TRUE
    /\ UNCHANGED <<phase, generation, observed, flushed, published, reused, value,
                   registry, shutdown, parked, joined, report>>

BeginShutdown(mode) ==
    /\ stop /\ shutdown = "running"
    /\ IF mode = "graceful" THEN registry = {} ELSE Deadline
    /\ shutdown' = mode
    /\ report' = IF Fault = "SnapshotAtDeadline" /\ mode = "forced" THEN value ELSE report
    /\ UNCHANGED <<phase, generation, observed, flushed, published, reused, value,
                   registry, stop, parked, joined>>

\* The last epoch waits for each home to pause. Shutdown collects a separate
\* retirement acknowledgement from every home before the final counter read.
Park(h) ==
    /\ shutdown # "running" /\ h \notin parked /\ parked' = parked \cup {h}
    /\ UNCHANGED <<phase, generation, observed, flushed, published, reused, value,
                   registry, stop, shutdown, joined, report>>
Join(h) ==
    /\ parked = Homes /\ h \notin joined /\ joined' = joined \cup {h}
    /\ UNCHANGED <<phase, generation, observed, flushed, published, reused, value,
                   registry, stop, shutdown, parked, report>>
Snapshot ==
    /\ joined = Homes /\ report = -1 /\ report' = value
    /\ UNCHANGED <<phase, generation, observed, flushed, published, reused, value,
                   registry, stop, shutdown, parked, joined>>

Next == RequestStop \/ BeginShutdown("graceful") \/ BeginShutdown("forced") \/ Snapshot
        \/ \E h \in Homes: Work(h) \/ Park(h) \/ Join(h)

Spec == Init /\ [][Next]_vars
             /\ WF_vars(Snapshot)
             /\ (\A h \in Homes: WF_vars(Park(h)) /\ WF_vars(Join(h)))
             /\ IF Deadline THEN WF_vars(BeginShutdown("forced"))
                ELSE WF_vars(BeginShutdown("graceful")) /\ \A h \in Homes: WF_vars(Work(h))

Capped(n) == IF n > Limit THEN Limit ELSE n
ExactCount == published \subseteq flushed /\ value = Capped(Cardinality(published))
PublicationOrder == reused \subseteq published
                    /\ \A h \in Homes: phase[h] = "retired" => Ticket(h) \in published
GracefulComplete == shutdown = "graceful" => registry = {} /\ published = flushed
FinalReport == joined = Homes /\ report >= 0 => report = Capped(Cardinality(published))
DrainProgress == stop ~> (joined = Homes /\ report >= 0)
=============================================================================
