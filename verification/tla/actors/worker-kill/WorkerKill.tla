------------------------------ MODULE WorkerKill ------------------------------
EXTENDS Naturals, Sequences, FiniteSets

CONSTANT Fault
VARIABLES pc, turn, victim, local, queue, kills, changed, armed, wake,
          running, live, killed, mail
vars == <<pc, turn, victim, local, queue, kills, changed, armed, wake,
          running, live, killed, mail>>

Workers == {"near", "far"}
Actors == {"spinner", "parked", "remote"}
Home(a) == IF a = "remote" THEN "far" ELSE "near"
Range(s) == {s[i] : i \in 1..Len(s)}
Without(s, a) == SelectSeq(s, LAMBDA x : x # a)
Epoch == running /\ live # {}

\* The spinner yields at every checkpoint. The others wait for mail.
Init ==
    /\ pc = [w \in Workers |-> "top"]
    /\ turn = [w \in Workers |-> "none"]
    /\ victim = [w \in Workers |-> "none"]
    /\ local = [w \in Workers |-> <<>>]
    /\ queue = [w \in Workers |-> IF w = "near" THEN <<"spinner">> ELSE <<>>]
    /\ kills = [w \in Workers |-> <<>>]
    /\ changed = [w \in Workers |-> TRUE]
    /\ armed = [w \in Workers |-> FALSE]
    /\ wake = [w \in Workers |-> FALSE]
    /\ running = TRUE
    /\ live = Actors
    /\ killed = {}
    /\ mail = {}

HasTicket(a) == \E w \in Workers : a \in Range(local[w]) \cup Range(queue[w]) \cup {turn[w]}

\* Requests from any thread. Each holds the directory lock.

Kill(a) ==
    /\ a \in live /\ a \notin killed
    /\ killed' = killed \cup {a}
    /\ LET w == Home(a)
       IN /\ kills' = [kills EXCEPT ![w] = <<a>> \o @]
          /\ changed' = [changed EXCEPT ![w] = @ \/ Fault # "KillUnflagged"]
          /\ wake' = [wake EXCEPT ![w] = @ \/ (armed[w] /\ Fault # "KillUnsignalled")]
    /\ UNCHANGED <<pc, turn, victim, local, queue, armed, running, live, mail>>

Send(a) ==
    /\ a \in live /\ a \notin mail
    /\ mail' = mail \cup {a}
    /\ LET w == Home(a)
       IN IF HasTicket(a) THEN UNCHANGED <<queue, changed, wake>>
          ELSE /\ queue' = [queue EXCEPT ![w] = Append(@, a)]
               /\ changed' = [changed EXCEPT ![w] = TRUE]
               /\ wake' = [wake EXCEPT ![w] = @ \/ armed[w]]
    /\ UNCHANGED <<pc, turn, victim, local, kills, armed, running, live, killed>>

Pause ==
    /\ running /\ running' = FALSE
    /\ changed' = [w \in Workers |-> TRUE]
    /\ wake' = [w \in Workers |-> wake[w] \/ armed[w]]
    /\ UNCHANGED <<pc, turn, victim, local, queue, kills, armed, live, killed, mail>>

Resume ==
    /\ ~running /\ \A w \in Workers : pc[w] = "out"
    /\ running' = TRUE
    /\ changed' = [w \in Workers |-> TRUE]
    /\ pc' = [w \in Workers |-> "top"]
    /\ UNCHANGED <<turn, victim, local, queue, kills, armed, wake, live, killed, mail>>

\* The home's loop, one action for each critical section or unlocked step.

\* The first locked section, which a worker with local tickets skips unless
\* its change flag is set.
Top(w) ==
    /\ pc[w] = "top"
    /\ IF local[w] = <<>> \/ changed[w]
       THEN IF ~Epoch
            THEN pc' = [pc EXCEPT ![w] = "second"] /\ UNCHANGED <<victim, kills>>
            ELSE IF kills[w] = <<>>
                 THEN pc' = [pc EXCEPT ![w] = "collect"] /\ UNCHANGED <<victim, kills>>
                 ELSE /\ pc' = [pc EXCEPT ![w] = "end"]
                      /\ victim' = [victim EXCEPT ![w] = Head(kills[w])]
                      /\ kills' = [kills EXCEPT ![w] = Tail(@)]
       ELSE pc' = [pc EXCEPT ![w] = "collect"] /\ UNCHANGED <<victim, kills>>
    /\ UNCHANGED <<turn, local, queue, changed, armed, wake, running, live, killed, mail>>

\* An exit may be the last one, and then every sleeper must leave the epoch.
WakeAfter(left) ==
    [w \in Workers |-> wake[w] \/ (left = {} /\ running /\ armed[w] /\ Fault # "LastExitUnsignalled")]

End(w) ==
    /\ pc[w] = "end"
    /\ LET a == victim[w]
       IN /\ local' = [local EXCEPT ![w] = IF Fault = "TicketKept" THEN @ ELSE Without(@, a)]
          /\ queue' = [queue EXCEPT ![w] = Without(@, a)]
          /\ live' = live \ {a}
          /\ mail' = mail \ {a}
          /\ wake' = WakeAfter(live \ {a})
    /\ victim' = [victim EXCEPT ![w] = "none"]
    /\ pc' = [pc EXCEPT ![w] = "top"]
    /\ UNCHANGED <<turn, kills, changed, armed, running, killed>>

Start(w, tickets) ==
    /\ turn' = [turn EXCEPT ![w] = Head(tickets)]
    /\ local' = [local EXCEPT ![w] = Tail(tickets)]
    /\ mail' = mail \ {Head(tickets)}
    /\ pc' = [pc EXCEPT ![w] = "turn"]

\* Without a change the next local ticket runs with no second lock.
Collect(w) ==
    /\ pc[w] = "collect"
    /\ IF local[w] # <<>> /\ ~changed[w]
       THEN Start(w, local[w])
       ELSE pc' = [pc EXCEPT ![w] = "second"] /\ UNCHANGED <<turn, local, mail>>
    /\ UNCHANGED <<victim, queue, kills, changed, armed, wake, running, live, killed>>

\* `fill` empties the queue into the local ring and settles the change flag.
Settled(w) == kills[w] # <<>> /\ Fault # "FlagCleared"

\* The second locked section goes back for a kill. Otherwise it takes a ticket,
\* or arms the sleep if there is none, or leaves the epoch.
Second(w) ==
    /\ pc[w] = "second"
    /\ IF ~Epoch
       THEN /\ pc' = [pc EXCEPT ![w] = "out"]
            /\ queue' = [queue EXCEPT ![w] = local[w] \o @]
            /\ local' = [local EXCEPT ![w] = <<>>]
            /\ UNCHANGED <<turn, mail, changed, armed>>
       ELSE LET tickets == local[w] \o queue[w]
                missed == kills[w] # <<>> /\ Fault # "ArmUnchecked"
            IN IF missed /\ (Fault # "KillAfterTickets" \/ tickets = <<>>)
               THEN /\ pc' = [pc EXCEPT ![w] = "top"]
                    /\ UNCHANGED <<turn, local, queue, mail, changed, armed>>
               ELSE /\ queue' = [queue EXCEPT ![w] = <<>>]
                    /\ changed' = [changed EXCEPT ![w] = Settled(w)]
                    /\ IF tickets # <<>>
                       THEN Start(w, tickets) /\ UNCHANGED armed
                       ELSE /\ pc' = [pc EXCEPT ![w] = "poll"]
                            /\ armed' = [armed EXCEPT ![w] = TRUE]
                            /\ UNCHANGED <<turn, local, mail>>
    /\ UNCHANGED <<victim, kills, wake, running, live, killed>>

Poll(w) ==
    /\ pc[w] = "poll" /\ wake[w]
    /\ wake' = [wake EXCEPT ![w] = FALSE]
    /\ pc' = [pc EXCEPT ![w] = "disarm"]
    /\ UNCHANGED <<turn, victim, local, queue, kills, changed, armed, running, live, killed, mail>>

Disarm(w) ==
    /\ pc[w] = "disarm"
    /\ armed' = [armed EXCEPT ![w] = FALSE]
    /\ pc' = [pc EXCEPT ![w] = "top"]
    /\ UNCHANGED <<turn, victim, local, queue, kills, changed, wake, running, live, killed, mail>>

\* A yielded ticket stays local while nothing has changed. Otherwise the lock
\* first imports earlier arrivals, or returns the ticket during a pause.
Yield(w) ==
    /\ pc[w] = "turn" /\ turn[w] = "spinner"
    /\ IF ~changed[w]
       THEN local' = [local EXCEPT ![w] = Append(@, turn[w])] /\ UNCHANGED <<queue, changed>>
       ELSE IF running
            THEN /\ local' = [local EXCEPT ![w] = Append(@ \o queue[w], turn[w])]
                 /\ queue' = [queue EXCEPT ![w] = <<>>]
                 /\ changed' = [changed EXCEPT ![w] = Settled(w)]
            ELSE /\ queue' = [queue EXCEPT ![w] = Append(@, turn[w])]
                 /\ UNCHANGED <<local, changed>>
    /\ turn' = [turn EXCEPT ![w] = "none"]
    /\ pc' = [pc EXCEPT ![w] = "top"]
    /\ UNCHANGED <<victim, kills, armed, wake, running, live, killed, mail>>

Park(w) ==
    /\ pc[w] = "turn" /\ turn[w] # "spinner"
    /\ LET again == turn[w] \in mail
       IN /\ queue' = [queue EXCEPT ![w] = IF again THEN Append(@, turn[w]) ELSE @]
          /\ changed' = [changed EXCEPT ![w] = @ \/ again]
    /\ turn' = [turn EXCEPT ![w] = "none"]
    /\ pc' = [pc EXCEPT ![w] = "top"]
    /\ UNCHANGED <<victim, local, kills, armed, wake, running, live, killed, mail>>

\* An actor that ends by itself leaves the kill list before its slot is reused.
Stop(w) ==
    /\ pc[w] = "turn"
    /\ LET a == turn[w]
       IN /\ kills' = [kills EXCEPT ![w] = IF Fault = "LinkKept" THEN @ ELSE Without(@, a)]
          /\ live' = live \ {a}
          /\ mail' = mail \ {a}
          /\ wake' = WakeAfter(live \ {a})
    /\ turn' = [turn EXCEPT ![w] = "none"]
    /\ pc' = [pc EXCEPT ![w] = "top"]
    /\ UNCHANGED <<victim, local, queue, changed, armed, running, killed>>

Step(w) ==
    \/ Top(w) \/ End(w) \/ Collect(w) \/ Second(w) \/ Poll(w) \/ Disarm(w)
    \/ Yield(w) \/ Park(w) \/ Stop(w)
Next ==
    \/ Pause \/ Resume
    \/ \E a \in Actors : Kill(a) \/ Send(a)
    \/ \E w \in Workers : Step(w)
Spec == Init /\ [][Next]_vars /\ \A w \in Workers : WF_vars(Step(w))

TypeOK ==
    /\ pc \in [Workers -> {"top", "end", "collect", "second", "poll", "disarm", "turn", "out"}]
    /\ turn \in [Workers -> Actors \cup {"none"}]
    /\ victim \in [Workers -> Actors \cup {"none"}]
    /\ \A w \in Workers : /\ Range(local[w]) \cup Range(queue[w]) \cup Range(kills[w]) \subseteq Actors
                          /\ (turn[w] # "none") = (pc[w] = "turn")
                          /\ (victim[w] # "none") = (pc[w] = "end")
                          /\ armed[w] = (pc[w] \in {"poll", "disarm"})
    /\ changed \in [Workers -> BOOLEAN] /\ wake \in [Workers -> BOOLEAN]
    /\ running \in BOOLEAN
    /\ live \subseteq Actors /\ killed \subseteq Actors /\ mail \subseteq live

\* A worker that would block in poll has nothing to do.
SleepsIdle ==
    \A w \in Workers :
        pc[w] = "poll" /\ ~wake[w] => Epoch /\ kills[w] = <<>> /\ queue[w] = <<>>

\* A killed actor is on its home's list once, or being ended, until it is gone.
KillsConserved ==
    \A a \in Actors :
        LET links(w) == Cardinality({i \in 1..Len(kills[w]) : kills[w][i] = a})
            here == links(Home(a)) + (IF victim[Home(a)] = a THEN 1 ELSE 0)
        IN /\ here = IF a \in killed /\ a \in live THEN 1 ELSE 0
           /\ \A w \in Workers \ {Home(a)} : links(w) = 0 /\ victim[w] # a

\* One ticket for each live actor at most, at its home, and none for others.
TicketsLive ==
    \A a \in Actors :
        LET count(w) == Cardinality({i \in 1..Len(local[w]) : local[w][i] = a})
                      + Cardinality({i \in 1..Len(queue[w]) : queue[w][i] = a})
                      + (IF turn[w] = a THEN 1 ELSE 0)
        IN /\ count(Home(a)) <= IF a \in live THEN 1 ELSE 0
           /\ \A w \in Workers \ {Home(a)} : count(w) = 0

\* No turn starts for an actor whose kill has been accepted.
NoKilledStart ==
    [][\A w \in Workers : turn[w] = "none" => turn'[w] \notin killed]_vars

\* Nothing obliges the controller to resume or anyone to send or kill.
KillServed ==
    <>[]running => \A a \in Actors : (a \in killed) ~> (a \notin live)
MailServed ==
    <>[]running => \A a \in Actors : (a \in mail) ~> (a \notin mail)
PauseCompletes == ~running ~> \A w \in Workers : pc[w] = "out"
EpochEnds == (live = {}) ~> \A w \in Workers : pc[w] = "out"
===============================================================================
