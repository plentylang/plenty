------------------------------ MODULE ChildHandoff ------------------------------
EXTENDS Naturals, FiniteSets

CONSTANT Mutation
ASSUME Mutation \in {"none", "enqueueEarly", "retainRoot", "ackDuringHook",
                    "staleWakeOwner", "ackBeforeReap", "skipClose", "omitTicket", "skipHookResult"}

VARIABLES workers, stage, child, heap
vars == <<workers, stage, child, heap>>
Homes == {"parent", "home"}
ParentOwns == workers.parent \in {"callback", "parked", "hook", "built", "drop"}
HomeOwns == workers.home \in {"turn", "drop"}
Busy(w) == IF w = "parent" THEN workers.parent \notin {"parked", "idle"}
           ELSE workers.home # "idle"
Deferred(w) == heap.life = "deferred" /\ heap.owner = w

\* Begin just after a parent callback's spawn request has been admitted.
Init ==
    /\ workers = [parent |-> "callback", home |-> "idle"]
    /\ stage = [mode |-> "run", ack |-> {}]
    /\ child = [slot |-> FALSE, ticket |-> "constructing", mail |-> FALSE,
                 hookSucceeded |-> FALSE, published |-> FALSE, started |-> FALSE, parentRetired |-> FALSE]
    /\ heap = [life |-> "mapped", owner |-> "parent", wakeOwner |-> "parent",
                pin |-> "unused", signal |-> {}, acquired |-> FALSE,
                retiredBy |-> [w \in Homes |-> 0], closedBy |-> [w \in Homes |-> 0]]

\* A suspended parent retains its construction request. A successful callback
\* enters its synchronous hook within the same dispatch, even if pause arrived.
ParentCallback ==
    /\ workers.parent = "callback"
    /\ \E next \in {"parked", "hook", "drop"} :
        /\ workers' = [workers EXCEPT !.parent = next]
        /\ child' = [child EXCEPT !.parentRetired = (next = "drop")]
    /\ UNCHANGED <<stage, heap>>
ResumeParent ==
    /\ stage.mode = "run" /\ workers.parent = "parked"
    /\ workers' = [workers EXCEPT !.parent = "callback"]
    /\ UNCHANGED <<stage, child, heap>>

AcquireResource ==
    /\ workers.parent = "hook" /\ ~heap.acquired
    /\ heap' = [heap EXCEPT !.acquired = TRUE]
    /\ UNCHANGED <<workers, stage, child>>
HookReturns ==
    /\ workers.parent = "hook"
    /\ \E next \in {"built", "drop"} :
        /\ workers' = [workers EXCEPT !.parent = next]
        /\ child' = [child EXCEPT !.hookSucceeded = (next = "built")]
    /\ UNCHANGED <<stage, heap>>
\* Pre-publication failure, including a withdrawn home or rejected native
\* handoff. A constructed node still belongs to the constructor on this path.
Reject ==
    /\ workers.parent = "built"
    /\ workers' = [workers EXCEPT !.parent = "drop"]
    /\ UNCHANGED <<stage, child, heap>>
Publish ==
    /\ workers.parent = "built" \/ (Mutation = "skipHookResult" /\ workers.parent = "hook")
    /\ workers' = [workers EXCEPT !.parent = IF Mutation = "retainRoot" THEN "drop" ELSE "return"]
    /\ child' = [child EXCEPT !.slot = TRUE, !.published = TRUE,
                       !.ticket = IF Mutation = "omitTicket" THEN "quiet" ELSE "queued"]
    /\ heap' = [heap EXCEPT !.owner = "home", !.wakeOwner =
                    IF Mutation = "staleWakeOwner" THEN @ ELSE "home"]
    /\ UNCHANGED stage
ReturnParent ==
    /\ workers.parent = "return"
    /\ workers' = [workers EXCEPT !.parent = "idle"]
    /\ UNCHANGED <<stage, child, heap>>
ParentRetires ==
    /\ workers.parent = "idle" /\ ~child.parentRetired /\ stage.mode = "run"
    /\ child' = [child EXCEPT !.parentRetired = TRUE]
    /\ UNCHANGED <<workers, stage, heap>>

\* One bounded early message; separate from the optional outstanding copy pin.
EarlyMail ==
    /\ child.ticket = "constructing" /\ ~child.mail /\ stage.mode = "run"
    /\ child' = [child EXCEPT !.mail = TRUE,
                    !.ticket = IF Mutation = "enqueueEarly" THEN "queued" ELSE @]
    /\ UNCHANGED <<workers, stage, heap>>

