#!/usr/bin/env bash
# Use one optimized object per workload with all runtime configurations.
set -euo pipefail
cd "$(dirname "$0")/../../.."
out=target/pool-app
mkdir -p "$out"
compiler=target/release/plenty
if [[ ! -x $compiler ]]; then
    cargo build --locked --release --bin plenty
fi
runtime=$(mktemp -d "$out/link.XXXXXXXX")
"$compiler" --emit-runtime "$runtime"
mapfile -t libs < "$runtime/link-args.txt"
sources=(scripts/pool_spike/apps/{logs,records}.plenty examples/{textwrap,set}_bench.plenty)
for src in "${sources[@]}"; do
    "$compiler" --emit-object "$src" -o "$out/$(basename "$src").o"
done
for mode in base transfer adaptive full prearmed expired grow front combined; do
    flags=()
    case "$mode" in
        transfer|adaptive|full|grow|front) flags+=(--cfg "pool_trial=\"$mode\"") ;;
        prearmed|expired) flags+=(--cfg 'pool_trial="adaptive"' --cfg "pool_trial=\"$mode\"") ;;
        combined) flags+=(--cfg 'pool_trial="transfer"' --cfg 'pool_trial="front"') ;;
    esac
    cargo rustc --locked --release -p plenty-runtime --features executable -- "${flags[@]}"
    # Cargo's executable runtime exports plenty_runtime_start so Cargo tests
    # can link their own main. Bind the native process entry to that symbol.
    for src in "${sources[@]}"; do
        name=$(basename "$src")
        cc -Wl,-u,plenty_runtime_start,--defsym=main=plenty_runtime_start \
            "$out/$name.o" target/release/libplenty_runtime.a "${libs[@]}" -o "$out/$name.$mode"
    done
done
