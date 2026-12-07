------------------------------ MODULE WorkerWake ------------------------------
EXTENDS Naturals, Sequences, FiniteSets

CONSTANT DurableMailWake
VARIABLES pc, turns, queues, wake, running, mail, socket, writerDone
vars == <<pc, turns, queues, wake, running, mail, socket, writerDone>>

Workers == {"local", "remote"}
Actors == {"writer", "peer", "sender"}
Home(a) == IF a = "sender" THEN "remote" ELSE "local"
Armed(w) == pc[w] \in {"armed", "waiting"}
AllPaused == \A w \in Workers : pc[w] = "ack"

\* One sender has a runnable turn. The local writer suspended in write_all_before
\* with a registered private wait, and an independent local peer is idle.
Init ==
    /\ pc = [w \in Workers |-> "scan"]
    /\ turns = [w \in Workers |-> "none"]
    /\ queues = [w \in Workers |-> IF w = "remote" THEN <<"sender">> ELSE <<>>]
    /\ wake = [w \in Workers |-> FALSE]
    /\ running = TRUE
    /\ mail = "unsent"
    /\ socket = "blocked"
    /\ writerDone = FALSE

\* The selector can become readable before or during poll, including while
\* paused. It stays readable until collect_events consumes the one-shot wait.
SocketReady ==
    /\ socket = "blocked"
    /\ socket' = "ready"
    /\ UNCHANGED <<pc, turns, queues, wake, running, mail, writerDone>>

\* Snapshot running under the first directory lock. A concurrent pause can
\* still allow the in-flight nonblocking collection to publish a ticket.
Scan(w) ==
    /\ pc[w] = "scan"
    /\ pc' = [pc EXCEPT ![w] = IF running THEN "collect" ELSE "select"]
    /\ UNCHANGED <<turns, queues, wake, running, mail, socket, writerDone>>

Collect(w) ==
    /\ pc[w] = "collect"
    /\ LET collect == w = "local" /\ socket = "ready"
       IN /\ socket' = IF collect THEN "collected" ELSE socket
          /\ queues' = IF collect THEN [queues EXCEPT ![w] = Append(@, "writer")]
                       ELSE queues
    /\ pc' = [pc EXCEPT ![w] = "select"]
    /\ UNCHANGED <<turns, wake, running, mail, writerDone>>

\* Recheck running, then take the FIFO head or publish the eventfd under the
\* same directory lock. There is deliberately no scheduling point between
\* observing the empty queue and registering the sleeper.
Select(w) ==
    /\ pc[w] = "select"
    /\ IF ~running
       THEN /\ pc' = [pc EXCEPT ![w] = "ack"]
            /\ UNCHANGED <<turns, queues>>
       ELSE IF queues[w] = <<>>
            THEN /\ pc' = [pc EXCEPT ![w] = "armed"]
                 /\ UNCHANGED <<turns, queues>>
            ELSE /\ pc' = [pc EXCEPT ![w] = "turn"]
                 /\ turns' = [turns EXCEPT ![w] = Head(queues[w])]
                 /\ queues' = [queues EXCEPT ![w] = Tail(@)]
    /\ UNCHANGED <<wake, running, mail, socket, writerDone>>

\* An actual OS thread may be descheduled in the unlocked arm-to-poll gap.
EnterPoll(w) ==
    /\ pc[w] = "armed"
    /\ pc' = [pc EXCEPT ![w] = "waiting"]
    /\ UNCHANGED <<turns, queues, wake, running, mail, socket, writerDone>>

ReturnPoll(w) ==
    /\ pc[w] = "waiting"
    /\ wake[w] \/ (w = "local" /\ socket = "ready")
    /\ wake' = [wake EXCEPT ![w] = FALSE]
    /\ pc' = [pc EXCEPT ![w] = "scan"]
    /\ UNCHANGED <<turns, queues, running, mail, socket, writerDone>>

\* The sender publishes one completed copy under the directory lock. Turning
\* durability off models a pulse which is lost before poll actually blocks.
Publish ==
    /\ turns["remote"] = "sender" /\ mail = "unsent"
    /\ mail' = "queued"
    /\ queues' = [queues EXCEPT !["local"] = Append(@, "peer")]
    /\ LET delivered == IF DurableMailWake THEN Armed("local")
                        ELSE pc["local"] = "waiting"
       IN wake' = [wake EXCEPT !["local"] = @ \/ delivered]
    /\ UNCHANGED <<pc, turns, running, socket, writerDone>>

