# Collection storage and costs

`collection.rs` supplies static operation signatures. Typed loops and builders
lower to structured operations; Cranelift calls a fixed runtime ABI using
128-bit slots and immutable element metadata. No per-element compilation or
dynamic type inference occurs.

Lists use dense storage with constant-time indexing. Primitive scalar rows use
their declared widths; other rows use a value slot plus their inline payload.
The buffer is a byte prefix of an aligned `Vec<u128>` allocation. Inline records,
tuples, and enum payloads occupy contiguous rows; buffer moves relocate private addresses.
Mutation grows buffers in place. Explicit `copy` duplicates owned contents.
Literals and comprehensions build in amortized linear time under ordinary hash
distribution; operation contracts retain their documented allocation failures.

## Hash storage

Dictionary/set hash buckets point to stable row slots. A separate fallibly
allocated buffer uses two machine words per reserved slot (16 bytes on the native
target) for insertion-order links or the dead-row free list. Occupancy does not
depend on payload bits. Removal unlinks a row and repairs its probe cluster by
backward shifts, without moving payloads or scanning the whole table.

Each bucket is one 64-bit word. For a table of `2^s` buckets, its low `s` bits
hold the row slot and the bits above hold the low `64 - s` bits of the key's
hash, so storing hashes costs no memory. A probe compares keys only where those
bits match its hash. Growth rebuilds the table from stored bits without reading
or hashing keys, and removal finds a shifted bucket's home from them; both fall
back to rehashing keys only above `2^32` buckets (issue #761). Load stays at most
one half, so the slot field always fits.

Stored bits also serve another table at least as long, which needs no more of
them (issue #817). A copy whose rows and table length match its source copies
the bucket array. When the keys and values also own nothing and need no inline
payload, a source without removed rows has its rows and order links copied as
blocks, whatever its insertion order. Set algebra probes each operand with the
other's stored bits and indexes its result from them, `update` reuses the
consumed source's bits, and `intersection_update` and `difference_update` repair
the index in place. Where a target table is shorter than the source's, each key
is hashed once; a copied dictionary with removed rows rehashes its keys.

New keys reuse free slots at the logical tail; replacement preserves position.
Live-row cursors make traversal, snapshots, copying, formatting, and destruction
follow insertion order without visiting dead rows. Capacity follows peak occupancy
and explicit reservation, and persists until destruction. Hashes use SipHash-1-3
with a process-wide secret key obtained from OS entropy. The key is shared across
worker threads; dictionary insertion order remains independent of bucket placement.
See the [hashing contract](../../facilities/01-builtins/collections.md) for
initialization, failure behavior, and complexity limits.

A `str` or `bytes` key is hashed without the streaming hasher: an inline
text's bytes are the final SipHash block already, and a heap text is read in
whole words. A probe for such a key compares candidate words first, since an
equal word is the same inline text or the same object; bytes are compared only
when the words differ, which a literal against an inline text of the same
bytes still needs (issue #931). Hash values are unchanged.

Top-level `str`, `bytes`, integer and `bool` keys hash their contents
directly. Tuple keys recursively hash scalar fields, string bytes, and byte-literal
contents using their static metadata. Inline storage addresses never participate in the hash, so copied
keys, relocated rows, lookup temporaries, and newly constructed equal strings
all retain the same hash. Tuple hashing and equality allocate nothing.

`std.deque` builds a ring buffer in Plenty over a private list of optional
payloads. End removal replaces a slot with `Nothing` and transfers its previous
owner. Growth doubles the slot count and initializes a replacement buffer
before moving live entries; list removal behavior is unchanged.

`std.collections` keeps each binary heap in a private list and restores heap
order with `swap`, so sifting never copies or drops a payload.

`std.bytes` does not use collection slots. Its private owner holds a contiguous
one-byte-per-element buffer, reached only through range-checked runtime
operations that never expose an address. See [std.bytes](../../stdlib/bytes.md).

Reservation obtains bucket, link, and row capacity before publishing indices or
transferring owners. Failure preserves contents and order, though capacity may
have grown. Relocation ignores dead rows. A popped inline payload stays readable
until mutation or receiver release; codegen snapshots it before either.

## Narrow native helpers

### Scalar list indexing

Integer, float, and `bool` reads and writes through any list place (local,
field such as `self.xs[i]`, borrowed receiver, or nested row `grid[i][j] += 1`)
compile to inline machine code with no runtime call (issue #509):

- **Header layout:** Codegen loads the first-row address, stored byte count, and popped-row flag using offsets from `plenty-runtime/src/list_layout.rs` (checked against `repr(C)` `Collection` and `Entries`). Scalar rows are 1, 2, 4, or 8 bytes. The length of a borrowed list of any element type is read inline the same way (byte count divided by constant row size, shifted for powers of two, minus the popped-row flag).
- **Bounds and negative-index check:** One unsigned comparison accepts `0..len`; other indices take a cold path that adds `len` and rechecks, avoiding normalization on nonnegative indices (issue #715). Constant or proven-nonnegative indices emit only the single comparison, joining on the row address (issue #720). Dominated checks on the same rows, length, and index reuse the verified address (issue #721).
- **Typed loads and stores:** Reads preserve payload bits before narrowing; `f32`/`f64` elements (and quantities over them) load directly into float registers (issue #812). In a summing loop, Cranelift 0.137.0 still loads into a register before `addsd` rather than folding a memory operand because the result feeds both back edge and exit across a separate latch block (`experiments/kernels/float-loads/upstream-use-state.md`, issue #853).
- **Trap path:** Out-of-bounds indices store the original index and length into a function scratch slot and call `plenty_trap_list_index` with its address, keeping loop values off call-argument registers.
- **Aliasing:** Outside the loop caches below, addresses are not cached across source operations, so growth between accesses is observed. Owned temporary lengths and scalar reads/by-value iteration use `plenty_list_len` and `plenty_list_scalar_get`, bypassing the generic operation argument block ([entry symbols](runtime.md#entry-symbols)).

### Loop header caching and bounds-check elimination

A `for` or `while` loop caches the length and first-row address of a named
scalar list (or scalar-list field `self.items[i]`) defined before the loop
(issues #429, #715, #717), lowering `xs[i]` to `ListScalarGetView` /
`ListScalarSetView`:

- **Other element types and clists:** Non-scalar lists cache row headers for `ElementRefView` (`bodies[i].x`, `&mut bodies[i]`, issue #739). Named clists cache row count and accessed column pointers for `GetView`/`SetView`, sharing one bounds check across fields of the same row (issue #759).
- **Mutability and call eligibility:** Immutable shared references always qualify. Owned lists, exclusive references, and retargetable bindings qualify when the finished loop cannot resize or replace the list (only arithmetic, control flow, loan bookkeeping, `?`, row access/references, length queries, views, and safe direct calls; no write to the binding). Because Plenty has no globals, a direct call is safe unless it takes a `&mut` list/class reaching the cached list or borrowed from a reference parameter, or a by-value argument holding references. Indirect calls, closures, and other ops fall back to `ListScalarGetRef` / `ListScalarSetRef` / `ElementRef` / clist `Get`/`Set`. Caches live in ordinary locals rather than Cranelift `readonly` loads so a later `append` remains visible.
- **Outer-loop hoisting:** A loop offers its caches to enclosing loops (issue #943). If the binding precedes an enclosing loop that passes the same test (including inner `RangeLength`), header reads hoist outward and sibling loops share one read. Exceptions that stay before their own loop: a length serving as the loop's own `range(len(xs))` stop (needed in one local by the range bounds proof), `Bytes` caches, and loops rejected by the test (such as collection `for` loops). Where the [guarded numerical state pass](numerical-loops.md) replaces an outer loop, it restores fallback reads.
- **Bounds-check elimination and loop duplication:**
  - `for i in range(start, len(xs))` (nonnegative constant `start`, step 1) and `for i, x in enumerate(xs)` (no start) omit bounds checks on immutable parameters, slice views (including a saved local `n = len(xs)`), or loop-cached lists when the stop is literally `len(xs)`. Owned `for x in xs` loops omit both bounds and counter-overflow checks.
  - A `while lo < hi` loop over an un-reassigned slice view checks once before entry when its body starts by indexing `hi` (and optionally `lo`), `lo` starts nonnegative and only grows, and `hi` changes only by checked subtraction of constants.
  - Other small `for i in range(start, stop)` (step 1, nonnegative `start`) and `while` loops (body at most 256 operations, no calls, no nested `range` loop) compile a checked and unchecked copy behind one pre-loop test comparing `stop` (or `u8`/`u16` max `255`/`65,535`, issue #760) against each cached list/view length for indices `i`, `i + k` (`0 <= k <= 64`), unchanged indices, and nonnegative constants. Divisions and `i + k` (`k > 1`) overflow checks remain in both copies.
  - After a dominating row bounds check on an SSA `i64` index, adding `1` omits its overflow check because valid indices cannot equal `i64.MAX` (issue #930).

### `Bytes` loop caching and text/byte helpers

The loop-caching analysis also caches a `std.bytes.Bytes` place (local,
reference parameter, or field path) for `get(i)` and `set(i, value)` (issue
#843):

- **Setup:** Reads length via `plenty_bytes_len` (or reuses a `data.len()` range stop) and rows via `plenty_byte_view_rows` (reads) or `plenty_byte_view_rows_mut` (writes, requiring an exclusive setup borrow; if an earlier loan of the owner may be live at loop entry, the setter keeps its method call, issue #1013).
- **Loop body:** Lowers to `BytesGetView`/`BytesSetView`—a direct load/store when the range proves bounds, or one unsigned check with a cold fallback to the method so the original `std` message and caller note are preserved. Any resizing method (`push`, `clear`), `&mut` call on the buffer/owner, reassignment, or unclassified op restores method calls.

Outside cached loops, scalar text and byte queries call narrow helpers directly:

- **`std.bytes` and `bytes`:** `Bytes` reads/writes/len call `plenty_bytes_item`, `plenty_bytes_set_item`, and `plenty_bytes_len`; `Bytes.push` reads its storage owner through the exclusive field reference into `plenty_bytes_push` with no retain/release. Static `bytes` `len`, indexing, and iteration are [inline loads](emission.md#bytes-values).
- **`str` queries:** `len`, `byte_len`, `isascii`, scalar indexing, `ord`, and forward/reverse iteration cursors call `plenty_text_*` helpers (`plenty_text_ord` returns `u64::MAX` for non-single-scalar text; codegen builds `Result` inline; scalar results are always inline).
- **Ownership elision:** A text or byte owner reached through a place (local, parameter, field, row) or full-expression temporary is read in place without retain/release, since nothing runs between the load and the helper. Indexing traps match the generic path's site and message.

### Read-only operand elision

`startswith`, `endswith`, `find`, `rfind`, and `count` call
`plenty_text_starts_with` and siblings with both texts in registers (`find` and
`rfind` return `u64::MAX` on miss and build `Option` inline).

Codegen reads copied operands in place—removing their retain and skipping their
release—when the source remains live across side-effect-free operand pushes
(loads, literals, references, last-use moves, stack swaps; tracking stops at
calls or conditionals). This applies to:

- Text searches, `in`, `==`, `<`, and all-text/scalar runtime ops (`replace`, `upper`, concatenation).
- Read-only collection ops of any element type: dictionary `get`/`get_ref`/`get_mut`/indexing; list `get_ref`/`get_mut`/`find`/`rfind`/`count`; `in` on lists, dictionaries, sets, ranges, and text; set subset/superset/disjoint checks; and non-resizing `Bytes` reads/writes/scans.

Operations that may release a stored value (`pop`, `discard`, inserts) keep the
copy's retain because the released entry could be the operand's source.

### Dictionary inserts and `get_or_insert`

Inserts transfer ownership of their operands without adjusting counts (issue
#762): every passed operand is already owned, so `insert`, `add`, `append`, and
`get_or_insert` misses adopt that count and failed inserts release it once.

- **`get_or_insert`:** Calls `plenty_dict_get_or_insert(dictionary, key, value)` directly with register operands and two return words. On a hit, the runtime releases affine operands and codegen tests the hit flag to release copyable operands inline.
- **`str` keys with copyable values:** Call `plenty_dict_get_or_insert_text`, which tail-calls a key-form-specific fast path (inline `<= 7`-byte keys vs. heap/literal keys) that returns first-candidate hits without building a `Slot` record; misses and non-trivial probes tail-call the slow path (issue #931).
- **Lazy `get_or_insert_with`:** Uses compiler-private probe and commit ops. The probe writes the existing address, hash, vacant bucket, and table length to caller-owned stack storage; generated control flow invokes the checked factory only on a miss and commits with the saved probe (relocating the bucket if the factory grew the table). Unused operands drop on hits, factory errors map to `DictInitError.Factory`, and allocation failure releases adopted operands.
- **`get_or_insert_bytes`:** Calls `plenty_dict_get_or_insert_bytes(dictionary, address, count, value)` with the view's two words (issue #949). First-candidate inline/heap hits return without a call; other outcomes tail-call byte comparison and—on a miss—validate UTF-8, build the key, and insert using the precomputed hash. Generated code releases the default on hits; the runtime releases it on errors.

### In-place receiver mutations

Mutations through `&mut` receivers (`insert`, `pop`, `discard`, `clear`, set
updates, `reverse`, `sort`) read the collection owner in place under the
exclusive loan with no retain/release.

- **Unit-returning mutators:** `clear`, `reverse`, `sort`, `swap`, and set updates return `()` instead of aliasing the receiver, avoiding count updates (issue #813).
- **Builders:** Literals, comprehensions, and `collect()` move each element from a hidden local directly into the builder's owner with no retain/release (issue #826).
- **Set updates:** `intersection_update` and `difference_update` also read their `&set` argument in place when its source remains live (parameter, local, parked temporary, or reference-reached field/element such as `grid[0].difference_update(&grid[1])`, issue #825). Removed keys cannot hold collections, so a key's `__del__` cannot alias the argument. The receiver may be a local, `&mut` parameter, field, or list element (`grid[i][j]`), since index evaluation can only trap (issue #831); dictionary values cannot be mutably borrowed by index.

### Element references, borrowed loops, and slices

- **Element references:** `&xs[i]`, `&mut xs[i]`, `&mut grid[i][j]`, and implicit field projections (`bodies[i].x`) check the index inline and compute `rows + index * row_bytes` (issue #739); out-of-bounds calls `plenty_trap_list_index`. Dictionary element references still use a runtime operation.
- **Borrowed list loops:** `for x in &xs`, `for x in &mut xs`, and `reversed(&xs)` read length and first-row address once before the loop and step by `row_bytes` without copying the owner. The loop holds the list's loan from its first condition to its last body use, keeping the cached pointer valid while preserving reference semantics for writes and returns.
- **Byte slice views and text conversion:** Shared views call `plenty_byte_view`; exclusive `Bytes` slices call `plenty_byte_view_mut` (issue #1013), both returning `(address, length)` in registers. Written slice bounds test `start <= stop <= len` with two unsigned comparisons and clamp negative or out-of-range bounds in a cold block (issue #931). `Bytes.to_text` calls `plenty_bytes_to_text(address, count)`, returning inline text directly for ASCII ranges up to 7 bytes and validating/copying once otherwise.

Managed reads and some nested projections retain the generic ownership path.
String length is cached, UTF-8 scalar indexing scans boundaries, and text
iteration uses a byte cursor. Compiler-generated builder/iterator locals count
toward the 256-slot limit. `examples/collection_bench.py` and
`examples/collection-bench.md` provide reproducible workloads and measured
costs.
