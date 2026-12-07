--------------------------- MODULE HttpCompletion ---------------------------
EXTENDS Integers, FiniteSets

CONSTANTS Fault, Deadline
Clients == {1, 2}
Tickets == {1, 2, 3}  \* client 1 can reuse its decoder; client 2 has ticket 3
Owner(t) == IF t = 3 THEN 2 ELSE 1
Empty == 0
Drain == -1
App == -2

VARIABLES phase, generation, parentBox, childBox, pending, registered,
          stopping, draining, noticed, result, requests, report,
          flushed, counted, credited, reused, listPresent, publications, expired

control == <<listPresent, publications, expired>>
vars == <<phase, generation, parentBox, childBox, pending, registered,
          stopping, draining, noticed, result, requests, report,
          flushed, counted, credited, reused, control>>
Ticket(c) == IF c = 1 THEN generation ELSE 3
Live == result = "running"

Init ==
    /\ phase = [c \in Clients |-> "serving"]
    /\ generation = 1
    /\ parentBox = Empty
    /\ childBox = [c \in Clients |-> IF c = 2 THEN App ELSE Empty]
    /\ pending = {} /\ registered = Clients
    /\ stopping = FALSE /\ draining = FALSE /\ noticed = {}
    /\ result = "running" /\ requests = 0 /\ report = -1
    /\ listPresent = TRUE /\ publications = 0 /\ expired = FALSE
    /\ flushed = {} /\ counted = {} /\ credited = {} /\ reused = {}

FinishWire(c) ==
    /\ phase[c] = "serving"
    /\ phase' = [phase EXCEPT ![c] = "offering"]
    /\ flushed' = flushed \cup {Ticket(c)}
    /\ UNCHANGED <<generation, parentBox, childBox, pending, registered,
          stopping, draining, noticed, result, requests, report,
          counted, credited, reused, control>>

Offer(c) ==
    /\ phase[c] = "offering" \/ (Fault = "RepeatOffer" /\ phase[c] = "waiting")
    /\ parentBox = Empty \/ Fault = "DropOffer"
    /\ phase' = [phase EXCEPT ![c] = "waiting"]
    /\ parentBox' = IF parentBox = Empty THEN Ticket(c) ELSE parentBox
    /\ UNCHANGED <<generation, childBox, pending, registered,
          stopping, draining, noticed, result, requests, report,
          flushed, counted, credited, reused, control>>

AcceptCompletion ==
    /\ parentBox \in Tickets
    /\ requests' = requests + 1
    /\ counted' = counted \cup {parentBox}
    /\ pending' = pending \cup {parentBox}
    /\ parentBox' = Empty
    /\ UNCHANGED <<phase, generation, childBox, registered, stopping, draining,
          noticed, result, report, flushed, credited, reused, control>>

SendCredit(t) ==
    LET c == Owner(t) IN
    /\ t \in pending
    /\ childBox[c] = Empty \/ Fault = "DropCredit"
    /\ childBox' = IF childBox[c] = Empty
                    THEN [childBox EXCEPT ![c] = t] ELSE childBox
    /\ pending' = pending \ {t}
    /\ UNCHANGED <<phase, generation, parentBox, registered, stopping, draining,
          noticed, result, requests, report, flushed, counted, credited, reused, control>>

Receive(c) ==
    LET msg == childBox[c] IN
    /\ phase[c] # "retired" /\ msg # Empty
    /\ childBox' = [childBox EXCEPT ![c] = Empty]
    /\ noticed' = IF msg = Drain THEN noticed \cup {c} ELSE noticed
    /\ IF msg \in Tickets /\ phase[c] = "waiting"
       THEN /\ phase' = [phase EXCEPT ![c] = "reported"]
            /\ credited' = credited \cup {msg}
       ELSE UNCHANGED <<phase, credited>>
    /\ UNCHANGED <<generation, parentBox, pending, registered, stopping,
          draining, result, requests, report, flushed, counted, reused, control>>

Reuse ==
    /\ generation = 1 /\ 1 \notin noticed
    /\ phase[1] = "reported" \/ (Fault = "EarlyReuse" /\ phase[1] = "waiting")
    /\ generation' = 2 /\ reused' = reused \cup {1}
    /\ phase' = [phase EXCEPT ![1] = "serving"]
    /\ UNCHANGED <<parentBox, childBox, pending, registered, stopping, draining,
          noticed, result, requests, report, flushed, counted, credited, control>>

Retire(c) ==
    /\ phase[c] = "reported"
    /\ c \in noticed \/ c = 2 \/ generation = 2
    /\ phase' = [phase EXCEPT ![c] = "retired"]
    /\ childBox' = [childBox EXCEPT ![c] = Empty]
    /\ UNCHANGED <<generation, parentBox, pending, registered, stopping, draining,
          noticed, result, requests, report, flushed, counted, credited, reused, control>>

Down(c) ==
    /\ phase[c] = "retired" /\ c \in registered
    /\ registered' = registered \ {c}
    /\ UNCHANGED <<phase, generation, parentBox, childBox, pending, stopping,
          draining, noticed, result, requests, report, flushed, counted,
          credited, reused, control>>

RequestStop ==
    /\ ~stopping /\ stopping' = TRUE
    /\ UNCHANGED <<phase, generation, parentBox, childBox, pending, registered,
          draining, noticed, result, requests, report, flushed, counted,
          credited, reused, control>>

SendDrain ==
    /\ stopping /\ parentBox = Empty /\ parentBox' = Drain
    /\ UNCHANGED <<phase, generation, childBox, pending, registered, stopping,
          draining, noticed, result, requests, report, flushed, counted,
          credited, reused, control>>