Finish(w) ==
    /\ pc[w] = "turn"
    /\ turns[w] # "sender" \/ mail # "unsent"
    /\ mail' = IF turns[w] = "peer" THEN "served" ELSE mail
    /\ writerDone' = (writerDone \/ turns[w] = "writer")
    /\ turns' = [turns EXCEPT ![w] = "none"]
    /\ pc' = [pc EXCEPT ![w] = "scan"]
    /\ UNCHANGED <<queues, wake, running, socket>>

Pause ==
    /\ running
    /\ running' = FALSE
    /\ wake' = [w \in Workers |-> wake[w] \/ Armed(w)]
    /\ UNCHANGED <<pc, turns, queues, mail, socket, writerDone>>

\* Controller collects both acks before issuing the next Run. Model delivery
\* of that command to the two waiting driver loops as one epoch transition.
Resume ==
    /\ ~running /\ AllPaused
    /\ running' = TRUE
    /\ pc' = [w \in Workers |-> "scan"]
    /\ UNCHANGED <<turns, queues, wake, mail, socket, writerDone>>

Step(w) == Scan(w) \/ Collect(w) \/ Select(w) \/ EnterPoll(w) \/ ReturnPoll(w) \/ Finish(w)
Next == Pause \/ Resume \/ SocketReady \/ Publish \/ (\E w \in Workers : Step(w))
Spec == Init /\ [][Next]_vars /\ WF_vars(Publish) /\ (\A w \in Workers : WF_vars(Step(w)))

TypeOK ==
    /\ pc \in [Workers -> {"scan", "collect", "select", "armed", "waiting", "turn", "ack"}]
    /\ turns \in [Workers -> Actors \cup {"none"}]
    /\ \A w \in Workers : queues[w] \in Seq(Actors)
    /\ wake \in [Workers -> BOOLEAN] /\ running \in BOOLEAN
    /\ mail \in {"unsent", "queued", "served"}
    /\ socket \in {"blocked", "ready", "collected"} /\ writerDone \in BOOLEAN

\* Count outstanding tickets AND executing turns across both threads.
Owners(a) == {w \in Workers : turns[w] = a}
Tickets(a, w) == {i \in 1..Len(queues[w]) : queues[w][i] = a}
Exclusive ==
    \A a \in Actors :
        /\ Cardinality(Owners(a)) + Cardinality(Tickets(a, "local"))
                                  + Cardinality(Tickets(a, "remote")) <= 1
        /\ Owners(a) \subseteq {Home(a)}
        /\ \A w \in Workers : Tickets(a, w) # {} => w = Home(a)
Outstanding(a) == Owners(a) # {} \/ (\E w \in Workers : Tickets(a, w) # {})
WorkConserved ==
    /\ (mail = "queued") = Outstanding("peer")
    /\ (socket = "collected" /\ ~writerDone) = Outstanding("writer")
    /\ writerDone => socket = "collected"
Quiescent ==
    \A w \in Workers :
        /\ (pc[w] = "turn") = (turns[w] # "none")
        /\ pc[w] = "ack" => ~running
AckStable == [][\A w \in Workers : (pc[w] = "ack" /\ ~running') => pc'[w] = "ack"]_vars
PauseCompletes == ~running ~> AllPaused
\* No fairness imposed on the network, controller or arrival of a Run. For
\* service claims, the controller must eventually leave the stage running.
SenderPublishes == (<>[]running) => <>(mail # "unsent")
PeerServed == (<>[]running) => (mail = "queued" ~> mail = "served")
WriterServed == (<>[]running) => (socket = "ready" ~> writerDone)
\* Scope the negative control to the arm-to-poll failure. Violating this
\* property requires an unwoken worker with queued peer mail in the trace.
StrandedPeer ==
    running /\ pc["local"] = "waiting" /\ ~wake["local"]
            /\ socket # "ready" /\ mail = "queued"
StrandedPeerServed == (<>[]running) => (StrandedPeer ~> mail = "served")
=============================================================================
