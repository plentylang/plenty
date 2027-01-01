# Installing a release

Use [plenty-manager](../../../tutorial/00-setting-up.md#install-with-plenty-manager)
on x86-64 Linux, Apple Silicon macOS, or x64 Windows. For ARM64 Linux or a
manual installation, follow [download, checksum verification, and PATH setup](../../../tutorial/00-setting-up.md#manual-compiler-installation).
Archives extract anywhere without root access, Rust, Cargo, or a source checkout.
Each includes installation instructions.

```text
plenty-VERSION-x86_64-unknown-linux-gnu/
  bin/plenty                  compiler and project tool
  bin/plentyc                 single-file compiler
  bin/libplenty_dataframe_v1.so
                              Polars engine for std.dataframe
  bin/dataframe-notices/      its manifest and licenses
  bin/libplenty_linalg_v1.so  faer engine for std.linalg
  bin/linalg-notices/         its manifest and licenses
  stdlib/                     Plenty standard library source files
  lib/plenty/                 prebuilt static runtime and C archives
  README.md                   requirements and installation
  LICENSE-MIT                 Plenty's license: MIT or Apache-2.0,
  LICENSE-APACHE                at your option
  THIRD-PARTY-NOTICES.md      licenses of software built into the compiler
  licenses/rust/              the Rust standard library's notices
```

The standard library sources live in `stdlib/` and the prebuilt static runtime
archives live in `lib/plenty/` beside `bin/`; keep the extracted directory
together when moving or renaming it. Compiled programs link statically against
`lib/plenty/` and remain standalone executables unless they reach an optional
shared engine (`std.dataframe` or `std.linalg`). On Linux, keep both shared
engines beside the compiler. Programs depend on an engine only if they reach
its native operations. See [application deployment](../../stdlib/dataframe-deployment.md)
to ship the required libraries.

## Requirements

| Requirement | Detail |
|---|---|
| Platform | x86-64 or ARM64 (AArch64) Linux with glibc 2.28 or later: RHEL/AlmaLinux/Rocky 8, Debian 10, Ubuntu 18.10, Fedora 29, or newer |
| Kernel | The Rust standard library's minimum, 3.2 on x86-64 and 4.1 on ARM64; old kernels are not tested |
| CPU | Any x86-64 CPU (the original SSE2 instruction set) or any ARMv8-A CPU; the compiler and generated programs use only that baseline |
| Linking | A `cc` driver, linker, startup files, and C library development files |

Rust's
[AArch64 Linux target](https://doc.rust-lang.org/rustc/platform-support/aarch64-unknown-linux-gnu.html)
sets the 4.1 kernel minimum. ARM64 archives are built and tested on native ARM
runners; page sizes other than 4 KiB are not tested.

musl distributions such as Alpine are outside the native target set; see
[native linking and targets](linking.md).

Plenty generates machine code itself and runs `cc` only to link it with the
packaged static runtime in `lib/plenty/` and the system C library, as described in
[native linking](linking.md). It is not a self-contained toolchain. Install the
linking prerequisites:

```sh
# Debian, Ubuntu
sudo apt-get update && sudo apt-get install gcc libc6-dev

# Fedora, RHEL, AlmaLinux, Rocky Linux
sudo dnf install gcc tar gzip

# Arch Linux
sudo pacman -Syu --needed gcc
```

The optional [LLVM and GCC backends](backends.md#prerequisites) need Clang 15 or
GCC 12, or later.

Release checks run these commands in clean AlmaLinux 8.10 (glibc 2.28),
Debian 12 and 13, Ubuntu 24.04, Fedora 44, and Arch Linux containers for
x86-64, and AlmaLinux 8.10 and Debian 13 for ARM64, then compile and run
programs from the extracted archive. Each archive's README lists the systems
it was tested on. AlmaLinux 8 is the
glibc 2.28 baseline; installing packages does not make an older system
compatible.

## Experimental macOS and Windows downloads

Releases also publish experimental compiler archives for macOS on Apple silicon
and for 64-bit Windows:

| Archive | Requirements |
|---|---|
| `plenty-VERSION-aarch64-apple-darwin.tar.gz` | macOS 11 or later on Apple silicon; the Xcode Command Line Tools (`xcode-select --install`) for linking |
| `plenty-VERSION-x86_64-pc-windows-msvc.zip` | Windows 10, Windows Server 2016, or later on x86-64; Visual Studio Build Tools with the "Desktop development with C++" workload and the Windows SDK, which also supply the MSVC runtime the compiler uses |

Both contain `bin/plenty`, `bin/plentyc` (`.exe` on Windows), `stdlib/`,
`lib/plenty/`, the README, licenses and notices. Both include the dataframe engine and
`bin/dataframe-notices/`: `bin/libplenty_dataframe_v1.dylib` on macOS,
`bin/plenty_dataframe_v1.dll` on Windows. Linear algebra remains unavailable
on these two platforms. The release
workflow builds each archive natively, runs the compiler/runtime unit tests and
platform-boundary checks, then extracts it on a macOS 15 or Windows Server 2025
runner with Rust and Cargo removed from `PATH`, and compiles and runs a small
program. Both additionally exercise a dataframe Parquet query and relocatable
application distribution. Projects, most standard-library services such as SQLite and TLS, and
the diagnostics for a missing linker are not yet tested there, and several OS
services are incomplete; see [platform support](../02-architecture/support.md).

The executables are not notarized or code-signed for distribution. The macOS
executables carry the linker's ad-hoc signature; a browser download is
quarantined, so run `xattr -dr com.apple.quarantine` on the extracted
directory, or download with `curl`, which does not quarantine files. Windows may show a SmartScreen warning. The
archive's README gives installation and troubleshooting steps for each system.

## Install and use

After [setting PATH](../../../tutorial/00-setting-up.md#add-plenty-to-your-path),
check the compiler and build a program from your working directory.

```sh
plenty --version
plenty --compile hello.plenty -o hello
./hello
```

The version line includes the target, for example
`plenty X.Y.Z (x86_64-unknown-linux-gnu)`, and any pre-release suffix.
You can move or rename the installation, including to a path with spaces.
Update PATH to match. Plenty stores its [compiled-function cache](../02-architecture/cache.md)
in `~/.cache/plenty` and temporary files in `TMPDIR`, outside the installation.

## Upgrade and switch versions

Each release extracts to its own versioned directory, so several can be
installed side by side. The first `plenty` on `PATH` is the one that runs:
point `PATH` at another release's `bin/` to switch, and check with
`plenty --version` or `command -v plenty`. Uninstall by deleting the directory.

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| `` failed to invoke linker driver `cc` ``, mentioning gcc or clang | No C compiler on `PATH`. Install the prerequisites, or pass `--linker clang` or another `cc`-compatible driver |
| `` linker driver `cc` failed `` naming `Scrt1.o` or `crt1.o`, `-lc`, `-lgcc_s`, or `-lpthread` | The C library development files are missing; install the prerequisites (`libc6-dev` on Debian and Ubuntu) |
| `GLIBC_2.xx not found` when starting `plenty` | The system is older than glibc 2.28 |

`plenty --check FILE` needs no linker.

## Programs you build

Generated programs link against the C library of the machine that compiles
them, through its `cc`. A program built on a new distribution can need a newer
glibc than Plenty itself and fail on an older system. To deploy to older
systems, compile there, or in a container of the oldest supported
distribution, as the release itself is built.

Maintainers: see [releasing Plenty](../../../development/releasing.md).
