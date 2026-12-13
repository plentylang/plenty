# Returning a decoded head (issue #1100)

Build each revision with `cargo build --locked --release --bin plenty`.
Use the same input for both. The program prints only on a mismatch.

```sh
src=experiments/kernels/tuple-result
p=target/release/plenty
export PLENTY_CACHE=off
"$p" --no-strip --compile "$src/head.plenty" -o /tmp/head
"$p" --dump asm,clif-opt --dump-filter decode "$src/head.plenty" -o target/decode
valgrind --tool=callgrind --callgrind-out-file=target/head.cg /tmp/head
callgrind_annotate --inclusive=yes --threshold=100 target/head.cg
gcc -O2 -c "$src/move.c" -o target/move.o
objdump -d --no-show-raw-insn target/move.o | python3 experiments/kernels/loops.py
```

Compare calls to `plenty_copy_inline_payload` from `decode` separately from
the decoder's own calls. The C function isolates the successful result move
and the inactive paths, using the x86-64 layout of the tuple in this example.
It does not parse HTTP.

For the output parameter control, replace the destructuring call in the loop
with these lines, keeping the rest of the loop intact.

```text
        mut head: Option[std.http.CompactHead] = Nothing
        n = parser.feed_compact_head(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n", &mut head).unwrap()
```

For elapsed time, change the loop count to 200000 in each input. Pin all
three binaries to one CPU, warm up once, then alternate forward and reverse
order for ten rounds. Use `perf stat -e cycles:u,instructions:u` on these
longer runs.
