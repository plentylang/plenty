# Optional message payloads

Issue #1092. The two programs alternate a two-field payload and a scalar
and print 250000000000. C uses a single explicit tag and two words, with
non-inlined producers and consumers to keep both paths visible. Plenty
inlines the functions and uses the ordinary packed option and enum ABI.

From the repository root, using an optimized compiler and the
[kernel harness](../README.md), run

```sh
k=experiments/kernels/actor-mail
gcc -O2 -fno-tree-loop-distribute-patterns "$k/mail.c" -o /tmp/mail-c
target/release/plenty --compile --no-strip "$k/mail.plenty" -o /tmp/mail
target/release/plenty --dump ops,clif-opt,asm "$k/mail.plenty" -o /tmp/mail-dump
python3 experiments/kernels/loops.py </tmp/mail-dump/asm.txt
target/kernel-harness/release/plenty-kernel-harness "$k/copy.clif"
for bin in /tmp/mail /tmp/mail-c; do
    perf stat -e instructions:u,cycles:u taskset -c 0 "$bin"
    valgrind --tool=callgrind --dump-instr=yes --compress-pos=no \
        --callgrind-out-file="$bin.cg" "$bin"
    objdump -d --no-show-raw-insn "$bin" >"$bin.asm"
done
```

Compare against `115fdec5b` using the same source. Divide counts by one
million. The dump counts all emitted alternatives. To count executed
instructions, join the Callgrind instruction addresses to the disassembly,
excluding the cost row following each `calls=` line. The table counts
the hot loop and the C helpers. Each path runs 500,000 times.

| x86-64 instructions per iteration | Before | After | C |
|---|---:|---:|---:|
| Loads and stores | 43 | 51 | 9 |
| Tag and loop tests, masks | 14 | 26 | 5.5 |
| Branches | 14.5 | 19.5 | 2 |
| Moves and address formation | 18 | 11.5 | 5.5 |
| Calls and returns | 6 | 0 | 4 |
| Arithmetic, shifts and conditional moves | 7.5 | 6.5 | 7 |
| Generic payload helper including callees | 549 | 0 | 0 |
| **Total** | **652** | **114.5** | **33** |

The old loop emitted eight calls and executed six per iteration. A scalar
cost 82 instructions in the helper, the pair 101. The replacement tests
the low three tag bits against 1 for `Some(Ready)`. A scalar's low word
can be any integer and must never be treated as an address. The loop
grew from 153 to 202 static instructions. Repeated copies through
temporary slots, tests and branches remain (issue #1093).

The reduced CLIF isolates a non-null move. The dynamic version has 14
instructions before counting any callee work. Five implement the frame
and return, four allocate and restore spill space and a saved register,
three shuffle arguments and the surviving tag, one loads metadata and one
calls the helper. The tagged version takes 12 on the scalar path or 15
for the pair using two vector loads before two stores. The compiler uses
its existing overlap-safe small-copy lowering, which emits four scalar
loads and four stores for 32 bytes on this build.

## Whole server

For the [archived HTTPS profiles](../../../book/src/design/stdlib/actor-https-instructions.md),
`costs.py` ranks symbols by their own instructions per GET. It also shows
incoming calls and their inclusive costs. The latter overlap, and crossing
actor stacks can confuse the profiler's caller attribution. Use the own
column for totals. Supply a dump from the matching revision to resolve
numbered specializations to source locations.

```sh
target/release/plenty --dump asm --dump-std --dump-filter __plenty_generic_ \
    examples/actor_https_server_bench.plenty -o /tmp/generics
python3 -B experiments/kernels/actor-mail/costs.py \
    book/src/assets/actor-https-burst-actor-final.gz --index /tmp/generics/index.txt
```
