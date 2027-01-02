# Releasing Plenty

A release is one `vX.Y.Z` tag on `main`. The maintainer uses
`just release` with [cargo-release](https://github.com/crate-ci/cargo-release).
Unified CI checks the source on `main`. The version tag starts
`.github/workflows/release.yml` to build and publish versioned assets.
Users install it as described in
[installing a release](../design/toolchain/01-building/installing.md).

Only the maintainer releases, after the changes to ship have been reviewed and
merged under the [local PR policy](workflow.md). Agents and PR branches never
run `just release patch --execute`, create release tags, or push.

## Versions

| Package | Version policy |
|---|---|
| `plenty` | The language release version. `cargo release` bumps it in `Cargo.toml` and `Cargo.lock` |
| `plenty-runtime` | Private and packaged as static archives in `lib/plenty/` beside the compiler. Keeps its own version; `plenty-runtime/release.toml` excludes it, so it is never bumped or tagged |
| `plenty-dataframe-engine` | Separately built workspace; its crate version is internal. Release archives bundle it under the Plenty version on Linux, macOS ARM64 and Windows x86-64, with the ABI generation in the shared-library filename |
| `plenty-linalg-engine` | Separately built faer workspace with the same release-version and ABI-generation policy |

`plenty --version` reports the `plenty` package version. Tags are `vX.Y.Z`, or
`vX.Y.Z-PRE` for a pre-release; asset names use the same version.

The root `Cargo.toml` is the source for the current compiler version. The CLI,
LSP server information, source-cache paths, compilation fingerprints, and the
minimum compiler version written by `plenty new`/`plenty init` use Cargo's
`CARGO_PKG_VERSION` at build time. Release scripts read the same manifest to
name archives and fill the packaged README; packaging rejects a compiler whose
reported version disagrees. The Python engine packager reads `[package].version`
directly with `tomllib`, without invoking Bash with a native Windows path;
`check-version.sh` remains the shell interface for archive/tag checks.
Rebuild executables after bumping the manifest.

Do not globally replace older version strings. The private runtime has an
independent version; new user packages start at `0.1.0`; example manifests,
minimum-version requirements, test fixtures, dependency pins, and historical
documentation references describe their own versions. Compiler-output examples
use `X.Y.Z` placeholders so they do not require edits on every release.

The [documentation release catalog](documentation-versions.md#admit-a-published-release)
is separate from a version bump. Admit a version only after its release is
published, preserving earlier archive pins. Development labels identify their
source revision automatically; archived labels come from the selected release.

## Tools

`release.toml` was tested with cargo-release 1.1.6:

```sh
cargo install cargo-release --version 1.1.6 --locked
```

Install the GitHub CLI and authenticate with `gh auth login` for read access to
Actions and repository contents. Git needs permission to push to `origin`.
The release build itself needs no local tools: it runs on GitHub Actions. To
rehearse it, Docker is enough (see [checking locally](#checking-locally)).

## Prepare a clean release checkout

cargo-release refuses a dirty tree and commits with `git commit -a`. The
primary checkout often has a modified `issues.db`, the shared issue register
described in `AGENTS.md`, which must not be reset, stashed, or committed to
make a release. Release from a separate clone of `main` instead, whose
`origin` is the primary checkout's `origin`:

```sh
PRIMARY=/path/to/plenty            # the primary checkout
git clone --branch main "$PRIMARY" ~/plenty-release
cd ~/plenty-release
git remote set-url origin "$(git -C "$PRIMARY" remote get-url origin)"
git fetch origin
git status --short --branch    # must be clean and level with origin/main
```

Bring `main` level with `origin/main` first, through the usual review flow, so
the release push is a fast-forward. Before releasing, run the full checks on
that commit:

```sh
just release-check
```

This runs every Linux CI step, both optional engines, the Docker reverse-proxy
tests, license notices for every release target, the documentation checks, and
`scripts/release/local-check.sh --test`. It continues past a failing step,
writes each step's log to `target/local-ci/`, and prints a summary.
`scripts/local_ci.sh --help` lists the steps; `just ci STEP...` reruns selected
ones. The macOS and Windows release jobs, and the host's other Linux
architecture, still run only in CI.

## Release

Preview, then execute:

```sh
just release patch             # preview the bump and commit
just release patch --execute   # bump, commit, tag and push together
```

| Level | Example from 0.3.0 |
|---|---|
| `patch` | 0.3.1 |
| `minor` | 0.4.0 |
| `major` | 1.0.0 |
| `rc`, `beta`, `alpha` | 0.3.1-rc.1, then 0.3.1-rc.2 |
| `release` | Drop the pre-release: 0.3.1-rc.2 becomes 0.3.1 |
| `X.Y.Z` | Exactly that version |

Before invoking cargo-release, the recipe compares local `HEAD` on clean
`main` with the live GitHub `main` at the push destination of `origin`.
The latest unified CI push run on that exact commit must have finished.
A mismatch, missing run, pending checks, skipped run or failure stops the
command, with one exception for [unavailable Mac runners](#unavailable-mac-runners).
Rerun the recipe when the commit is ready.

Arguments pass through to `cargo release`, including `--execute`. Options
overriding the remote, configuration or manifest are rejected. A dry run
changes nothing. Execution bumps the version, commits and tags it, then
pushes both refs atomically. The version commit carries `[plenty-release]`
so the main workflow skips its checks. Reserve that marker for cargo-release.
The tag workflow repeats the CI check on the parent of the marked version
commit, or on the tagged commit itself for an unmarked tag. Publishing to
crates.io is disabled.

Afterwards, bring the release commit into the primary checkout without touching
`issues.db`:

```sh
cd "$PRIMARY"
git fetch ~/plenty-release main --tags
git merge --ff-only FETCH_HEAD
```

Then publish the matching [coding-agent skill](agent-skill.md) to
[`plentylang/skills`](https://github.com/plentylang/skills), tagged with the
same version:

```sh
git clone git@github.com:plentylang/skills.git ~/plenty-skills   # once
cd "$PRIMARY"
just skill-sync ~/plenty-skills
cd ~/plenty-skills
git add -A
git commit -m "Plenty X.Y.Z"
git tag vX.Y.Z
git push --atomic origin main vX.Y.Z
```

The [v0.8.9 glibc verification](glibc-compatibility.md) records downloaded-artifact
symbol audits and glibc 2.28 execution evidence for both Linux architectures.

## Unavailable Mac runners

CI and tag builds run the macOS archive jobs separately so that Windows can
finish packaging even when GitHub cannot assign a Mac. Linux and Windows
remain mandatory.

A release omits the experimental Apple Silicon archive if a Mac job in
source qualification or tag packaging failed to acquire a hosted runner.
The job must have no assigned runner, no steps and GitHub's explicit
acquisition failure annotation. A capacity notice alone is insufficient.
A failed test, an execution timeout, a cancelled workflow or an error reading
the job or check annotations blocks release.

Both checks examine every attempt of the workflow run. If a job fails,
only a later success of that same job clears the failure. A retry that
cannot get a Mac or skips the failed job leaves the release blocked.

GitHub can show a failed workflow even when publication succeeds. Check
the publish job and release notes. To include macOS, rerun failed jobs
before tagging if qualification missed a Mac. Once published, a release's
assets are fixed. Ship a new version to add the missing build.

## What the workflow does

Unified CI calls `archives.yml` to exercise the full build, test and smoke
matrix. The release workflow calls it in packaging mode on the tag so the
executables, engine metadata and archives all carry the new version. That mode
skips script tests, glibc 2.28 tests, engine validation suites and smoke jobs.
It retains binary audits, license generation and archive checks. The table
covers both modes. Timing reports and test jobs run only during qualification.

Release jobs restore the [builds](ci-workflow.md#build-caches) that qualification
saved on `main` for the same toolchain and flags. A tagged release reuses only
third-party dependencies from them: it compiles this repository's own sources
and validates the resulting artifacts.

In qualification, the full all-feature workspace suite also runs in the pinned
glibc 2.28 images with the debug-checked `ci` Cargo profile. For each
architecture, one job compiles the tests into a cargo-nextest archive and runs
the doctests. Three shards then run the archive in the same image, as the same
non-root user and with the release CPU flags. `--partition slice:K/3` gives each
test to one shard; `TEST_SHARDS` in `scripts/release/matrix.py` sets the count.
nextest starts a process per test. `ci.yml` runs the same suite with the same
Rust version [on current Ubuntu](ci-workflow.md#ci-build-caches-and-timings).

Independent engine jobs run each engine's formatting, tests and Clippy through
`build_native_engine.py --validate`. Shipped executables use the `release`
profile. Linux package jobs require every compiler build and engine job to
succeed, then audit and assemble the artifacts of the same run for the smoke
tests. The test shards run at the same time. A failed shard fails the run, which
blocks a release even if the smoke tests passed.

CI runs one phase of `build.sh --out-dir DIR --phase PHASE` per job:

| Phase | Work |
|---|---|
| `setup` | Install and check the pinned tools |
| `prepare` | Build and audit the compiler; with `--test`, also run the full suite with `cargo test` |
| `test-build` | Compile the tests into `DIR/tests/` and run the doctests |
| `test-run --shard K/N` | Run one shard of `DIR/tests/`, with the same checkout path and `CARGO_TARGET_DIR` as `test-build` |
| `engine --engine NAME` | Build one engine; with `--test`, also validate it |
| `package --engine-dir DIR` | Audit and assemble the compiler with the libraries from `DIR`; rejects `--test` |

Every phase repeats the setup checks. Without `--phase`, `build.sh` runs
`prepare`, both engines and `package` in turn, for local builds.
`--engine-workspace-targets` places each engine's Cargo output in its own
workspace `target/`, outside the compiler's `CARGO_TARGET_DIR`.

| Job | Work |
|---|---|
| Plan archives | Read the package version and pinned target matrices on the CI commit |
| Test release scripts | The tests of `scripts/` on native Ubuntu x86-64 and ARM64 runners |
| Prepare compiler | For each architecture in its pinned glibc 2.28 image: installs the pinned Rust, builds both executables with `--locked` and audits them (`build.sh --out-dir dist --phase prepare`) |
| Build tests | For each architecture in the same image: compiles the full test suite with the `ci` profile and runs the doctests (`build.sh --out-dir dist --phase test-build`) |
| Test (glibc 2.28, shard K/3) | For each architecture in the same image: runs one shard of the compiled suite (`build.sh --out-dir dist --phase test-run --shard K/3`) and uploads its JUnit report |
| Prepare engine | For each engine (dataframe, linalg) and architecture in the same pinned glibc 2.28 image: builds and validates the engine with the pinned baseline (`build.sh --out-dir dist --test --phase engine --engine NAME --engine-workspace-targets`) |
| Package | For each architecture, requires the compiler builds and engines to succeed: assembles same-run validated artifacts, audits and packages them in the compiler archive (`build.sh --out-dir dist --phase package --engine-dir DIR`) |
| Smoke test | For each target and its pinned distribution images: installs only the documented prerequisites, disconnects the network, and exercises all archives, including app-only engine relocation with the compiler/original engine removed (`smoke-in-container.sh`) |
| Prepare compiler (experimental) | On `macos-15` and `windows-2025` with the pinned Rust: builds both executables and runs platform-boundary and compiler/runtime unit tests (`build-native.sh --test --phase prepare`) |
| Prepare dataframe (experimental) | Concurrently builds the dataframe engine and runs its formatting, tests and Clippy checks with the pinned baseline |
| Package (experimental) | Requires both preparations, audits the supplied executables and engine, and packages the archive (`build-native.sh --phase package`) |
| Smoke test (experimental) | On a fresh runner of the same kind, with Rust, Cargo and `PLENTY*` variables removed from the environment: checks the archive, then type-checks, compiles and runs a program from paths with spaces, before and after moving the installation (`smoke-native.py`) |
| Publish | Tag pushes only. Creates a draft release with each selected target's archives and checksums, then publishes it (`publish.sh`) |
| Check timing report | Runs after the CI jobs, even when predecessors fail; retains summary and raw job/step data for 30 days when produced. Cancellation can prevent reporting. |

The [native archive workflow](ci-workflow.md#native-os-qualification)
prepares the compiler and dataframe engine concurrently, then packages their
artifacts on a fresh runner. `build-native.sh --out-dir DIR --test --phase prepare`
only builds/tests the pinned compiler. `--phase package --engine-dir DIR`
packages the prepared compiler binaries from `CARGO_TARGET_DIR/release/` with
previously validated engines from that directory, retaining all packaging
audits. Package mode requires `--engine-dir` and rejects `--test`; the caller
must ensure both preparations succeeded. Omitting `--phase` keeps the complete
local build, engine validation and packaging flow; release jobs select the
explicit phases.

Native Ubuntu test runners and the x86-64 baseline build install the
SHA-256-verified mold version pinned in `scripts/release/toolchain.env`, without
requiring root. They check a linked program's `.comment` section before running
the suite, so a missing linker fails early rather than silently changing
executable sizes. The ARM glibc 2.28 build and its local rehearsal use the GNU
linker already pinned by the build image: upstream's ARM mold 3.0.0 binary
imports `gettid@GLIBC_2.30` and cannot run in that image. This preserves the
existing glibc floor. Size budgets measured with mold require care when comparing
GNU ld outputs, which can retain additional unused runtime code and panic strings.
The clean distribution smoke tests also exercise system linkers; mold is not a
release-installation dependency.

The tag workflow checks that the tagged revision is on `main` and that the
tag matches `Cargo.toml`. Publication requires the packaged archives for
every selected target and verifies the asset set and checksums.
Pre-release tags
(`vX.Y.Z-PRE`) publish GitHub pre-releases that are not marked latest. Runs for the same tag
are serialized. Only the publish job can write repository contents, through
the workflow token; no crates.io or other credential is used.

`scripts/release/target.sh` defines each target and `scripts/release/matrix.py`
turns the list into job matrices:

| Target | Runner | Archives |
|---|---|---|
| `x86_64-unknown-linux-gnu` | `ubuntu-24.04` | compiler with dataframe and linalg engines (`.tar.gz`) |
| `aarch64-unknown-linux-gnu` | `ubuntu-24.04-arm` | compiler with dataframe and linalg engines (`.tar.gz`) |
| `aarch64-apple-darwin` (experimental) | `macos-15` | compiler with dataframe dylib (`.tar.gz`), macOS 11 or later |
| `x86_64-pc-windows-msvc` (experimental) | `windows-2025` | compiler with dataframe DLL (`.zip`), Windows 10 or later |

Each target publishes `plenty-VERSION-TRIPLE.EXT` and its checksum. All
components are built from the tagged source (never reusing engines from other
releases), with `release_engines` in `target.sh` selecting each target's
bundled engines:

- **Linux (x86-64 and AArch64):** Bundles both ELF engines as `bin/libplenty_NAME_v1.so` beside the compiler, plus `bin/NAME-notices/` (licenses, notices, and `engine.json` recording release/source, target, and checksum). `build.sh` builds each engine and `package.sh --engine NAME=LIBRARY` installs it via `package-engine.py`, which rejects wrong SONAMEs, embedded search paths, unsupported dependencies/symbol versions, and missing stdlib facade symbols. See the [ARM harness](linux-aarch64.md) for pre-native-runner emulated evidence.
- **macOS and Windows (experimental):** `build-native.sh` natively builds and validates the dataframe dylib (macOS 11+ minimum, `@rpath/libplenty_dataframe_v1.dylib`, system-only dependencies, linker ad-hoc signatures) or DLL (audited x86-64 PE headers, dynamic MSVC runtime via Build Tools, all facade exports). Native archives are unsigned/unnotarized beyond ad-hoc macOS signatures and marked experimental in release notes; clean smoke tests verify Parquet queries, compiler/`--dist` relocation, and missing-engine errors.
- **Reproducible packaging:** `archive.py` writes sorted entries with fixed owners, modes (`0755` directories and compiler binaries, `0444` `stdlib/` files, `0644` libraries/notices), and `SOURCE_DATE_EPOCH` timestamps. The archive README covers using and shipping the engines.

Normal compiler builds remain independent of Polars and faer, and the compiler
links neither; programs load an engine only when they reach it.
The release engine is built once for reuse when compiling and running many
applications. The engine's native dependency graph supplies its own notices;
it is not a copy of the compiler's dependency inventory.

### The release build environment

`scripts/release/toolchain.env` pins every input that is not in the lockfile:

- `BUILD_IMAGE` and `BUILD_IMAGE_AARCH64`: architecture-matched
  `quay.io/pypa/manylinux_2_28_x86_64` and `manylinux_2_28_aarch64` images by
  digest. They provide AlmaLinux 8 with glibc 2.28 and gcc-toolset, so C/Rust
  objects are built against that baseline. ELF symbol auditing and execution
  in the oldest smoke environment must confirm the result for each target.
- `RUST_VERSION`, and architecture-specific checksummed `rustup-init`, mold and
  cargo-nextest. CI's Linux jobs also test and lint with `RUST_VERSION`, so fix
  new compiler and Clippy warnings in the change that raises it.
- `SMOKE_IMAGES` and `SMOKE_IMAGES_AARCH64`: separate pinned inventories.
  x86 retains its six distributions; ARM uses AlmaLinux 8 and Debian 13.
  A distribution without a matching ARM image is not silently treated as tested.

Update these deliberately: change the pin, run `scripts/release/local-check.sh`,
and update the tested distribution list in `scripts/release/README.dist.md`
and the installation page when it changes. `check-elf.sh` fails the build if a
change raises the glibc requirement.

## Recovering from a failed release

Never move or delete a pushed release tag, and never change a published
release.

- **A job failed before publishing**, for example a flaky test or an
  unavailable image: rerun the failed jobs. No release exists yet, or only a
  draft.
- **Publishing was interrupted**: rerun the publish job. `publish.sh` finds
  the draft, replaces its assets, and publishes it, without creating a second
  release.
- **A rerun after publishing**: succeeds without changes when both published
  checksums match, and fails otherwise, including a missing engine checksum.
- **The tagged source is wrong**: fix it on `main` through review and release
  the next version. Delete an unpublished draft for the bad tag in the GitHub
  interface if one remains; the tag stays.

## Dry runs

Run the archive workflow manually to build and smoke-test selected targets
from a branch. Manual runs never publish or satisfy the release gate.

```sh
gh workflow run archives.yml --ref BRANCH -f targets=all    # or linux, native
gh run watch
```

Or use **Actions → Release archives → Run workflow** in the GitHub interface. The
built archives remain downloadable from the run's artifacts for 30 days, named
`candidate-archive-TARGET`. An archive can exist although the run's tests
failed, so use one only if the whole run passed. Only a tag's run uploads
`release-archive-TARGET`, the name that the publish job downloads.

## Checking locally

`scripts/release/local-check.sh` runs the build and smoke jobs with Docker,
without tagging, uploading, or publishing. It builds in the pinned image into
`target/release-container-ARCH/`, separate from host builds, and smoke-tests the
archives in that target's pinned distributions. By default it selects the host
architecture; `PLENTY_RELEASE_TARGET` explicitly selects one of the two triples.
The native release build refuses a mismatched host rather than quietly relying
on emulation. For example, on an ARM host:

```sh
PLENTY_RELEASE_TARGET=aarch64-unknown-linux-gnu scripts/release/local-check.sh --test
```

The engine builder accepts `--target TRIPLE` and `--validate`; a successful
cross-build alone does not validate engine execution. Options:

| Option | Effect |
|---|---|
| `--test` | Also run the full test suite in the build image |
| `--skip-smoke` | Only build, audit, and package |

`scripts/release/smoke-test.sh ARCHIVE` runs the archive checks on the host.
`bash scripts/release/smoke-engine.sh ARCHIVE dataframe` checks the bundled
engine's files and modes, optional linkage, discovery beside the compiler, a
Parquet query, `--dist` relocation without the compiler, and the missing runtime
library diagnostic. `smoke-engine.sh ARCHIVE linalg` runs the same checks with
a linear solve. `smoke-in-container.sh` runs both after `smoke-test.sh`.
Containers are labelled `org.plenty.release-build` and
`org.plenty.release-smoke` and removed when the check ends.

## Licenses in the archive

See [release archive licenses](release-licenses.md) for inventories and
maintenance requirements.

[Source-built GUI packages](../design/stdlib/gui-build.md) are not compiler
release components. Their runtime, renderer crates and font assets require
a separate selected-graph notice audit; do not use the compiler notices to
redistribute a GUI executable.
