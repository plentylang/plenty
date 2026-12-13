# Completed work

Delivery history and retired backlog entries live here, separate from the
[backlog](backlog.md), which is the single maintained list of future work.
The [completed proposals archive](https://github.com/plentylang/completed-proposals/blob/main/index.md)
holds design rationale for shipped features and outcomes of concluded
investigations.

## Records by area

- [Language and tooling](completed-work/language-and-tooling.md): language
  foundations, ownership, explicit allocators (B13), error handling and
  checked-default arithmetic (B14), value parameters and units, project tooling
  and native concurrency.
- [Checked-default validation](completed-work/checked-default-validation.md):
  branch-scoped semantic and native qualification, controlled measurements and
  limits for checked-default arithmetic.
- [Libraries and applications](completed-work/libraries.md): shipped standard
  library modules, HTTP acceptance, dataframes, plotting, GUI packages, exact
  decimals and actors (B85).
- [Compiler performance and SIMD](completed-work/performance.md): delivered
  codegen, storage and SIMD optimizations, measurements and concluded or
  deferred investigations.

## Conventions

B IDs are stable. A record here means the **described subset** shipped or its
investigation concluded, not that every extension of that B item is implemented.
Mixed items keep their remaining scope only in the [backlog](backlog.md), linked
from these records. A completed investigation may have rejected an
implementation rather than shipped one.

These pages are concise delivery records, not a second reference or work queue.
Current behavior and limits live in the [reference](design/index.md) and
[implementation status](design/toolchain/02-architecture/support.md). Local
issue and PR numbers refer to the shared `issues.db`, not GitHub.

## Reconciliation history

The backlog was reconciled against local `main`, reference/tutorial content and
`issues.db` in October 2026 (through local PRs #477 and #531) and split from
completed work on 2026-10-31. Later merges appended delivery records to the area
pages above. Ongoing regression suites for landed milestones (B17, B34, B39–B70,
B71, B76) are maintained in CI rather than tracked as unfinished backlog items.

## Maintaining the split

When work ships, update its reference, implementation status and runnable
lessons, then add a short delivery record to the appropriate area page above
with issue/PR evidence and a reference link. Remove the delivered scope from the
[backlog](backlog.md); if extensions remain, keep the B ID there and link both
ways. Do not copy outstanding task lists into these pages or recycle retired
B IDs.
