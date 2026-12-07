------------------------------ MODULE HttpRetry ------------------------------
EXTENDS Integers

CONSTANTS Fault, Churn
Parent == 0
Clients == {1, 2}
Actors == Clients \cup {Parent}
Empty == -1
Resume == -2
Other == -3
Credit == -4
Reserved == -5
Ordinary(m) == m # Empty /\ m # Reserved

VARIABLES phase, childPC, timer, retryHeld, inbox, resuming, pending,
          scan, parentPC, extraUsed, fromResume
vars == <<phase, childPC, timer, retryHeld, inbox, resuming, pending,
          scan, parentPC, extraUsed, fromResume>>

Init ==
    /\ phase = [c \in Clients |-> "offer"]
    /\ childPC = [c \in Clients |-> "try"]
    /\ timer = [c \in Clients |-> "none"] /\ retryHeld = {}
    /\ \E first \in {Resume, Empty}: inbox = [a \in Actors |-> IF a = 1 THEN first ELSE Other]
    /\ resuming = {a \in Actors: inbox[a] = Resume}
    /\ pending = {} /\ scan = {} /\ parentPC = "idle" /\ extraUsed = FALSE /\ fromResume = {}

\* Mark resuming only after a self-send actually succeeds. A committed
\* message (or an eventual publication) already occupies a refused slot.
SelfResume(a, suppress) ==
    IF a \notin resuming /\ inbox[a] = Empty /\ ~suppress
    THEN /\ inbox' = [inbox EXCEPT ![a] = Resume]
         /\ resuming' = resuming \cup {a}
    ELSE UNCHANGED <<inbox, resuming>>

AfterFlush(c) == IF c \in fromResume THEN "drive" ELSE "idle"

TryOffer(c) ==
    /\ childPC[c] = "try" /\ phase[c] = "offer" /\ c \notin retryHeld
    /\ IF inbox[Parent] = Empty
       THEN /\ inbox' = [inbox EXCEPT ![Parent] = c]
            /\ phase' = [phase EXCEPT ![c] = "wait"]
            /\ childPC' = [childPC EXCEPT ![c] = AfterFlush(c)]
       ELSE /\ childPC' = [childPC EXCEPT ![c] = "plan"]
            /\ UNCHANGED <<phase, inbox>>
    /\ UNCHANGED <<timer, retryHeld, resuming, pending, scan, parentPC, extraUsed, fromResume>>

PlanRetry(c) ==
    /\ childPC[c] = "plan" /\ childPC' = [childPC EXCEPT ![c] = AfterFlush(c)]
    /\ \/ /\ timer' = [timer EXCEPT ![c] = "armed"]
          /\ retryHeld' = retryHeld \cup {c}
          /\ UNCHANGED <<inbox, resuming>>
       \/ /\ SelfResume(c, Fault = "SkipFallback")
          /\ UNCHANGED <<timer, retryHeld>>
    /\ UNCHANGED <<phase, pending, scan, parentPC, extraUsed, fromResume>>

TimerDue(c) ==
    /\ timer[c] = "armed" /\ timer' = [timer EXCEPT ![c] = "due"]
    /\ UNCHANGED <<phase, childPC, retryHeld, inbox, resuming, pending, scan, parentPC, extraUsed, fromResume>>

TakeTimer(c) ==
    /\ timer[c] = "due" /\ childPC[c] = "idle" /\ Fault # "SkipDelivery"
    /\ timer' = [timer EXCEPT ![c] = "none"]
    /\ IF Fault = "StaleTimerKey"
       THEN UNCHANGED <<childPC, retryHeld>>
       ELSE /\ retryHeld' = retryHeld \ {c}
            /\ childPC' = [childPC EXCEPT ![c] = "try"]
    /\ UNCHANGED <<phase, inbox, resuming, pending, scan, parentPC, extraUsed, fromResume>>

ChildMail(c) ==
    LET m == inbox[c] IN
    /\ childPC[c] = "idle" /\ Ordinary(m)
    /\ inbox' = [inbox EXCEPT ![c] = Empty]
    /\ resuming' = IF m = Resume THEN resuming \ {c} ELSE resuming
    /\ phase' = IF m = Credit THEN [phase EXCEPT ![c] = "done"] ELSE phase
    /\ IF phase[c] = "offer" /\ c \notin retryHeld /\ ~(m = Other /\ Fault = "SkipChildMail")
       THEN /\ childPC' = [childPC EXCEPT ![c] = "try"]
            /\ fromResume' = IF m = Resume THEN fromResume \cup {c} ELSE fromResume
       ELSE UNCHANGED <<childPC, fromResume>>
    /\ UNCHANGED <<timer, retryHeld, pending, scan, parentPC, extraUsed>>

\* The live client enters drive with the same mail after flush_control has
\* had a chance to queue a replacement. Only the original receipt spends it.
DriveResume(c) ==
    /\ childPC[c] = "drive" /\ childPC' = [childPC EXCEPT ![c] = "idle"]
    /\ fromResume' = fromResume \ {c}
    /\ resuming' = IF Fault = "LateClear" THEN resuming \ {c} ELSE resuming
    /\ UNCHANGED <<phase, timer, retryHeld, inbox, pending, scan, parentPC, extraUsed>>

