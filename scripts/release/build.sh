#!/usr/bin/env bash
# Build, audit, and package a release inside the pinned glibc 2.28 image.
#
# Usage: build.sh --out-dir DIR [--test] [--phase PHASE] [--shard K/N]
#                 [--engine NAME] [--engine-dir DIR] [--engine-workspace-targets]
# PHASE: all (default), setup, prepare, test-build, test-run, engine or package
#
# A relative DIR is resolved against the caller's working directory.
#
# Run inside BUILD_IMAGE from toolchain.env (the release workflow's container,
# or scripts/release/local-check.sh). Installs RUST_VERSION with a verified
# rustup-init when no matching toolchain is present, builds both executables
# with the tracked lockfile, optionally runs the full test suite with the same
# toolchain, builds the dataframe and linalg engines, rejects binaries above the
# glibc baseline, and packages one archive with the engines beside the compiler.
# Set CARGO_TARGET_DIR to keep these outputs apart from host builds.
# --phase setup installs/selects the pinned tools without compiling.
# prepare builds/tests the compiler; engine builds/validates one --engine;
# package audits and assembles the compiler plus libraries from --engine-dir.
# test-build compiles the test suite into DIR/tests/ and runs the doctests;
# test-run runs the --shard K/N part of DIR/tests/. Together, all N shards
# run the same tests as --test, but in a process per test.
# CI runs preparation jobs independently; the default all phase stays serial.
# --engine-workspace-targets places engines in their own workspace target/
# directories, outside the compiler target, for non-overlapping CI caches.
# Tests use the same debug-checked ci profile as the main Cargo workflow.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
# shellcheck source=/dev/null
. "$here/toolchain.env"
# shellcheck source=target.sh
. "$here/target.sh"

out_dir=""
run_tests=0
phase=all
engine=""
engine_dir=""
engine_workspace_targets=0
shard=""
while [ $# -gt 0 ]; do
    case "$1" in
        --out-dir) out_dir="$2"; shift 2 ;;
        --test) run_tests=1; shift ;;
        --phase) phase="$2"; shift 2 ;;
        --shard) shard="$2"; shift 2 ;;
        --engine) engine="$2"; shift 2 ;;
        --engine-dir) engine_dir="$2"; shift 2 ;;
        --engine-workspace-targets) engine_workspace_targets=1; shift ;;
        *) echo "build.sh: unknown argument $1" >&2; exit 2 ;;
    esac
done
[ -n "$out_dir" ] || { echo "usage: build.sh --out-dir DIR [--test]" >&2; exit 2; }

if [ "$phase" = test-run ]; then
    # Out-of-range shards would select no tests and pass.
    [[ "$shard" =~ ^([1-9][0-9]*)/([1-9][0-9]*)$ ]] && [ "${BASH_REMATCH[1]}" -le "${BASH_REMATCH[2]}" ] ||
        { echo "--phase test-run requires --shard K/N with 1 <= K <= N" >&2; exit 2; }
    run_tests=1
else
    [ -z "$shard" ] || { echo "--shard requires --phase test-run" >&2; exit 2; }
fi
case "$phase" in
    all|setup|prepare|test-build|test-run)
        [ -z "$engine$engine_dir" ] || { echo "--engine/--engine-dir require engine/package phases" >&2; exit 2; } ;;
    engine)
        [ -n "$engine" ] && [ -z "$engine_dir" ] || { echo "--phase engine requires --engine and rejects --engine-dir" >&2; exit 2; }
        case "$engine" in dataframe|linalg) ;; *) echo "unsupported release engine: $engine" >&2; exit 2 ;; esac
        case " $release_engines " in *" $engine "*) ;; *) echo "unsupported release engine: $engine" >&2; exit 2 ;; esac ;;
    package)
        [ -n "$engine_dir" ] && [ -z "$engine" ] && [ "$run_tests" = 0 ] || { echo "--phase package requires --engine-dir and rejects --engine/--test" >&2; exit 2; } ;;
    *) echo "unknown release build phase: $phase" >&2; exit 2 ;;
esac
# Resolve caller-relative engine paths before changing to the repository.
if [ -n "$engine_dir" ]; then engine_dir="$(cd "$engine_dir" && pwd)"; fi

glibc="$(ldd --version | sed -n '1s/.* //p')"
if [ "$glibc" != 2.28 ]; then
    echo "build.sh: running on glibc $glibc; release builds need the glibc 2.28 image ($BUILD_IMAGE)" >&2
    exit 1
fi

export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export PATH="$CARGO_HOME/bin:$PATH"
if ! rustc +"$RUST_VERSION" --version >/dev/null 2>&1; then
    init="$(mktemp "${TMPDIR:-/tmp}/rustup-init.XXXXXX")"
    curl --proto '=https' --tlsv1.2 -sSfL -o "$init" \
        "https://static.rust-lang.org/rustup/archive/$RUSTUP_INIT_VERSION/$PLENTY_RELEASE_TARGET/rustup-init"
    echo "$RUSTUP_INIT_SHA256  $init" | sha256sum -c -
    chmod +x "$init"
    "$init" -y --no-modify-path --profile minimal --default-toolchain "$RUST_VERSION"
    rm -f "$init"
fi
export RUSTUP_TOOLCHAIN="$RUST_VERSION"
rustc --version
cc --version | head -n1

