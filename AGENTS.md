# Plenty — agent guide

Statically typed language with Python-shaped syntax, single ownership with checked borrows, and native Cranelift compilation. Goals: low memory use, no hidden allocation, fast compilation, small understandable language. No interpreter, REPL, or JIT.

`CLAUDE.md` is a symlink to this file. The book in `book/src/` is authoritative.

## Concurrency design

When proposing or reviewing a public concurrency API, apply the [design principles](book/src/design/principles.md#keep-concurrent-programs-simple) to a representative application example. Show the calling code in the PR or link to a runnable example. Include what happens on failure or cancellation.

Ask **Would a programmer reasonably expect this problem to require this much code and knowledge?** Check which sequential helpers can be reused, what concepts the caller must learn, and who coordinates startup, cancellation and cleanup. Explain any added burden on callers and why the library or runtime cannot reasonably take it on.

## Where things are

| Path | Contents |
|---|---|
| `book/src/design/` | Reference: implemented behavior, limits, architecture |
| `book/src/design/toolchain/02-architecture/support.md` | What works today |
| [Standard library](book/src/design/stdlib/index.md) | Module catalogue and API references (`stdlib/std/` for exact declarations) |
| `book/src/design/stdlib/conventions.md` | Public `std` API rules and known deviations |
| `book/src/tutorial/` | Runnable lessons (`tests/test_tutorial.rs`) |
| `book/src/design/examples/cheatsheet.md` | Executable syntax cheat sheet (read before writing Plenty) |
| `book/src/backlog.md` | Sole list of future work and priorities (root `BACKLOG.md` links here) |
| `book/src/completed-work.md` | Delivered milestones and topic subpages |
| `book/src/proposals/` | Design rationale and alternatives (may contain old syntax) |
| `src/` | Compiler frontend (`parse`, `check`) and Cranelift codegen |
| `plenty-runtime/` | Rust runtime crate (embedded in compiler, linked into programs) |
| `stdlib/std/` | Standard library modules in Plenty (embedded in compiler) |
| `tests/` | Integration tests, one area per file (registered in `tests/integration.rs`) |
| `examples/` | Sample programs and compile-time benchmark |

`book/src/SUMMARY.md` lists every book page in reading order.

## Local worktrees, claims, and pull requests

Issues and PRs live only in the local shared `issues.db`. Never create GitHub issues/PRs, add GitHub URLs, or fetch/push as part of this workflow.

### Worktrees and isolation

- Inspect `git status` and `git worktree list` first. Never reset, stash, or commit another worker's or the user's changes.
- Use a dedicated local branch and worktree from the target branch (normally `main`); never implement in the primary worktree or on the target branch. Reuse your assigned worktree, claim, and PR when continuing a task. Unnumbered tasks still use a worktree and PR without inventing an issue.
- Agree on file/component ownership before concurrent work. Keep independent tasks in separate PRs and state dependencies rather than copying unmerged work.
- Pass explicit worktree paths to commands; cwd and env vars may not persist between calls.

### Shared `issues.db`

Every worktree reads and writes the **primary** worktree's `issues.db` (first entry of `git worktree list --porcelain`) via its absolute path (`mode=rw` for writes, `mode=ro` for reads) so a wrong path cannot create a new file. Never use a task worktree's copy, symlink `issues.db`, or stage `issues.db` in a feature PR.

```sh
export PLENTY_MAIN_WORKTREE="$(git worktree list --porcelain | sed -n '1s/^worktree //p')"
export PLENTY_ISSUES_DB="$PLENTY_MAIN_WORKTREE/issues.db"
export PLENTY_REVIEW_CLI="$(dirname "$PLENTY_MAIN_WORKTREE")/issues-browser/cli.js"
test -n "$PLENTY_MAIN_WORKTREE" && test -f "$PLENTY_ISSUES_DB"
```

Use short transactions, a 5s busy timeout, and `PRAGMA foreign_keys = ON`; never hold a transaction while researching, building, or waiting. Persisting tracked `issues.db` is a separate coordinated change using a consistent SQLite snapshot and transactional reconciliation so other workers' rows are preserved — never ordinary-copy an active WAL database or reset/overwrite the live file.

### Claim an issue before starting

Read all comments and open PRs first (informal ownership comments and open PRs also require coordination), then claim atomically via `scripts/issue_claim.py` (`BEGIN IMMEDIATE`, 5s timeout). Never check and post an ordinary comment separately.

- Use a unique `--author` per agent/task (e.g. `codex-issue-15-<session>`). Never impersonate an owner or assume a claim expired.
- **Proceed only if `claim` succeeds.** A competing claim, closed/missing issue, or error exits nonzero. Continuing your own assigned task reuses its existing claim (re-running `claim` fails by design even for the same author).
- Keep the returned claim comment number (`#N`). Claims (`[claim]`) stay active through review and revisions; only the owner releases (`[release #N]`), and other comments (including PR links) do not release claims. For a user-authorized takeover, release under the original owner citing the authorization, then claim under the new owner. Never delete or edit old claims.

```sh
sqlite3 -readonly "$PLENTY_ISSUES_DB" \
  "SELECT number, author, body, pull_request_number FROM comments WHERE issue_number = 15 ORDER BY number"
node "$PLENTY_REVIEW_CLI" --db "$PLENTY_ISSUES_DB" pr-list --status open
python3 scripts/issue_claim.py status --db "$PLENTY_ISSUES_DB" --issue 15
python3 scripts/issue_claim.py claim --db "$PLENTY_ISSUES_DB" --issue 15 \
  --author codex-issue-15-SESSION --note 'Implementing issue #15 in branch codex/issue-15, worktree /tmp/plenty-issue-15.'
python3 scripts/issue_claim.py release --db "$PLENTY_ISSUES_DB" --issue 15 \
  --author codex-issue-15-SESSION --claim 42 --note 'Merged into main as COMMIT; issue resolved.'
```

Helper tests: `python3 -B -m unittest discover -s scripts -p 'test_issue_claim.py'`.

### Implementer self-review

For every task, the implementer must review the full change against the request after the initial implementation and after each revision. Fix any blockers, rerun the relevant checks, and review the full change again. Hand off the work for user review only after a pass finds no blockers. If a blocker cannot be resolved, report it and keep the task open.

### Create and update a local PR

A change request authorizes committing scoped changes locally and creating/updating a local PR via `../issues-browser/cli.js` (Node.js 24+, resolved from the primary worktree). If missing, report it; never fall back to GitHub. Run `migrate` on older DBs.

```sh
node "$PLENTY_REVIEW_CLI" --db "$PLENTY_ISSUES_DB" migrate
git worktree add -b codex/issue-15 /tmp/plenty-issue-15 main
node "$PLENTY_REVIEW_CLI" --db "$PLENTY_ISSUES_DB" pr-create \
  --repo "$PLENTY_MAIN_WORKTREE" --worktree /tmp/plenty-issue-15 --target main \
  --title 'Fixes #15: explain resulting behavior' --details-file /tmp/issue-15-pr.md
node "$PLENTY_REVIEW_CLI" --db "$PLENTY_ISSUES_DB" comment \
  --issue 15 --pr 3 --author codex-issue-15-SESSION --body-file /tmp/issue-15-comment.md
node "$PLENTY_REVIEW_CLI" --db "$PLENTY_ISSUES_DB" pr-show --number 3
node "$PLENTY_REVIEW_CLI" --db "$PLENTY_ISSUES_DB" pr-update \
  --number 3 --revision 1 --details-file /tmp/issue-15-pr.md
```

- Link local issues via title (`Fixes #N`, `Closes #N`, `Resolves issue #N`) or `comment --issue N --pr P`. Plain prose does not link.
- In `--details-file`, state the problem, resulting behavior, backlog items, actual validation (including blockers or skipped checks), and remaining limitations.
- Reuse the same PR for revisions: read `revision` first and pass `--revision R` (reconcile if stale). Statuses: `open`, `merged`, `closed` (no draft).
- Hand off the local PR number, source/target branches, and worktree path.

### Review and merge policy

The user reviews PRs and authorizes merging. Never merge or rewrite a branch under review unless instructed; keep claim, branch, and worktree intact until then.

**"merge the PR"** authorizes the full completion workflow without further prompts:

1. Merge the branch into its local target.
2. Mark the PR `merged` (`pr-update --number N --revision R --status merged` — metadata only; does not run Git or close issues).
3. Close resolved linked issues (`status = 'closed'` and `resolution` with the actual fixing commit in one `UPDATE`). Keep issues open until actually merged; closing an unmerged PR does not resolve an issue (the owner must release the claim if abandoning).
4. Release the task's claim (`issue_claim.py release`).
5. Reconcile docs and `book/src/backlog.md` if the merge changed them.
6. Remove the task worktree only after confirming its changes are preserved; preserve unrelated changes and other workers' worktrees.

## Issues register

`issues.db` records defects and gaps in implemented behavior (crashes, misleading diagnostics, missing operations, performance concerns). Planned work belongs in `book/src/backlog.md` (cite `issue #N` when scheduled). Never delete issues; work highest `severity` first.

- `issues(number, title, details, status, severity, resolution)`: `status` in `open|closed`; `severity` in `low|normal|high` (default `normal`). `details` uses `## Problem`, `## Reproduction` (when applicable), and `## Suggested fix`. Closing requires non-empty `resolution` (fixing commit or why not fixed). `issues_fts` is trigger-maintained FTS5 over title, details, and resolution — never write to it directly.
- `comments(number, issue_number, pull_request_number, author, body, created_at)` (append-only).
- `pull_requests(number, title, details, repository_path, worktree_path, source_branch, target_branch, status, created_at, updated_at, revision)` (one open PR per repo/source/target; manage via `cli.js`).

| Task | Command |
|---|---|
| List open | `sqlite3 -readonly "$PLENTY_ISSUES_DB" "SELECT number, severity, title FROM issues WHERE status = 'open' ORDER BY CASE severity WHEN 'high' THEN 0 WHEN 'normal' THEN 1 ELSE 2 END, number"` |
| Read | `sqlite3 -readonly "$PLENTY_ISSUES_DB" "SELECT details FROM issues WHERE number = 3"` |
| Search | `sqlite3 -readonly "$PLENTY_ISSUES_DB" "SELECT i.number, i.status, i.title FROM issues_fts JOIN issues i ON i.number = issues_fts.rowid WHERE issues_fts MATCH 'stack overflow' ORDER BY rank"` |
| Add | In one `BEGIN IMMEDIATE` transaction, repeat the duplicate search, run parameterized `INSERT INTO issues(title, severity, details) VALUES (?, ?, ?)`, and read the assigned ID (never `MAX(number) + 1`). |

Search full text before adding; narrow noisy queries with `issues_fts MATCH 'title : "verifier"'`. For edits, read and update in one short transaction or compare the original value in the `UPDATE` predicate to avoid overwriting concurrent edits. Close in one statement, leaving `details` as the record of the problem:

```sh
sqlite3 -cmd ".timeout 5000" "$PLENTY_ISSUES_DB" \
  "UPDATE issues SET status = 'closed', resolution = 'Fixed in <commit>.' WHERE number = 3"
```

## Build, test, and validation

| Command | Use |
|---|---|
| `just test` | Full `--all-features` suite (`runtime-checks` + `allocation-checks`) with timings in `target/check-timings/suite-*/` |
| `just test --filter test_std_url::` | Focused integration run with saved timings and full-suite artifacts |
| `just ci` | Local CI checks, saving step logs and timings in `target/local-ci/run-*/` |
| `cargo test --locked --workspace` | Compiler and runtime tests without allocation-accounting features |
| `cargo test --locked --workspace --all-features` | Full suite without timing reports |
| `cargo test --locked --test integration test_type_laws::` | Run the standard sweep after changes to type inference, conversions, generics, matching, ownership, borrowing or expression lowering |
| `PLENTY_TYPE_LAWS=deep cargo test --locked --test integration test_type_laws::` | Run before releases or after broad compiler changes. Includes the standard cases and raises expression depth from 3 to 4, ownership traces from 4 to 5 actions and sum types from 4 to 5 candidate members |
| `cargo test --locked --test integration test_tutorial::` | Run executable tutorial and reference examples |
| `cargo test --locked --test integration test_std_url::` | Run one integration test module |
| `PLENTY_CACHE=off cargo test ...` | Bypass compiled-function cache (`target/plenty-cache`) |
| `cargo clippy --locked --workspace --all-targets -- -D warnings` | Lint workspace (CI `lint` also runs `cargo fmt --all -- --check` and `check_links.py`) |
| `just arm-lint` | Lint AArch64 Linux from x86-64 (after `cfg(target_arch)`, x86-only tests, or `isa::x64` edits) |
| `cargo run --locked --release --example compile_bench -- 1000 10 --workload aot` | Benchmark one workload (`book/src/development/profiling.md`) |
| `cargo run --bin plenty -- FILE` | Run a Plenty file (`--bin` disambiguates `plentyc`; `--check` checks only; `--compile FILE -o OUT` builds binary) |
| `target/release/plenty FILE` | Probe with an existing release build (rebuild after compiler/runtime edits) |
| `mdbook serve book --open` | Preview docs locally |

- **Rust checks**: Format (`cargo fmt --all -- --check`), lint (`clippy`), and run applicable tests before committing. Preserve original exit status when filtering output; a matching `grep` does not prove tests passed.
- `PLENTY_TYPE_LAWS` accepts `standard` (default) or `deep`. Other values fail the sweep. Both modes generate cases deterministically.
- When a typing rule spans several contexts, extend [the type laws](tests/test_type_laws.rs) or the [expression](tests/type_laws/expressions.rs) and [ownership](tests/type_laws/ownership.rs) generators. Derive expectations from the language rules independently of the compiler. Replay a reported program with `plenty --check FILE` for typing failures or `plenty FILE` for runtime failures. Keep a focused regression for a confirmed bug.
- **Timing reports**: Direct Cargo commands save no reports; use `just test` for full-suite checks. Inspect CI or compare reports with `python3 -B scripts/check_timings.py ci --repo OWNER/REPO --run RUN_ID` and `report NEW.json --baseline OLD.json` ([local reports](book/src/development/workflow.md#check-timing-reports), [CI timings](book/src/development/ci-workflow.md#timings)).
- **Dependencies**: Preserve `Cargo.lock` and validate with `--locked`; update dependencies deliberately via `cargo update` ([dependency versions](book/src/development/workflow.md#dependency-versions)).
- **Cranelift and regalloc2 forks**: Built from the `fork` branches of `plentylang/wasmtime` (`../wasmtime`) and `plentylang/regalloc2` (`../regalloc2`, Apache-2.0 WITH LLVM-exception). Read Cranelift's API in `../wasmtime/cranelift` or `~/.cargo/git/checkouts/` (not context7); we depend on individual `cranelift-*` crates. Keep fork commits small and upstreamable, run fork tests plus Plenty measurements, and get user authorization before pushing ([fork workflow](book/src/development/workflow.md#cranelift-and-regalloc2-forks)).

### Shell conditions and pipelines

Agent shells run with `set -o pipefail`. Early-exiting readers (`grep -q`, `grep -m1`) can cause SIGPIPE (exit 141). Prefer pipe-free conditions or `grep -c`. To wait for a merge, test the branch while it exists, or test the merge commit's subject:

```sh
until git -C "$PLENTY_MAIN_WORKTREE" merge-base --is-ancestor claude/issue-15 main; do sleep 30; done
until test -n "$(git -C "$PLENTY_MAIN_WORKTREE" log -1 --fixed-strings \
    --grep='Merge local PR #447' --format=%H main)"; do sleep 30; done
```

### Quick reproductions

The compiler expects a complete `main` (`tests/support/mod.rs` wraps fragments only for test fixtures); collection literals and `print` return `Result`:

```text
def main() -> Result[(), AllocError | IoError]:
    xs = [1, 2, 3]?
    print(xs)?
    Ok(())
```

Use `def main() -> ():` for infallible bodies. See [quick reproductions](book/src/development/workflow.md#quick-reproductions).

## Skills and subagents

| Skill | Use |
|---|---|
| [plenty-search](.agents/skills/plenty-search/SKILL.md) | Conceptual search across docs, source docs, and local issues/PRs (`rg` for exact symbols/code; setup in `book/src/development/semantic-search-corpus.md`) |
| [std-conventions](.agents/skills/std-conventions/SKILL.md) | Check public `std` signatures against `book/src/design/stdlib/conventions.md` |
| [emitted-code](.agents/skills/emitted-code/SKILL.md) | Generated-code optimization (`book/src/development/emitted-code.md`): isolate small kernels, compare with C, attribute every extra instruction, judge by elapsed time |
| [consistency-check](.agents/skills/consistency-check/SKILL.md) | Sweep one precise question (stale syntax, renamed API) across every repo area; reports only |
| [upstream-check](.agents/skills/upstream-check/SKILL.md) | Review pinned dependencies, data, and tools for releases and advisories; reports only |

Delegate these tasks to a subagent on the named model (requester verifies results, including docs CI):

| Work | Model | Brief and result |
|---|---|---|
| Cranelift or regalloc2 fork changes (`../wasmtime`, `../regalloc2`) | Fable | Follow the [fork procedure](book/src/development/workflow.md#cranelift-and-regalloc2-forks) |
| Documentation lookups (book, Cranelift/crate docs, upstream sources) | Sonnet | Return a concluded summary with sources, not raw dumps |
| Rewriting documentation sections | Haiku | Send exact required changes (files, sections, content) |

## Documentation and writing conventions

- **Update together**: A learner-visible change updates implementation, tests, `book/src/design/`, `book/src/tutorial/`, `cheatsheet.md` (on syntax changes), and `backlog.md` / `completed-work.md` on the PR branch before merge. Keep reference and implementation aligned; mixed backlog entries keep only outstanding scope with stable B IDs and links to delivery records.
- **Write concisely and consolidate in place**: Cut unnecessary words. Rewrite the affected section rather than appending PR notes onto existing paragraphs. Avoid PR-diff phrasing (`still`, `unchanged`, `the existing API`) and inline `issue #N` / `BNN` tags in user-facing specs or tutorials.
- **Structure for scanning**: Keep paragraphs short; use tables or bullets for multi-rule sets, method families, and eligibility conditions. State defaults once and document only exceptions; never duplicate rules across `AGENTS.md` and `workflow.md` or across `std` pages.
- **Keep internals out of user docs**: Put compiler heuristics, `unchecked:` justifications, benchmark diaries, and private regression lists in `book/src/design/toolchain/02-architecture/`, `book/src/development/`, or source comments — not language or `std` user pages.
- **Descriptive links**: Never link by position ("the next chapter", "the previous section"); use descriptive links that survive page reordering.
- **Pages and fences**: Keep pages small and list every page in `book/src/SUMMARY.md`. Tutorial and `design/` `plenty` fences run as tests; tag excerpts `plenty fragment`, link-only executables `plenty build`, and unexecuted proposal syntax `text`. Keep `plenty-file` companions on the same page as their example.
- **Docs CI checks**: Required before handing off changes to book content, navigation, assets, config, or docs scripts (requires the mdBook version pinned in `book/releases.json`; plain `mdbook build` is insufficient):

```sh
python3 -B scripts/check_links.py book/src
python3 -B -m unittest discover -s scripts -p 'test_*.py'
python3 -B scripts/build_docs_site.py
```

Report the complete-site result in the PR (or the exact missing check and blocker). Prose-only edits need no compiler rebuild; changed runnable examples also require `cargo test --locked --test integration test_tutorial::`.

### Tutorial maintenance

- Ask **Would we recommend writing this code this way today?** Passing tests proves correctness, not good idiom.
- Teach the simplest clear idiom using implemented features (check error propagation, ownership, allocation costs, `std` operations); never teach proposal-only syntax.
- Respect `SUMMARY.md` order: keep introductory loops or matches where needed, combine conveniences in later examples, and link forward instead of introducing unexplained concepts.
- Distinguish teaching simplifications from implementation limits (e.g. explain intentional error recovery vs. propagating errors and exit status).
- When a feature or `std` operation lands, revisit older lessons it simplifies; remove obsolete workarounds, lead with recommended patterns, move legacy details to notes or reference links, and explain *why* rather than narrating statements.
- In tutorial PRs, report improved patterns, intentional simplifications, validation run, and actual sweep coverage.

## Code and standard-library conventions

- **Plenty vs. native wrappers**: Prefer implementing small, straightforward `std` functionality directly in Plenty. Wrap Rust or C when there is concrete justification (substantial complexity such as SQLite/Polars, or security-sensitive primitives such as cryptography and timing-attack resistance); never reimplement complex storage engines or security primitives just to avoid a dependency. Explain the choice and preserve allocation-failure and API contracts.
- **Acknowledgements**: On a `std` reference page, add a final `## Acknowledgements` section listing each wrapped library, ported code/data, published algorithm, or modelled API (link, role, and license if code/data ships). Credit only recorded facts; omit when empty. Shipping code/data also needs an entry in `scripts/release/third_party_notices.py` (`book/src/development/releasing.md`) and a module header credit.
- **Comments**: Explain *why* (invariants, non-obvious constraints, reference links) — never restate the code.
- **Phase-guard tests**: Tests asserting a feature is rejected until later work lands must name the backlog ID in a comment so they are deleted when it lands.
- **Retrospective hygiene**: When later work overturns an entry in `SUGGESTED_SYSTEM_IMPROVEMENTS.md`, add `> **Superseded YYYY-MM-DD:** ...` under the original.
