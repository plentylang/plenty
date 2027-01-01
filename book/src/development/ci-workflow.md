# CI and repository configuration

For contributor commands, see the [development workflow](workflow.md).

## Rust build profiles

Both workspace crates (`plenty` and `plenty-runtime`) use Rust edition 2024.
The embedded runtime archives built directly by `build.rs` use the same edition;
vendored third-party crates retain their upstream editions.

Development and release builds disable incremental compilation, except in
[CI's cached test builds](#build-caches). Workspace
sources (`plenty` and `plenty-runtime`) retain line tables for backtraces with
file names and line numbers; third-party dependencies emit no debug information.
Tests inherit the development settings, and benchmarks inherit the release
settings. These profiles are configured in the workspace's `.cargo/config.toml`
so they take precedence over user-wide Cargo profile settings.

## CI build caches and timings

The Cargo workflow (`.github/workflows/ci.yml`) runs on stable Rust on pushes
to `main` except the marked cargo-release version bump. It calls the documentation, native qualification and
[release archive](releasing.md#what-the-workflow-does) workflows in the same
run. Tags build and publish versioned assets. The Cargo jobs run the all-feature suite, doctests and a
default-feature build on both `ubuntu-24.04` and `ubuntu-24.04-arm`; function
and build cache keys include runner architecture. Optional engines are built
and exercised independently. Its jobs run in parallel:

- `test`: four shards of the full all-features suite under
  [cargo-nextest](https://nexte.st), split with `--partition hash:K/4` so a
  test stays in the same shard from run to run. The Docker proxy tests are
  excluded; they run in `proxy_tests`. Each shard uploads its JUnit report
  (`junit-shard-K`) with per-test durations.
- `doctests`: builds default features once, then runs the doctests, which
  nextest does not run. It saves the [build](#build-caches) that the other jobs
  start from.
- `lint`: format, clippy and book links.
- `proxy_tests`: the [reverse-proxy tests](proxy-tests.md).

The optional-engine and proxy jobs run their module tests and tutorial examples
with the shards' build: the same profile and all features. The sales-report
application uses the compiler from that build. The linalg jobs also run
`test_std_numeric::`, whose engine tests return early elsewhere.

The shards build with the `ci` Cargo profile, defined in `.cargo/config.toml`:
the `dev` profile with the `plenty` crate at `opt-level = 1` and dependencies
at `opt-level = 2`, keeping debug assertions and overflow checks. Nearly every
test compiles a Plenty program, so suite time is mostly the compiler's own
run time, and an optimized compiler shortens it by about a third. Building
takes longer, so the local default stays `dev`, which rebuilds faster after an
edit. For a local full-suite run, `cargo nextest run --locked --workspace
--all-features --cargo-profile ci` uses CI's build; its artifacts live in
`target/ci/`. Every Cargo job except `lint` uses this profile, so they share one
build. The nightly workflow uses `dev`, the profile `cargo test` uses locally,
so the full suite runs weekly with an unoptimized compiler.

Each job compiles what changed since the build it restores. A shared build job
would make the shards wait for its setup, compilation and upload. The
[glibc 2.28 test shards](releasing.md#what-the-workflow-does) do share an
archive, because installing that container's tools takes each job longer.

Jobs that run tests install the mold version pinned for releases
(`.github/actions/mold`) and fail unless `cc` links with it
(`scripts/ci_check_mold.sh`); see
[Running tests](workflow.md#running-tests) for why. A weekly workflow,
`.github/workflows/nightly.yml`, runs the full all-features suite with
`cargo test` on nightly Rust, also on demand through `workflow_dispatch`.

### Native OS qualification

Unified CI runs two workflows in parallel on macOS ARM64 and Windows x86-64.

- `portability.yml` builds the compiler and runtime with stable Rust, checks
  native tools and ring crypto sources, and runs unit tests. macOS also runs
  AArch64 stack-probe integration tests. The unit tests run under nextest,
  which gives each test a process, so a crash names its test.
- [Release archives](releasing.md#what-the-workflow-does) uses the pinned Rust
  toolchain in `archives.yml`. Independent jobs prepare the compiler and
  dataframe engine. Packaging requires both, audits the binaries and adds
  notices. Fresh runners smoke-test the archives, including relocation.

Both workflows disable Git line-ending conversion before checkout so Windows
hashes the same policy files. Tar archives preserve executable modes and
macOS signatures. The [unified timing report](#timings) covers both workflows.
See the [native build reuse record](../completed-work/language-and-tooling.md#native-qualification-build-reuse-issue-850)
for historical measurements.

These checks admit no new OS.

### Build caches

A job restores the target directory that the same job left on the last `main`
run, so Cargo compiles only what changed. Three local actions do this:

| Action | Work |
|---|---|
| `.github/actions/cargo-target-restore` | Restores dependency sources and the newest build with the same role, compiler, flags, dependencies and actions |
| `.github/actions/cargo-target-save` | On `main`, saves the build if Cargo compiled anything, and deletes the one it replaces |
| `.github/actions/ci-build` | Installs Rust and mold, and restores the `ci` build that the `doctests` job saves |

Cargo decides whether a crate is current from file times, and a checkout makes
every file new. `scripts/ci_build_cache.py save` records each tracked file's
digest and time with the build; `restore` gives a file that time back if its
content is the same. Changed files keep the current time. Cargo therefore
rebuilds the same crates it would in a checkout that stayed in place.

Only the `release-host` build is incremental. Its job is the longest, and with
incremental state a changed compiler builds about four times as fast. That
state nearly triples a cache, so the other jobs, which end well before, do
without. Incremental state does not slow the compiler that the tests run.

No saved build has debug information, which would double its size, so a
backtrace from a CI test has function names but no line numbers.

A role is a set of jobs with the same profile, features and flags:

| Role | Jobs | Contents |
|---|---|---|
| `ci` | Test shards, doctests, proxy, engine tests, documentation, book examples | `target/ci` |
| `lint` | Lint | `target/debug` |
| `engine-*` | Optional engines | The engine's own target directory |
| `qualification` | Native OS qualification | `target/qualification/debug` |
| `release-host`, `release-tests` | Host and glibc 2.28 tests of the release archives | Their `ci` profile output |
| `release-engine-*`, `native-release`, `native-engine` | Linux engines; macOS and Windows compilers and engines | Their release output |

The glibc 2.28 release compiler keeps only its dependencies' sources, and the
GUI toolkits of the book examples keep nothing. Those jobs, and the ones that
wait for them, finish well before the longest one, so their builds are not worth
the space.

Add a job to a role only if it runs the same Cargo builds; otherwise each job
recompiles what the other replaced. A tagged release sets `reuse-workspace` to
false: it reuses dependencies and compiles this repository's crates itself.

GitHub keeps 10 GB of caches for a repository and evicts the least recently
used beyond that. Each save first deletes the build it replaces where the job
has permission. The `doctests` jobs save first and delete afterwards, because a
test shard may look for the `ci` build at any moment. The book examples job and
the **Check timing report** job delete the rest: a run keeps the old and the
new build for a while, and the total must fit then too. Leave about 2 GB free
between runs, and check the total after adding a role:

```sh
gh api repos/OWNER/REPO/actions/cache/usage
```

A change to a third-party dependency, the compiler, `.cargo/config.toml` or
`.github/actions/` starts a new cache, and the next run is cold. A version bump
does not. The nightly workflow keeps no cache, since each nightly compiler
invalidates it.

### Embedded-runtime Rust dependencies

`build.rs` compiles the vendored Rust crates, SQLite, Brotli and ring at the
same time, then the application, library and profiling runtimes. It uses
at most eight threads, and no more than Cargo's job count.

It keeps the vendored rlibs for both embedded runtimes in a content-checked
cache. They are independent of runtime source, Cargo profile and
allocation-check mode. The key is a SHA-256 over the vendored source tree,
build logic, lockfile, target, Rust compiler version and target standard-library
contents. Each restored rlib's content is checked before reuse, and complete
entries are published atomically.
Custom `PLENTY_RUNTIME_RUSTFLAGS` bypass reuse because flags may name extra
files that the key cannot infer. Unreadable or symlinked key inputs also bypass
reuse; they do not prevent an otherwise valid compiler build.

Entries live under the Cargo profile's `plenty-runtime-vendor-cache/` directory
and survive runtime-source and feature-only rebuilds.
`PLENTY_RUNTIME_VENDOR_CACHE=/absolute/path` shares entries across profiles or
isolated targets; `PLENTY_RUNTIME_VENDOR_CACHE=off` disables reuse. Delete the
directory to reclaim entries after a dependency or toolchain change. Cache
status and stage durations appear in verbose Cargo build output.

### Native and runtime archive reuse

`build.rs` keys each application, library and profiling runtime archive and its
link metadata on the vendored rlibs, runtime sources and manifest, recipe,
target, Rust toolchain/standard-library contents and allocation-check mode.
Restored artifacts are content-validated; per-key locks and atomic publication
protect concurrent builds. Custom `PLENTY_RUNTIME_RUSTFLAGS`, unsupported key
inputs and `PLENTY_RUNTIME_ARCHIVE_CACHE=off` bypass archive reuse.

Entries live in the profile's `plenty-runtime-archive-cache/`;
`PLENTY_RUNTIME_ARCHIVE_CACHE=/absolute/path` can share them across isolated
targets. Delete the cache to reclaim entries.

On Linux, `just test` and `just ci` automatically use an installed ccache for
the C sources, with objects under `target/native-ccache/` (or `CCACHE_DIR`).
Preprocessor mode checks actual source, flags and SDK/system-header
contents on every invocation, including newly appearing headers. Compiler
identity uses its contents, with discovered GCC backend, assembler and specs
contents fingerprinted once per check into a ccache namespace. No global ccache
configuration or sloppiness is loaded.
[The ccache manual](https://ccache.dev/manual/latest.html#_the_preprocessor_mode)
describes this boundary. Assembly that ccache cannot cache follows the ordinary
compiler path. Without ccache (or with an older release lacking namespaces) they use
the ordinary compiler. `PLENTY_NATIVE_CACHE=off` disables this automatic setup.
Explicit compiler selections or wrappers, custom C flags or other ccache settings preserve
the caller's environment. Only `HOST_CC` is selected automatically; cross-target
compiler discovery remains with cc-rs. Direct Cargo commands and hosted CI do not
use ccache.

Measurements and invalidation probes for issue #832 are recorded in the
[completed-work entry](../completed-work/language-and-tooling.md#native-and-runtime-archive-reuse-issue-832).

### Compiled-function cache

Each shard also keeps the function entries of the
[compiled-function cache](../design/toolchain/02-architecture/cache.md),
`target/plenty-cache/fn`, in its own GitHub Actions cache, because each shard
compiles different programs. Entry
keys depend on the compiler and Cranelift versions and the compiled IR, so
entries stay valid across commits. Program entries, `target/plenty-cache/program`,
key on the compiler binary's modification time, never hit in a new CI build,
and are not kept.

The cache needs no maintenance. A cache hit only reads its entry, so
`scripts/ci_fn_cache.sh mark` gives every restored entry an old access time,
and the next read updates it. After a successful `main` run,
`scripts/ci_fn_cache.sh prune` deletes the entries the run did not read or
write. The saved cache is therefore the shard's working set for that commit:
it grows only with the suite, and entries for replaced code generation leave
it at the next save. The cache key ends with a digest of the remaining entry
names, so an unchanged working set is not saved again. A save deletes the
cache it replaces, so storage holds about one cache per shard. If reads do not
update access times on the runner, `mark` warns and nothing is pruned or
saved. GitHub removes a cache unused for seven days; the next run is then
cold, as is the first run after the shard count changes.

The release archives' host test job runs the whole suite in one job, so it keeps
its function entries in its [build cache](#build-caches) and prunes them the
same way.

### Timings

Jobs have `timeout-minutes: 30`, so a hung test fails its job within half an
hour instead of holding a runner for hours. Keep new jobs within this limit;
split work across jobs or shards rather than raising it. The release archives'
host test job has 45 minutes: without a cache it takes over 30, and a job that
is cancelled saves no cache for the next run.

The Cargo workflow ends with a **Check timing report** job, also after failed
checks. Its job summary shows jobs ranked by duration and a table of step names
aggregated across shards and architectures, with counts, seconds, status and
share of measured step time. The `check-timings` artifact retains the Markdown,
normalized JSON and raw Actions timestamps for 30 days. The reporting job itself
is excluded. Cancellation can prevent a report from being produced.

The same small helper can report on an existing run of any workflow. It reads
job/step timestamps through an authenticated `gh` CLI, including all pages and
only the latest run attempt; it does not download logs or rerun checks:

```sh
python3 -B scripts/check_timings.py ci --repo OWNER/REPO --run RUN_ID
python3 -B scripts/check_timings.py report target/check-timings/ci-CURRENT/timings.json --baseline target/check-timings/ci-EARLIER/timings.json
```

Use the output directories printed by the commands. Comparisons show the
absolute delta for every step name; a changed number of steps is marked rather
than treated as a slowdown. Job and step status remains visible when checks
fail. A report collected during a run is partial; unfinished jobs have no
completed duration. Raw timestamps remain in `jobs.json` and run metadata in
`run.json` for further inspection.

Elapsed span (first job start to last job finish) and summed runner-step time
are separate: jobs run concurrently, and runner time cannot be summed into
workflow latency. Initial queue time is outside the span. Step timestamps have
second resolution and do not attribute scheduling gaps between steps. Compare
the same workflow, architectures, shard counts and cache conditions; cache
restore/save and setup/post-action costs are included as their own steps.
These reports locate growing process steps; existing JUnit and Cargo artifacts
provide more detail when needed.

Test compilation is a separate step from execution. The `cargo-timings-*`
artifacts retain Cargo's HTML compilation reports for seven days, including
reports available after a failed run: `cargo-timings-tests` from the first
shard, `cargo-timings-build` from the default-feature build,
`cargo-timings-proxy` and `cargo-timings-nightly`.

Documentation caches only the pinned mdBook executable, keyed by its version,
Rust version, runner OS, architecture and Ubuntu image. Every run checks its
version before building. Cache hits skip both Rust setup and `cargo install`.
Main documentation deployments run to completion. Release packaging keeps its isolated, pinned build environment.

Compare the restore, compile, test and cache-save step durations on hosted runs
before attributing a speedup.

## GitHub source highlighting

Plenty is its own language. Until GitHub supports it through Linguist, the root
`.gitattributes` selects Python highlighting for every `.plenty` file, including
nested modules. This is approximate coloring: Plenty-specific syntax can be
miscolored, and a file viewer may label the file as Python. The
`linguist-detectable=false` attribute excludes these files from repository
language statistics so they do not count as Python; genuine Python files keep
their normal classification. The files remain visible in diffs.

This override applies only to repositories containing the rule. It does not
provide editor integration or guarantee GitHub code navigation or search
classification. Keep Markdown's `plenty` fences and the book's custom highlighter;
they are independent of GitHub's source viewer. Once native Plenty support
reaches GitHub, remove both temporary attributes and recheck source highlighting
and language statistics.