\* next_ticket claims under the directory lock; dispatch then separately takes
\* the node out of the route table. A claimed ticket can enter after a pause.
TakeTicket ==
    /\ stage.mode = "run" /\ workers.home = "idle" /\ child.ticket = "queued"
    /\ workers' = [workers EXCEPT !.home = "claimed"]
    /\ child' = [child EXCEPT !.ticket = "taken"]
    /\ UNCHANGED <<stage, heap>>
Enter ==
    /\ workers.home = "claimed" /\ child.slot
    /\ workers' = [workers EXCEPT !.home = "turn"]
    /\ child' = [child EXCEPT !.slot = FALSE, !.started = TRUE]
    /\ UNCHANGED <<stage, heap>>
FinishTurn ==
    /\ workers.home = "turn"
    /\ \E keep \in BOOLEAN :
        /\ workers' = [workers EXCEPT !.home = IF keep THEN "idle" ELSE "drop"]
        /\ child' = [child EXCEPT !.slot = keep, !.ticket = "quiet"]
    /\ UNCHANGED <<stage, heap>>

\* One admitted, bounded structural copy. Releasing a closed lifetime posts a
\* durable wake to the owner recorded in the native physical lifetime.
Pin ==
    /\ heap.pin = "unused" /\ heap.life = "mapped" /\ stage.mode \in {"run", "pausing"}
    /\ heap' = [heap EXCEPT !.pin = "held"]
    /\ UNCHANGED <<workers, stage, child>>
Unpin ==
    /\ heap.pin = "held"
    /\ heap' = [heap EXCEPT !.pin = "released", !.signal =
                        IF heap.life = "deferred" THEN {heap.wakeOwner} ELSE @]
    /\ UNCHANGED <<workers, stage, child>>

\* Count root retirement and the disposal of one optional heap-tracked
\* resource. The modeled resource survives to discard (e.g. a trapped hook).
CloseCount(w) == IF heap.acquired /\ Mutation # "skipClose"
                 THEN [heap.closedBy EXCEPT ![w] = @ + 1] ELSE heap.closedBy
Retire(w) ==
    /\ workers[w] = "drop"
    /\ workers' = [workers EXCEPT ![w] = IF w = "parent" THEN "return" ELSE "idle"]
    /\ child' = [child EXCEPT !.ticket = "closed", !.mail = FALSE]
    /\ heap' = [heap EXCEPT !.retiredBy[w] = @ + 1,
                 !.life = IF heap.pin = "held" THEN "deferred" ELSE "free",
                 !.closedBy = IF heap.pin = "held" THEN @ ELSE CloseCount(w)]
    /\ UNCHANGED stage
Reap(w) ==
    /\ Deferred(w) /\ heap.pin = "released" /\ w \in heap.signal
    /\ heap' = [heap EXCEPT !.life = "free", !.signal = {}, !.closedBy = CloseCount(w)]
    /\ UNCHANGED <<workers, stage, child>>

\* Cancellation seals this epoch. The controller waits for acks from both
\* scheduler stacks; it may subsequently resume or issue shutdown commands.
Cancel ==
    /\ stage.mode = "run"
    /\ stage' = [stage EXCEPT !.mode = "pausing"]
    /\ UNCHANGED <<workers, child, heap>>
AckPause(w) ==
    /\ stage.mode = "pausing" /\ w \notin stage.ack /\ ~Deferred(w)
    /\ ~Busy(w) \/ (Mutation = "ackDuringHook" /\ w = "parent" /\ workers.parent = "hook")
    /\ stage' = [stage EXCEPT !.ack = @ \cup {w}]
    /\ UNCHANGED <<workers, child, heap>>
AfterPause ==
    /\ stage.mode = "pausing" /\ stage.ack = Homes
    /\ \E next \in {"run", "clear"} : stage' = [mode |-> next, ack |-> {}]
    /\ UNCHANGED <<workers, child, heap>>
ClearRoot(w) ==
    /\ stage.mode = "clear"
    /\ IF w = "parent" THEN workers.parent = "parked" ELSE child.slot
    /\ workers' = [workers EXCEPT ![w] = "drop"]
    /\ child' = IF w = "home" THEN [child EXCEPT !.slot = FALSE, !.ticket = "quiet"]
                 ELSE child
    /\ UNCHANGED <<stage, heap>>
