# Multicore HTTP under resource pressure

The public whole-request and event servers share admission and completion accounting. This x86-64 GNU/Linux qualification runs both handlers with plain TCP and verified TLS, while healthy clients compete with trapped actors, heap allocation refusal, stalled input and output, and a full stage.

## Workload

One server process keeps constructing and draining stages until its controller reaches EOF. It cycles through whole-request TCP, whole-request TLS, event TCP and event TLS. The controller waits between stages so the client can sample process resources after the workers join. Each stage has twelve connection slots, a 32 MiB heap limit per actor and a 400 ms request-head timeout.

Each stage exercises the following outcomes.

- Twelve clients hold admitted connections, confirmed by a healthy response on each. Three additional peers must close without a response. The driver admits fresh verified connections after teardown, allowing transient admission refusals while the previous clients retire.
- Six keep-alive clients run for fifteen seconds, mixing seven fast requests with one CPU-heavy request. They check the HTTP status, length and body on every response, including the CPU-work checksum.
- A fault client repeatedly asks for a 64 MiB fallible allocation in a 32 MiB actor heap. It verifies the handler's 503 response and a successful request on the same connection. It then triggers a contained unwrap trap and checks that connection closes. On separate connections it withholds the end of a request head until the server returns 408, and sends a malformed header that must produce 400.
- A separate client requests a 6 MiB response with an 8 KiB socket receive buffer and pauses reading. Linux must report a TCP zero-window probe timer and queued server bytes for that specific socket. Another client then obtains a healthy response before the slow reader resumes and verifies every response byte.
- A final shutdown request must complete. The test compares the server's reported completions with the count of verified responses, including the 400, 408 and 503 replies. It separately reconciles capacity refusals and protocol errors and requires a graceful drain. It checks zero live actor heaps, used bytes, committed bytes and reserved stack bytes, plus a return to the process's initial descriptor and thread counts.

## Reproduction

Run on Linux with Python 3.11 or newer, loopback networking, readable process and TCP tables in procfs, and the repository's TLS fixture certificates. Choose available physical CPU sets for the server and client. Run these commands from the repository root.

```sh
target/debug/plenty --no-cache --compile tests/fixtures/actor_http/resource_pressure.plenty -o /tmp/actor-pressure
taskset -c 8,10,12,14 python3 -B tests/fixtures/actor_http/resource_pressure.py /tmp/actor-pressure --server-cpus 0,2,4,6 --workers 4 --rounds 3 --seconds 15
taskset -c 8,10,12,14 python3 -B tests/fixtures/actor_http/resource_pressure.py /tmp/actor-pressure --server-cpus 0,2,4,6 --workers 1 --rounds 2 --seconds 15
```

The driver emits a JSON record per stage. Expected actor traps appear on the server's stderr. Latencies cover individual healthy requests. Process CPU time also includes the fault and slow-reader work. Descriptor, thread and resident-memory peaks are samples. RSS includes runtime and allocator memory outside actor heaps. These rounds exercise actor-local memory limits, with no machine-wide OOM injection or kernel OOM kill. Longer deployment soaks and native AArch64 measurements remain open.