mkdir -p "$out_dir"
out_dir="$(cd "$out_dir" && pwd)"
cd "$repo"
target_dir="${CARGO_TARGET_DIR:-$repo/target}"
mkdir -p "$target_dir"
target_dir="$(cd "$target_dir" && pwd)"
if [ "$release_arch" = aarch64 ]; then
    # Upstream mold 3.0.0's ARM binary imports gettid@GLIBC_2.30 and
    # cannot run in this glibc 2.28 image. Use the image's pinned GNU linker;
    # Ubuntu ARM host CI can still use the separately pinned mold binary.
    release_ld="$(cc -print-prog-name=ld)"
    release_ld="$(command -v "$release_ld")"
    "$release_ld" --version | sed -n '1p'
    COMPILER_PATH="$(dirname "$release_ld")"
    export COMPILER_PATH
else
    bash "$here/install-mold.sh" "$target_dir/release-tools/mold"
    export PATH="$target_dir/release-tools/mold/bin:$PATH"
    export COMPILER_PATH="$target_dir/release-tools/mold/libexec/mold"
    "$repo/scripts/ci_check_mold.sh"
fi
# Baseline CPU: no host tuning reaches the compiler or runtime archives.
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
export RUSTFLAGS="-C target-cpu=$release_cpu"
export PLENTY_RUNTIME_RUSTFLAGS="-C target-cpu=$release_cpu"
export CFLAGS="$release_cflags" CXXFLAGS="$release_cflags"
host="$(rustc -vV | sed -n 's/^host: //p')"
[ "$host" = "$PLENTY_RELEASE_TARGET" ] || { echo "build.sh: target $PLENTY_RELEASE_TARGET differs from host $host" >&2; exit 1; }
# Setup runs before CI cache restoration so its rustc identity is pinned.
# The complete invocation still performs every check when run locally.
if [ "$run_tests" = 1 ]; then rustup component add rustfmt clippy; fi
if [ "$phase" = setup ]; then exit 0; fi
if [ "$phase" = test-build ] || [ "$phase" = test-run ]; then
    bash "$here/install-nextest.sh" "$target_dir/release-tools/nextest"
    export PATH="$target_dir/release-tools/nextest:$PATH"
    # Tests embed the absolute path of the compiler they run, so both phases
    # use one target directory. The archive names it `target`.
    export CARGO_TARGET_DIR="$target_dir/shards/target"
    export PLENTY_CACHE_DIR="$target_dir/plenty-cache"
    tests="$out_dir/tests"
    mkdir -p "$tests" "$CARGO_TARGET_DIR"
    if [ "$phase" = test-build ]; then
        suite=(--locked --workspace --all-features)
        cargo nextest archive "${suite[@]}" --cargo-profile ci --archive-file "$tests/tests.tar.zst"
        # Stage the build's verified runtime archives for the separate shard
        # runners (nextest archives omit Cargo's OUT_DIR/runtime/).
        rm -rf "$tests/lib/plenty"
        "$CARGO_TARGET_DIR/ci/plenty" --stage-runtime "$tests/lib/plenty"
        # nextest cannot run doctests.
        cargo test "${suite[@]}" --profile ci --doc
        # Some tests run Cargo offline on the runtime crate.
        tar -cf "$tests/registry.tar" -C "$CARGO_HOME" registry/index registry/cache
    else
        tar -xf "$tests/registry.tar" -C "$CARGO_HOME"
        rm -rf "$CARGO_TARGET_DIR/ci/lib/plenty"
        mkdir -p "$CARGO_TARGET_DIR/ci/lib"
        cp -R "$tests/lib/plenty" "$CARGO_TARGET_DIR/ci/lib/plenty"
        cargo nextest run --profile ci --partition "slice:$shard" \
            --archive-file "$tests/tests.tar.zst" \
            --extract-to "$target_dir/shards" --extract-overwrite
    fi
    exit 0
fi
if [ "$phase" = all ] || [ "$phase" = prepare ]; then
    PLENTY_RELEASE_BUILD=1 cargo build --locked --release --bins
    "$here/check-elf.sh" "$target_dir/release/plenty" "$target_dir/release/plentyc"
    rm -rf "$target_dir/release/lib/plenty"
    "$target_dir/release/plenty" --stage-runtime "$target_dir/release/lib/plenty"
    if [ "$run_tests" = 1 ]; then
        # Keep the tests' compiled-function cache with this build's outputs.
        PLENTY_CACHE_DIR="$target_dir/plenty-cache" cargo test --locked --workspace --all-features --profile ci
    fi
fi
if [ "$phase" = prepare ]; then exit 0; fi
# The engines use the same pinned toolchain, libc and source as the compiler.
engine_validation=()
if [ "$run_tests" = 1 ]; then
    engine_validation+=(--validate)
fi
engine_args=()
selected_engines="$release_engines"
if [ "$phase" = engine ]; then selected_engines="$engine"; fi
for name in $selected_engines; do
    install_dir="$engine_dir"
    if [ "$phase" != package ]; then
        engine_target="$target_dir/$name-engine"
        if [ "$engine_workspace_targets" = 1 ]; then engine_target="$repo/plenty-$name/target"; fi
        install_dir="$target_dir/$name-install"
        python3 -B scripts/build_native_engine.py "$name" --out "$install_dir" \
            --target-dir "$engine_target" --jobs "${CARGO_BUILD_JOBS:-3}" "${engine_validation[@]}"
    fi
    engine_args+=(--engine "$name=$install_dir/libplenty_${name}_v1.so")
done
if [ "$phase" = engine ]; then exit 0; fi
"$here/package.sh" --bin-dir "$target_dir/release" --out-dir "$out_dir" \
    --rust-sysroot "$(rustc --print sysroot)" "${engine_args[@]}"