AckClear(w) ==
    /\ stage.mode = "clear" /\ w \notin stage.ack /\ workers[w] = "idle"
    /\ w # "home" \/ ~child.slot
    /\ ~Deferred(w) \/ Mutation = "ackBeforeReap"
    /\ stage' = [stage EXCEPT !.ack = @ \cup {w}]
    /\ UNCHANGED <<workers, child, heap>>
Complete ==
    /\ stage.mode = "clear" /\ stage.ack = Homes
    /\ stage' = [stage EXCEPT !.mode = "done"]
    /\ UNCHANGED <<workers, child, heap>>

ParentStep == ParentCallback \/ HookReturns \/ Reject \/ Publish \/ ReturnParent \/ Retire("parent")
HomeStep == Enter \/ FinishTurn \/ Retire("home")
Clear(w) == ClearRoot(w) \/ AckClear(w)
Next == ParentStep \/ HomeStep \/ ResumeParent \/ AcquireResource \/ EarlyMail \/ Pin \/ Unpin
        \/ TakeTicket \/ ParentRetires \/ Cancel \/ AfterPause \/ Complete
        \/ (\E w \in Homes : Clear(w) \/ AckPause(w) \/ Reap(w))
Spec == Init /\ [][Next]_vars /\ WF_vars(ParentStep) /\ WF_vars(HomeStep) /\ WF_vars(Unpin)
        /\ WF_vars(TakeTicket) /\ WF_vars(Complete) /\ (\A w \in Homes : WF_vars(Reap(w))
                                     /\ WF_vars(AckPause(w)) /\ WF_vars(Clear(w)))

TypeOK ==
    /\ workers \in [parent: {"callback", "parked", "hook", "built", "drop", "return", "idle"},
                    home: {"idle", "claimed", "turn", "drop"}]
    /\ stage \in [mode: {"run", "pausing", "clear", "done"}, ack: SUBSET Homes]
    /\ child \in [slot: BOOLEAN, ticket: {"constructing", "queued", "taken", "quiet", "closed"},
                  mail: BOOLEAN, hookSucceeded: BOOLEAN, published: BOOLEAN,
                  started: BOOLEAN, parentRetired: BOOLEAN]
    /\ heap \in [life: {"mapped", "deferred", "free"}, owner: Homes, wakeOwner: Homes,
                 pin: {"unused", "held", "released"}, signal: SUBSET Homes, acquired: BOOLEAN,
                 retiredBy: [Homes -> 0..1], closedBy: [Homes -> 0..1]]

\* Count real locations independently from the native owner and the heap's
\* deferred-retirement bit. A claimed ticket still leaves its node in slot.
Locations == {s \in {"parent", "table", "home"} :
    CASE s = "parent" -> ParentOwns [] s = "table" -> child.slot [] OTHER -> HomeOwns}
OneCustodian == Cardinality(Locations) = (IF heap.life = "mapped" THEN 1 ELSE 0)
RightOwner == /\ ParentOwns => heap.owner = "parent"
              /\ (HomeOwns \/ child.slot) => heap.owner = "home"
              /\ child.published = (heap.owner = "home")
HookBeforeHandoff == (child.published \/ child.started) => child.hookSucceeded
DispatchSafe == /\ child.ticket \in {"queued", "taken"} => child.published /\ heap.owner = "home"
                /\ workers.home = "claimed" => child.slot
                /\ child.started => child.published
AckSafe ==
    \A w \in stage.ack :
        /\ ~Busy(w) /\ ~Deferred(w)
        /\ stage.mode \in {"clear", "done"} =>
            (workers[w] = "idle" /\ (w = "home" => ~child.slot))
Disposal ==
    /\ heap.retiredBy[heap.owner] = (IF heap.life = "mapped" THEN 0 ELSE 1)
    /\ heap.closedBy[heap.owner] = (IF heap.acquired /\ heap.life = "free" THEN 1 ELSE 0)
    /\ \A w \in Homes \ {heap.owner} : heap.retiredBy[w] = 0 /\ heap.closedBy[w] = 0
    /\ heap.life = "free" => heap.pin # "held"
ShutdownClean == stage.mode = "done" => heap.life = "free" /\ Locations = {}
FirstTurnServed == (<>[](stage.mode = "run")) => (child.published ~> child.started)
FailureReclaims == ((workers.parent = "drop") \/ (workers.home = "drop")) ~> heap.life = "free"
ShutdownCompletes == stage.mode = "clear" ~> stage.mode = "done"
PauseCompletes == stage.mode = "pausing" ~> stage.ack = Homes
=============================================================================
