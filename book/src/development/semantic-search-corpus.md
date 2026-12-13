# Search the repository

The local semantic index covers tracked Markdown documentation, source
documentation, and all local issue/PR titles and descriptions. It is a separate,
rebuildable database; `issues.db` remains authoritative. The CLI, extraction,
chunking, invalidation and queries run in Plenty. A native helper handles
tokenization and ONNX inference. See [the search interface](semantic-search.md) for the
model identity, storage schema and individual-document commands.

## Setup and use

From a checkout, install the pinned dependencies/model and build the executable:

```sh
examples/search.plenty setup
examples/search.plenty sync
examples/search.plenty find 'How do borrowed values interact with worker threads?'
examples/search.plenty status
examples/search.plenty check
examples/search.plenty show repo:doc:book/src/design/stdlib/sqlite.md
```

The executable uses `#!/usr/bin/env -S plenty script`. You can also run
`plenty script examples/search.plenty check`. The old `bash scripts/search.sh`
command forwards to this script. Put a current `plenty` on PATH and have a
C linker available. Plenty recompiles the script when sources change.

On x86-64 GNU/Linux, setup uses Cargo, curl, unzip and coreutils. It checks
SHA-256 digests for the model, tokenizer and native libraries. It can reuse
matching files from the former Python 3.14 environment and model cache.
Run setup once when upgrading. It leaves the old files and database intact.
Missing assets and uncached Cargo dependencies require network access.
Setup extracts only the native libraries from pinned wheel archives. No
Python interpreter, package manager or virtual environment is needed for search.

The primary worktree's ignored `.search/` holds `search.db`, `vec0.so`,
the ONNX runtime, tokenizer, model and `bin/search-embed`. Run `build` to
rebuild just the helper from its own Cargo lockfile. Queries and indexing use
local files. Only the database belongs in an index snapshot.

The default corpus is the primary checkout, even when running the wrapper from
a task worktree. Set `PLENTY_SEARCH_ROOT` to index another checkout, or
`PLENTY_SEARCH_HOME` to use a separate index/environment. The issues register
must always be the primary worktree's absolute `issues.db` path; the Plenty
program validates it against `git worktree list`.

## Coverage and lifecycle

`check` is a deterministic freshness audit. It recomputes SHA-256 hashes of each
document's title and extracted text, compares them with the hashes stored in
`documents`, and lists added, changed and deleted IDs. It opens the search
database read-only, never invokes inference and does not modify embeddings.
Exit status is zero when fresh and nonzero when stale or on an operational
error (the diagnostic distinguishes these). This lets scripts/agents check
freshness without relying on a model's judgment. Only indexed text matters:
changing implementation code without changing extracted documentation need
not invalidate its embeddings. A rename is a deletion plus an addition.

- `repo:doc:PATH`: tracked Markdown, including the book and root/project docs.
  Vendor trees, tracked symlinks (such as `CLAUDE.md`), and the duplicate `BACKLOG.md` alias are excluded.
- `repo:source:PATH`: Rust `///`/`//!` documentation with declaration context;
  Python and Plenty module/function/class triple-quoted docstrings; and Plenty
  module headers and comment blocks preceding declarations. Source is grouped
  by file so its embeddings can be replaced/deleted together. The lightweight
  lexical extractor skips strings/test fixtures; it is not a general AST parser.
  Rust block doc comments and `#[doc = ...]` attributes are not extracted.
- `repo:issue:N` and `repo:pr:N`: titles and descriptions from a read-only SQLite
  snapshot, across all statuses. Discussion comments and PR code/diffs are not
  read. Code snippets already contained in descriptions remain part of that text.

`sync` scans Git's tracked paths (including staged new files and working-copy
edits), skips missing tracked files, and reads issues/PRs in one transaction.
Untracked files are excluded. It compares each document's extracted title/text
hash before inference, groups changed documents, and embeds at most 128 chunks
per subprocess call. Each document replacement is transactional. Successful
batches survive an interruption and are reused on the next run.

Only after the whole scan and all embeddings succeed does synchronization
remove missing `repo:` documents. Explicitly indexed IDs outside that prefix
are preserved. It then compacts the database. Run one sync at a time. A failed
run does not prune missing documents, and any document whose replacement fails
retains its previous chunks. `sync_info` records the source checkout, its HEAD
and the last successful completion time; working-copy edits are also indexed,
so HEAD alone is not a content fingerprint.

Run `sync` after document edits/deletions or issue/PR updates. Search results can
be stale between runs. The current 400-character chunker can split paragraphs
and Markdown structures; search is a discovery aid, so read the original source
before relying on a result. A different model/chunker identity requires rebuilding
the database.

## Tests

After setup, run the extraction/synchronization tests against the real
SQLite extension and a deterministic fake inference process:

```sh
export PLENTY_SEARCH_HOME="$(git worktree list --porcelain | sed -n '1s/^worktree //p')/.search"
plenty script --compile -o /tmp/plenty-search examples/semantic_search.plenty
PLENTY_SEARCH_BIN=/tmp/plenty-search \
PLENTY_SQLITE_VEC="$PLENTY_SEARCH_HOME/vec0.so" \
python3 -B scripts/test_search_index.py
```

The tests cover extraction, skipped inference, changed docs/issues, deletion,
failed inference, stale-register rejection, manual document preservation,
read-only freshness auditing, foreign keys and FTS cleanup. The fake tests
skip unless both binary paths are set. Setting `PLENTY_SEARCH_HOME` also runs
the script with real inference in an isolated database, using the installed
assets without downloading anything.
