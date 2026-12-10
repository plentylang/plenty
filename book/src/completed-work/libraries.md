# Completed library and application work

[Completed-work index](../completed-work.md) · [Remaining work](../backlog.md)

The initial library slices below shipped. “Complete” refers to that bounded
slice, not every extension of a module. The backlog owns all remaining
candidates; linked references define current behavior and platform limits.

## Summing numeric iterables

[`std.math.sum`](../design/stdlib/math.md#summing-an-iterable) and the serial
pipeline terminal accept an optional start and add in source order. Integer
sums report the first overflow and floating sums retain IEEE behavior.
Coercible newtypes with forwarded addition preserve their nominal type.
The one math function replaces `sum_iter`, `sum_float` and `sum_iter_float`.

## ANSI terminal styling

[`std.cli.ansi`](../design/stdlib/cli-ansi.md) adds chainable colors and
attributes to CLI text. Rendering honors terminal detection and the color
environment, with a Windows virtual-terminal mode hook. `as_str()` shares the
original text for string APIs. Implicit wrapper-to-string coercion remains a
compiler design question (issue #1053). Styled fields reject format specs,
and the complete escape sequence and text must fit the byte budget before
the formatter writes any part of the styled value (issue #1054). The standard
module import test binds each module under a distinct alias so it checks both
`std.cli` and its `std.cli.ansi` submodule (issue #1055).

## Frequency counters

[`std.collections.Counter`](../design/stdlib/collections.md#counter) counts
dictionary keys, supports signed adjustments, and reports the most or least common keys with ties in insertion order.

## Fixed-size heap operations

Both [heap types](../design/stdlib/collections.md#heaps) can build a queue
from an owned list in linear time. A min-heap's `push_pop` keeps the larger of
the root and the incoming value. `replace_top` always replaces an existing
root. The [top-three example](../tutorial/07-modules/05-priority-queues.md#keep-the-three-highest-scores)
keeps the largest scores as they arrive.

## Windows outbound TCP and hostname resolution

The manager can [resolve release hostnames and open outbound TCP connections](../design/stdlib/net.md#limits) on Windows x64. Nonblocking socket operations support deadlines and cancellation (issue #1035).

## Windows TLS trust roots

The manager can construct its HTTPS client from [Windows trust roots](../design/stdlib/tls.md#trust-roots-and-configuration) (issue #1035). The snapshot accepts roots whose effective Windows usages explicitly permit both TLS client and server authentication.

## Windows directory enumeration

Windows x64 supports listing UTF-8 child names through an [open directory](../design/stdlib/fs/helpers.md). Each listing has its own cursor (issue #1035).

## Windows toolchain selection

On Windows x64, the manager can read the [current working directory](../design/stdlib/env.md#working-directory) to locate a project pin. Standalone executables read [Unicode command-line arguments](../design/facilities/02-io/streams-args.md#arguments), including an invocation path outside the active ANSI code page (issue #1035). [Path display](../design/stdlib/path.md) escapes Windows path bytes for manager selection diagnostics.

## Windows installation staging directories

Windows x64 supports [private temporary directories](../design/stdlib/fs/temporary.md) under a held parent, with exclusive creation, identity-checked cleanup and bounded deletion of ordinary staged files (issue #1035).

## Windows manager lockfiles

Windows x64 supports [shared and exclusive lock acquisition and close](../design/stdlib/fs/lock.md) for private manager lockfiles. Windows foreground [compiler dispatch](../design/stdlib/process.md#replacing-the-current-process) transfers the selected native lock handle at process creation and forwards the child exit status. The native sharing reservation keeps an exclusive contender out while another process retains a copy of the shared handle (issue #1035).

## Windows setup file operations

The compiler now uses the Windows x64 C return convention for byte views and other two-word native helper results (issue #1042). The native Windows runner verified fresh manager setup, executable hashes and partial-install recovery with this fix.
Windows x64 supports [ordinary file streams](../design/stdlib/io.md) and [private, rooted file creation and publication](../design/stdlib/fs/helpers.md) for staging the manager and its compiler proxies (issue #1035).

## Windows path joining

The manager can [join UTF-8 paths](../design/stdlib/path.md) to its home directory, drive and share roots on Windows x64 (issue #1035).

## Windows executable filenames

On Windows x64, [path filenames and parents](../design/stdlib/path.md) accept UTF-8 drive and share paths. The manager uses the filename to select its command or compiler proxy (issue #1035).

## Windows manager child directories

[Rooted directory creation](../design/stdlib/fs/helpers.md) opens and creates named children relative to a held Windows directory. These operations create the manager’s locks and toolchains directories (issue #1035).

## Opening the Windows manager home

Windows x64 supports [opening a directory and applying its private ACL by handle](../design/stdlib/fs/helpers.md) and [resolving its canonical path](../design/stdlib/fs/metadata.md). A final junction is refused for root acquisition and followed for canonicalization (issue #1035).

## Windows manager home directory creation

On Windows x64, [ordinary directory creation](../design/stdlib/fs/creation.md#windows-x64) can create a missing manager home with a protected owner ACL and accept existing directories on retry (issue #1035).

## Windows absolute path recognition

[`Path.is_absolute()`](../design/stdlib/path.md) recognizes drive-qualified and network paths on Windows. The manager uses this check on its home override before accessing the filesystem (issue #1035).

## Single-variable environment lookup on Windows

The manager can read its home override through [`std.env.get_bytes`](../design/stdlib/env.md) on 64-bit Windows. Lookup distinguishes missing and empty variables and preserves Unicode text (issue #1035).

## Outbound TCP for macOS manager downloads

The [network runtime](../design/stdlib/net.md#limits) supports DNS resolution, outbound IPv4 and IPv6 TCP, and cancellable single-handle waits on 64-bit macOS (issue #1041). The manager uses these operations through its existing HTTPS client.

## Rooted publication of named files on macOS

On 64-bit macOS, [rooted filesystem operations](../design/stdlib/fs/helpers.md) support exclusive file creation, descriptor-based permission changes and atomic same-directory rename with an existing-destination check.

Rooted enumeration, temporary directories and [confined archive extraction](../design/stdlib/archive.md#extraction) use held directory descriptors. Extraction writes each file exclusively inside the private staging tree and publishes the tree with one no-replace rename (issue #1036).

## Single-variable environment lookup on macOS

[`std.env.get` and `get_bytes`](../design/stdlib/env.md) read individual environment variables on 64-bit macOS (issue #1038). The manager can also read the current directory to search for a project toolchain pin (issue #1040).

## Toolchain lock inheritance on macOS

[`Command.exec`](../design/stdlib/process.md) on 64-bit macOS carries explicitly selected file descriptors, including shared toolchain locks, into the replacement executable (issue #1037).

## Rooted opens on macOS

[Rooted directory and file opening](../design/stdlib/fs/helpers.md) supports macOS through no-follow descriptor-relative opens (issue #1033).

## B38: Library breadth

Issue #49's initial B39–B70 slices are delivered. Modules are implemented in
Plenty unless native complexity/security warrants a wrapper (issue #505,
local PR #578); large native dependencies use separately packaged
[engines](../design/toolchain/01-building/engines.md) (issue #504, local PR #579).
The [catalogue rationale](../proposals/standard-library-scope.md) records the
scope decision, not a second task list.

| Delivery | Contract / evidence |
| --- | --- |
| [Arbitrary-precision integers](../design/stdlib/bigint.md) ([completed proposal](https://github.com/plentylang/completed-proposals/blob/main/bigint.md)) | Inline `i64` values and canonical `u64` limbs, fallible arithmetic, Karatsuba, Toom-3 and packed five-prime NTT/CRT multiplication, Knuth division, bounded divide-and-conquer radix conversion, and compiler widening-multiply/add-with-carry methods (issue #481 design; B38 implementation). |
| [XML](../design/stdlib/xml.md) | Bounded UTF-8 events and validating writes without DTDs/external entities (issue #462). |
| [Advisory file locks](../design/stdlib/fs/lock.md) | Owned shared/exclusive Linux and macOS locks (issue #1034), nonblocking acquisition and cancellable deadline waits; close-only lifetime preserves inherited descriptions (issue #774), with [explicit child inheritance](#explicit-child-file-inheritance) (issue #777). |
| [Ordinary-path directory creation](../design/stdlib/fs/creation.md) | New `fs.create_dirs` follows OS symlink and dot-segment resolution, applies the requested mode to each missing level and returns unit without opening readable handles. The rooted API remains strict. |
| [Directory trees](../design/stdlib/fs/helpers.md#creating-a-directory-tree) | `Root.create_dirs` opens or creates each relative component with an explicit mode, refuses symlinks/non-directories/`..`, accepts concurrent creators and keeps partial creation (issue #906). |
| [Filesystem watch](../design/stdlib/fs/watch.md) | Bounded Linux inotify batches, overflow reporting and readiness integration (issue #484). |
| [Templates](../design/stdlib/template.md) | Bounded Jinja-style interpolation, filters, conditions, named inheritance and HTML escaping over explicit JSON (issue #499); reusable bounded text and quote-specific attribute escaping (issue #823); raw-value per-placeholder escape contexts with explicit filter chaining (issue #834); registered fragment composition with isolated object/loop/inheritance scopes and shared render budgets (issue #835); bounded scalar comparisons, boolean composition and flat `elif` chains (issue #836). |
| [Linalg](../design/stdlib/linalg.md) | Finite f64 matrices, solves and dense decompositions over allocation-safe faer kernels, with engine-parameterized build/packaging/CI (issue #490). |
| [MIME](../design/stdlib/mime.md) | RFC 9110 media parsing/building/formatting/matching and the extension table used by HTTP files (issue #485). |
| [Images](../design/stdlib/image.md) | Plenty over `std.compress`: bounded owned 8-bit buffers, all PNG colour types/depths/Adam7 decoding, encoding, crop, conversion and nearest/bilinear resizing; dimensions/bytes checked before allocation (issue #476). |
| [Statistics](../design/stdlib/stat.md) | Finite-f64 descriptions, inclusive quantiles and normal/uniform/exponential distributions with explicit fixed-draw sampling (issue #494). |
| [Sketches](../design/stdlib/sketch.md) | Dense HyperLogLog, reservoir quantiles, Misra–Gries bounds, static xor/scalable cuckoo filters, bounded memory and versioned checkpoints (issues #496–#498). |
| [Key/value database](../design/stdlib/kv.md) | Named ordered byte maps, transactions and bounded scans in Plenty over SQLite; versioned file schema and [engine decision](../design/stdlib/kv-engine.md) (issue #495). |
| [UUID](../design/stdlib/uuid.md) | Canonical text/network bytes, OS-backed v4/v7 and allocation-free numeric sort keys (issue #461). |
| [System](../design/stdlib/system.md) | Bounded Linux procfs snapshots for CPU/memory/load/uptime/block devices/disk I/O/processes (issue #487). Positive, fallible CPU-availability estimates for pool sizing and a [coverage/backend assessment](../design/stdlib/system-backends.md) were added by issue #716; Linux uses affinity and visible conventional cgroup quotas, with explicit platform limits. |

Remaining breadth is **B38** in the [backlog](../backlog.md).

### Standard-library decimal core (issue #1023)

[`std.decimal`](../design/stdlib/decimal.md) makes the 38-digit core available
through a standard import. Construction and numerical operations use fixed
storage. Scale-preserving display, explicit rounding, binary64 conversion
and numeric `compare` are part of the public API. The compiler rejects
`==` and `!=` with a hint to compare numerically.

Arithmetic uses the caller's trap or `checked:` boundary and supplies a
deterministic wrapped result. Division requires `NonZero[Decimal]`.
`allocate` splits an amount exactly at its stored scale, giving the earliest
shares any extra units and propagating allocator failure. Constructors are
module functions, consistent with Plenty's class support. The [decimal quick start](../design/stdlib/decimal-quick-start.md)
uses a parcel bill to teach scale, rounding and exact splitting.

Both native compiler profiles passed **38,899 differential cases each**,
including 7,651 compatible vectors from CPython and 184 from libmpdec 4.0.1.
The verification package also tests allocation denial, typed overflow and
scaled zero divisors. The [General Decimal Arithmetic operation map](https://github.com/plentylang/completed-proposals/blob/main/decimal-operations.md)
relates the specification to the bounded API and identifies common components.
Fused multiply-add uses the exact intermediate product and shared signed
addition before rounding once to an explicit scale. Its verifier compares
against CPython’s `Decimal.fma` and applicable external `.decTest` vectors.

### B86 exact decimals

The bounded decimal milestone is complete. The module covers exact literals,
38-digit arithmetic, explicit rounding, amount splitting, formatting, numeric
collection keys and dataframe, Parquet, JSON and CSV interchange. The four
[rounding methods with status](../design/stdlib/decimal.md#detecting-inexact-arithmetic)
report whether the returned value differs from the exact result. The verifier
checks this per-operation flag against CPython and upstream decimal test vectors.
The [operation map](https://github.com/plentylang/completed-proposals/blob/main/decimal-operations.md) documents the boundary
with general decimal floating-point arithmetic.

### Decimal JSON and CSV interchange (issue #1028)

JSON's typed decimal APIs read the original number token and write an unquoted
number at the stored scale. The CSV reader and writer expose typed decimal
fields, use the configured dialect and limits, and report a positioned parse
cause for malformed fields. Tests exercise both compiler profiles, maximum
precision and scale, exponents, short reads, quoting, limits, and invalid
input. The ordinary JSON tree and float codecs keep their existing types.

### Decimal dataframe columns (issue #1027)

The optional Polars engine exposes [Decimal128 columns](../design/stdlib/dataframe-types.md#fixed-point-decimal-columns)
with exact rescaling and typed scalar, bulk and nullable extraction.
Frame and query schemas report precision and scale. Parquet preserves
the coefficients, precision, scale and null values. The native integration
probe verifies the full 38-digit coefficient, scale 38, nulls, and streaming
Parquet scans in both compiler profiles. On x86-64 GNU/Linux the engine
grew from 151,591,152 to 160,897,704 bytes. The existing nested-column
fixture executable was 527,192 bytes in both builds.

Issue #1029 reduced the native constructor's peak memory by appending each
validated coefficient directly to a pre-sized Polars column. The constructor
publishes the column after every row passes validation. On x86-64 Linux,
four million rows took peak process memory from 256 to 134 MiB for dense
input and from 257 to 135 MiB with every seventh row null. Median construction
time across seven runs fell from 122 to 50 ms and from 130 to 49 ms,
respectively.

### Decimal collection keys (issue #1026)

Dictionaries and sets use an allocation-free canonical projection of a
decimal's coefficient, scale and sign. Equivalent numeric keys have the
same hash and lookup identity, including within tuple, class and enum keys.
Replacement and deduplication preserve the original stored scale.
Integration tests cover growth, removal, nested keys, scaled zeroes, and
named set relations. Use `Decimal.compare()` for explicit value comparisons.
Sets, dictionaries and key views with Decimal keys reject `==` and `!=`.

### Decimal fixed-point formatting (issue #1025)

Decimal f-string fields accept fixed-point precision, sign, padding,
alignment and grouping. The formatter rounds ties to even with the
full coefficient, including across the two coefficient words. Precision
can add trailing zeroes beyond the stored scale. The amount tutorial
uses the fixed-point spec, and integration tests cover boundary rounding,
dynamic precision and text conversion.

### Decimal arithmetic signatures (issue #1024)

Issue #1024 corrected how the former generated listing presented scalar and
tuple results for decimal arithmetic. The [decimal arithmetic reference](../design/stdlib/decimal.md#arithmetic-and-rounding)
describes ordinary return values, which calls can overflow in `checked:`,
and the allocation error from `allocate`.

### Bounded decimal core prototype (issue #1020)

The [decimal proposal](https://github.com/plentylang/completed-proposals/blob/main/decimal.md) first had a runnable
Plenty-only prototype in `experiments/packages/decimal/`. It stores up to 38 digits and
0–38 fractional places in a copyable value. Parsing, exact arithmetic,
comparison, explicit rounding, division and integer and binary64 conversions
use fixed stack storage. The consumer can print the preserved scale through
the standard formatter.

The verifier runs generated CPython decimal comparisons and reads compatible
General Decimal Arithmetic and libmpdec cases from local source trees. It
checked **22,350 cases in each profile**, including 7,651 vectors from CPython
and 184 supplied with libmpdec 4.0.1. A second seed checked 14,519 more generated
cases per profile. The package tests also run the numerical core with further
allocations refused.

The prototype used explicit `Result` overflow, a named numeric comparison and
a validated divisor owner. The compiler rejects structural equality for
`Decimal` and values containing it, including equality-based searches.
The [standard-library core](#standard-library-decimal-core-issue-1023)
supersedes the path dependency. The package remains a verification harness.

### Caller-site library arithmetic (issue #1021)

[`@arithmetic` methods](../design/language/03-types/numbers.md#standard-library-arithmetic)
return an overflow Result internally. Direct calls and value-producing
operators yield the success value. Failure returns the original typed error
from an explicit `checked:` block or reports an arithmetic trap at the call.
The std-only annotation supports the bounded decimal core's planned
overflow contract. The test fixture exercises class and tuple results,
wrapped values, named arguments, local recovery and the caller note in both
compiler profiles. The [decimal core](#standard-library-decimal-core-issue-1023)
uses the mechanism for its overflow contract.

### Nonzero standard-library values (issue #1022)

[`ZeroTest`](../design/language/07-generics/index.md#zerotest) lets a trusted
standard-library class use `NonZero[T]`. Conversion rejects zero through the
class's predicate. Successful multiplication and negation preserve the wrapper
and return typed overflow from a `checked:` block. A fixed-storage fixture
exercises the contract in both compiler profiles, including scaled zeros.
Integer literal conversion and integer divisor proofs retain their existing
contracts. The [decimal core](#standard-library-decimal-core-issue-1023)
opts in for validated divisors.

### Bigint scratch and limb costs (issue #987)

Issue #987 closed after the [division workspace change](#bigint-division-workspace-issue-987).
[B100](../backlog/bigint-performance.md) collects the remaining performance
questions and compares the delivered operations with Malachite. The measurements
in the individual delivery records describe each change at the time it shipped.

Karatsuba now borrows operand limbs and combines its three products directly
into the result instead of constructing shifted intermediate bigints. Fixed
multiplication and division scratch loops borrow views, and each text conversion
shares its radix powers. Small parsing retains its allocation-free scalar path;
single-word rendering avoids a power cache. Immediate scalar tuple destructuring
also keeps widening-multiply and carrying-add results in compiler scalar values.
The retained comparison in `experiments/bigint-comparison/performance/`
records instruction counts against the merged baseline and independent Malachite
oracle, including the substantial remaining gap. No native bigint dependency
is introduced.

The initial algorithm work for issue #987 added a direct Plenty two-prime
NTT/CRT path with 16-bit digits for large balanced products, using exact
Montgomery and Shoup arithmetic and reusable fixed scratch. Its investigation
and before/after evidence are retained in
`experiments/bigint-comparison/algorithm/`.

The follow-up in `experiments/bigint-comparison/algorithms-next/` adds Toom-3
for medium products, with evaluations at 0, ±1, 2, and infinity, and replaces
the large-product path with five-prime NTT/CRT over 128-bit digits (two `u64`
limbs). The independently generated, approximately 60-bit Proth primes have
exact primality witnesses retained in `algorithms-next/constants.py`. Residue,
root and product arithmetic uses exact Montgomery reduction with R = 2⁶⁴;
Garner CRT reconstructs coefficients in five scalar `u64` words before
base-2¹²⁸ carries. At 65,536 bits per operand, packing reduces the transform
length to 1,024 from the original 8,192 and intermediate 32-bit path's 4,096.
Karatsuba and Toom-3 write their low and high products into disjoint final-output
regions, avoiding two owned recursive product arrays. Evaluation and
interpolation scratch remains
fallible. Toom-3 currently starts at 128 limbs with nonempty thirds in both
operands and a size ratio at most 5:4; the NTT retains its 1,024-limb minimum per
operand, 2:1 ratio, seven-eighths occupancy and 524,288 combined-limb limit.
Occupancy includes odd-limb padding in the actual 128-bit digit counts; the
primes' 2⁴⁰ transform order exceeds the retained cap. Independent Python,
Malachite and Plenty oracle checks pass 608 products; the constants proof checks
the arithmetic bounds and primality witnesses. There is no new public API,
native dependency, copied third-party code or tables, floating-point arithmetic,
or SIMD.

Final measurements reduce multiplication from about 40.84 million to
16.31 million instructions at 65,536 bits (2.50×), and from 84.36 million to
33.92 million at 131,072 bits (2.49×). The remaining Malachite gaps are about
18.4× and 19.0× respectively. The experiment report in
`experiments/bigint-comparison/algorithms-next/` records the exact final counts
and timings. This version preceded truncated transforms and radix-power squaring.

Issue #705 corrects the [archive PAX decimal parser](../design/stdlib/archive.md#limits)
to accept every nonnegative `i64`, including its final eight values. Boundary
tests cover both optimization modes, overflow and malformed digits; the separate
TAR content-length cap remains 2⁶² bytes.

### Bigint long-division scratch (issue #987)

Each trial quotient uses a bounded row of the numerator scratch. A
multiply-add with a complemented digit produces both the difference digit and
its borrow. Division packs the remainder from the same scratch and skips
scaling by one. The signed floor and remainder rules still apply, including
when Knuth’s quotient estimate requires adding back the divisor.

At 65,536 bits, division used 61.5% fewer instructions and decimal rendering
used 18.2% fewer on the Linux x86-64 reference host. The workloads and
extracted row kernel are in `experiments/bigint-comparison/division/`.
At this stage large division was quadratic for similar quotient and divisor widths.

### Bigint radix rendering (issue #987)

Multiword integers now render into one shared ASCII buffer sized from the
bit length. Non-power-of-two leaves divide by a radix power that fits one
base-2³² digit. Bases 2, 4, 8, 16, and 32 extract digits directly from the
limbs. Exact caps still count magnitude digits, including when the sign
requires an extra output byte.

At 65,536 bits, decimal rendering used 74.7% fewer instructions on the
Linux x86-64 reference host. The Malachite differential corpus matched all
16,378 outputs, and regression tests cover exact caps for every radix in
both compiler modes. The algorithm trace and measurements are in
`experiments/bigint-comparison/radix-render/`. This version used quadratic division at recursive splits.

### Bigint 64-bit division (issue #987)

Multiword division now works on 64-bit limbs and reuses the reciprocal of
the normalized leading limb for each quotient estimate. Recursive radix
rendering shares each prepared divisor by exponent. Skipping whole zero
limbs in the divisor reduces the work for powers of ten.

At 65,536 bits, balanced division used 55% fewer instructions and decimal
rendering used 42% fewer on the Linux x86-64 reference host. All 16,378
outputs in the Malachite corpus matched. Regression tests cover quotient
correction, low remainder limbs, signs and recursive radix caps in both
compiler modes. The algorithm and measurements are in
`experiments/bigint-comparison/wide-division/`. This version still used quadratic division.

### Bigint division and rendering latency (issue #987)

Word arithmetic now derives each trial-product borrow without a
data-dependent branch. Radix leaves divide by a 64-bit radix power and
share its reciprocal for the conversion. Decimal leaves extract 19
digits per scan. The regression suite covers exact caps at chunk
boundaries in both compiler modes.

The latency measurements and Malachite algorithm trace are in
`experiments/bigint-comparison/latency/`. The balanced division
regression from the first 64-bit implementation is addressed. A
recursive quotient-block prototype remains slower through 131,072 bits.

### Bigint single-word division (issue #987)

Floor division, remainder and checked divmod by any one-limb magnitude use
direct 64-bit short division. The quotient owns the copied dividend limbs
and also supplies the space for signed floor correction. The radix renderer
shares the normalized word loop. The public timings and validation are in
`experiments/bigint-comparison/word-division/README.md`.

### Bigint division workspace (issue #987)

General floor division makes bulk copies for the normalized operands and
quotient workspace. Every quotient digit is overwritten, including zero
digits in short, recursive and Barrett quotients. The workspace experiment
and comparison with a two-limb estimate are recorded in
`experiments/bigint-comparison/wide-division/README.md`.

### Bigint two-limb division (issue #987)

Same-sign two-limb operands with a smaller dividend magnitude return a zero
quotient and a copy of the dividend. The two-limb division loop otherwise
reuses one precomputed reciprocal throughout the dividend.
The three-by-two loop carries the exact remainder in two words, and the
quotient buffer also serves signed floor correction. Timings, neighboring
divisor sizes and exact-result checks are recorded in
`experiments/bigint-comparison/word-division/README.md`.

### Bigint recursive division and radix reciprocals (issue #987)

Large balanced division processes quotient blocks recursively using
multiplication to correct the truncated-divisor estimates. Non-power-of-two
rendering shares a split exponent at each depth. Qualifying repeated
splits cache a multi-limb Barrett reciprocal and use a cyclic transform for
the correction product. Both algorithms use the existing fallible limb
storage and retain the floor-division and exact digit-cap behavior.

The algorithm trace and timings in `experiments/bigint-comparison/block-division/`
record the crossover against optimized Algorithm D and Malachite.

### Bigint grouped radix parsing (issue #987)

Parsing packs power-of-two digits into limbs and builds other bases in
word-sized groups. Large inputs share split powers and combine limb
products directly. Generating a large radix power omits whole low zero
limbs and squares in one forward transform. Signs, exact digit caps, and
fallible allocation are preserved.

Both compiler modes check mixed-case inputs around limb boundaries and
large grouped parsing against a separate power expansion. The algorithm
trace, elapsed times, and differential checks are in
`experiments/bigint-comparison/radix-parse/`.

### Bigint short-quotient division and skewed products (issue #987)

Large, unequal products split the longer input into blocks where
full-size blocks can use the packed transform. The overlapping partial
products reuse one scratch row. Large divisors with short quotients can
use the existing recursive quotient estimate when the correction
product can use a direct or blocked transform.

Regressions in both compiler modes cover saturated and two-step
quotient correction, signed floor division with skipped low limbs,
and multiplication carries across block boundaries. The elapsed-time
sweep and independent checks are in
`experiments/bigint-comparison/short-division/`.

### Bigint truncated transforms and Newton reciprocals (issue #987)

Linear multiplication skips padded transform values. Full blocks of a skewed
product reuse the shorter operand's transform and roots, with scratch bounded
by the block width. The transform applies normalization before its inverse
pass.

Wide Barrett reciprocals use a precision-doubling Newton iteration. Division
also uses them for large operands when each quotient block can use a short
cyclic correction. Exact product and quotient fixtures cover odd packed
lengths, carry boundaries, and rounded reciprocal prefixes. Benchmark data
and the reciprocal error bound are described in
`experiments/bigint-comparison/truncated-transform/`.

### Bigint vector multiplication for skewed operands (issue #987)

Multiplication can reuse the shorter operand’s prepared AVX2/FMA transform
across full blocks when the operand lengths exceed the one-shot kernel’s
width ratio. The portable prepared product handles machines outside the
vector kernel’s requirements. The elapsed-time comparisons and exact-result
checks are in `experiments/bigint-comparison/skewed-vector/README.md`.

### Bigint medium skewed products (issue #987)

Products with a 256–1,023-limb shorter operand and a longer operand over
twice that width use balanced tiles. Full tiles reuse a prepared AVX2/FMA
transform where available. The portable fallback shares Karatsuba and
Toom-3 scratch across tiles. Timing comparisons and carry, tail and
fallback checks are in `experiments/bigint-comparison/skewed-vector/README.md`.

### Bigint cyclic correction across limb boundaries (issue #987)

A divisor at or just above a power-of-two limb width can use Barrett
division with a cyclic transform at that width. A second residue from a
short low product reconstructs the exact correction. Qualifying Newton
steps use the same technique to recover their residuals.

The report in `experiments/bigint-comparison/cyclic-products/` records the
crossover, exact validation, and the scalar radix-4 and guarded high-product
trials.

### Bigint reusable Barrett transforms (issue #987)

Barrett quotient blocks share the divisor's forward transform. Full blocks
can share the reciprocal's forward transform for quotient estimation.
Repeated radix splits use those same prepared operands. This removes the
two-divisor-width quotient cutoff while keeping transform scratch bounded
by the divisor width. A regression in both compiler modes covers wide
signed quotients, full and short final blocks, and quotient blocks wider
than the cyclic modulus.

The measurements and packing and vector transform experiments are in
`experiments/bigint-comparison/barrett-plans/`.

### Bigint near-balanced division and fractional digit extraction (issue #987)

Large division can use two equal Barrett blocks for a quotient narrower than
the significant divisor when a cyclic correction fits. The two blocks share a
shorter reciprocal and its prepared transform. A short initial division handles
an odd leading quotient limb. Non-power-of-two radix rendering extracts each
group of digits from a fixed-point fraction using multiplication by the radix.

Regressions cover signed quotient and remainder, odd and even quotient widths,
low zero limbs in the divisor, grouped decimal digit boundaries and exact
digit caps. `experiments/bigint-comparison/radix-vector/` records elapsed times
and a standalone cache-blocked AVX2/FMA multiplication experiment.

### Bigint rendering workspace and vector packing (issue #987)

Non-power-of-two rendering keeps each split's remainder in the mutable
magnitude and reuses one quotient workspace across sibling splits.
Tests cover exact caps, unequal sibling magnitudes and low zero limbs.

The standalone AVX2/FMA prototype shares coefficient extraction across
prime rows and truncates the forward and inverse transforms in blocks of
256 points. It matched 416 exact Python products under address and
undefined-behavior sanitizers. Timings and the portable cofactor CRT
comparison are recorded in `experiments/bigint-comparison/radix-vector/`.

### Bigint single-call vector multiplication experiment (issue #987)

The standalone AVX2/FMA prototype can use generated, read-only twiddle tables
and falls back to runtime generation above the table's supported length.
The single-call benchmark includes allocations, setup, exact multiplication
and cleanup. It compares padded-length and truncation-aware profile scoring
and sweeps the valid profiles, including wider coefficients enabled by a
tighter CRT bound. The reproduction commands and results are in
`experiments/bigint-comparison/radix-vector/`.

### Bigint borrowed inputs and AVX2 multiplication (issue #987)

The multiplication operator borrows stored limbs and uses a direct
carry loop for a mixed inline and heap-backed product. An overflowing
inline product uses one widening multiply. Large products within the
native kernel's bounds use AVX2/FMA at runtime on Linux x86-64, with
fallible scratch allocation and a portable fallback. The kernel is
shared with the standalone experiment and generates roots as needed.

The benchmark and exact-product verification are recorded in
`experiments/bigint-comparison/radix-vector/`. Reusing division
arithmetic scratch across rendering splits produced mixed latency
results. Profiling the million-bit decimal conversion attributed about
54% of user-mode sampled cycles to normalized long division.

### Bigint normalized quotient estimation and carry propagation (issue #987)

The division base case and grouped radix rendering use the Möller–Granlund
two-by-one estimator. Keeping the fractional word of the reciprocal product
allows the estimator to correct a single-word trial remainder. The long
division row feeds both borrow comparisons into add-with-carry, computing
the first carry independently of the incoming borrow. The implementation
runs in Plenty across targets and uses the existing reciprocal and scratch
storage.

Million-bit decimal rendering took 10–15% less time across two pinned
benchmark sweeps. The regression cases cover both estimator corrections
and the trial quotient wrapping through zero. The algorithm trace and
elapsed comparisons with Malachite are recorded in
`experiments/bigint-comparison/wide-division/`.

### Bigint vector products in division (issue #987)

Recursive division uses the existing AVX2/FMA product on borrowed limb
subviews at eligible widths. Barrett division can cache vector transforms
of the fixed divisor and reciprocal, reusing the work rows across quotient
blocks. Its cyclic correction uses one limb per coefficient and three primes.
The portable product paths remain available for other hosts and shapes.
Trusted C calls now accept shared and exclusive numeric subviews through
the [strided adapter](../design/facilities/04-interop/borrowing-text.md#strided-numeric-lists-and-views).

The elapsed-time and exact-result comparisons are recorded in
`experiments/bigint-comparison/vector-division/`.

### Bigint Newton division workspace (issue #987)

Reciprocal construction reuses a product buffer across precision levels.
Eligible AVX2/FMA products recover the bounded Newton residual directly from
the low limbs. Portable division retains cyclic reconstruction. End-to-end
division timings and the schoolbook quotient and borrow experiments are in
`experiments/bigint-comparison/vector-division/README.md`.

### Bigint recursive multiplication workspace (issue #987)

Karatsuba and Toom-3 share one workspace across recursive calls. Toom-3
also reuses the product at −1 when it evaluates at 2. This speeds up dense
products below the transform threshold and the intermediate products in
large non-power-of-two parses. The elapsed-time comparisons with the prior
implementation and Malachite are in
`experiments/bigint-comparison/toom-workspace/README.md`.

### Bigint parser workspace and paired product rows (issue #987)

Recursive non-power-of-two parsing reuses limb storage for the high and low
children and shares Karatsuba and Toom-3 scratch across radix splits.
Schoolbook multiplication consumes two multiplier limbs per pass over the
longer input. The independent and combined elapsed-time measurements are in
`experiments/bigint-comparison/parse-workspace/README.md`.

### Release note: ordinary-path directory creation

`std.fs.create_dirs(&path, unix_mode=0o700u32)` is a new operation for ordinary
absolute or relative paths, including symlinks and dot segments. It returns
`Result[(), IoError]` and leaves existing permissions unchanged. This is an
addition, not a relaxation of `Root.create_dirs` or `fs.root`.

## B39–B70: Initial delivery slices

The local issues listed here recorded acceptance checks, ownership/allocation
contracts and prerequisites. They are completion evidence, not active task
assignments. Extensions retain their original B IDs in the
[standard-library follow-ups](../backlog.md#standard-library-follow-ups).

| ID / local issue | Delivered subset |
| --- | --- |
| B39 / #76 | [Bytes](../design/stdlib/bytes.md): owned buffers, checked ranges, explicit copies, borrowed access, list-style indexing, loops, native fill and bulk scans (issue #115). Copying slices (issue #579), borrowed `&[u8]` subranges and mutable borrowed loops (issues #581/#594) shipped. Static `bytes` literals and `ByteSource` support in byte operations and std stream writes shipped (issue #156, local PRs #198/#203). Original lossless Unix transport remains `list[u8]` (issue #61). |
| B40 / #77 | [Binary streams](../design/stdlib/io.md): statically dispatched reader/writer/seek/close, explicit partial progress, exact/bounded reads/writes/copy, fixed buffering and distinct flush/close failures, with file/process/memory adapters over Bytes. [Sequential binary Cursor fields](../design/stdlib/io-binary.md) add checked reads/writes, payload caps and contextual truncation (issue #658). |
| B41 / #78 | [Error context](../design/stdlib/error.md): typed operation/path/cause, explicit conversion, descriptions, stderr fallback reports, unit Results (issue #110), `Formattable` causes and readable entrypoint reports. |
| B42 / #79 | [Time](../design/stdlib/time.md): checked durations, monotonic instants/deadlines, timestamps and sleep; [typed std time APIs and cancellable waits](../completed-work.md#typed-time-and-cancellable-waits) (issue #635). Calendar/time-zone/RFC 3339 support is the official external `plentylang/tz` package (issue #463); `Zoned.until`/`since` calendar differences shipped in v0.3.0 (issue #566). |
| B43 / #80 | [Environment](../design/stdlib/env.md)/[process](../design/stdlib/process.md): lossless variables/snapshots/cwd, argument-vector spawning without a shell, child env/cwd, piped streams, bounded deadlock-free collection, exit/signal status, termination and reaping. [Explicit child-file inheritance](#explicit-child-file-inheritance) selects owned files and lock copies (issue #777). [Shlex](../design/stdlib/shlex.md) splits/quotes shell words without executing/expanding (issue #478). |
| B43 / #80 | [Environment](../design/stdlib/env.md)/[process](../design/stdlib/process.md): lossless variables/snapshots/cwd, argument-vector spawning without a shell, child env/cwd, piped streams, bounded deadlock-free collection, exit/signal status, termination and reaping; redirection to owned files, including append mode, and `stderr_to_stdout` (issue #778). [Shlex](../design/stdlib/shlex.md) splits/quotes shell words without executing/expanding (issue #478). |
| B44 / #81 | [CLI](../design/stdlib/cli.md): validated schemas, typed/repeatable arguments, `--`, help/errors and lossless paths. [Progress](../design/stdlib/cli-progress.md) adds terminal-only throttled bars/spinners/counts/rates/ETA (issue #477); [fileinput](../design/stdlib/cli-fileinput.md) adds buffered fallible line iteration over native/raw command-line paths and stdin fallback (issue #553). |
| B45 / #82 | [Formatting](../design/stdlib/fmt.md): static display/debug contracts, scalar/callback aggregate formatting, bounded partial-progress streaming and fallible strings. F-strings add field expressions, conversions, debug `=`, checked Python-style specs and nested fill/alignment/width/precision, returning `FormatError`; formatter output avoids intermediate strings (issue #157, local PRs #200/#202). |
| B46 / #83 | [Logs](../design/stdlib/log.md): leveled typed events and generic caller-selected sinks (logfmt text, bounded memory and nonblocking channel/drain), clock policies and bounded lines. |
| B47 / #84 | [Text](../design/stdlib/text.md) builders/join/scalar wrapping, [Python-style paragraph tools](../design/stdlib/text-wrapping.md) (issue #654), and [Unicode 17 normalization](../design/stdlib/unicode.md), combining-class/Mark classification. UAX #29 segmentation/UAX #11 width ship in external `plentylang/unicode-text` (issue #465). |
| B48 / #85 | [Regex](../design/stdlib/regex.md): Plenty Pike VM with explicit pattern/nesting/repetition/instruction/memory/work/output/match limits; text/bytes captures, iteration, split and replacement. |
| B49 / #86 | [Collections](../design/stdlib/collections.md): natural/comparator heaps and generator drains, including tuple ordering/heap values (issue #111). B75 pipelines superseded the former `std.iter` adapters. |
| B50 / #87 | [Random](../design/stdlib/random.md): owned version-stable seeded xoshiro256** generators, unbiased ranges, shuffle/index sampling/byte fill. [Secrets](../design/stdlib/secrets.md): OS-only random fill/tokens/unbiased integers over `getrandom`, with no fallback. |
| B51 / #88 | [JSON](../design/stdlib/json.md): strict RFC 8259 event decoder/validating encoder/value tree, depth/input/output/duplicate-key limits, located errors and std.io integration. |
| B52 / #89 | [TOML](../design/stdlib/toml.md): bounded strict TOML 1.0 parser/writer with located errors. [Format-preserving edits](../design/stdlib/toml-editing.md) add atomic in-memory changes and explicit path limits (issue #475). |
| B53 / #90 | [CSV](../design/stdlib/csv.md): streaming reusable-record reader/writer, explicit delimiter/quote/newline/width/size policies, strict RFC 4180 quoting and positioned errors. |
| B54 / #91/#489/#656 | [Encoding](../design/stdlib/encoding.md): strict hex/base64/base64url/base32/base32hex, MIME wrapping, validated alphabets/padding and explicit-endian integer/bit-exact IEEE binary32/binary64 packing. |
| B55 / #92 | [Filesystem](../design/stdlib/fs.md): descriptor-rooted no-follow operations, anonymous publication, bounded copy/delete and byte globs; [tempfile](../design/stdlib/tempfile.md) resources with explicit retention/cleanup. [Recursive copying and selected metadata preservation](../design/stdlib/fs/copying.md) add shared bounds, explicit partial-tree recovery and strict ordinary permissions/timestamps (issues #659/#660). [Directories](../design/stdlib/fs/dirs.md) resolves HOME/XDG config/cache/data/state (issue #472), with Linux trusted-parent/publication limits documented. Explicit [private creation modes and held-handle permission updates](../design/stdlib/fs/helpers.md#private-creation-and-permission-changes) avoid create-then-chmod windows (issue #773). [Link creation and canonicalization](../design/stdlib/fs/metadata.md#creating-and-resolving-links) preserve native bytes and OS errors on workers, with explicit path limits and no confinement guarantee (issue #775). |
| B56 / #93 | Explicit thread/sync/channel/concurrent modules preserve builtin identities and ownership/effect guarantees. [Atomics](../design/stdlib/atomic.md) and [mutexes](../design/stdlib/sync.md) shipped (local PR #362). |
| B57 / #94 | [Test support](../design/stdlib/test.md): located assertions, Scratch, seeded RNG, fake clock/stream failures and short transfers; parallel package test processes, filters/list/capture/jobs/timeouts/seeds, per-test TMPDIR and allocation/file-I/O failure injection (local PR #142). |
| B58 / #95 | Every native primitive declares a worker effect, without std-wide exemption. [Readiness](../design/stdlib/ready.md) supports bounded waits/cancellation and many-handle selection with direct token wakeups. |
| B59 / #96 | [Sockets/DNS](../design/stdlib/net.md): owned TCP/UDP, bounded deadline/token resolver, descriptor-limit errors and measured accept bounds (local PRs #135/#140); immediate `accept_now`/`read_now`/`write_now` report WouldBlock for selector-driven TLS (issue #527). Initial platform: x86-64 Linux; Unix-domain sockets were declined. |
| B60 / #97 | [URL](../design/stdlib/url.md): strict RFC 3986 absolute parsing/validated formatting, component-aware percent encoding, query pairs and bulk scans (issue #115). |
| B61 / #98 | [TLS](../design/stdlib/tls.md): verified TLS 1.2/1.3 client/server streams over std.net using vendored rustls/ring; PEM/system roots, deadlines/cancellation, certificate errors, client certs, ALPN/SNI, version/cipher choice, CRLs and selector-driven try operations (local PRs #145/#147). Recoverable rustls allocation, resumption/0-RTT and OCSP were declined for this slice. |
| B62 / #99 | [HTTP/1.1](../design/stdlib/http.md): bounded head read/write and content-length/chunked/close-delimited framing, strict ambiguous-frame rejection and mutation corpus (local PR #139). |
| B63 / #100 | [HTTP client](../design/stdlib/http-client.md): pooling, bounded deadlines/redirects, cross-origin credential stripping, proxies and idempotent replay; verified HTTPS, CONNECT, streamed uploads/Expect (local PRs #146/#154). Shared-client locking/atomics (issue #326, local PR #369) and pool accounting/cancellation fixes (issue #333, local PR #378) landed. `ws`/`wss` clients shipped (issue #467, local PR #593). Cookie jar/content decoding were declined; callers retain their own policies. |
| B64 / #101 | [HTTP server](../design/stdlib/http-server.md): typed customizable fallback/method handlers and opt-in method-preserving slash redirects (issue #784), ordered typed routing, bounded admission/fixed workers, deadlines/logging, transport abstraction, graceful shutdown, parked idle keep-alives and accept-timed HTTPS handshakes (local PRs #143/#148). WebSocket upgrades/shutdown (issue #466, local PR #593) and detached close-delimited [SSE](../design/stdlib/sse.md) shipped (issue #468, local PR #597). |
| B65 / #102 | Bounded forms/JSON/multipart temporary uploads, validated signed cookies/rotation, reverse-proxy/direct-TLS guidance and root-confined conditional static files (local PRs #144/#152). See [body](../design/stdlib/http-body.md), [cookie](../design/stdlib/http-cookie.md), [proxy](../design/stdlib/http-proxy.md) and [files](../design/stdlib/http-files.md). |
| B66 / #103 | [HTTP production qualification](../design/stdlib/http-qualification.md): framing mutations, curl/TLS interop, slow clients/load/shutdown, allocation/descriptor/heap failures, relocated tools and backend linkage (local PR #157). Host/absolute-form validation, parked heads/handshakes, signal drain, lingering close and TLS Finished acknowledgement fixes landed (issues #131–#133/#138/#142/#148). Nginx/Caddy reverse-proxy Docker checks, installed CLI/data and JSON-service workflows, HTTPS baselines and libFuzzer integration shipped (local PRs #171/#180/#183/#186). Production-ready label: 2026-10-18. Typed application routes shipped (issue #159, local PR #199). Proxy fixture port leases prevent cooperating same-process HTTP/TLS reuse across socket handoff and through cleanup (issue #719); deterministic non-Docker ownership tests cover concurrency and unwind. Separate parallel native qualification passes all ten worker/actor nginx/Caddy cases with authenticated removals and unchanged foreign containers (local PR #918), not a whole-workspace gate. External bind races remain; see [reverse proxies](../design/stdlib/http-qualification.md#reverse-proxies). |
| B67 / #104 | [Crypto](../design/stdlib/crypto.md): SHA-1 protocol use, SHA-256/512, HMAC and constant-time comparison via RustCrypto; BLAKE3 incremental/keyed/derivation (issues #473/#483). AEAD, Ed25519, ephemeral X25519 and HKDF use ring (issue #464). RSA/P-256, SPKI/PKCS#8/JWK import, strict PEM and Wycheproof checks shipped (issue #561); [JWT](../design/stdlib/jwt.md) builds on them (issue #488, local PR #697). RSA arenas make allocation failure explicit (issue #567); Ed25519 small-order rejection uses `SmallOrderKey`, while mixed-order keys remain accepted (issue #569). |
| B68 / #105 | [Compression](../design/stdlib/compress.md): bounded gzip/zlib/DEFLATE buffers/streams over zlib-rs, member/trailing-data/checksum policies and fixed per-stream memory. [Brotli](../design/stdlib/compress-brotli.md) qualities 0–11 support bounded streams and fallible native allocation (issue #491). |
| B69 / #106 | [Archives](../design/stdlib/archive.md): TAR ustar/pax/GNU and ZIP/ZIP64 stored/DEFLATE streaming with root-confined staging extraction under explicit policy. |
| B70 / #107 | [SQLite](../design/stdlib/sqlite.md): vendored 3.54.0, typed statements, owned rollback-on-drop transactions, copied values and explicit length limits. |

## B48: Regex acceleration

Issue #742 adds bounded ASCII prefix filters across alternatives and classes,
a lazy DFA for existence and fixed-length match offsets, and a one-pass engine
for unambiguous ASCII transitions. The Pike VM preserves subgroup captures and
handles unsupported patterns, Unicode fallback and exhausted DFA caches. Work
limits include accelerated scans and fallbacks; optional scratch fits within
the existing memory budget, and allocations remain fallible. Issue #752 adds
pattern and search-budget compatibility checks before a cursor reuses cached
transitions. Issue #753 removes per-byte text calls from the ASCII engines
by borrowing UTF-8 storage once per search, iterates byte slices directly in
the prefix scanner, and applies that filter at DFA restart states. The full
regex-redux workload uses 44.36% fewer instructions than the merged #742
implementation. Issue #758 adds separate bit lanes for small alternative sets
and bounded native substring batches for at most eight short ASCII prefixes.
The unchanged full workload uses another 11.39% fewer instructions than main
`d951457d`, with identical reference output. Scalar fallback lowering is
isolated with CLIF variants and tracked in issue #760.

The unchanged regex-redux program measures cleaning, all nine variant counts,
and five substitutions against the Rust `regex` reference. Reproducible
instruction-count results and the C/Plenty prefix-loop comparison are recorded
in `experiments/regex/README.md`. See the [regex costs and coverage](../design/stdlib/regex.md#costs)
and [benchmark workflow](../development/benchmarks-game.md). B48 retains broader
engine coverage, scalar scan lowering and Unicode feature expansion.

## B71: Error composition and HTTP

The language/reporting foundation and precise-error migration are delivered:
general sums, enum methods, structural protocols, `Formattable`, typed context,
entrypoint reports and typed HTTP handlers. `std.error.map_error` and
`Result.map_error` accept payload variants as function values (issue #556).
Explicit retained-job errors/`drop_job()` preserve start/submission causes;
`Failure` remains a last resort.

[Typed I/O](../design/stdlib/io-typed.md) supplies stream helpers/legacy bridges.
[Typed HTTP](../design/stdlib/http-typed.md) body readers preserve concrete causes
and partial progress, validate parsed framing and guard connection recovery.
Typed parsing/writes/buffering serve the whole HTTP client, including CONNECT,
uploads/redirects/pooling; stored-error retrieval was removed while the legacy
Reader bridge and typed response composition remain.

Installed CLI/data and JSON-service workflows validate causes, reports, exit
status, recovery and cleanup (local PR #472). See the
[composition evidence](https://github.com/plentylang/completed-proposals/blob/main/error-composition/streams-and-evidence.md).

Issue #634 unifies report and display formatting on
`std.fmt.Formatter[W]` and `FormatError`. Report methods use a method-local
writer parameter, including anonymous-sum dispatch and conditional typed
contexts. Reports can use arbitrary writers and floating-point format specs;
stderr text/integer/boolean reports still allocate no memory. Canonical owned
text methods on URLs, media types, socket addresses and Set-Cookie values are
`to_string()`. See [report formatting](../design/stdlib/report.md).

Issue #824 adds explicit residual member patterns: after cases that handle
some members, `case rest: B | C:` binds the remaining members as a smaller sum
for forwarding. The compiler checks the written set against coverage; borrowed
matches cannot narrow. See [residual members](../design/language/03-types/anonymous-sums.md#residual-members).

Remaining presentation/inference candidates stay **B71** in the [backlog](../backlog.md).

## B76: Columnar data

The optional [dataframe](../design/stdlib/dataframe.md) foundation includes bulk
numeric/string/bool construction/extraction, nullable schema inspection,
conditional/cast/string/distinct/window expression plans, grouping, five join
kinds, stable sorting/windows and CSV/Parquet streaming (issues #448–#451).
The Polars engine is reached-only and separately packaged; version-matched
release archives, compatibility/notices and deployment checks shipped (issue #456).
Integer-key checked as-of joins shipped (issue #453); Date/Datetime units,
naive/UTC metadata, nullable epochs and calendar formatting followed (issue #457).
Numeric widths, owned binary columns and nested list/struct schema/access/
Parquet interchange shipped with issues #458–#460, preserving parent/child nulls.
The [original spike](https://github.com/plentylang/completed-proposals/blob/main/polars-dataframes/evidence.md) records its evidence.

The [sales report application](../tutorial/special-purpose/dataframe-application.md)
and `examples/sales_report/` exercise catalogue validation, CSV/partitioned
Parquet, nullable cleanup, UTC daily grouping and audited exports, with independent
checks and an optional scaled workload. Classified rows are materialized once.

Primitive-field [clist](../design/facilities/01-builtins/clists.md) provides
native-width packed columns, allocation-free empty owners, transactional
reserve/append, scalar indexed fields, explicit row copies and borrowed
scalar-valued pipelines. Ordered removal/clear retain capacity without allocating.
[Direct indexed access](../proposals/columnar-list/indexed-access.md) avoids
per-field runtime dispatch (issue #432); bounded optimized integer count/filter
SIMD is recorded under [B23](performance.md#b23-simd). It remains distinct from
Polars-backed dataframes. [Columnar evidence](../proposals/columnar-list.md)
records whole-row tradeoffs. The [paired list/clist tutorial idioms](../tutorial/special-purpose/columnar-lists/index.md)
cover aggregation, conditional aggregation and simulation updates, with retained
emitted-code counts and eight-/64-field correctness checks (issue #887).
Read-only multi-field scans teach zipped columns, using the delivered
shared-cursor and immutable-capture optimizations (issues #888 and #891);
mutation examples retain indexed field writes. Remaining scope stays **B76** in the [backlog](../backlog.md).

## B78: Diffs

[Myers/patience diffs](../design/stdlib/diff.md) over lists, Bytes and
line/word/char tokens produce GNU-compatible unified output (issue #469,
local PR #589). `max_cost` optionally bounds Myers work (issue #510,
local PR #596). The scalar-list codegen improvement is recorded under
[B19](performance.md#b19-generated-code-and-storage), not an unfinished diff fix.
Extensions stay **B78** in the [backlog](../backlog.md).

## B79: Markdown

[Markdown](../design/stdlib/markdown.md) is a Plenty port of commonmark.js,
targeting CommonMark 0.31.2 with events/HTML and input/depth/output limits
(issue #470, local PR #595). Extensions stay **B79** in the [backlog](../backlog.md).

## B80: Plotting

The partial [plotting implementation](../design/stdlib/plot.md) delivers owned
tables/record accessors, layer-specific data/inherited mappings, nine geoms
(including supplied errors/ranges/ribbons), grouped counts/binning/bar positions,
wrapped/grid facets, transformed continuous/discrete position scales with breaks/
labels, palettes/gradients, basic themes/legends, wrapped text layout preflight
and streaming SVG. [Draw a chart](../tutorial/07-modules/26-plotting.md) shows
the SVGs generated from both examples during the book build. Remaining scope is tracked under **B80** in the
[backlog](../backlog.md).

## B81: LRU cache

[LRU](../design/stdlib/cache-lru.md) implements fixed-capacity expected-O(1)
operations in Plenty with no allocation after construction (issue #482,
local PR #613). Copying getters followed use-site generic checking
(issues #515/#516, local PR #619); optional reference/mutable getters replaced
callback/trapping getters (local PR #623). No separate outstanding B81 item was
recorded; future additions need their own use case/scope.

## B82: Graphs

[Graphs](../design/stdlib/graph.md) deliver stable directed/undirected handles,
BFS/DFS, topological sort, SCC/components, Dijkstra, A*, Bellman–Ford and Kruskal
(issue #486, local PR #614). Extensions stay **B82** in the [backlog](../backlog.md).

## B85: Actors

Compiled enum moves [pass their arguments in registers](../design/stdlib/actor-http-tls-comparison.md#passing-enum-moves-in-registers) and reuse the tag width from the type descriptor. Four x86-64 one-worker runs measured 916 fewer retired userspace instructions per small actor HTTPS GET (issue #1081).

Actor TLS [sends small application records directly](../design/stdlib/actor-http-tls-comparison.md#sending-small-tls-records-directly) when the TCP queue is empty. Six paired x86-64 rounds measured 2.8% and 3.3% higher small-GET throughput with one and four workers (issue #1081).

The [HTTP decoder](../design/stdlib/http-decoder.md#progress-and-events) reuses validated line endings when parsing contiguous request heads. A warmed small actor HTTPS GET took 351 fewer userspace instructions on x86-64.

[Borrowing byte storage during growth](../design/stdlib/actor-http-tls-comparison.md#borrowing-byte-storage-during-growth) removed 246 instructions per warmed small HTTPS GET on x86-64 (issue #1081).

Pinned workers [poll the Linux selector directly](../design/stdlib/ready.md) at a zero deadline. A 5,185-request x86-64 actor HTTPS trace eliminated 836 `ppoll` calls (issue #1081).

The runtime [constructs empty header and trailer collections](../design/stdlib/actor-http-tls-comparison.md#constructing-empty-http-collections) with 356 fewer userspace instructions per warmed small HTTPS GET on x86-64 (issue #1081).

Actor callbacks use a [fixed-size witness for stage operations](../design/stdlib/actor-http-tls-comparison.md#storage-for-actor-callback-contexts). On x86-64 this removed four 624-byte copies and one 624-byte clear per warmed small HTTPS GET (issue #1081). The [warmed request profiles](../design/stdlib/actor-https-instructions.md) identify the callers responsible for the remaining copies and HTTP parsing costs.

Actor-owned sockets can [deliver readiness directly on their worker selector](../design/stdlib/actor-http-tls-comparison.md#delivering-socket-readiness-directly), avoiding an epoll group lookup on each event (issue #1081).

Actor TLS [borrows session and destination storage](../design/stdlib/actor-http-tls-comparison.md#borrowing-tls-buffers-during-actor-turns). Four warmed small requests used 69 fewer retains and 271 fewer releases (issue #1081).

Actor TLS [sends full records directly on Linux](../design/stdlib/actor-http-tls-comparison.md#sending-full-tls-records-directly). Short writes retain the unsent suffix. The actor HTTPS throughput target remains in B85 (issue #1081).

Compiled enum moves [use per-variant layout metadata](../design/stdlib/actor-http-tls-comparison.md#moving-enum-payloads-during-actor-turns). One-worker actor HTTPS used 16.7% fewer userspace instructions per small GET (issue #1081).

Pinned HTTP workers [collect up to eight readiness events per poll](../design/stdlib/actor-http-tls-comparison.md#matching-the-http-readiness-batch-to-worker-turns), matching their local ticket capacity (issue #1081).

Actor HTTP now [decodes into caller storage](../design/stdlib/actor-http-tls-comparison.md#delivering-decoded-requests-into-caller-storage). The paired release benchmarks cover sixteen connections and a separate native-client load at 64 connections (issue #1081).

[Four-worker x86-64 actor HTTPS](../design/stdlib/actor-http-tls-comparison.md#four-worker-axum-reference) served 97–106% of four-worker Axum on the warm sixteen-connection workload.

[Single-worker actor HTTPS](../design/stdlib/actor-http-tls-comparison.md#single-worker-actor-https-after-readiness-batching) improved 2.48–2.78 times across three warm routes on x86-64 through readiness batching, stable connection state and HTTP/TLS buffer reuse.

The [numeric HTTP GET adapter](../design/stdlib/http-client.md#numeric-get-for-blocking-workers)
runs on a blocking worker, bounds each HTTP response and uses numeric origins,
redirects and forward proxies. Loopback coverage exercises budget refusal and
reuse, chunked bodies, stalled origins, cancellation and a pinned [actor fetch
service](../tutorial/11-concurrency/actor-http-fetch.md).

The [blocking pool API](../design/stdlib/actor-blocking.md) connects a bounded
native job registry to serial actors, pinned homes and event HTTP/HTTPS
servers. Completion delivery uses reserved job records, including for actors
with zero ordinary mailbox capacity and no timers. Each callback validates
its attachment and physical incarnation before claiming a typed result.
Stage teardown retires its jobs without joining uncooperative workers. A real-socket
HTTP test holds a file read open on a FIFO. Both the serial server and the
two-worker pinned server answer a healthy request and return 503 for a second
file request while the single job slot is occupied. Closing the writer
completes the original response with the bytes read from the FIFO.

The [registry slot reuse model](../proposals/actor-blocking-work/runtime.md#registry-slot-reuse-model) checked 122 states for each of two worker-return assumptions and reproduced seven counterexamples. A native registry regression drives both release orders after a timeout, checks capacity while one claim remains and verifies that a stale job handle cannot take or abandon its same-owner replacement.

The [pinned completion model](../proposals/actor-blocking-work/runtime.md#pinned-completion-model) checks two jobs sharing a one-notice scan budget on a busy or parked home. It covers timeout followed by late return, one same-address restart and one detach/reattach. Removing the epoch increment, durable wake or full-batch continuation, or sampling the epoch after scanning, can strand a live owner’s job.

Pinned workers with an attached idle pool now take cached local tickets
without locking the directory or the pool registry at every checkpoint
(issue #1075). A busy-home regression releases a real FIFO read while two
actors take turns on the same core. Both callbacks stay runnable until the
third actor receives its completion. A separate timeout test checks that the
deadline monitor publishes a change while the native call remains blocked.

On x86-64 GNU/Linux, 32 actors each completed the same eight-million-step
checksum. Both modes opened an idle pool before timing. Each worker count
and budget ran two warm-up pairs and 14 measured pairs, alternating the order
of the attached and unattached runs. The table gives the percentage change in
median elapsed time on attaching the pool. The process had one or two physical cores available to match its worker count.

| Checkpoint budget | Workers | Before | With publication counter |
|---:|---:|---:|---:|
| 1,024 | 1 | +3.47% | +0.61% |
| 1,024 | 2 | +4.29% | −0.07% |
| 64 | 1 | +5.33% | +0.25% |
| 64 | 2 | +8.77% | −0.37% |

At the default budget the two-worker median was 458.46 ms without attachment
and 458.15 ms with it. An instrumented run counted two registry lookups in
250,020 checkpoint samples, one initial lookup per home. A separate busy-home run kept both peers spinning for 100 ms after the owner
claimed a real result. The terminal notice and its end-of-batch check were
the last registry calls, with over 10,000 more checkpoint samples.

A separate default-budget comparison ran after the concurrent pressure soak
ended. It interleaved old and new binaries and both attachment modes across
one, two and four physical cores, with two warm-ups and 12 measured runs
per configuration. The table gives median elapsed times for the attached pool.

| Workers | Before | With publication counter |
|---:|---:|---:|
| 1 | 852.77 ms | 830.88 ms |
| 2 | 436.56 ms | 439.13 ms |
| 4 | 213.40 ms | 205.58 ms |

Four-worker speedup against one worker was 4.00× before and 4.04× after.
On four cores, attachment added 4.45% before the change and 0.15% after
it. With the new scheduler and four workers, the median ratio of whole-process
CPU time to elapsed time was 3.77 cores. All 168 measured and warm-up
processes returned 32 correct checksums. These measurements cover pinned
CPU callbacks on x86-64 GNU/Linux. The [HTTP pressure measurements](../design/stdlib/actor-http-resource-pressure.md)
use server workloads and separate qualification runs. A [reproducible fixed-work driver](../design/stdlib/actor-http-resource-pressure.md#fixed-work-actor-stage-without-a-network-client) measures both budgets with one, two and four cores in the manual native ARM workflow.

On native AArch64, [fixed-work stages](../design/stdlib/actor-http-resource-pressure.md#native-arm-fixed-work-results) with the idle pool attached reached 3.71× on four workers at the default checkpoint budget. The [mixed numeric GET run](../design/stdlib/actor-http-resource-pressure.md#native-arm-numeric-get-results) passed nine timeout and allocation-failure rounds across one, two and four workers.

The [private blocking-work pool](../proposals/actor-blocking-work/runtime.md#native-pool)
preallocates bounded job records and starts native workers plus a deadline
monitor. It preserves independent output until claimed, times out blocked
workers without reusing their slots, and validates stale handles after
detachment and close. Native tests exercise file-read allocation failure,
partial worker startup, deadlines, teardown and selector wakeups.

The [manual native ARM matrix](../design/stdlib/actor-http-resource-pressure.md#short-native-arm-matrix) passed all twelve 4 KiB AArch64 pressure stages at revision `332698d6b`. CPU-heavy HTTP reached 1.90× with two workers and 3.07× with four. The four-worker row shared one core with the client.

The [pinned stack and signal regression](../proposals/multicore-actors/qualification.md#guarded-stacks-and-host-signals-on-pinned-workers) checks host signal delivery on two actor workers and process-level guard exhaustion on a pinned actor. The native AArch64 shards exercise the same regression as x86-64.

The [home-local checkpoint queue model](../proposals/multicore-actors/qualification.md#tests-that-distinguish-the-designs)
checks starvation under repeated checkpoint yields and publication or pause
while a worker prepares to sleep (issue #1072). Its [native regression](../proposals/multicore-actors/evidence.md#home-ready-publication-and-sleeper-registration) forces publication and pause against a live pinned scheduler and caught all five seeded faults.

[Actors](../design/stdlib/actor.md) deliver supervised single-thread execution,
per-actor heaps on x86-64 and AArch64 GNU/Linux, bounded copied-message mailboxes and trap
containment (issue #536, local PR #657). Typed trap exits, heap-safe spawn
checks, allocation-free timers, timeout/gone request-reply and opt-in one-for-one
fixed-window restart shipped (issue #537, local PR #658).

[Actor networking](../design/stdlib/actor-net.md) adds actor-per-connection
listeners, pause/refuse admission, bounded back-pressure buffers, one-timer
idle/stall/read deadlines and nonblocking dial/lookup (issue #538, local PR #660).
[Actor TLS](../design/stdlib/actor-tls.md) uses a nonblocking TLS session
(issue #543, local PR #664). General Watchable handles, named readiness,
spawn tags on Down and in-place connection-buffer compaction shipped
(issues #540–#542/#545, local PRs #661/#662).

[`std.actor.http.server`](../design/stdlib/actor-http-server.md) adds a second
HTTP/1.1 server with isolated connection construction, bounded complete-request
handlers, resumable TCP/TLS streaming, deadlines and draining. The shared
[`std.http.decoder`](../design/stdlib/http-decoder.md) supplies byte-feed
request framing. Stage observations, isolated spawning and immediate/destructor
shutdown support its lifecycle; runnable deadline and live-stage cleanup fixes
address issues #638 and #639. Fair child-exit delivery and safe runnable-slot
reuse under connection churn address issues #640 and #642. Scalar-wrapper list
references use their actual storage width (issue #643), preventing neighboring
actor-address entries from being overwritten. The [qualification record](../design/stdlib/actor-http-qualification.md)
separates implementation delivery from production readiness and comparative
measurements. The worker HTTP server remains independently supported.
The [qualification record](../design/stdlib/actor-http-qualification.md) includes
540,000 successful matched HTTP/TLS benchmark requests, a mixed-failure run
with 400 contained traps and stable resources, and relocated native binaries.
TLS sessions reconstruct a private configuration graph within their actor heap,
so trapped sessions and repeated configuration rotation release retired generations
without dropping interrupted rustls state (issue #641). This adds per-session
configuration memory and setup work; the original TLS comparison predates that
change. Completion acknowledgements and bounded retry timers reduced concurrent
keep-alive mailbox retry overhead while preserving application mail, completion
accounting and shutdown control (issue #644). The qualification record retains
the original comparison and adds a controlled before/after HTTP measurement. A
[refreshed TLS comparison](../design/stdlib/actor-http-tls-comparison.md)
after both fixes records 270,000 successful requests, 9,000 verified handshakes,
current idle RSS and 400 contained traps with stable after-batch resources.

[Actor budget checkpoints](../proposals/actor-budget-scheduling.md) let
ordinary Plenty handlers yield inside nested calls and loops. Each admitted
actor has a guarded stack, and each handler owns its node and context while
suspended. Mail waits for the active handler to return. A deadline or
cancellation can return control to the caller, which can run the stage again
or discard suspended handlers under the [stage shutdown contract](../design/stdlib/actor.md#actors-and-stages).
Admission reserves the full callback frame before publishing the actor. A
declined deferred restart resolves incoming requests, and stage-owned counters
preserve HTTP completion counts through forced drain (issues #1057–#1059).
Stages now accept a positive runtime checkpoint budget with a default of 1,024.
The HTTP server exposes the same setting for its internal stage (issue #1060).
The [native probe](../proposals/actor-budget-scheduling/evidence.md) records
the experiment that preceded compiler and stage integration.

The compiler rejects synchronous waits reached from [actor callbacks](../design/stdlib/actor.md#blocking-effects),
including calls through Plenty dependencies and foreign calls declared
`@may_block`. Opaque native code relies on the binding author's declaration.

[Socket waits](../design/stdlib/actor.md#waiting-for-socket-io) can now suspend
`started` and `receive` inside a shared helper. The stage can run peers until
readiness, cancellation or a deadline wakes the call. TCP, UDP and DNS keep
their ordinary result types. Single-attempt operations and readiness messages
remain available when the same actor must continue receiving other mail. A
parked reader can keep an explicit write watch without repeatedly waking
the stage. Its watches resume level-triggered delivery on the private wake
(issue #1063).

The [B85 allocating mail rollback model](../proposals/multicore-actors/qualification.md#allocating-application-mail-and-retry-after-rollback) reproduced a stranded completion in both directions after two partial copies rolled back. TLC checked a dedicated one-shot retry across 4,280 states, including temporary copy refusal with spare capacity. The release-watcher alternative required atomic subscription and capacity-only refusal. The [pinned HTTP retry regression](../proposals/multicore-actors/evidence.md#http-control-retry-after-allocating-mail-rolls-back) implements the reserved one-shot and exercises both credit directions, mixed publication and rollback, stale delivery and teardown with slot reuse.

Issue #1073 covers the interaction between remote Stop and the HTTP retry cell. A pinned actor can enqueue Stop after fifteen older messages while its retry is pending. The ordinary ring wraps at sixteen entries and leaves the retry cell available until delivery or teardown.

The [B85 HTTP retry model](../proposals/multicore-actors/qualification.md#http-retry-triggers) checked delivery of retained offers and credits through actual timer, self-Resume and ordinary-mail callbacks. TLC exhausted 5,721 states with finite traffic and 8,383 with repeated contention. Separate counterexamples exposed sender starvation and loss of the last retry trigger on reservation rollback. A late flag-clear control reproduced issue #1067 after a live client queued a replacement Resume.

The [HTTP worker scaling measurements](../design/stdlib/actor-http-worker-scaling.md) compare identical serial and pinned-worker handlers at one, two and four workers, using CPU-heavy and mixed workloads on x86-64 GNU/Linux. The [controller notification comparison](../design/stdlib/actor-http-worker-scaling.md#controller-pause-notification-at-the-default-budget) records the pause change for issue #1069, including throughput, fast-request latency and condition waits at the default checkpoint budget. The [home-residency experiment](../design/stdlib/actor-http-home-residency.md) records the child transfer change for issue #1071, allocation-refusal recovery, and separate-process controls. [Home-local checkpoint queues](../design/stdlib/actor-http-home-residency.md#home-local-checkpoint-queues) retain a bounded FIFO per worker and restore pending turns on pause (issue #1072).

The [B85 HTTP completion and drain model](../proposals/multicore-actors/qualification.md#http-completion-and-drain-model) checked the handshake between two connections and one acceptor. TLC explored 2,792 fair-service states and 8,024 deadline states. Graceful return accounted for every flushed response and returned credit. Forced return preserved every count published before cutoff. Ten seeded faults produced counterexamples, including a repeated successful offer, a missing drain publication and forced shutdown without an expired deadline.

The [B85 child handoff model](../proposals/multicore-actors/runtime.md#child-handoff-model-check) checked one cleanup owner across construction, publication and teardown. TLC exhausted 1,502 states and reproduced eight faults, including a final copy release waking the former constructor after shutdown had retired the child on its home.

The [B85 mailbox model check](../proposals/multicore-actors/qualification.md#tests-that-distinguish-the-designs) exercised two producers and one retirement or same-address restart. TLC exhausted 1,899 states and reproduced each of five seeded failures, including loss of a replacement's mailbox credit and a missed wake after the old heap's final pin.

The [worker-wake model check](../proposals/multicore-actors/qualification.md#tests-that-distinguish-the-designs) exercises two pinned workers across mail publication, socket readiness and pause. TLC exhausted 835 states with the durable wake and reproduced stranded peer mail when the signal was reduced to a pulse.

The [multicore actor proposal](../proposals/multicore-actors.md) specifies how the delivered checkpoint, blocking-effect and socket-wait contracts would carry over to pinned worker threads. [Delivery and construction experiments](../proposals/multicore-actors/evidence.md) test the proposed boundaries. The [native ownership regression](../proposals/multicore-actors/evidence.md#native-heap-ownership-and-trap-recovery) runs two dedicated workers alongside an ordinary serial stage through allocation refusal, trap cleanup and budget resumption. The [private stage controller](../proposals/multicore-actors/evidence.md#stage-control-and-compiler-checks) assigns generation-checked root reservations to workers and shares saturating counters. The compiler checks the concrete callback graph and transfer types before worker admission. The [cross-worker mailbox](../proposals/multicore-actors/evidence.md#cross-worker-mailbox-delivery) pins the receiver during structural copies and revalidates publication across replacement. The [private pinned root dispatcher](../proposals/multicore-actors/evidence.md#scheduling-pinned-roots) alternates runnable peers at checkpoints, wakes idle workers on delivery and reclaims retired heaps on their owner. The [private run barrier](../proposals/multicore-actors/evidence.md#pausing-and-resuming-pinned-roots) pauses these workers for observation and resumes queued mail and checkpointed callbacks. The [private child handoff](../proposals/multicore-actors/evidence.md#child-construction-on-the-parent-worker) delivers mail queued during construction after the child starts on its assigned home. A child that stops, fails or traps on that worker now [notifies its parent in mailbox order](../proposals/multicore-actors/evidence.md#child-exits-across-workers). Handlers now [reserve children directly](../proposals/multicore-actors/evidence.md#child-requests-from-handlers), retaining early mail and settling ordinary and isolated hook failures after the parent returns. [Supervised rebuilding](../proposals/multicore-actors/evidence.md#supervised-rebuilding-on-pinned-workers) keeps the child address and home while replacing its heap and mailbox, including when the parent is parked. [Cross-worker requests](../proposals/multicore-actors/evidence.md#requests-across-workers) now complete once across answer, timeout and receiver restart. The [private worker selector and timers](../proposals/multicore-actors/evidence.md#worker-socket-readiness-and-timers) resume parked UDP reads through a full mailbox and coalesce periodic ticks. [Reusable worker shutdown](../proposals/multicore-actors/evidence.md#reusable-shutdown-on-pinned-workers) waits for pinned copies, closes parked sockets and admits fresh roots on the same workers. The [private stage now owns its threads](../proposals/multicore-actors/evidence.md#stage-owned-worker-threads) and joins them on drop or partial startup failure.

The [public whole-request HTTP entry point](../design/stdlib/actor-http-server.md#parallel-whole-requests) runs plain TCP connection handlers on an explicit number of pinned workers. It reports counted completions, refusals, protocol errors and whether shutdown drained. Two-worker loopback tests cover overlapping callbacks, exact responses under backpressure, forced return and shutdown of a published connection before its first turn. Compile checks preserve serial use of valid single-thread factories and reject unsafe parallel callbacks and unqualified node fields.

The [public parallel stage](../design/stdlib/actor.md#parallel-stages) accepts an explicit worker count. It returns unstarted root nodes on admission failure, checks callback eligibility and keeps each actor on its assigned OS thread. The [runnable tutorial](../tutorial/11-concurrency/parallel-actors.md) counts primes in independent numeric intervals on two workers. The [native AArch64 qualification](../proposals/multicore-actors/qualification.md#guarded-stacks-and-host-signals-on-pinned-workers) exercised the controller, pinned dispatch, trap containment and host signals on a 4 KiB GNU/Linux kernel.

The [blocking-worker compiler boundary](../proposals/actor-blocking-work/ownership.md#eligibility-and-api-capability) checks named callbacks, preserves fieldless error variants and keeps the worker's native entry private to the standard library. The native regression enters a Plenty callback from a pthread in fast-compile and optimized builds.

The [general pinned-stage controller](../proposals/multicore-actors/evidence.md#general-stage-controller) adds bounded stop requests, transactional timer growth and generation-checked heap observations across worker threads. A two-worker lifecycle regression checks allocation refusal, detached addresses, rejected-node ownership and repeated shutdown on x86-64 GNU/Linux. The controller also reports serial-compatible lifetime and delivery statistics, and the compiler rejects sending a nested controller handle to a worker.

The [parallel HTTPS entry point](../design/stdlib/actor-http-server.md#parallel-whole-requests) serves whole requests with an owned TLS configuration on pinned workers. The two-worker regression exercises handshake refusal and timeout, traps followed by healthy requests, TLS shutdown and actor heap reclamation.

The [Linux post-drain observer](../design/stdlib/actor-http-resource-pressure.md#observing-joined-workers-on-linux) distinguishes live workers from joined tasks that remain briefly visible in procfs (issue #1074), preserving the initial snapshot and checking the final descriptor and thread baselines.

The [multicore HTTP resource-pressure matrix](../design/stdlib/actor-http-resource-pressure.md) exercises the whole-request and event APIs on TCP and TLS. It reconciles peer-visible responses, admission refusals and protocol errors after each stage, checks worker and actor resource recovery across repeated stages in one process, and verifies progress while a slow reader has closed its TCP window.

In [two-hour whole-request runs](../design/stdlib/actor-http-resource-pressure.md#two-hour-whole-request-pressure), independent HTTP and verified HTTPS clients reconciled 204,324,355 responses across two concurrent x86-64 servers. Each actor-local allocation refusal returned 503 and its connection recovered. Both servers drained to their original descriptor and thread counts.

The [fixed-route HTTPS diagnostic](../design/stdlib/actor-http-fixed-routes.md) records elapsed time, connection placement and Linux scheduling time for each actor worker across identical request counts. The [completion-accounting experiment](../design/stdlib/actor-http-fixed-routes.md#isolating-completion-accounting) isolated the cost of the former per-response credit exchange. The [HTTP server](../design/stdlib/actor-http-server.md#errors-reports-and-shutdown) now publishes the stage counter directly from each connection after its response flushes, before decoder reuse or retirement. A forced report snapshots those publications after stage shutdown.

[Resident parallel actor state](../design/stdlib/actor-http-fixed-routes.md#resident-actor-state) gives each admitted node a stable slot in its activation. Ordinary turns borrow it on the home worker. The child constructor hands the same storage to the new home. Native tests exercise handoff, checkpoint suspension, failure, retirement and destructor trapping. The [fixed-route profile](../design/stdlib/actor-http-fixed-routes.md#checkpoint-cost-in-the-cpu-route) measures checkpoint cycles at one and four workers and identifies the calling loop. [Inline checkpoint charging](../design/stdlib/actor-http-fixed-routes.md#inline-checkpoint-charging) reduces the common cost of short loops while preserving the charge at each header (issue #1076). The [native ARM comparison](../design/stdlib/actor-http-fixed-routes.md#resident-actor-state-on-native-aarch64) records stock and resident results at one and two workers.

The [equal-core HTTPS comparison](../design/stdlib/actor-http-tls-comparison.md#equal-core-parallel-https-on-x86-64) records ordinary and actor throughput, CPU cost, peak RSS and matched-rate tail latency on one and four x86-64 cores. A 32 KiB actor output-buffer probe narrowed the large-response gap with a measured memory cost (issue #1077).

Actor HTTP connections start with up to 4 KiB of TCP output and can grow to the configured ceiling. The default fits a full 16 KiB TLS application record. The [x86-64 measurements](../design/stdlib/actor-http-tls-comparison.md#demand-sized-actor-output) compare throughput, CPU and idle memory with the fixed-buffer actor server (issue #1078).

Actor HTTP handlers can [produce a fixed-length body directly in the response queue](../design/stdlib/actor-http-server.md#produce-a-fixed-length-body-in-the-queue). The same queue owns the bytes through partial plain and TLS writes (issue #1079).

The [single-core Axum comparison](../design/stdlib/actor-http-tls-comparison.md#single-core-axum-reference)
records ordinary and actor reference throughput. Immediate TCP transfers, a larger TLS
ciphertext output buffer and fixed-width date formatting raised ordinary 16 KiB
throughput from 16,602 to 20,384 requests/s in the paired run (issue #1080).
A follow-up combines short buffered heads with 4–16 KiB body writes and flushes
the TLS records together. Single-worker servers can now reuse an idle
connection through an admission-visible bounded queue. The [matched three-route
results](../design/stdlib/actor-http-tls-comparison.md#reusing-a-recently-active-connection-on-one-worker)
record the remaining gap to Axum.

Borrowed Option and Result presence checks in the HTTP request path now
read the variant tag in place (issue #1080). A generated-code regression
checks all four predicates on fields whose payload owns a list. A matched
x86-64 run of the single-worker server gave 59,266 versus 58,467 small
GETs/s, 41,965 versus 43,581 large GETs/s, and 52,384 versus 52,284
echoes/s. This compiler change removes the payload ownership calls. The
three route measurements showed no consistent throughput improvement.


The ordinary single-worker HTTPS server reached the [80% Axum throughput
target on all three x86-64 routes](../design/stdlib/actor-http-tls-comparison.md#reusing-worker-buffers-and-parsed-input)
(issue #1080). Workers reuse connection storage and validated response heads.
They parse complete request heads from gathered input and preserve remaining
body and pipeline bytes. The paired measurements cover warm HTTP/1.1 over
TLS with sixteen persistent connections.

The [mixed TLS event-handler qualification](../design/stdlib/actor-http-resource-pressure.md#verified-tls-with-a-blocked-upstream) covers verified HTTPS clients during stalled and allocation-limited upstream fetches.

The [mixed numeric HTTP GET qualification](../design/stdlib/actor-http-resource-pressure.md#numeric-http-get-under-mixed-traffic) uses a controlled upstream alongside five healthy HTTP clients. The driver verifies typed upstream timeouts, worker-budget refusal, successful reuse of the same pool, client and actor-delivery latency, and complete resource drain on x86-64 GNU/Linux.

The [mixed event-handler qualification](../design/stdlib/actor-http-resource-pressure.md#mixed-cpu-and-blocking-file-event-requests) runs fast and CPU-heavy requests alongside a native file worker. It measures worker-return-to-actor-callback latency, checks that a saturated pool still permits healthy responses, and reconciles requests, descriptors, worker threads and actor heaps after shutdown. The 1-, 2- and 4-worker short runs passed on x86-64 and [native AArch64 GNU/Linux](../design/stdlib/actor-http-resource-pressure.md#short-native-arm-results-with-blocking-completions). A [four-worker x86-64 run](../design/stdlib/actor-http-resource-pressure.md#two-hour-x86-64-results-with-blocking-completions) delivered 41,327,385 file results over two hours and returned to its starting descriptor and thread counts.

The [parallel event entry points](../design/stdlib/actor-http-streaming.md) support plain TCP and TLS, independently copied application mail, bounded writes and connection-local state across requests. The two-worker regression checks a binary echo spanning many writes while a second connection is active, then checks reuse, drain and heap reclamation.

[Starting a root on the private stage](../proposals/multicore-actors/evidence.md#starting-one-root-on-its-worker) now runs its first slice on its assigned worker before returning. Other actors remain paused, including children constructed in that slice. The [accepted TCP handoff regression](../proposals/multicore-actors/evidence.md#accepted-tcp-streams-on-pinned-workers) checks a watched echo and exactly one close on the owning worker across trap, shutdown and descriptor reuse. The [TCP write backpressure regression](../proposals/multicore-actors/evidence.md#tcp-write-backpressure) checks that a parked writer releases its worker for another actor, resumes to deliver every byte, and can be shut down while the peer is still withholding reads. The [pinned DNS regression](../proposals/multicore-actors/evidence.md#dns-completion-on-pinned-workers) covers a resolver callback resuming after another actor runs on its worker, and shutdown while the native lookup is still outstanding. The [TLS child handoff regression](../proposals/multicore-actors/evidence.md#actor-owned-tls-child-handoff) verifies both certificate generations after parent retirement and checks socket and heap cleanup on normal close, contained trap and shutdown before first dispatch. The [private plain HTTP driver](../proposals/multicore-actors/evidence.md#whole-request-http-admission-and-drain) shares the serial drain-completion signal and verifies counted responses, concurrent progress under backpressure, forced drain and shutdown before the child starts. The [completion-credit contention regression](../proposals/multicore-actors/evidence.md#http-completion-credit-under-mailbox-contention) checks pipelined decoder reuse and independent peer progress with both control-message destinations full. Issue #1067 keeps a replacement runnable retry marked as queued when the timer pool is exhausted.

The private controller now publishes [counters registered between runs](../proposals/multicore-actors/evidence.md#stage-control-and-compiler-checks) to existing workers, including on stage reuse after shutdown (issue #1066).

## Standard-library argument and error contracts

B92's allocation/error-type work (local PR #804) gives std domain errors an
`Allocation(AllocError)` cause, narrows allocation-only byte operations to
`AllocError`, and reports invalid caller positions with named traps. Stream
reads and `read_exact` validate buffer ranges before transport access, EOF,
handshake work, or stored errors; TLS session transfers follow the same rule
(issue #666). Encoding fields, UUID output, crypto finalization and CSV field
positions trap on invalid caller offsets or indices; operations with no other
failure return plain values (issue #667).

Unused byte-error adapters and unreachable range variants have been removed
(issue #668). Real failures remain recoverable: truncation, malformed encoded
text, allocation failure, transport failures and the capacities, limits and
seek targets that still return named errors. `BytesError.OutOfRange`, kept
then for actor networking connection limits, was removed by
[B95](language-and-tooling.md#b95-std-limit-domains).
See the [invalid-argument convention](../design/stdlib/conventions.md#invalid-arguments)
and [byte-stream contract](../design/stdlib/io.md).

B92's remaining worker-certification subset is delivered in issue #661. Thin
function and variant-constructor values are certified against all matching
function addresses in the closed program. The 30 pure allocation adapters
introduced by local PR #804 now use direct `map_error` calls at 227 current
call sites, including nested domain-error wrapping. Helpers that attach
partial-progress context retain that behavior. See
[worker callable certification](../design/facilities/03-concurrency/effects.md#thin-callable-targets)
for its signature-wide conservatism and remaining erased-callable limits.
Static integer domains were completed by [B95](language-and-tooling.md#b95-std-limit-domains).

### Dataframe byte-view inputs (issue #657)

`std.dataframe.lit_binary` accepts `&[u8]` from literals, owned buffers, byte
lists and subviews. Its C `strided` adapter passes address, length and stride
1 directly, with no Plenty-side payload allocation. Binary-column constructors
pass their packed `Bytes` through that adapter too, removing the additional
`list[u8]` payload copy. Polars still owns a native copy; extraction still
builds independent owned buffers. Mutable byte views remain unsupported by
this adapter. See [binary payloads](../design/stdlib/dataframe-types.md#binary-payloads)
and [C borrowing](../design/facilities/04-interop/borrowing-text.md#strided-numeric-lists-and-views).

## Windows x86-64 dataframe packaging

The experimental Windows release builds the Polars dataframe engine natively
and bundles `plenty_dataframe_v1.dll` with its licenses. The compiler generates
an MSVC import library from the selected DLL, copies the DLL beside ordinary
applications, and includes validated metadata and notices in `--dist` output.
Release and portability workflows exercise Parquet queries and app relocation;
Windows execution still requires native runner validation. Linear algebra and
macOS engine packaging remain outside this delivery. See the
[engine installation reference](../design/stdlib/dataframe-engine.md#windows-application-linking).

## macOS ARM64 dataframe packaging

The experimental Apple silicon release builds the Polars dataframe engine for
Apple M1 and macOS 11, and bundles `libplenty_dataframe_v1.dylib` with its
metadata and licenses. The dylib has a versioned `@rpath` identity; applications
find their sibling copy through `@loader_path`. Ordinary output copies the
dylib through a temporary sibling and atomic rename, preserving already-open
engine files when rebuilding (issue #678); `--dist` adds validated notices and
checks library identity and checksum. Selected-engine validation errors include
the supported rebuild command.
Packaging checks native dependencies, exports, deployment minimum and ad-hoc
code signature. Native workflows exercise Parquet queries, moved installations
and application-only relocation; native execution remains for CI to verify.

The shared native archive writer now gives libraries and notices mode 0644,
resolving issue #677 for both Windows and macOS bundles. Broader B18.7 library
qualification, linear algebra on these platforms and signing/notarization
remain outside this delivery. See
[macOS engine installation](../design/stdlib/dataframe-engine.md#macos-application-linking).


## Explicit child-file inheritance

B43/B55, issue #777: [`std.process.Command.inherit_file`](../design/stdlib/process.md#explicit-file-inheritance)
owns close-on-exec copies for a selected child, and
[`std.fs.lock.Lock.inherit_into`](../design/stdlib/fs/lock.md#ownership-and-release)
keeps advisory locks alive after runner death. Child-only flag changes preserve
parent flags and isolate concurrent spawns; commands cap selection at 64 files,
retain copies for reuse, and release them through `clear_inherited_files()` or
drop. Focused tests cover concurrent selection, source close, failed exec,
allocation failure and lock lifetime across runner death. Arbitrary descriptor
remapping remains B43 scope. Explicit inheritance composes with owned-file
standard-stream redirection, merged stderr and isolated groups/sessions; tests
check that redirection-source descriptors remain close-on-exec. Issue #845
makes the composed inheritance/redirection fixture distinguish its own file
identities from unrelated host-inherited descriptors, with a child-only
extra-descriptor regression. The exact selected-file and redirection-leak
checks remain in place; the process runtime's inheritance behavior is unchanged.

## B43: Process groups and sessions

Issue #776 adds declarative `Command.process_group` modes for a child-led
process group or a new session, established before execution. Group signalling
reaches descendants that retain group membership, without shell wrappers or
parent-side setup polling. The unreaped leader pins the group ID; after reaping,
group signals send nothing. Timeout/cancellation preserve cleanup ownership when
they return without a status. This Linux-only slice does not contain escaping
descendants, signal groups after reaping, or change dropped-child reaping policy.
Group/session selection also composes with owned-file redirection and merged
stderr after their integration (issue #778). Combined checks cover stream flags,
cwd/environment flags, descendant pipe EOF and pre-spawn allocation-failure retry.
See [the process contract](../design/stdlib/process.md#process-groups-and-sessions).

## Template literal whitespace control

Issue #837 adds opt-in `{{-`/`-}}`, `{%-`/`-%}` and `{#-`/`-#}` markers.
The lexer trims adjacent ASCII literal whitespace while preserving default
source bytes, Unicode whitespace and rendered values. Diagnostics and source
budgets retain original byte positions; inheritance retains each defining
source's boundaries. Executable checks cover inline navigation, comments,
branches/loops, preformatted content, mixed line endings, Unicode, inheritance,
syntax failures and exact source/token limits. See
[the template contract](../design/stdlib/template.md#whitespace-control).

## Template quote scanning

Issue #881: quoted literals and include names read their opening delimiter once
before iterating Unicode scalars. This removes repeated full-view indexing
scans introduced by accepting `&strview`, including on long ASCII input.
Escapes, syntax positions, allocation errors and registration limits retain
their existing contracts; text views remain two words without a scalar cache.
Behavior checks cover long names/literals, Unicode, escaped quotes and malformed
input, and operation dumps guard against scalar indexing inside either loop.

## Declared template context shapes

Issue #838: [recursive Shape declarations](../design/stdlib/template-schema.md)
check all reachable branches, loop element shapes and effective inheritance/include
scopes without sample contexts. Checked rendering verifies actual JSON against
required/optional fields, bounded arrays and unions, sharing the work budget with
preflight. Optional reads and variant correlation remain deliberately conservative;
ordinary dynamic rendering is unchanged.

## HTTP routing policies

Issue #784 adds explicit fallback and method-not-allowed values to the worker
[HTTP router](../design/stdlib/http-server.md#fallback-and-method-policy), using
the existing typed route and handler. Custom responses use the computed
`exchange.allowed_methods`; malformed requests still bypass application dispatch.
The opt-in slash policy returns method-preserving `308` redirects after exact
route lookup, retaining raw query text. Default exact matching, built-in
`404`/`405`, manual `find` dispatch and the actor server stay compatible.

The [server lesson](../tutorial/11-concurrency/http-server.md) demonstrates typed
fallbacks. Wire fixtures cover default/custom/cleared policies, explicit method
handling, HEAD/OPTIONS, captures, redirect precedence and query preservation,
unsafe reference spellings, and ordinary handler failure reporting.

## Checked HTML template rendering

Issue #839 delivers `Engine.validate_html` and `render_html`: static names, exact
written element stacks, ordinary quoted attributes, title text, literal URLs and
Data-only balanced composition through conditions, loops, includes and inherited
blocks. Mandatory preflight checks every branch and escaping policy before
rendering; work, depth, output and allocation errors preserve engine/context
reuse. Existing rendering remains unchanged. The [bounded contract](../design/stdlib/template-html.md)
excludes HTML5 tree repair, scripting/style/foreign content, comments, dynamic
URLs and sanitization.

## Bounded JSON pretty output (issue #782)

The shared JSON encoder accepts optional indentation for events, owning trees,
and typed `@serial` values. Empty containers remain inline, member order and
escaping stay unchanged, and compact output remains the default. Whitespace
counts against cumulative output limits even across incremental drains;
indentation requires no separate proportional buffer. See
[pretty output](../design/stdlib/json.md#pretty-output). B51 retains bulk scans
and JSON Lines in the [backlog](../backlog.md).

## HTTP response dates (issue #786)

The HTTP server adds `Date` to final, streaming, upgraded, detached and
server-generated responses, preserving caller overrides and leaving interim
`100 Continue` unchanged. The shared [`std.http.http_date`](../design/stdlib/http.md#http-dates)
formatter retains the static-file API through a compatibility wrapper.
Unrepresentable wall readings omit the field; allocation refusal remains an
ordinary response failure. See [response dates](../design/stdlib/http-server.md#response-dates).

## Serialization diagnostics (issue #783)

JSON/TOML errors and typed serial failures now render readable typed causes,
expected/actual kinds and root-first paths through the shared bounded formatter.
An opt-in `std.report.diagnostic` helper adds a bounded, escaped Unicode-aware
source excerpt when coordinates are known, including EOF. Formatting failure
preserves the borrowed structured error. TOML schema/tree errors retain paths
without invented source coordinates. See
[serialization diagnostics](../design/stdlib/serial-diagnostics.md).

## HTTP malformed-capture responses (issue #787)

Worker HTTP servers support a separate capture-free renderer for malformed
percent escapes and invalid decoded UTF-8 in matched captures. The callback
gets only a validated reason and a bounded, failure-poisoned response buffer;
ordinary typed handlers still reject these captures. The server controls fixed
400 status, Date, length framing, HEAD suppression and connection close, with
existing deadlines and cooperative cancellation. See the
[contract](../design/stdlib/http-refusals.md). Other parsing refusals and actor
servers retain their existing behavior.

## Lossy UTF-8 text (issue #808)

`Bytes.to_text_lossy()` and `to_text_lossy_range(start, stop)` convert
arbitrary bytes, such as subprocess output, to text by replacing each maximal
ill-formed subpart with U+FFFD, as Unicode and WHATWG specify. Strict
`to_text` stays the default. The result is at most three bytes per input byte,
and allocation failure is `AllocError`. See [lossy text](../design/stdlib/bytes.md#lossy-text).

## Nonblocking mutex lock (issue #791, part 1)

`with mutex.lock_now()? as value:` takes a `Mutex[T]` only if it is free and
otherwise propagates `std.sync.LockError.WouldBlock`. It is an inline
compare-exchange with no allocation or waiting. It may nest under a lock on a
place that might alias it, such as `cells[i]` then `cells[j]`. Relocking a held
place is still rejected, and the wait checks treat the lock as held. See
[locking without waiting](../design/facilities/03-concurrency/mutex.md#locking-without-waiting).
Condition waiting followed in
[part 2](#mutex-condition-waits-issue-791-part-2).

## Mutex condition waits (issue #791, part 2)

`with mutex.lock_when(ready, &deadline, &cancel)? as value:` locks a
`Mutex[T]`, waits until `ready(value)` holds, and runs the block with the lock
held, or propagates `LockError.TimedOut` or `LockError.Cancelled` after
unlocking. Every unlock that follows a change wakes the waiters through a
sequence word in the mutex, so there is no notify call or separate condition
variable; nothing allocates. The compiler rejects a predicate that can wait or
whose body it cannot see, and `lock_when` under another lock. See
[waiting for a condition](../design/facilities/03-concurrency/mutex.md#waiting-for-a-condition).
A deadline for acquiring the lock itself (`lock_before`) remains in B56.

## Memory-mapping package experiment (issue #480)

The unpublished `memmap` package prototype lives in
`experiments/packages/memmap/`,
ready to extract into an independent package. It uses a small Linux C shim and
ordinary Plenty foreign ownership/loading primitives, with no compiler or runtime
changes and no `std.memmap` commitment. Actual read-only file mappings are owned
by affine wrappers; bounded reads copy into a caller-owned buffer through a
kernel fault-contained read, including partial/error results after external
truncation. The package README records the API, restrictions and native ABI.

This delivers a mapping/package experiment, not issue #480's original zero-copy
borrowed byte source. The cache-hot 64 KiB-buffer probe measured mapped copy-out
at 5.39–5.55 GiB/s against 5.81–6.18 GiB/s for `pread` on the development x86-64
Linux host; no application performance benefit is claimed. Other platforms and
worker use are not qualified.

Issue #480 is closed as deferred. Making memory-mapped file usage safe is too
complex at present, and Plenty's safety posture will not be changed to
accommodate this use case now. The prototype is retained as experimental
evidence; any future support may be explored in a separate library outside the
standard library. No further implementation or publication is scheduled.

## Binary string operations

Byte literals, `Bytes` and byte views support byte/subsequence membership and
[ASCII/binary string methods](../design/stdlib/bytes-stringlike.md), including
optional-index forward/reverse search, classification/case conversion,
stripping, splitting, replacement and list-based separator joining. The core
implementation is Plenty over shared byte views; reverse subsequence search
uses the runtime's existing pinned memchr dependency for linear worst-case
time. High bytes and NUL are preserved, owned results remain fallible, and
existing explicit-range `Bytes.find`/`count` calls keep their signatures.
General list-view parity and iterator-based joins are not claimed here.

## Runtime-backed text input views (issue #864)

Forty-nine read-only text declarations across 13 standard-library modules accept
`&strview`, preserving ordinary `&str` reference semantics. Domain native hooks
read an address/count UTF-8 range; retained SQLite/TLS/resolver inputs are copied
before the loan ends. IP parsers and temporary-name validation scan byte views
without an intermediate encoding buffer. `Bytes.matches_text` also accepts a
text view, retaining byte offsets. `std.bytes.to_text` validates and copies a
selected byte range directly into an owned string. See
[Text inputs and substring views](../design/stdlib/text-input-views.md) for the
module matrix and native-copy/NUL contracts.

## Native error descriptions (issue #907)

`std.error.native_message(code)` returns the C-locale GNU C library text for
each Linux (x86-64 and aarch64) error number (1 to 133, except the unassigned
41 and 58) as a string literal, and `Nothing` otherwise and on other targets. The table is Plenty, so the call
allocates nothing, is locale- and thread-independent, and keeps the same text
under any C library. Error values still keep `IoError.System(code)`; see
[describing a native code](../design/stdlib/error.md#describing-a-native-code).
Formatting builtin `IoError` causes in `describe`/`format` is not included.

Issue #923 puts the Linux table in the alternate compile-time branch, so
non-Linux imports no longer fail with an unreachable-statement diagnostic.
A compiler regression test selects both branches on every host; native OS
qualification also exercises the real target selection through JSON imports.

## Experimental GPUI host binding

`experiments/packages/gpui/` supplies a pinned GPUI 0.2.2 Rust host and a
resident Plenty shared application library, without adding GPUI to the compiler
or runtime graph. One window, bounded row/column/text/click commands and the
Plenty-owned counter are delivered. A static-archive link probe exposed duplicate
Rust runtime/allocator symbols; the approved shared-library revision uses normal
export hiding and passes opaque command addresses per render. No symbol
suppression, archive surgery or compiler callback expansion was used.

Six deterministic Rust boundary tests and optimized/fast-compile Plenty lifecycle
tests cover state transitions, error/configuration paths and exactly-once
originating destruction. Real Fedora 44 X11/Xwayland XTest smoke checks rendered
Count pixels, Increment/Reset and clean native close. A deferred quit avoids an
upstream inline X11-close borrow panic. These are separate from the runner's
headless ABI/model tests, which do not qualify a renderer.

See the [binding reference](../design/facilities/04-interop/gpui-binding.md) and
package README for bounds, dependencies and build commands. GPUI allocations
and upstream panic paths can terminate the process. The UI is not a complete
keyboard/accessibility API. Binary redistribution is not qualified: optional
GPUI notice generation reports 31 transitive crates missing license texts rather
than emitting incomplete notices. Remaining scope stays under B38.

## iced counter experiment

`experiments/packages/iced/` links one Plenty executable against an isolated
iced 0.14.0 support archive. Plenty renders the column, row, count label and
buttons and handles checked updates. The iced view borrows a native snapshot,
not Plenty state. Headless callback tests and native clicks on a private X11
display exercise the same counter. The package README describes building,
bounds, ownership and validation. Only this Linux x86-64 software-rendered
slice is qualified; it does not select a framework or change `std` or the CLI.

## Experimental egui counter

`experiments/packages/egui/` uses egui/eframe 0.37.0 and the opt-in
[native executable callbacks](language-and-tooling.md#native-executable-callbacks).
In one exclusive UI pass, Plenty reads each button response, updates its own
counter and paints the resulting label. This Linux x86-64 X11/Glow experiment
is not a std GUI API or a qualified binary distribution. See the package README
for build commands, tests and ownership limits.

## Source-built GUI packages

The [iced widget examples](../design/stdlib/gui-iced-widgets.md) and
[egui widget examples](../design/stdlib/gui-egui-widgets.md) show a complete
Plenty executable on a separate reference page for each exposed control or container. Their build-only book fences
link the actual packages in CI without opening a window.

B38: the retained iced and immediate egui counter ports now have embedded std
facades and ordinary [package builds](../design/stdlib/gui-build.md) on Linux
GNU x86-64. Selection follows resolved imports; CLI packages build neither
archive. The reviewed whole-interface guards and distinct programming models
remain intact. No release/distribution support or changes to GPUI.

MouseArea presses and Sensor visibility notifications send validated actions to the iced update callback.

Iced ComboBox filters choices as the user types; only selection sends an update action.

Iced PickList choices send distinct validated action IDs; the model owns the selection.

Iced Slider and VerticalSlider deliver checked `u16` values to `run_events`; the original `run` keeps its action-only update signature.

Iced Canvas paints checked rectangle commands from the immutable view snapshot.

Iced PaneGrid splits two child subtrees at a model-supplied ratio.

The egui completion popup replaces the current word with an accepted prefix match from a Plenty list.

The [retained command picker](../tutorial/special-purpose/gui-counters.md#a-retained-command-picker) filters four commands in view and records the selected button in update without executing it.

Importing [iced Shader](../design/stdlib/gui-iced-widgets/shader.md) selects wgpu for a trusted WGSL fragment expression; ordinary iced keeps tiny-skia.

Iced QRCode encodes a nonempty text payload into a scannable symbol.

Iced TextEditor keeps cursor state by editor ID and proposes a bounded multiline document to Plenty update.

Iced TextInput sends a bounded, owned UTF-8 replacement to the model in update.

Iced Svg renders trusted inline SVG markup at its intrinsic size.

Iced Image copies borrowed RGBA pixels into the immutable snapshot. Responsive lays out the same children horizontally or vertically according to available width.

The iced catalog includes Float (scale), Themer (light/dark), Grid, Container, Pin, Scrollable and Tooltip. The snapshot builder rejects missing or excess children before publishing a fixed-child layout.

The iced catalog adds Checkbox, Toggler, Radio, ProgressBar, Rule, Space and Stack.
Selection controls deliver action IDs through the validated snapshot; only the update
callback changes the model.

The egui Hyperlink widget asks the desktop browser to open an absolute web URL.

The egui Image widget accepts bounded borrowed RGBA pixels and integer magnification without requiring file or network loaders.

The egui catalog adds Checkbox, RadioButton, Link, Separator, Spinner, ProgressBar,
Slider, RangeSlider and DragValue, each with a linked executable. Numeric controls reject
invalid ranges rather than publishing a partial edit.

The [egui command picker](../tutorial/special-purpose/gui-counters.md#filtering-commands-as-you-type)
adds one bounded single-line field with stable identity. Plenty owns its query,
filters commands and displays the first match on Enter; checked edit failure
preserves the old text. Backend selection is unchanged. The egui std package now accepts runtime-selected
`create` and `draw` function values in `main`; the application supplies no C exports.
The native loop borrows one private driver for the duration of `run` and never
owns the application model. The iced std package likewise accepts `create`, read-only `view`, and optional
mutable `update` function values. Both external-binding experiments retain their original ABIs.
