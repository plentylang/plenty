# Connection pool qualification

The [prototype gates](../proposals/protocol-clients/connection-pool.md#prototype-gates)
decide whether protocol clients can be built on
[`std.net.pool`](../design/stdlib/net-pool.md). All six pass on x86-64 Linux.
The tests, including the [long stress run](#aarch64), also pass on AArch64
Linux. The costs have not been measured there.

## Results

The tests are in `tests/test_std_net_pool.rs` unless another file is named.

| Gate | Result | Evidence |
| --- | --- | --- |
| Handoff | Pass | `actors_and_a_thread_share_one_connection`: two actors on two workers and a thread make 150 turns on one connection, over TCP, TLS and upgraded TCP |
| Failure | Pass | `an_actor_that_ends_in_any_state_frees_its_place` and its encrypted counterpart: trapped and discarded actors leave no place, descriptor or memory behind |
| Waiting | Pass | `waiters_are_served_in_order_of_arrival`: threads and actors share one bounded queue while another actor on the stage works |
| Shutdown | Pass | `closing_a_pool_ends_every_loan_and_wait`; the stress test also discards stages with loans outstanding |
| Reuse | Pass | `an_idle_connection_may_receive_only_control_records` in `plenty-runtime/src/aggregates/pool/session_tests.rs` |
| Cost | Pass | [Measurements](#measurements) |

## Stress test

`random_loans_never_mix_replies_or_leak` runs actors on four workers and two
threads against a pool of six connections. Borrowers exchange, drop, time out,
cancel and trap at random. The server delays, closes and sends stray data. Every
request has its own number, and the saved state names the last request on the
connection, so a reply or state that reaches the wrong borrower is detected.

At the end the test requires no loans or waiters, all six places available, the
initial number of descriptors, no live actor heaps and, in builds with
`allocation-checks`, the initial number of native bytes.

Seeds 1 to 100 pass in each of the three modes on x86-64 and
[AArch64](#aarch64). The ordinary suite runs seed 1.

To check that the tests detect faults, each of these was put in the pool
temporarily:

| Fault | Detected by |
| --- | --- |
| Keep a connection after an error | Stress test, every run |
| Do not wake a waiter that was given a connection | Stress test, every run |
| Skip the idle check | `a_connection_in_an_unknown_state_is_never_lent_again` |
| Lose a connection given to a waiter that has just left | `a_waiter_that_leaves_after_a_grant_passes_the_connection_on`, a runtime test |

The stress test cannot detect the last two. It accepts stray data that arrives
just after an idle check, and the moment between a grant and its use is too
short to hit by chance.

The TLA+ model in `verification/tla/actors/pool-handoff` checks every order of
waiting, granting, leaving, dying and closing for up to three borrowers. It
detects the second and fourth faults, and four others in the queue.

## AArch64

AArch64 orders memory accesses less strictly than x86-64, so it can expose
faults that x86-64 hides. These passed on native AArch64 Linux
(`ubuntu-24.04-arm`) at revision `e7972f0f4`:

| Tests | Run |
| --- | --- |
| The stress test with seeds 1 to 100 in its three modes, in 255 seconds | `53035881716` |
| The four `kill` tests in `tests/test_std_actor.rs`, 20 times | `53035881716` |
| All 13 tests in `tests/test_std_net_pool.rs`, with the stress test at seed 1, and the pool's 12 runtime tests | `53035875348` |

Run `53035881716` had four Neoverse-N2 processors. CI repeats the last row, and
the `kill` tests once, on every push to `main`.

To repeat the long run, start the manual **Native ARM actor qualification**
workflow in Actions: choose **Run workflow**, a pushed revision and the
`pool-stress` workload. The logs are in the run's **actor-arm-qualification**
artifact. Or, with the `gh` command:

```sh
gh workflow run actor-arm-qualification.yml --ref main -f measurement=pool-stress
```

## Measurements

Medians from an optimized build on an AMD Ryzen 7 7840HS with Linux 7.3.8. The
client ran on one physical core and the server on two others, over loopback.
Three runs agreed within 3%.

| Quantity | Target | Result |
| --- | --- | --- |
| TCP `acquire` and `release`, with the idle check | Under 5 µs | 0.9 µs in a thread or an actor |
| The same over TLS | None | 1.0 µs |
| Memory for each idle TCP connection, without the kernel's | Under 1 KiB | 258 bytes |
| Resident memory for each idle TLS connection | Under 64 KiB | 35 KiB |
| TLS throughput with 16 KiB messages, relative to a stream outside the pool | At least 90% | 101% |

One small request costs much less on a pooled connection:

| 16-byte request and reply | New connection | Pooled connection |
| --- | --- | --- |
| TCP | 52 µs | 18 µs |
| TLS | 1,420 µs | 19 µs |

A new connection's time includes the server's work, and loopback has almost no
network delay. A real network adds round trips to it.

Notes on the method:

- Loan times are medians of 1,001 samples of 100 loans each.
- Memory is the growth in resident pages for 1,000 connections. It includes one
  `Slot` object for each, so it is an upper bound.
- The stream outside the pool is a `std.net.transport.Stream` over `TlsStream`,
  in a thread.

## Repeat

```sh
PLENTY_POOL_STRESS_SEEDS=100 cargo test --locked --all-features \
  --test integration test_std_net_pool::lending::random

cargo build --locked --release
target/release/plenty --compile examples/pool_bench.plenty -o target/pool_bench
ulimit -n 8192
taskset -c 2,4 target/pool_bench server 7400 &
for kind in loans memory messages requests; do
  taskset -c 0 target/pool_bench $kind 7400
done
kill %1
```

Choose processor numbers that are separate physical cores.
