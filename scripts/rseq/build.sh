#!/usr/bin/env bash
# Build a standalone copy so the experiment can use the private slab machinery.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=target/rseq
mkdir -p "$out"
cargo build --locked --release -p libc --target-dir "$out"
cat plenty-runtime/src/small_pool.rs scripts/rseq/spike.rs > "$out/main.rs"
rustc --edition 2024 -O --extern libc="$out/release/liblibc.rlib" "$out/main.rs" -o "$out/bench"
sed 's/const CACHE_BYTES: usize = 16 << 10;/const CACHE_BYTES: usize = 8 << 10;/' "$out/main.rs" > "$out/small.rs"
cmp -s "$out/main.rs" "$out/small.rs" && { echo "cache-size substitution failed" >&2; exit 1; }
rustc --edition 2024 -O --extern libc="$out/release/liblibc.rlib" "$out/small.rs" -o "$out/small"
