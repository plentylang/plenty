#!/usr/bin/env bash
# Run after build.sh on Linux.
set -euo pipefail
cd "$(dirname "$0")/../.."
unset POOL_ROTATE
for kib in 8 24 96; do
    for binary in check check-adaptive check-full; do
        echo "$binary $kib KiB per class"
        exe=target/pool-spike/$binary
        POOL_KIB=$kib "$exe" --exact uncontended_residency --nocapture
        POOL_KIB=$kib POOL_ROTATE=1 "$exe" --exact uncontended_residency --nocapture
    done
done
