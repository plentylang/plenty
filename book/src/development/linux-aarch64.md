# Linux AArch64 development

The source tree implements native `aarch64-unknown-linux-gnu` alongside
`x86_64-unknown-linux-gnu`, and releases publish its compiler archive, with both
engines, built and tested on native ARM runners as described in
[releasing](releasing.md). This page describes the emulation harness used to
develop the port and the evidence it recorded. That evidence does not establish
minimum kernel versions, page sizes other than 4 KiB, or weak-memory behavior on
other ARM hardware.
[Platform support](../design/toolchain/02-architecture/support.md) describes the
implemented contract; future work remains in [B18](../backlog.md).

## Build the ARM compiler on x86

Cross-building the Rust compiler is a development facility. It does not add a
user-facing Plenty cross-compilation mode. Install the matching Rust target and
supply both Rust and C build tools (with `ARM_TOOLS` pointing to an AArch64
GCC/glibc sysroot such as Bootlin's `aarch64--glibc--stable-2025.08-1`):

```sh
rustup target add aarch64-unknown-linux-gnu
export CC_aarch64_unknown_linux_gnu="$ARM_TOOLS/bin/aarch64-buildroot-linux-gnu-gcc"
export AR_aarch64_unknown_linux_gnu="$ARM_TOOLS/bin/aarch64-buildroot-linux-gnu-ar"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="$CC_aarch64_unknown_linux_gnu"
cargo build --locked --target aarch64-unknown-linux-gnu --bins
qemu-aarch64 -cpu cortex-a53 \
    -L "$ARM_TOOLS/aarch64-buildroot-linux-gnu/sysroot" \
    target/aarch64-unknown-linux-gnu/debug/plenty --print-target
```

Native build helpers resolve `CC_TARGET`, `CC_target_with_underscores`,
`TARGET_CC`, then `CC` (and the equivalent `AR` variables). Without an override,
cross builds choose the architecture-prefixed GNU tools, never host `cc`.
Both embedded runtime archives, native dependencies and test/fuzz helper objects
must match the selected Cargo target. Use a disk-backed `CARGO_TARGET_DIR` with
adequate space; the compiler and runtime are large enough to exhaust a small
tmpfs. Limit `CARGO_BUILD_JOBS` when sharing a machine with other builds.

A Cargo runner wraps the Rust test process only. Plenty integration tests also
spawn a compiler, linker and generated programs, so setting a QEMU runner alone
is insufficient. Use an explicit subprocess harness or run inside an ARM guest.
Keep task scratch files outside the sysroot. In this harness, a task-owned
`sysroot/tmp` directory interfered with QEMU path handling: three SQLite/KV
cases failed before removing it and passed afterward with unchanged binaries.
Preserve the original results and test artifacts before correcting harness inputs.

## Full ARM Linux guest

A full-system guest exercises an ARM kernel's signal contexts, filesystem flags
and stack behavior. The initial environment used QEMU 10.2.2, Cortex-A53 with TCG,
two virtual CPUs and 2 GiB RAM, and Debian 13 genericcloud ARM64, kernel
6.12.113 with 4 KiB pages, glibc 2.41 and native GCC 14.2. Its base image was
downloaded from
[Debian cloud images](https://cloud.debian.org/images/cloud/trixie/latest/)
and verified against the official sibling `SHA512SUMS`:

```text
debian-13-genericcloud-arm64.qcow2
71aa5d5dbcb3d9ecfe96bc3f6dd41b6805a0a41c852204a32747d230b64b95912297fb453b11a6031fd54d84a0a0a430e137d07e6986dc9ebc9d41483be003c4
```

The `latest` URL can change: preserve the verified base image and checksum,
or obtain the same image from a dated archive. A different checksum is a new
qualification environment, not permission to bypass verification. Create a
16 GiB qcow2 overlay with `qemu-img create -f qcow2 -F qcow2 -b BASE work.qcow2
16G`. Create `meta-data` containing `instance-id: plenty-arm` and
`local-hostname: plenty-arm` on separate lines. Create this `user-data`, replacing
the key placeholder with your SSH **public** key:

```yaml
#cloud-config
users:
  - name: plenty
    groups: sudo
    shell: /bin/bash
    sudo: "ALL=(ALL) NOPASSWD:ALL"
    ssh_authorized_keys:
      - ssh-ed25519 REPLACE_WITH_YOUR_PUBLIC_KEY
package_update: true
packages: [gcc, libc6-dev, binutils, make, pkg-config, curl, git, python3]
```

Build the seed with `genisoimage -output seed.iso -volid cidata -joliet -rock
user-data meta-data`. Keep private keys and guest credentials outside the repository.

With AAVMF firmware installed, boot from the directory containing those files:

```sh
qemu-system-aarch64 -machine virt -cpu cortex-a53 -accel tcg -smp 2 -m 2048 \
    -bios /usr/share/AAVMF/AAVMF_CODE.fd \
    -drive file=work.qcow2,if=virtio,format=qcow2 \
    -drive file=seed.iso,if=virtio,format=raw,readonly=on \
    -netdev user,id=net0,hostfwd=tcp:127.0.0.1:22264-:22 \
    -device virtio-net-pci,netdev=net0 -display none \
    -serial file:console.log -monitor none -daemonize
ssh -p 22264 plenty@127.0.0.1
```

Copy the exact source revision and matching ARM binaries/test executables into
the guest, preserving executable permissions. Tests that compile C fixtures need
the guest's native `cc`, and tests that launch `plenty` need the matching compiler
at the path captured when the test executable was built. Record `uname -a`,
`getconf PAGESIZE`, `ldd --version`, `cc --version`, Rust/QEMU versions, compiler
revision and feature flags with the results. A native build inside the guest
avoids captured host paths; it needs Rust and sufficient disk/RAM as well.

## Qualification boundaries

The isolated C/backend probe and all-feature runtime suites passed under QEMU.
Compiler workflow qualification combines a broad all-feature user-mode run with
exact tests in the full ARM guest. Guest execution covers checked traps and
stack overflow, signal-host coexistence, actor ownership, native process and
environment contracts, relocated/offline toolchains, persistent SQLite/KV and
required fuzz tests. The guest uses native tools where user-mode subprocesses
would otherwise find x86 tools or lose their ARM loader settings.

Raw user-mode failures are retained rather than reported as a clean run. Exact
guest reruns preserve the assertions, including missing-program errors and fatal
signal output. A tutorial allocation imbalance observed in user mode did not
reproduce in the complete unchanged guest shard; its cause remains unproven.
An earlier integration harness itself exited on SIGILL without a core, before
several qualification fixes. Focused reruns did not reproduce it, and local
issue #592 records the missing original binary and diagnostic evidence without
attributing a cause. Use the [ARM fault capture procedure](arm-fault-diagnostics.md)
to preserve a recurrence before rebuilding. Local PR #706 records revisions,
totals and reconciled results; its retained artifacts are now under the primary
worktree's ignored `target/portability-pr706/worker-qualification/` and
`target/portability-pr706/aarch64-vm/evidence/` directories.

Seven tests are explicitly ignored: the large specialization-budget resource
case, the external SQLite-vec extension trial, the systemd/playpen memory-limit
case, and four runtime timing/scaling benchmarks. Additionally, 13 dataframe
real-engine/tutorial cases and eight Docker proxy cases return early without
their opt-ins. Their libtest `ok` entries do not establish execution coverage.
Dataframe all-target compilation passed; full dataframe execution remains unrun
locally. FFI tests ran without optional Valgrind instrumentation.

The required nine libFuzzer tests passed in the guest with native clang and its
matching runtime/interceptor archives. The supported engine-build helper's
SONAME-bearing linalg package passed all six enabled integration tests and the
optional tutorial test. That local package requires GLIBC 2.39; it does not
qualify the release floor. The release configuration retains glibc 2.28 with
GNU ld for ARM, avoiding the pinned ARM mold binary's glibc 2.30 requirement.

The emulated Cortex-A53 advertises AES, PMULL, SHA1, SHA2 and CRC32, but no LSE.
Known-answer crypto and compression checks also passed with a temporary
`getauxval` interposer reporting only mandatory FP/ASIMD features. This exercises
runtime fallback dispatch; it does not emulate the physical absence of crypto
instructions or change the compiler's generic ARMv8-A baseline.

User-mode QEMU cannot establish kernel signal coexistence or ARM's real
weak-memory concurrency behavior by itself. Full-system TCG adds kernel coverage
but is still emulation. Native hardware stress, additional page sizes and
release-baseline clean-container execution must each be recorded before claiming
them as supported. Native ARM CI is configured for the compiler/runtime suite,
both optional engines and the Docker reverse-proxy tests. Run `41210234842`
on 2026-10-31 passed all of those jobs at revision `4c07ea01`, including all four
ARM integration shards, default-feature build/doctests and strict lint checks.
These native results supplement the emulation evidence above; they do not
establish minimum deployment versions, additional page sizes or release-package
compatibility.

For the complete developer gate, run the locked workspace suite with all
features, default-feature tests, formatting, clippy and tutorial/reference
examples, as described in [development workflow](workflow.md). Run cold, warm
and cache-off compilation, C/library/Tail tests, checked traps and stack overflow,
actors, filesystem no-follow cases, crypto/compression known answers, packages,
runtime extraction, LSP and relocated distributions. Record missing services,
libFuzzer/sanitizer tools and ignored tests explicitly. Release packaging and
native runner gates are described in [releasing](releasing.md).
