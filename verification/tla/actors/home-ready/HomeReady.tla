------------------------------- MODULE HomeReady -------------------------------
EXTENDS Naturals, Sequences
CONSTANT Fault
VARIABLES pc, queue, turn, mail, running, wake, cpuLive, hint
vars == <<pc, queue, turn, mail, running, wake, cpuLive, hint>>
actors == {"cpu", "peer"}

Init ==
    /\ pc = "boundary" /\ queue = <<"cpu">> /\ turn = "none"
    /\ mail = "unsent" /\ running = TRUE /\ wake = FALSE /\ cpuLive = TRUE /\ hint = FALSE

Publish ==
    /\ mail = "unsent" /\ mail' = "incoming"
    /\ hint' = TRUE
    /\ wake' = (wake \/ pc \in {"armed", "waiting"})
    /\ UNCHANGED <<pc, queue, turn, running, cpuLive>>

Pause ==
    /\ running /\ running' = FALSE
    /\ hint' = TRUE
    /\ wake' = (wake \/ pc \in {"armed", "waiting"})
    /\ UNCHANGED <<pc, queue, turn, mail, cpuLive>>

Resume ==
    /\ pc = "ack" /\ running' = TRUE /\ pc' = "boundary"
    /\ UNCHANGED <<queue, turn, mail, wake, cpuLive, hint>>

(* Local queue belongs to the home. Only the incoming record and pause
   request can change behind its back. One already claimed slice may finish. *)
Boundary ==
    /\ pc = "boundary"
    /\ IF ~running /\ (hint \/ queue = <<>>)
       THEN /\ pc' = "ack" /\ UNCHANGED <<queue, turn, mail, hint>>
       ELSE LET import == mail = "incoming" /\ ((hint /\ Fault # "skipImport") \/ queue = <<>>)
                ready == IF import THEN Append(queue, "peer") ELSE queue
            IN /\ hint' = (hint /\ ~import /\ mail = "incoming")
               /\ mail' = IF import THEN "queued" ELSE mail
               /\ IF ready = <<>>
                  THEN /\ pc' = "empty" /\ UNCHANGED <<queue, turn>>
                  ELSE /\ pc' = "active" /\ turn' = Head(ready) /\ queue' = Tail(ready)
    /\ UNCHANGED <<running, wake, cpuLive>>

(* Recheck incoming work and pause atomically with registering the waker.
   The owner could have been preempted after observing its local queue empty. *)
Arm ==
    /\ pc = "empty"
    /\ pc' = IF (mail = "incoming" /\ Fault # "missMail")
                \/ (~running /\ Fault # "missPause")
             THEN "boundary" ELSE "armed"
    /\ UNCHANGED <<queue, turn, mail, running, wake, cpuLive, hint>>

Wait ==
    /\ pc = "armed" /\ pc' = "waiting"
    /\ UNCHANGED <<queue, turn, mail, running, wake, cpuLive, hint>>
Wake ==
    /\ pc = "waiting" /\ wake /\ wake' = FALSE /\ pc' = "boundary"
    /\ UNCHANGED <<queue, turn, mail, running, cpuLive, hint>>

ObserveHint ==
    /\ pc = "active"
    /\ pc' = IF hint THEN "finish" ELSE "cleanFinish"
    /\ UNCHANGED <<queue, turn, mail, running, wake, cpuLive, hint>>

Finish(again) ==
    /\ pc \in {"finish", "cleanFinish"} /\ (again => turn = "cpu")
    /\ LET lateClear == Fault = "lateClear" /\ pc = "cleanFinish" /\ again
           import == again /\ running /\ hint /\ mail = "incoming"
                       /\ Fault # "skipImport" /\ ~lateClear
           ready == IF import THEN Append(queue, "peer") ELSE queue
       IN /\ queue' = IF ~again THEN ready ELSE IF Fault = "prepend"
                      THEN <<"cpu">> \o ready ELSE Append(ready, "cpu")
          /\ mail' = IF import THEN "queued" ELSE IF turn = "peer" THEN "served" ELSE mail
          /\ hint' = (hint /\ ~import /\ ~lateClear)
    /\ cpuLive' = IF turn = "cpu" THEN again ELSE cpuLive
    /\ pc' = "boundary" /\ turn' = "none"
    /\ UNCHANGED <<running, wake>>

Step == Boundary \/ Arm \/ Wait \/ Wake \/ ObserveHint \/ (\E again \in BOOLEAN : Finish(again))
Next == Step \/ Publish \/ Pause \/ Resume
Spec == Init /\ [][Next]_vars /\ WF_vars(Step)
TypeOK ==
    /\ pc \in {"boundary", "empty", "armed", "waiting", "active", "finish", "cleanFinish", "ack"}
    /\ queue \in Seq(actors) /\ turn \in actors \cup {"none"}
    /\ mail \in {"unsent", "incoming", "queued", "served"}
    /\ hint \in BOOLEAN /\ running \in BOOLEAN /\ wake \in BOOLEAN /\ cpuLive \in BOOLEAN
RangeOfQueue == {queue[i] : i \in 1..Len(queue)}
Count(a) == (IF turn = a THEN 1 ELSE 0)
          + (IF a \in RangeOfQueue THEN 1 ELSE 0)
Conserved ==
    /\ Len(queue) <= 2 /\ (Len(queue) = 2 => queue[1] # queue[2])
    /\ Count("peer") = (IF mail = "queued" THEN 1 ELSE 0)
    /\ Count("cpu") = (IF cpuLive THEN 1 ELSE 0)
    /\ (turn # "none") = (pc \in {"active", "finish", "cleanFinish"})
    /\ (pc = "ack" => ~running)
PauseCompletes == ~running ~> (pc = "ack")
PeerServed == (<>[]running) => (mail = "incoming" ~> mail = "served")
=============================================================================
