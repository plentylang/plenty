# ByteBlock moves (issue #1083)

Build at each revision with `cargo build --locked --release --bin plenty`.
Use the same source file and distinct output names for both builds.

```sh
src=experiments/kernels/block-moves
PLENTY_CACHE=off target/release/plenty --no-strip --compile "$src/blocks.plenty" -o /tmp/after
target/release/plenty --dump asm,clif-opt --dump-filter moves "$src/blocks.plenty" -o target/moves
python3 experiments/kernels/loops.py <target/moves/asm.txt
gcc -O2 -fno-tree-loop-distribute-patterns -c "$src/move.c" -o target/move.o
objdump -d --no-show-raw-insn target/move.o
for mode in move root budget pool; do
    perf stat -e cycles:u,instructions:u taskset -c 2 /tmp/after "$mode" 100000
    valgrind --tool=callgrind --callgrind-out-file="target/$mode.cg" /tmp/after "$mode" 1000
    callgrind_annotate --tree=calling --threshold=100 "target/$mode.cg"
done
taskset -c 2 python3 "$src/compare.py" /tmp/before /tmp/after
```

Choose an available CPU. The C function isolates the 48-byte payload transfer.
The Plenty move loop includes list pop, option unwrap and append. Each provider
loop creates a capacity-64 fixed list, appends and reads one value, then drops
the list. Divide whole-program counts by iterations, including startup.
The timer discards one warmup per binary and alternates run order.

For issue #1087, compare the link updates on the single-block class path
with `gcc -O2 -S links.c -o -`. These C functions omit the list operations
on the owning block, size classification and bounds checks. In the pool
Callgrind report, compare calls to `plenty_op_40` (pop) and the reserved
push operation under `_Pool._take` and `_Pool._keep`. The first release at
each new free-list length initializes three link words. Subsequent releases
at that length overwrite them.

For issue #1088, `gcc -O2 -S release.c -o -` isolates the observer and
armed-state checks with a known record layout. Compare the budget provider's
release adapter in the Callgrind report. Under `plenty_op_27`, look for the
three destructor calls per list and any recursive releases of the storage
array and its individual words. The C hook boundary excludes runtime
caller-context and nested-drop handling.
