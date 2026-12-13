#!/usr/bin/env bash
# Keep the experiment in the same module as the private slab machinery.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=target/pool-spike
mkdir -p "$out"
cargo build --locked --release -p libc --target-dir "$out"
cat plenty-runtime/src/small_pool.rs scripts/pool_spike/{pool,bench}.rs > "$out/main.rs"
for mode in bench profile; do
    rustc --edition 2024 -O --cfg "$mode" --extern libc="$out/release/liblibc.rlib" "$out/main.rs" -o "$out/$mode"
done
cat "$out/main.rs" scripts/pool_spike/check.rs > "$out/check.rs"
rustc --edition 2024 --test --extern libc="$out/release/liblibc.rlib" "$out/check.rs" -o "$out/check"
"$out/check" --exact spike_handoff
cp plenty-runtime/src/small_pool/transfer.rs "$out/transfer.rs"
for mode in transfer adaptive full; do
    rustc --edition 2024 --test --cfg "pool_trial=\"$mode\"" \
        --extern libc="$out/release/liblibc.rlib" "$out/check.rs" -o "$out/check-$mode"
    "$out/check-$mode" --exact pressure_retry_reuses_a_slab_held_by_another_class
    "$out/check-$mode" --exact refill_sweeps_an_idle_class
    "$out/check-$mode" --exact transfer::tests::old_batches_expire_and_pressure_releases_fresh_blocks
done
"$out/check-adaptive" --exact only_sustained_contention_enables_one_class_temporarily
for mode in adaptive full; do
    "$out/check-$mode" --exact burst_then_quiet_then_burst
done
for binary in check check-adaptive check-full; do
    "$out/$binary" --exact serial_workers_rotate_size_classes
done
rustc --edition 2024 --test --cfg 'pool_trial="adaptive"' --cfg 'pool_trial="prearmed"' \
    --extern libc="$out/release/liblibc.rlib" "$out/check.rs" -o "$out/check-prearmed"
"$out/check-prearmed" --exact first_renewal_replaces_initial_permission
rustc --edition 2024 --test --cfg 'pool_trial="adaptive"' --cfg 'pool_trial="expired"' \
    --extern libc="$out/release/liblibc.rlib" "$out/check.rs" -o "$out/check-expired"
"$out/check-expired" --exact only_sustained_contention_enables_one_class_temporarily
