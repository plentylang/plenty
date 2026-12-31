# Design principles

Plenty aims to keep the language small enough to understand, compilation
fast, and memory use low and predictable. Avoid hidden allocation. Make it
clear who owns each resource and when it is released.

## Complexity must earn its place

Start with a program someone wants to write. What becomes easier to express,
safer to change or cheaper to run? Weigh that benefit against what programmers
must learn, the cost of maintaining the compiler, runtime and libraries,
and the time and memory needed to compile and run the program.

A complicated runtime can be a good trade if it solves a hard problem once
for many applications. If every application also has to solve that problem,
revisit the design.

## Keep concurrent programs simple

Adding concurrency should change the part of a program that decides which
work can overlap. Ordinary sequential helpers should remain useful on a
thread and inside an actor.

For example, the [socket helper lesson](../tutorial/11-concurrency/actor-socket-helpers.md)
uses the same `read_tag` function on both sides of a connection. When the
actor has to wait for a byte, the runtime lets other actors run. The parser
needs no scheduling code.

Aim for the same simplicity across an application.

- Let programmers benefit from actor isolation and lightweight suspension
  without having to create and manage actors themselves. For example, an
  [HTTP handler](../tutorial/11-concurrency/actor-http-server.md) can serve
  a request while the server manages the connection's actor. Expose
  coordination controls when the application needs them.
- Make failure, cancellation and cleanup compose predictably. A caller
  should be able to tell what happens to outstanding work and who releases
  resources when an operation ends early.
- Give common operations sensible bounds by default. Make resource costs
  visible and let callers set limits on work in flight, queues and memory.

Judge a concurrency model by the programs people write with it. Compare
the simplest idiomatic solutions to the same problem, including their
failure paths, alongside performance, memory use and reliability.
