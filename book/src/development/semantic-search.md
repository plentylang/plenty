# Local semantic search trial

`examples/semantic_search.plenty` is a native Plenty CLI for a separate SQLite
search database. It uses `sqlite-vec` for exact cosine-distance search and
built-in FTS5 for keyword search, combining their top 30 candidates with
reciprocal rank fusion and returning up to ten chunks. All parsing, validation,
hashing, database operations, transactions and ranking are driven by Plenty.
The executable `examples/search.plenty` imports this CLI. Its Rust subprocess
uses Hugging Face Tokenizers and ONNX Runtime for WordPiece tokenization and
quantized transformer inference. This keeps those specialized engines outside
the compiler and avoids implementing them in the script.

For the repository corpus, use the [setup and synchronization wrapper](semantic-search-corpus.md),
which scans documentation, source docs and the local issue register and removes
deleted documents. This page covers the underlying interface and individual
document operations. No generated database or model is committed.

## Setup

Follow [repository setup](semantic-search-corpus.md#setup-and-use) for the
pinned sqlite-vec 0.1.9 extension and native inference helper. For direct use
of the underlying CLI with a separate database, run from the checkout root.

```sh
export SEARCH_CACHE="$(git worktree list --porcelain | sed -n '1s/^worktree //p')/.search"
export PLENTY_SQLITE_VEC="$SEARCH_CACHE/vec0.so"
plenty script --compile -o /tmp/plenty-search examples/semantic_search.plenty
```

The executable loads that library through
[`Connection.load_extension`](../design/stdlib/sqlite.md#native-extensions-and-full-text-search).
Use only a trusted extension. SQLite's SQL loading function remains disabled.
Storage-only commands do not start the inference helper.

## Search document text

Run these commands from the checkout root. Setup downloads the pinned
`BAAI/bge-small-en-v1.5` quantized ONNX model (about 67 MB); inference thereafter
uses only the local cache and CPU. The helper pins the model artifact revision,
uses 384-dimensional vectors, and refuses input beyond its 512-token limit.

```sh
export SEARCH_ENGINE="$SEARCH_CACHE/bin/search-embed"
export SEARCH_MODEL="bge-small-en-v1.5:aa8f8b060edb00e03bfdd08813a2949946c8ba55:fastembed-0.9.0:chars400-overlap64-v1"
/tmp/plenty-search "$PLENTY_SQLITE_VEC" /tmp/search.db "$SEARCH_MODEL" init 384
/tmp/plenty-search "$PLENTY_SQLITE_VEC" /tmp/search.db "$SEARCH_MODEL" index docs:sqlite SQLite book/src/design/stdlib/sqlite.md "$SEARCH_ENGINE" embed "$SEARCH_CACHE"
/tmp/plenty-search "$PLENTY_SQLITE_VEC" /tmp/search.db "$SEARCH_MODEL" find "How do I undo changes when a transaction fails?" "$SEARCH_ENGINE" embed "$SEARCH_CACHE"
```

`index ID TITLE TEXT_FILE ENGINE ACTION CACHE` reads one UTF-8 text document.
Plenty hashes its title and text before inference; unchanged input returns
immediately. Changed documents are split into 400-character windows with
64-character overlap, then embedded in one subprocess invocation. This simple
trial chunker can split sentences and Markdown structures; corpus-aware
chunking remains follow-on work. Empty files keep a document with zero chunks.
All replacement happens in one transaction after successful inference; a failed
subprocess, invalid response or wrong vector dimension leaves the old document.

`find QUERY ENGINE ACTION CACHE` embeds the query and runs hybrid search. The
process receives JSON text and returns JSON vectors; it never opens a database
or reads source files. There is no shell interpolation of paths or queries.
The helper reports errors on stderr, which Plenty preserves in its error.
The `fastembed-0.9.0` identity records the original embedding convention.
The native helper retains it for existing databases. It pads batches of up
to 32, takes the first token of each sequence and L2-normalizes that vector
for both documents and queries. Each inference call loads the model anew, trading latency for a
simple setup without a background service.

Use `show ID`, `status` and `delete ID` with the same extension, database and
model arguments. Reindex after editing a file; explicitly `delete` its stable
ID after deleting it. Nothing modifies the original source or `issues.db`.

## Vector input and document operations

Every invocation starts with `EXTENSION DB MODEL`. Use a new database path,
separate from the authoritative `issues.db`. `MODEL` identifies the exact model,
revision, normalization and chunking configuration; changing it requires a new
database. The CLI rejects a different identity or initialization dimension.

The following example uses synthetic two-dimensional vectors to test storage;
they are not embeddings of the example text.

```sh
/tmp/plenty-search "$PLENTY_SQLITE_VEC" /tmp/search-trial.db fixture-v1 init 2
```

Save this JSON as `/tmp/search-chunks.json`:

```json
[
  {"text": "Owned resources are released on scope exit.", "embedding": [1.0, 0.0]},
  {"text": "Borrows cannot outlive their owners.", "embedding": [0.9, 0.1]}
]
```

```sh
/tmp/plenty-search "$PLENTY_SQLITE_VEC" /tmp/search-trial.db fixture-v1 put docs:ownership "Ownership" /tmp/search-chunks.json
/tmp/plenty-search "$PLENTY_SQLITE_VEC" /tmp/search-trial.db fixture-v1 show docs:ownership
/tmp/plenty-search "$PLENTY_SQLITE_VEC" /tmp/search-trial.db fixture-v1 status
```

`put` replaces all chunks belonging to that document in one transaction. Its
hash covers the title, chunk text and supplied vectors. Identical input prints
`unchanged`. Parsing happens before the transaction; if insertion fails (for
example, a vector has the wrong dimension), the previous document remains.
An empty chunk array keeps the document with no searchable chunks.

Save `[1.0, 0.0]` as `/tmp/search-query.json`, then query:

```sh
/tmp/plenty-search "$PLENTY_SQLITE_VEC" /tmp/search-trial.db fixture-v1 query /tmp/search-query.json "resource cleanup"
/tmp/plenty-search "$PLENTY_SQLITE_VEC" /tmp/search-trial.db fixture-v1 delete docs:ownership
```

Query words are quoted individually and joined with OR for FTS5. Empty words
give vector-only results. Results show document ID/title, zero-based chunk
number, fused score and text. Vectors must come from the same model and
preprocessing as the stored documents; the CLI cannot infer this from numbers.
Supply finite, nonzero vectors suitable for cosine similarity.

`delete` removes the document, its chunks and embedded vectors through a foreign
key cascade; triggers remove the associated FTS5 entries. It never deletes a
source file. The trial uses ordinary SQLite BLOB columns and `sqlite-vec`
distance functions, so vector ownership follows normal relational deletion.

## Validation

The deterministic integration test uses the actual extension and fake inference
and checks
insertion, unchanged input, search, rollback on malformed dimensions,
replacement, deletion, Unicode chunking, skipped inference and subprocess
failure preserving the previous document:

```sh
PLENTY_SQLITE_VEC="$PLENTY_SQLITE_VEC" cargo test --locked --test integration test_std_sqlite::sqlite_vec_search_trial -- --ignored
```

The test is explicitly ignored in the default suite because the extension is
an optional external dependency. The ordinary SQLite tests exercise extension
loading with a locally compiled fixture and check FTS5 without any download.
