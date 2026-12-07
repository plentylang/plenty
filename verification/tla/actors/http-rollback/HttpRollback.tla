----------------------------- MODULE HttpRollback -----------------------------
EXTENDS Integers, Sequences, FiniteSets

CONSTANTS Roles, Recovery, CanAbort, SpareRefusal, Fault
Producers == {1, 2}
Capacity == 2
Resume == 0

VARIABLES role, retained, pc, peerBox, sent, received, peerCopyFailed,
          copies, journal, ring, primary, backup, watching, inBackupTurn
vars == <<role, retained, pc, peerBox, sent, received, peerCopyFailed,
          copies, journal, ring, primary, backup, watching, inBackupTurn>>

Reserved == {p \in Producers: copies[p] \in {"reserved", "partial"}}
Used == Len(ring) + Cardinality(Reserved)
Room == Used < Capacity
Contains(m) == \E i \in 1..Len(ring): ring[i] = m
ReturnPC == IF inBackupTurn THEN "finish" ELSE "idle"
RetryPC == IF retained /\ ~primary THEN "send" ELSE "idle"

Init ==
    /\ role \in Roles /\ retained = TRUE /\ pc = "send"
    /\ peerBox = "traffic" /\ sent = 0 /\ received = 0 /\ peerCopyFailed = FALSE
    /\ copies = [p \in Producers |-> "new"] /\ journal = {} /\ ring = <<>>
    /\ primary = FALSE /\ backup = "none" /\ watching = FALSE /\ inBackupTurn = FALSE

\* Two independent senders each copy an allocating application payload into
\* the HTTP actor's heap. Neither the reservation nor a partial copy is mail.
Reserve(p) ==
    /\ copies[p] = "new" /\ Room /\ copies' = [copies EXCEPT ![p] = "reserved"]
    /\ UNCHANGED <<role, retained, pc, peerBox, sent, received, peerCopyFailed,
                   journal, ring, primary, backup, watching, inBackupTurn>>

Allocate(p) ==
    /\ copies[p] = "reserved" /\ copies' = [copies EXCEPT ![p] = "partial"]
    /\ journal' = journal \cup {p}
    /\ UNCHANGED <<role, retained, pc, peerBox, sent, received, peerCopyFailed,
                   ring, primary, backup, watching, inBackupTurn>>

Publish(p) ==
    /\ copies[p] = "partial" /\ copies' = [copies EXCEPT ![p] = "queued"]
    /\ journal' = journal \ {p} /\ ring' = Append(ring, p)
    /\ UNCHANGED <<role, retained, pc, peerBox, sent, received, peerCopyFailed,
                   primary, backup, watching, inBackupTurn>>

Abort(p) ==
    /\ CanAbort /\ copies[p] = "partial" /\ copies' = [copies EXCEPT ![p] = "rolled"]
    /\ journal' = journal \ {p}
    /\ ring' = IF Fault = "GhostMail" THEN Append(ring, p) ELSE ring
    /\ IF watching
       THEN /\ backup' = "due" /\ watching' = FALSE
       ELSE UNCHANGED <<backup, watching>>
    /\ UNCHANGED <<role, retained, pc, peerBox, sent, received, peerCopyFailed, primary, inBackupTurn>>

\* One outgoing CompletedBy or one outgoing credit. A Full response leaves
\* the obligation local. Model at most one transient outgoing copy refusal
\* with room at the peer, independently of local reservation rollback.
TrySend ==
    /\ pc = "send"
    /\ IF peerBox # "empty"
       THEN /\ pc' = "plan" /\ UNCHANGED <<peerBox, retained, sent, peerCopyFailed>>
       ELSE \/ /\ peerBox' = "control" /\ pc' = ReturnPC /\ retained' = FALSE
               /\ sent' = sent + 1 /\ UNCHANGED peerCopyFailed
            \/ /\ SpareRefusal /\ ~peerCopyFailed /\ peerCopyFailed' = TRUE
               /\ pc' = "plan" /\ UNCHANGED <<peerBox, retained, sent>>
    /\ UNCHANGED <<role, received, copies, journal, ring, primary, backup, watching, inBackupTurn>>

PeerTurn ==
    /\ peerBox # "empty" /\ peerBox' = "empty"
    /\ received' = IF peerBox = "control" THEN received + 1 ELSE received
    /\ UNCHANGED <<role, pc, retained, sent, peerCopyFailed, copies, journal,
                   ring, primary, backup, watching, inBackupTurn>>

\* Only the client attempts a shared retry timer. It can fail on every turn.
\* A pre-existing Resume is already eligible, even if the ring is full.
PlanRetry ==
    /\ pc = "plan"
    /\ \/ /\ role = "client" /\ primary' = TRUE /\ pc' = ReturnPC
          /\ UNCHANGED <<ring, backup, watching>>
       \/ /\ UNCHANGED primary
          /\ \/ /\ Contains(Resume) /\ pc' = ReturnPC /\ UNCHANGED <<ring, backup, watching>>
             \/ /\ ~Contains(Resume) /\ Room /\ pc' = ReturnPC /\ ring' = Append(ring, Resume)
                /\ UNCHANGED <<backup, watching>>
             \/ /\ ~Contains(Resume) /\ (~Room \/ SpareRefusal) /\ UNCHANGED ring
                /\ pc' = IF Fault = "LateWatch" THEN "register" ELSE ReturnPC
                /\ CASE Recovery = "dedicated" ->
                         /\ backup' = IF backup = "none" THEN "armed" ELSE backup
                         /\ UNCHANGED watching
                      [] Recovery = "release" -> /\ watching' = (Fault # "LateWatch") /\ UNCHANGED backup
                      [] OTHER -> UNCHANGED <<backup, watching>>
    /\ UNCHANGED <<role, retained, peerBox, sent, received, peerCopyFailed, copies, journal, inBackupTurn>>

