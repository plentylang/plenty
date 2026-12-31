# Development workflow

The [backlog](../backlog.md) is the sole list of future work and priorities.
Issues, claims, and local PR reviews live in the shared `issues.db`;
`AGENTS.md` (with `CLAUDE.md` symlinked to it) describes the worktree and review workflow.

Keep implementation, reference contracts, and executable lessons aligned in the
same change. Reference pages describe implemented rules and current limits;
proposals preserve rationale and alternatives. Update a backlog entry when its
scope changes or completes.

Native tests should check observable output, diagnostics, evaluation order,
mutation, ownership, borrowing, and cleanup. Allocating operations need failure
and partial-state cleanup checks. Use runtime allocation checks, sanitizers, or
Miri where they exercise the changed boundary.

## Build a complete local installation

Install [just](https://just.systems/man/en/packages.html), a stable Rust toolchain
with its `rust-docs` component, Python 3, and the native C compiler/linker and
binutils (`readelf`, `nm`). From the checkout, run:

```sh
just                       # same as just build
just compiler              # compiler only
just engine dataframe      # one engine and its redistribution notices
just engine linalg
just test                  # all-features workspace suite, with a timing report
just docs                  # all three published-site checks
just ci                    # every CI check this Linux host can run
just release-check         # just ci plus the Docker release build and smoke tests
just --list
```

The default builds release `plenty` and `plentyc`, then both optional engines,
sequentially. The first engine builds are substantial; later builds reuse Cargo
artifacts. `target/release/` contains both executables, both shared libraries,
and `dataframe-notices/` and `linalg-notices/` with checksummed metadata and
licenses for `--dist`. Missing Rust license files can be installed with
`rustup component add rust-docs`. Cargo may need network access for uncached
registry and pinned Git dependencies.

Add the checkout's absolute `target/release` directory to PATH. For Fish:

```fish
fish_add_path /path/to/plenty/target/release
```

Rebuilding updates this installation; moving the checkout or cleaning its
artifacts removes it. The compiler recipe explicitly selects `target/`, even
if `CARGO_TARGET_DIR` is set. Engine caches stay under
`target/dataframe-engine/` and `target/linalg-engine/`. Ordinary
`cargo build --release --locked` remains compiler-only. Existing Python engine
build commands remain available for custom output paths and job counts.

These are **local host builds**, not portable release archives. Local packaging
retains architecture, SONAME, export, dependency and RPATH checks, but records
the engine's actual required glibc symbol version rather than enforcing 2.28.
It also records `build_kind: local` and whether the checkout is dirty (excluding
the shared issues register); this is provenance information, not an attestation.
The compiler and generated applications can require newer system libraries too.
The explicit `--local-install` packaging mode does not produce release archives
or enforce the portable GLIBC/GCC symbol baseline; the release workflow never
selects it. [Portable releases](releasing.md) keep the strict baseline audit.

Do not run builds against the same installation concurrently. Recipes stop on
the first failure; the complete installation is not a transaction. Notices are
staged before replacement, and `--dist` rejects a library whose checksum no
longer matches its notices after an interrupted update. Re-run the recipe to
repair that installation. Existing notices directories are generated output and
are replaced, not a location for application-owned files.

## Check timing reports

`just test` runs the full all-features workspace suite (including doctests) with
separate compile and test timings, writing Markdown and JSON reports under
`target/check-timings/suite-*/` and retaining Cargo's compilation HTML under
`target/cargo-timings/`. The execution phase includes Cargo's freshness check
and doctest builds (command-level attribution, not a per-test profiler).

```sh
just test --filter test_std_url::
just test --profile ci
python3 -B scripts/check_timings.py report target/check-timings/suite-CURRENT/timings.json --baseline target/check-timings/suite-EARLIER/timings.json
```

- `--filter` selects matching integration tests while keeping the full suite's
  workspace/features for artifact reuse; `--build-jobs 3 --test-threads 3` caps
  concurrency on a shared host.
- On Linux, `just test` and `just ci` automatically enable `ccache` under
  `target/native-ccache/` (`PLENTY_NATIVE_CACHE=off` disables it); see
  [native and runtime cache reuse](ci-workflow.md#native-and-runtime-archive-reuse).
- `just ci` saves per-step logs, `steps.tsv`, `timings.json`, and `timings.md`
  under `target/local-ci/run-*/` and continues past failures (integer-second
  resolution; `just test` uses a monotonic clock).
- Direct `cargo test` saves no timing reports. Note profile, cache warmth, and
  host load when comparing runs; for CI job reports see
  [CI timings](ci-workflow.md#timings).

## Dependency versions

The compiler and runtime share a tracked workspace `Cargo.lock`. Validate
locally with `--locked` and update deliberately via `cargo update`. Cranelift or
regalloc2 updates require rerunning object-identity checks and affected
performance comparisons, recording dependency versions with the results.

### Cranelift and regalloc2 forks

Plenty builds Cranelift and regalloc2 from its own forks so backend defects can
be fixed directly:

| Crate | Repository | Branch | Base |
|---|---|---|---|
| `cranelift-*` | <https://github.com/plentylang/wasmtime> (`cranelift/`) | `fork` | Pinned in `Cargo.lock`, plus Plenty x86-64/regalloc patches (see fork `git log`) |
| `regalloc2` | <https://github.com/plentylang/regalloc2> | `fork` | Pinned in `Cargo.lock`, plus loop-exit, spill-bundle, and loop-extension patches (see fork `docs/`) |

`Cargo.toml` pulls `cranelift-*` from Git and overrides Cranelift's crates.io
`regalloc2` via `[patch.crates-io]`. Both forks are licensed Apache-2.0 WITH
LLVM-exception; keep license headers intact and document changes in commit
messages.

To change a fork:

1. Work in the fork's checkout beside the primary worktree (`../wasmtime`,
   `../regalloc2`), on a branch from `fork` or in a worktree of it.
2. Build Plenty against the checkout with an uncommitted override in the task
   worktree's `Cargo.toml`, without `--locked`. Set `PLENTY_CACHE=off` for
   every compiler run: the compiled-function cache key holds the locked fork
   revisions, and a path override has none, so cached code from an earlier
   edit would be reused:

   ```toml
   [patch.crates-io]
   regalloc2 = { path = "../regalloc2" }

   [patch."https://github.com/plentylang/wasmtime"]
   cranelift-codegen = { path = "../wasmtime/cranelift/codegen" }
   cranelift-frontend = { path = "../wasmtime/cranelift/frontend" }
   cranelift-module = { path = "../wasmtime/cranelift/module" }
   cranelift-object = { path = "../wasmtime/cranelift/object" }
   cranelift-native = { path = "../wasmtime/cranelift/native" }
   ```

3. Run the fork's own tests (`cargo test` in regalloc2, which includes its
   fuzz targets' smoke runs; the Cranelift filetests for a Cranelift change),
   and the [allocator integration check](fork-filetests.md) for either fork.
   The ordinary Cranelift filetests use the registry allocator; the separate
   check also runs them with Plenty's locked regalloc2, without blessing. Then
   run Plenty's suite and the [emitted-code](emitted-code.md) measurements
   against the override.
4. Commit to the fork's `fork` branch and push it. Pushing publishes; an agent
   needs the user's authorization.
5. In the Plenty PR, remove the override, run
   `cargo update -p regalloc2` or `cargo update -p cranelift-codegen`, and
   commit the lockfile with the measurements. Update
   `experiments/kernels/harness/Cargo.lock` the same way so hand-written CLIF
   is compiled by the same backend.

Keep each fork commit small and self-contained, with the reproduction in its
message, so it can be offered upstream. To take an upstream release, rebase
`fork` onto the release tag, resolve conflicts with the fork's commits, and
treat the result as a dependency update. `scripts/aarch64-probe` and the older
experiments keep their own crates.io pins.

<span id="rust-build-profiles"></span><span id="ci-build-caches-and-timings"></span><span id="dependency-cache"></span><span id="compiled-function-cache"></span><span id="timings"></span><span id="github-source-highlighting"></span>

## Build profiles and CI

The workspace uses Rust edition 2024. Development and release builds disable
incremental compilation; workspace code keeps line tables for backtraces, while
dependencies have no debug information. See [CI and repository configuration](ci-workflow.md)
for the build profiles, jobs, caches, timings, and source highlighting.

For the local CI-profile full suite, run:

```sh
cargo nextest run --locked --workspace --all-features --cargo-profile ci
```

## Running tests

`AGENTS.md` lists the standard `cargo test`, `clippy`, `fmt`, and `just`
validation commands. On a shared host, add `-j 3 -- --test-threads=3` (or
`--build-jobs 3 --test-threads 3` for `just test` / `cargo nextest`).

- **Single integration binary:** `tests/test_*.rs` modules compile into
  `tests/integration.rs` (list every new file there; `every_test_file_is_listed`
  enforces it). Filter by module (`just test --filter test_std_url::`) or exact
  test (`cargo test --locked --workspace --all-features --test integration -- --exact MODULE::TEST`).
  Keep `--workspace --all-features` to reuse Cargo's build, and keep fixture
  state local (`tests/support/shared.rs` holds shared helpers).
- **Fast linking (`mold`) and function cache:** `.cargo/config.toml` sets
  `COMPILER_PATH` (selecting `/usr/libexec/mold/ld` when present),
  `PLENTY_LINKER_THREADS=1` (avoiding thread oversubscription across concurrent
  test links), and `PLENTY_CACHE_DIR=target/plenty-cache` (worktree-local
  [compiled-function cache](../design/toolchain/02-architecture/cache.md)).
  Override with `COMPILER_PATH=`, `PLENTY_LINKER_THREADS=`, or
  `PLENTY_CACHE=off`. Tests must not depend on one linker's output.
- **`cargo-nextest`:** Optional locally, used by CI
  (`cargo nextest run --locked --workspace --all-features`). Runs each test in
  its own process and skips doctests (`cargo test --doc` runs them). Tests that
  must not overlap use a test group in `.config/nextest.toml` rather than a
  `static` lock. `--profile ci` runs all tests after a failure and writes
  `target/nextest/ci/junit.xml`.

## Runnable documentation

`tests/test_tutorial.rs` executes tutorial and `design/` fences in `SUMMARY.md`
order across 16 parallel shards (every book page must appear in `SUMMARY.md`):

- `plenty` + `output`: run both directly and as a compiled binary.
- `plenty fragment`: syntax-highlighted excerpt, not executed (labeled
  **Fragment · not executed**).
- `plenty-error` + `error`: must fail with the expected substring and no
  effects.
- `plenty-file`: companion module on the same page as its example.
- `plenty build`: compiled and linked by CI's **Link build-only book examples**
  job without running (handles inline snippets, package entries, and standalone
  files). On a [GUI build host](../design/stdlib/gui-build.md), run
  `python3 -B scripts/build_book_examples.py --plenty target/debug/plenty` with
  a normal (non-`runtime-checks`) compiler.
- Proposal fences are not executed; use `text` for proposed syntax.

`book/theme/plenty-highlight.js` and `book/theme/plenty-highlight.css` style
these fences; `tests/test_book_highlighting.rs` verifies their keyword and
prelude lists match the compiler.

For the required docs CI check commands (`check_links.py`, `scripts/test_*.py`,
`build_docs_site.py`, and `test_tutorial::` for changed examples), see
`AGENTS.md`. `scripts/check_links.py` checks local file targets (not remote
URLs, HTML links, or heading anchors) and accepts an optional subtree filter
such as `python3 -B scripts/check_links.py book/src proposals`.

<span id="first-publication-and-recovery"></span>

## Documentation site

Install the pinned tools and preview the book locally:

```sh
rustup toolchain install 1.99.0 --profile minimal
cargo +1.99.0 install mdbook --version 0.5.4 --locked
mdbook serve book --open
```

`python3 -B scripts/build_book.py` builds the checkout into `book/book`;
`python3 -B scripts/build_docs_site.py` builds and checks the complete versioned
site in `book/site`. Do not use `mdbook test` for Plenty
fences; the tutorial integration tests execute them.

See [documentation deployment](documentation-deployment.md) for site previews,
publication, permissions and recovery, and [documentation versions](documentation-versions.md)
for release admission and retention.

## Reverse-proxy tests

Run the nginx and Caddy integration tests when needed; they require Docker and curl:

```sh
PLENTY_DOCKER_TESTS=1 cargo test --locked --test integration test_std_http_server_proxy::
```

Without the variable, these tests report a skip and pass. With it, a missing
Docker daemon or curl fails them. See [reverse-proxy tests](proxy-tests.md) for
container cleanup and CI image maintenance.

## Time to notice a lost client

The test that a client's departure cancels its handler allows two seconds, so
that a loaded machine does not fail it. After changes to the actor HTTP server or
its wakeups, check the target of 100 ms on an idle machine:

```sh
PLENTY_DISCONNECT_LIMIT_MS=100 cargo test --locked --test integration \
    test_std_actor_http_sockets::a_client_that_leaves_cancels_the_token_of_its_handler
```

## Quick reproductions

The compiler expects a complete program with a `main` entry point (see the
minimal template in `AGENTS.md`; `tests/support/mod.rs` wraps fragments only for
test fixtures). For repeated probes, build once with `cargo build --release` and
run `target/release/plenty FILE` from that worktree, rebuilding after compiler
or runtime edits.

When changing checking or lowering, measure compilation cost with the opt-in
[compiler profiler](profiling.md) (`compile_bench --workload check|scale|aot`,
using `--no-warmup` to exclude warm-up from the profile). See
[measuring compilation](../design/toolchain/02-architecture/emission.md#measuring-compilation)
for reporting conventions. Normal tests never enable profiling automatically.
