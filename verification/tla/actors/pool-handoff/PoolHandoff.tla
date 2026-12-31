------------------------------ MODULE PoolHandoff ------------------------------
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS Fault, Borrowers, Places, Loans
VARIABLES pc, held, used, lent, connected, idle, free, waiters,
          signals, readable, closing, closer
vars == <<pc, held, used, lent, connected, idle, free, waiters,
          signals, readable, closing, closer>>

\* A ticket names one request, so a late signal cannot reach the next one.
None == <<0, 0>>
Drained == <<0, 1>>
Ticket(b) == <<b, used[b]>>
Range(s) == {s[i] : i \in 1..Len(s)}
Waiting(q) == {i \in 1..Len(q) : q[i].out = "waiting"}
Least(s) == CHOOSE i \in s : \A j \in s : i <= j
Greatest(s) == CHOOSE i \in s : \A j \in s : i >= j
Mine(b) == {i \in 1..Len(waiters) : waiters[i].ticket = Ticket(b)}
Removed(q, t) == SelectSeq(q, LAMBDA x : x.ticket # t)
Outstanding(l, q) == {p \in Places : l[p] # None} # {} \/ q # <<>>

Init ==
    /\ pc = [b \in Borrowers |-> "want"]
    /\ held = [b \in Borrowers |-> 0]
    /\ used = [b \in Borrowers |-> 1]
    /\ lent = [p \in Places |-> None]
    /\ connected = {}
    /\ idle = <<>>
    /\ free = Places
    /\ waiters = <<>>
    /\ signals = {}
    /\ readable = {}
    /\ closing = FALSE
    /\ closer = "open"

\* Every step on the pool ends here: a closing pool with nothing outstanding
\* has its closer signalled after the lock is released.
Settle(l, q, more) ==
    /\ lent' = l
    /\ waiters' = q
    /\ signals' = signals \cup more
        \cup (IF closing /\ ~Outstanding(l, q) THEN {Drained} ELSE {})

\* `give_back`: place p goes to the longest waiter, or becomes idle or free.
\* q is the queue after the caller has left it.
GiveBack(p, q, keep) ==
    LET open == keep /\ ~closing /\ p \in connected
        next == IF Fault = "Overtaken" THEN {} ELSE Waiting(q)
    IN /\ connected' = IF open THEN connected ELSE connected \ {p}
       /\ IF next # {}
          THEN LET i == IF Fault = "NewestFirst" THEN Greatest(next) ELSE Least(next)
               IN /\ Settle([lent EXCEPT ![p] = q[i].ticket],
                            [q EXCEPT ![i] = [ticket |-> q[i].ticket, out |-> "granted", place |-> p]],
                            IF Fault = "GrantUnsignalled" THEN {} ELSE {q[i].ticket})
                  /\ UNCHANGED <<idle, free>>
          ELSE /\ Settle([lent EXCEPT ![p] = None], q, {})
               /\ idle' = IF open THEN Append(idle, p) ELSE idle
               /\ free' = IF open THEN free ELSE free \cup {p}

\* `leave`: a waiter goes, and a place it was granted goes on.
Leave(b) ==
    LET w == waiters[Least(Mine(b))]
        q == Removed(waiters, Ticket(b))
    IN IF w.out = "granted" /\ Fault # "GrantLost"
       THEN GiveBack(w.place, q, TRUE)
       ELSE Settle(lent, q, {}) /\ UNCHANGED <<connected, idle, free>>

\* The borrower is done with this request and may make another.
Then(b, to) ==
    /\ pc' = [pc EXCEPT ![b] = to]
    /\ used' = IF to = "want" THEN [used EXCEPT ![b] = @ + 1] ELSE used
After(b) == IF used[b] < Loans THEN "want" ELSE "done"

Take(b, p) ==
    /\ held' = [held EXCEPT ![b] = p]
    /\ pc' = [pc EXCEPT ![b] = "held"]
    /\ UNCHANGED used

\* `acquire`, called first, after its event became readable, and once more
\* after its deadline passed.
Acquire(b) ==
    /\ \/ pc[b] \in {"want", "late"}
       \/ pc[b] = "wait" /\ Ticket(b) \in readable
    /\ IF Mine(b) # {}
       THEN LET w == waiters[Least(Mine(b))]
            IN CASE w.out = "waiting" ->
                    /\ pc' = [pc EXCEPT ![b] = IF pc[b] = "late" THEN "leave" ELSE "wait"]
                    /\ UNCHANGED <<held, used, lent, connected, idle, free, waiters, signals>>
                 [] w.out = "granted" /\ ~closing ->
                    /\ Take(b, w.place)
                    /\ Settle(lent, Removed(waiters, Ticket(b)), {})
                    /\ UNCHANGED <<connected, idle, free>>
                 [] OTHER -> Leave(b) /\ Then(b, "done") /\ UNCHANGED held
       ELSE IF closing
       THEN /\ Then(b, "done")
            /\ UNCHANGED <<held, lent, connected, idle, free, waiters, signals>>
       ELSE IF idle # <<>> \/ free # {}
       THEN LET p == IF idle # <<>> THEN idle[Len(idle)] ELSE Least(free)
            IN /\ Take(b, p)
               /\ Settle([lent EXCEPT ![p] = Ticket(b)], waiters, {})
               /\ idle' = IF idle # <<>> THEN SubSeq(idle, 1, Len(idle) - 1) ELSE idle
               /\ free' = free \ {p}
               /\ UNCHANGED connected
       ELSE /\ pc' = [pc EXCEPT ![b] = "wait"]
            /\ Settle(lent, Append(waiters, [ticket |-> Ticket(b), out |-> "waiting", place |-> 0]), {})
            /\ UNCHANGED <<held, used, connected, idle, free>>
    /\ UNCHANGED <<readable, closing, closer>>

Timeout(b) ==
    /\ pc[b] = "wait" /\ pc' = [pc EXCEPT ![b] = "late"]
    /\ UNCHANGED <<held, used, lent, connected, idle, free, waiters, signals, readable, closing, closer>>

Cancel(b) ==
    /\ pc[b] = "wait" /\ pc' = [pc EXCEPT ![b] = "leave"]
    /\ UNCHANGED <<held, used, lent, connected, idle, free, waiters, signals, readable, closing, closer>>

GiveUp(b) ==
    /\ pc[b] = "leave" /\ Leave(b) /\ Then(b, After(b))
    /\ UNCHANGED <<held, readable, closing, closer>>

Connect(b) ==
    /\ pc[b] = "held" /\ held[b] \notin connected /\ ~closing
    /\ connected' = connected \cup {held[b]}
    /\ UNCHANGED <<pc, held, used, lent, idle, free, waiters, signals, readable, closing, closer>>

\* `replace`: the idle check failed. The loan moves to another idle connection.
Replace(b) ==
    /\ pc[b] = "held" /\ held[b] \in connected
    /\ connected' = connected \ {held[b]}
    /\ IF idle = <<>> THEN UNCHANGED <<held, lent, idle, free>>
       ELSE LET p == idle[Len(idle)]
            IN /\ held' = [held EXCEPT ![b] = p]
               /\ lent' = [lent EXCEPT ![held[b]] = None, ![p] = Ticket(b)]
               /\ idle' = SubSeq(idle, 1, Len(idle) - 1)
               /\ free' = free \cup {held[b]}
    /\ UNCHANGED <<pc, used, waiters, signals, readable, closing, closer>>

Return(b, keep) ==
    /\ pc[b] = "held" /\ GiveBack(held[b], waiters, keep) /\ Then(b, After(b))
    /\ held' = [held EXCEPT ![b] = 0]
    /\ UNCHANGED <<readable, closing, closer>>

\* The actor was killed or trapped: `reclaim` takes back what it had.
Die(b) ==
    /\ pc[b] \in {"wait", "late", "leave", "held"}
    /\ IF pc[b] = "held" THEN GiveBack(held[b], waiters, FALSE)
       ELSE IF Fault = "WaiterForgotten" THEN UNCHANGED <<lent, connected, idle, free, waiters, signals>>
       ELSE Leave(b)
    /\ held' = [held EXCEPT ![b] = 0]
    /\ Then(b, "dead")
    /\ UNCHANGED <<readable, closing, closer>>

\* A thread writes to an event after it has released the lock.
Signal(t) ==
    /\ t \in signals
    /\ signals' = signals \ {t}
    /\ readable' = readable \cup {t}
    /\ UNCHANGED <<pc, held, used, lent, connected, idle, free, waiters, closing, closer>>

Expire ==
    /\ idle # <<>>
    /\ connected' = connected \ {idle[1]}
    /\ free' = free \cup {idle[1]}
    /\ idle' = Tail(idle)

ExpireIdle ==
    /\ ~closing /\ Expire
    /\ UNCHANGED <<pc, held, used, lent, waiters, signals, readable, closing, closer>>

\* `close` marks the waiters in one step and signals them one by one.
Close ==
    /\ closer = "open" /\ closer' = "tell" /\ closing' = TRUE
    /\ waiters' = [i \in 1..Len(waiters) |->
        IF waiters[i].out = "waiting" /\ Fault # "CloseForgotten"
        THEN [waiters[i] EXCEPT !.out = "closed"] ELSE waiters[i]]
    /\ signals' = signals \cup (IF Outstanding(lent, waiters) THEN {} ELSE {Drained})
    /\ UNCHANGED <<pc, held, used, lent, connected, idle, free, readable>>

Tell ==
    /\ closer = "tell"
    /\ LET untold == {i \in 1..Len(waiters) : waiters[i].out = "closed"}
       IN IF untold # {}
          THEN /\ waiters' = [waiters EXCEPT ![Least(untold)].out = "told"]
               /\ signals' = signals \cup {waiters[Least(untold)].ticket}
               /\ UNCHANGED closer
          ELSE closer' = "drop" /\ UNCHANGED <<waiters, signals>>
    /\ UNCHANGED <<pc, held, used, lent, connected, idle, free, readable, closing>>

DropIdle ==
    /\ closer = "drop"
    /\ IF idle # <<>> THEN Expire /\ UNCHANGED closer
       ELSE closer' = "drain" /\ UNCHANGED <<connected, idle, free>>
    /\ UNCHANGED <<pc, held, used, lent, waiters, signals, readable, closing>>

Finish ==
    /\ closer = "drain" /\ Drained \in readable
    /\ closer' = "done"
    /\ UNCHANGED <<pc, held, used, lent, connected, idle, free, waiters, signals, readable, closing>>

Step(b) == Acquire(b) \/ GiveUp(b) \/ \E keep \in BOOLEAN : Return(b, keep)
Closer == Tell \/ DropIdle \/ Finish
Next ==
    \/ \E b \in Borrowers : Step(b) \/ Timeout(b) \/ Cancel(b) \/ Connect(b) \/ Replace(b) \/ Die(b)
    \/ \E t \in signals : Signal(t)
    \/ ExpireIdle \/ Close \/ Closer

\* Threads finish what they have begun. No deadline need ever pass, and nothing
\* here obliges a borrower to return its loan.
Tickets == (Borrowers \X (1..Loans)) \cup {Drained}
KeptLoans ==
    /\ Init /\ [][Next]_vars
    /\ \A b \in Borrowers : WF_vars(Acquire(b)) /\ WF_vars(GiveUp(b))
    /\ \A t \in Tickets : WF_vars(Signal(t))
    /\ WF_vars(Closer)
\* A borrower uses a loan for a finite time.
Spec == KeptLoans /\ \A b \in Borrowers : WF_vars(\E keep \in BOOLEAN : Return(b, keep))

Granted(p) == {i \in 1..Len(waiters) : waiters[i].out = "granted" /\ waiters[i].place = p}
Holders(p) == {b \in Borrowers : held[b] = p}

\* Each place is free, idle or lent, and a lent one has one user or is
\* granted to one waiter.
PlacesConserved ==
    \A p \in Places :
        /\ Cardinality(Holders(p)) + Cardinality(Granted(p))
            + (IF p \in free THEN 1 ELSE 0)
            + Cardinality({i \in 1..Len(idle) : idle[i] = p}) = 1
        /\ (lent[p] = None) = (p \in free \cup Range(idle))
        /\ \A b \in Holders(p) : lent[p] = Ticket(b)
        /\ \A i \in Granted(p) : lent[p] = waiters[i].ticket
        /\ p \in Range(idle) => p \in connected
        /\ p \in free => p \notin connected

NoWaitBesidePlace == Waiting(waiters) # {} => idle = <<>> /\ free = {}
OldestFirst ==
    \A i, j \in 1..Len(waiters) :
        i < j /\ waiters[j].out = "granted" => waiters[i].out # "waiting"
WaitersPresent ==
    \A i \in 1..Len(waiters) :
        \E b \in Borrowers : waiters[i].ticket = Ticket(b) /\ pc[b] \in {"wait", "late", "leave"}
\* A wait that ends has a reason. A readable event never makes its owner spin.
NoEmptyWake == \A i \in Waiting(waiters) : waiters[i].ticket \notin readable
FinishedEmpty == closer = "done" => free = Places /\ waiters = <<>>

Served == \A b \in Borrowers : (pc[b] = "wait") ~> (pc[b] # "wait")
\* Closing ends a wait even if every borrower keeps its loan.
CloseWakes == \A b \in Borrowers : (closing /\ pc[b] = "wait") ~> (pc[b] # "wait")
CloseCompletes == closing ~> (closer = "done")
================================================================================