OrdinaryTurn ==
    /\ pc = "idle" /\ Len(ring) > 0
    /\ LET m == Head(ring) IN
        /\ ring' = Tail(ring)
        /\ copies' = IF m \in Producers THEN [copies EXCEPT ![m] = "consumed"] ELSE copies
    /\ pc' = RetryPC /\ watching' = FALSE
    /\ UNCHANGED <<role, retained, peerBox, sent, received, peerCopyFailed, journal, primary, backup, inBackupTurn>>

PrimaryTurn ==
    /\ pc = "idle" /\ primary /\ primary' = FALSE
    /\ pc' = IF retained THEN "send" ELSE "idle"
    /\ UNCHANGED <<role, retained, peerBox, sent, received, peerCopyFailed, copies, journal,
                   ring, backup, watching, inBackupTurn>>

BackupDue ==
    /\ backup = "armed" /\ backup' = "due"
    /\ UNCHANGED <<role, retained, pc, peerBox, sent, received, peerCopyFailed,
                   copies, journal, ring, primary, watching, inBackupTurn>>

\* The preallocated record is consumed outside the ordinary ring. Clear it
\* before running the callback and examine the actor's current obligation.
BackupTurn ==
    /\ pc = "idle" /\ backup = "due" /\ Fault # "SkipDispatch" /\ backup' = "none"
    /\ IF Fault = "ThroughRing"
       THEN /\ inBackupTurn' = FALSE
            /\ ring' = IF Room /\ ~Contains(Resume) THEN Append(ring, Resume) ELSE ring
            /\ UNCHANGED pc
       ELSE /\ pc' = IF Fault = "Replay" THEN "send" ELSE RetryPC
            /\ inBackupTurn' = (pc' = "send")
            /\ UNCHANGED ring
    /\ UNCHANGED <<role, retained, peerBox, sent, received, peerCopyFailed,
                   copies, journal, primary, watching>>

FinishBackupTurn ==
    /\ pc = "finish" /\ pc' = "idle" /\ inBackupTurn' = FALSE
    /\ backup' = IF Fault = "ClearRearm" THEN "none" ELSE backup
    /\ UNCHANGED <<role, retained, peerBox, sent, received, peerCopyFailed, copies, journal,
                   ring, primary, watching>>

LateRegistration ==
    /\ pc = "register" /\ pc' = ReturnPC /\ watching' = TRUE
    /\ UNCHANGED <<role, retained, peerBox, sent, received, peerCopyFailed, copies, journal,
                   ring, primary, backup, inBackupTurn>>

CopyStep(p) == Allocate(p) \/ Publish(p) \/ Abort(p)
Next == \/ \E p \in Producers: Reserve(p) \/ CopyStep(p)
        \/ TrySend \/ PeerTurn \/ PlanRetry \/ OrdinaryTurn \/ PrimaryTurn \/ BackupDue \/ BackupTurn \/ FinishBackupTurn \/ LateRegistration
Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A p \in Producers: WF_vars(CopyStep(p))
    /\ WF_vars(TrySend) /\ WF_vars(PeerTurn) /\ WF_vars(PlanRetry)
    /\ WF_vars(OrdinaryTurn) /\ WF_vars(PrimaryTurn) /\ WF_vars(BackupDue) /\ WF_vars(BackupTurn)
    /\ WF_vars(FinishBackupTurn) /\ WF_vars(LateRegistration)

Types ==
    /\ role \in {"client", "acceptor"} /\ pc \in {"idle", "send", "plan", "finish", "register"}
    /\ peerBox \in {"traffic", "control", "empty"} /\ retained \in BOOLEAN
    /\ peerCopyFailed \in BOOLEAN /\ sent \in 0..1 /\ received \in 0..1
    /\ copies \in [Producers -> {"new", "reserved", "partial", "queued", "consumed", "rolled"}]
    /\ journal \subseteq Producers /\ Len(ring) <= Capacity
    /\ \A i \in 1..Len(ring): ring[i] \in Producers \cup {Resume}
    /\ inBackupTurn \in BOOLEAN /\ primary \in BOOLEAN /\ backup \in {"none", "armed", "due"} /\ watching \in BOOLEAN
CopyOwnership ==
    /\ Used <= Capacity /\ journal = {p \in Producers: copies[p] = "partial"}
    /\ \A p \in Producers:
        Cardinality({i \in 1..Len(ring): ring[i] = p}) = IF copies[p] = "queued" THEN 1 ELSE 0
ExactlyOnce == sent \in 0..1 /\ received <= sent /\ (retained = (sent = 0))
LocalTrigger == pc # "idle" \/ primary \/ backup # "none" \/ Len(ring) > 0
\* Even a possibly successful producer cannot help once its reservation is gone.
NoOrphan == retained => (LocalTrigger \/ Reserved # {})
DurableRetry == retained => LocalTrigger
Complete == <> (received = 1)
CopiesSettle == \A p \in Producers: (p \in Reserved) ~> (p \notin Reserved)
=============================================================================