AcceptDrain ==
    /\ parentBox = Drain /\ parentBox' = Empty /\ draining' = TRUE
    /\ childBox' = [c \in Clients |->
          IF phase[c] # "retired" /\ childBox[c] = Empty THEN Drain ELSE childBox[c]]
    /\ UNCHANGED <<phase, generation, pending, registered, stopping, noticed,
          result, requests, report, flushed, counted, credited, reused, control>>

Publish ==
    /\ draining /\ (listPresent \/ Fault = "RepeatPublish") /\ (registered = {} \/ Fault = "EarlyPublish")
    /\ Fault # "SkipPublish"
    /\ listPresent' = FALSE /\ publications' = publications + 1
    /\ UNCHANGED <<phase, generation, parentBox, childBox, pending, registered,
          stopping, draining, noticed, result, requests, report, flushed, counted,
          credited, reused, expired>>

Expire ==
    /\ Deadline /\ stopping /\ ~expired /\ expired' = TRUE
    /\ UNCHANGED <<phase, generation, parentBox, childBox, pending, registered,
          stopping, draining, noticed, result, requests, report, flushed, counted,
          credited, reused, listPresent, publications>>

Return(outcome) ==
    /\ IF outcome = "graceful"
       THEN publications > 0 \/ (Fault = "EarlyReturn" /\ draining)
       ELSE expired \/ (Fault = "ForceEarly" /\ stopping)
    /\ result' = outcome
    /\ report' = IF outcome = "forced" /\ Fault = "CountOnCredit"
                 THEN Cardinality(credited) ELSE requests
    /\ UNCHANGED <<phase, generation, parentBox, childBox, pending, registered,
          stopping, draining, noticed, requests, flushed, counted, credited, reused, control>>

Service ==
    \/ \E c \in Clients: FinishWire(c) \/ Offer(c) \/ Receive(c) \/ Retire(c) \/ Down(c)
    \/ \E t \in Tickets: SendCredit(t)
    \/ AcceptCompletion \/ Reuse \/ SendDrain \/ AcceptDrain \/ Publish \/ Return("graceful")

Next == Live /\ ((~expired /\ (Service \/ RequestStop \/ Expire)) \/ Return("forced"))

\* A full one-slot mailbox may free and refill infinitely often under repeated
\* Drain broadcasts. Retried sends need access to an occasional free slot.
ServiceFairness ==
    /\ \A c \in Clients:
        /\ WF_vars(Live /\ FinishWire(c)) /\ WF_vars(Live /\ Receive(c))
        /\ WF_vars(Live /\ Retire(c)) /\ WF_vars(Live /\ Down(c))
        /\ SF_vars(Live /\ Offer(c))
    /\ \A t \in Tickets: SF_vars(Live /\ SendCredit(t))
    /\ SF_vars(Live /\ SendDrain)
    /\ WF_vars(Live /\ AcceptCompletion) /\ WF_vars(Live /\ AcceptDrain)
    /\ WF_vars(Live /\ Reuse) /\ WF_vars(Live /\ Publish) /\ WF_vars(Live /\ Return("graceful"))

Spec == Init /\ [][Next]_vars
             /\ IF Deadline THEN WF_vars(Live /\ Expire) /\ WF_vars(Live /\ Return("forced"))
                ELSE ServiceFairness

Types ==
    /\ phase \in [Clients -> {"serving", "offering", "waiting", "reported", "retired"}]
    /\ generation \in 1..2 /\ parentBox \in Tickets \cup {Empty, Drain}
    /\ childBox \in [Clients -> Tickets \cup {Empty, App, Drain}]
    /\ pending \subseteq Tickets /\ registered \subseteq Clients /\ noticed \subseteq Clients
    /\ stopping \in BOOLEAN /\ draining \in BOOLEAN /\ expired \in BOOLEAN
    /\ listPresent \in BOOLEAN /\ publications \in 0..1
    /\ result \in {"running", "graceful", "forced"}
    /\ requests \in 0..3 /\ report \in -1..3
    /\ flushed \subseteq Tickets /\ counted \subseteq Tickets
    /\ credited \subseteq Tickets /\ reused \subseteq Tickets

ExactCount == counted \subseteq flushed /\ requests = Cardinality(counted)
CreditOrder == /\ credited \subseteq counted /\ reused \subseteq credited
               /\ \A c \in Clients: phase[c] = "retired" => Ticket(c) \in credited
\* The ordinary messages carry only addresses. Ticket tags expose stale or
\* duplicated credits along the return path without affecting who can receive.
Locations(t) ==
    (IF parentBox = t THEN {"parent inbox"} ELSE {})
    \cup (IF t \in pending THEN {"pending credit"} ELSE {})
    \cup (IF childBox[Owner(t)] = t THEN {"child inbox"} ELSE {})
SingleFlight ==
    \A t \in Tickets:
        LET c == Owner(t) IN
        Cardinality(Locations(t)) = IF phase[c] = "waiting" /\ t = Ticket(c) THEN 1 ELSE 0
DrainPublication == /\ publications \in 0..1
                   /\ (publications > 0 => (draining /\ registered = {} /\ ~listPresent))
ForcedAuthority == result = "forced" => (Deadline /\ expired /\ stopping)
GracefulComplete == result = "graceful" =>
    (publications = 1 /\ draining /\ registered = {} /\ flushed = counted /\ counted = credited
     /\ \A c \in Clients: phase[c] = "retired")
PublishedReport == ~Live => report = Cardinality(counted)
CreditsProgress == \A t \in Tickets: (t \in flushed) ~> (t \in credited)
PatientDrain == stopping ~> (result = "graceful")
DrainProgress == stopping ~> ~Live
=============================================================================