ParentMail ==
    LET m == inbox[Parent] IN
    /\ parentPC = "idle" /\ Ordinary(m)
    /\ inbox' = [inbox EXCEPT ![Parent] = Empty]
    /\ resuming' = IF m = Resume THEN resuming \ {Parent} ELSE resuming
    /\ pending' = IF m \in Clients THEN pending \cup {m} ELSE pending
    /\ scan' = IF m = Other /\ Fault = "SkipParentMail" THEN {} ELSE pending'
    /\ parentPC' = IF scan' = {} THEN "idle" ELSE "scan"
    /\ UNCHANGED <<phase, childPC, timer, retryHeld, extraUsed, fromResume>>

TryCredit(c) ==
    /\ parentPC = "scan" /\ c \in scan
    /\ scan' = scan \ {c}
    /\ parentPC' = IF scan' = {} THEN "finish" ELSE "scan"
    /\ IF inbox[c] = Empty
       THEN /\ inbox' = [inbox EXCEPT ![c] = Credit] /\ pending' = pending \ {c}
       ELSE UNCHANGED <<inbox, pending>>
    /\ UNCHANGED <<phase, childPC, timer, retryHeld, resuming, extraUsed, fromResume>>

FinishScan ==
    /\ parentPC = "finish" /\ parentPC' = "idle"
    /\ IF pending # {} THEN SelfResume(Parent, Fault = "SkipAcceptorResume")
                       ELSE UNCHANGED <<inbox, resuming>>
    /\ UNCHANGED <<phase, childPC, timer, retryHeld, pending, scan, extraUsed, fromResume>>

\* One unrelated producer reserves an ordinary slot, then publishes mail
\* that reaches the recipient's flush. Churn can repeat at the acceptor.
ReserveOther(a) ==
    /\ (~extraUsed \/ (Churn /\ a = Parent)) /\ inbox[a] = Empty
    /\ inbox' = [inbox EXCEPT ![a] = Reserved] /\ extraUsed' = TRUE
    /\ UNCHANGED <<phase, childPC, timer, retryHeld, resuming, pending, scan, parentPC, fromResume>>

ResolveReservation(a) ==
    /\ inbox[a] = Reserved
    /\ inbox' = [inbox EXCEPT ![a] = Other]
       \/ (Fault = "Rollback" /\ inbox' = [inbox EXCEPT ![a] = Empty])
    /\ UNCHANGED <<phase, childPC, timer, retryHeld, resuming, pending, scan, parentPC, extraUsed, fromResume>>

Next ==
    \/ \E c \in Clients: TryOffer(c) \/ PlanRetry(c) \/ TimerDue(c) \/ TakeTimer(c)
                          \/ ChildMail(c) \/ DriveResume(c) \/ TryCredit(c)
    \/ ParentMail \/ FinishScan
    \/ \E a \in Actors: ReserveOther(a) \/ ResolveReservation(a)

\* Fairness applies to real turns, clocks, and an in-flight producer. No
\* fairness on winning a free slot or spontaneously revisiting a retained item.
Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A c \in Clients:
        /\ WF_vars(TryOffer(c)) /\ WF_vars(PlanRetry(c))
        /\ WF_vars(TimerDue(c)) /\ WF_vars(TakeTimer(c))
        /\ WF_vars(ChildMail(c)) /\ WF_vars(DriveResume(c)) /\ WF_vars(TryCredit(c))
    /\ WF_vars(ParentMail) /\ WF_vars(FinishScan)
    /\ \A a \in Actors: WF_vars(ResolveReservation(a))

Types ==
    /\ phase \in [Clients -> {"offer", "wait", "done"}]
    /\ childPC \in [Clients -> {"idle", "try", "plan", "drive"}]
    /\ timer \in [Clients -> {"none", "armed", "due"}] /\ retryHeld \subseteq Clients
    /\ inbox[Parent] \in Clients \cup {Empty, Other, Resume, Reserved}
    /\ \A c \in Clients: inbox[c] \in {Empty, Credit, Other, Resume, Reserved}
    /\ fromResume \subseteq Clients /\ resuming \subseteq Actors /\ pending \subseteq Clients /\ scan \subseteq pending
    /\ parentPC \in {"idle", "scan", "finish"} /\ extraUsed \in BOOLEAN
ResumeRecorded == resuming = {a \in Actors: inbox[a] = Resume}
OfferTrigger(c) ==
    \/ childPC[c] # "idle"
    \/ IF c \in retryHeld THEN timer[c] \in {"armed", "due"} ELSE inbox[c] # Empty
NoOrphan ==
    /\ \A c \in Clients: phase[c] = "offer" => OfferTrigger(c)
    /\ pending # {} => (parentPC # "idle" \/ inbox[Parent] # Empty)
OfferService == \A c \in Clients: (phase[c] = "offer") ~> (childPC[c] = "try" \/ phase[c] # "offer")
CreditService == \A c \in Clients: (c \in pending) ~> (c \in scan \/ c \notin pending)
Complete == <> (\A c \in Clients: phase[c] = "done")
=============================================================================
