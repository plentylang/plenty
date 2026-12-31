# Completed library and application work

[Completed-work index](../completed-work.md) · [Remaining work](../backlog.md)

The initial library slices below shipped. “Complete” refers to that bounded
slice, not every extension of a module. The backlog owns all remaining
candidates; linked references define current behavior and platform limits.

## Regex parsing

[Text captures](../design/stdlib/regex.md#text-captures) share source strings
and group metadata. Raw strings and conditional patterns support line parsing
with whole matches, borrowed indexing, owned dictionaries and lazy iteration.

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
| [Numerics (milestones 1–3)](../design/stdlib/numeric.md) ([completed proposal](https://github.com/plentylang/completed-proposals/blob/main/numerics.md)) | `std.numeric` (`linspace`, `logspace`, `cumsum`, `diff`, Shewchuk `fsum`, Dekker–Shewchuk `dot`, scaled `norm`, `polyval`, plus `std.linalg`-backed `polyfit` and `roots`), pure-Plenty `std.numeric.special` (`gamma`, `lgamma`, `digamma`, `beta`, `lbeta`, `erf`/`erfc`/`erfinv`/`erfcinv`, regularized incomplete gamma/beta and inverses), `std.numeric.optimize` (pure-Plenty `brentq`, `chandrupatla`, `newton`, `secant`, `minimize_scalar`, `minimize_nelder_mead`, `minimize_bfgs`, `minimize_lbfgsb`, plus `std.linalg`-backed `least_squares` LM/TRF, `curve_fit`, Powell hybrid `root`, and bounded revised-simplex `linprog`), `std.numeric.integrate` (pure-Plenty QUADPACK-style Gauss–Kronrod `quad` with infinite bounds and Wynn epsilon acceleration, `trapezoid`, `simpson`, Dormand–Prince 5(4) `solve_ivp` with 4th-order dense output, plus `std.linalg`-backed stiff Radau IIA order-5 `solve_ivp_radau` and `solve_ivp_radau_jac`), pure-Plenty `std.numeric.differentiate` (Ridders/Richardson `derivative`, `gradient`, `jacobian`, `hessian`), pure-Plenty `std.numeric.interpolate` (`linear`, `cubic_spline` natural/clamped/not-a-knot, `pchip`), pure-Plenty `std.numeric.fft` (arbitrary-length mixed-radix/Bluestein `fft`, `ifft`, `rfft`, `irfft`, `fftfreq`, `rfftfreq`), `std.linalg` (`det`, `lstsq`, `vector_from`, `into_list`), plus Student's t, χ², F, gamma, beta, binomial and Poisson distributions in [`std.stat`](../design/stdlib/stat.md). |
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
for medium products (128+ limbs, ≤ 5:4 ratio, writing low/high products directly
into final output regions) and replaces the large-product path with five-prime
NTT/CRT over 128-bit digits (1,024+ limbs per operand, ≤ 2:1 ratio, 524,288
combined-limb cap). The ~60-bit Proth primes carry primality witnesses in
`algorithms-next/constants.py`; arithmetic uses Montgomery reduction (R = 2⁶⁴)
and five-word Garner CRT before base-2¹²⁸ carries.

Packing cuts 65,536-bit transform length from 8,192 to 1,024. Independent
Python, Malachite and Plenty oracle checks pass 608 products with no new public
API, native dependency, floating-point arithmetic or SIMD.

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
| B42 / #79 | [Time](../design/stdlib/time.md): checked durations, monotonic instants/deadlines, timestamps and sleep; [typed std time APIs and cancellable waits](#typed-time-and-cancellable-waits) (issue #635). Calendar/time-zone/RFC 3339 support is the official external `plentylang/tz` package (issue #463); `Zoned.until`/`since` calendar differences shipped in v0.3.0 (issue #566). |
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
| B66 / #103 | [HTTP production qualification](../development/http/http-qualification.md): framing mutations, curl/TLS interop, slow clients/load/shutdown, allocation/descriptor/heap failures, relocated tools and backend linkage (local PR #157). Host/absolute-form validation, parked heads/handshakes, signal drain, lingering close and TLS Finished acknowledgement fixes landed (issues #131–#133/#138/#142/#148). Nginx/Caddy reverse-proxy Docker checks, installed CLI/data and JSON-service workflows, HTTPS baselines and libFuzzer integration shipped (local PRs #171/#180/#183/#186). Production-ready label: 2026-10-18. Typed application routes shipped (issue #159, local PR #199). Proxy fixture port leases prevent cooperating same-process HTTP/TLS reuse across socket handoff and through cleanup (issue #719); deterministic non-Docker ownership tests cover concurrency and unwind. Separate parallel native qualification passes all ten worker/actor nginx/Caddy cases with authenticated removals and unchanged foreign containers (local PR #918), not a whole-workspace gate. External bind races remain; see [reverse proxies](../development/http/http-qualification.md#reverse-proxies). |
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
[Direct indexed access](https://github.com/plentylang/completed-proposals/blob/main/columnar-list/indexed-access.md) avoids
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

Phases 1–4 of [`std.plot`](../design/stdlib/plot.md) deliver:

- **Milestone 1:** owned tables and typed record accessors, layer-specific data
  and inherited mappings, `factor` with explicit levels, `after_stat`, 15 core
  geoms (points, lines, paths, columns, bars, histograms with
  `binwidth`/`boundary`/`center`, supplied errorbars/lineranges/ribbons, OLS
  `geom_smooth` with Student-t confidence bands and per-group opacity, reference
  lines `hline`/`vline`/`abline`, segments, and text), continuous/discrete
  position scales with transforms, Wilkinson extended breaks, `LabelFormat`,
  `expand`, and `xlim`/`ylim`/`lims`, 657 R/X11 named colours with HCL hue,
  `gradient`/`gradient2`, Viridis, ColorBrewer 2.0, grey, and manual palettes
  plus continuous colourbars, size/alpha/shape/linetype scales,
  `coord_cartesian`/`coord_flip`/`coord_fixed`, multi-variable `facet_wrap` and
  `facet_grid` with proportional `space=`, all 8 complete themes plus
  `theme(...)` element inheritance, bundled Liberation Sans 2.1.5 metrics with
  `textLength` layout preflight, deterministic streaming SVG, and all six
  proposal gallery examples. [Draw a chart](../tutorial/07-modules/26-plotting.md)
  renders its SVG examples during the book build.
- **Milestone 2:** 12 additional geoms plus `stat_summary` (signed stacked areas,
  stacked and normalized summary columns, `boxplot`,
  `violin`, `density`, `freqpoly`, `pointrange`, `tile`, `raster`, `rect`,
  `label`, `step`, seeded `jitter`, `SummaryFun`/`SummaryGeom`), default
  tricube-weighted loess smoothing (`Smooth.Loess` with interpolation above 250
  observations), `position_jitter` and `position_dodge2` (`Preserve`), date and
  datetime columns/accessors/scales (`Column.Date`/`MaybeDate`/`DateTime`/
  `MaybeDateTime`, `ymd`, `parse_date`, `scale_{x,y}_{date,datetime}` with
  automatic calendar breaks and `strftime` labels), continuous ColorBrewer
  `_distiller`, multi-stop `_gradientn`, pass-through `_identity` colour and
  aesthetic scales, `guides()` (`guide_none`, `guide_legend`,
  `guide_colourbar`/`guide_colorbar`), facet `Labeller` (`LabelBoth`/
  `LabelValue`) and `facet_grid(margins=True)`, bundled Liberation Sans 2.1.5
  subset TrueType glyph outlines (`plot_font_data.plenty`, OFL-1.1), custom
  `.ttf` loading (`font_file`/`use_font`), vector-outline SVG (`Text.Paths`),
  and deterministic pure-Plenty anti-aliased scanline PNG rendering
  (`write_png` and `.png` support in `save`).
- **Phase 3 (`records`):** `@serial` `records(&[T], fields=...)` over
  [`std.serial.Encoder`](../design/stdlib/serial.md) streaming records directly
  into plot columns without an intermediate tree, nullable `Column.MaybeInt`
  and `Column.MaybeBool` support, optional `fields=` column selection/ordering
  that skips unselected nested fields, and row/field-path error diagnostics for
  unsupported nested records, collections, and payload enums.

- **Phase 4 (`std.plot.dataframe`):** [`std.plot.required_columns`](../design/stdlib/plot.md#data-and-ownership)
  and `std.plot.optional_columns`, plus the separate [`std.plot.dataframe`](../design/stdlib/plot-dataframe.md)
  bridge submodule (`from_frame`, `ggplot_frame`, `aes`/`factor` supporting
  `std.dataframe.Expr` aesthetics evaluated in one Polars `select`, schema
  pre-validation and required-column extraction across numeric, decimal,
  string, boolean, date, and naive/UTC datetime columns with `FramePlotError`)
  so `std.plot` never links the optional Polars engine.

Remaining Phase 5 scope (Milestone 3 geoms
`contour`/`density_2d`/`bin_2d`/`hex`/`polygon`/`quantile`, binned/`sec_axis`
scales, `coord_polar`/`coord_radial`/`coord_trans`, and optional Polars stat
push-down) stays tracked under **B80** in the [backlog](../backlog.md).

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

### Core runtime, networking, TLS and HTTP

- **Supervised actors (`std.actor`):** single-thread execution, per-actor heaps
  on x86-64 and AArch64 GNU/Linux, bounded copied-message mailboxes, trap
  containment, typed trap exits, allocation-free timers, timeout/gone
  request-reply and opt-in one-for-one restart (issues #536–#537, #540–#542,
  #545; [reference](../design/stdlib/actor.md)).
- **Networking and TLS (`std.actor.net`, `std.actor.tls`):** actor-per-connection
  listeners, pause/refuse admission, bounded back-pressure buffers, one-timer
  deadlines, nonblocking dial/lookup, nonblocking TLS sessions, general
  `Watchable` handles and in-place buffer compaction (issues #538, #543;
  [net](../design/stdlib/actor-net.md), [TLS](../design/stdlib/actor-tls.md)).
- **HTTP/1.1 server (`std.actor.http.server`):** isolated connection
  construction, bounded whole-request and resumable TCP/TLS streaming handlers
  using [`std.http.decoder`](../design/stdlib/http-decoder.md), deadlines,
  draining and stage observations. Follow-up fixes addressed runnable deadline
  and live-stage cleanup (#638–#639), fair child-exit delivery and slot reuse
  (#640, #642), scalar-wrapper reference widths (#643), per-session private TLS
  configuration graphs (#641) and keep-alive completion acknowledgements (#644).
  The [qualification record](../development/http/actor-http-qualification.md) and
  [refreshed TLS comparison](../development/http/actor-http-tls-comparison.md)
  verify 540,000 matched HTTP/TLS requests, 270,000 post-fix TLS requests
  (9,000 handshakes) and 400 contained traps with stable resources.

### WebSocket session with blocking and actor server drivers

[`std.http.websocket.session`](../design/stdlib/websocket-session.md) holds
the RFC 6455 framing, message, close and handshake rules without I/O.
`std.http.websocket` and `std.http.wss` run on it with their public API kept.
The actor HTTP server uses it to keep
[WebSockets and event streams](../design/stdlib/actor-http-sockets.md) open
from event handlers, with whole-message back-pressure, heartbeats and drain,
over TCP and TLS, on one or several workers, and beside a blocking pool
([lesson](../tutorial/11-concurrency/actor-live-connections.md)). Session tests
feed one wire corpus at every split point; server tests check bytes over real
sockets. The actor client and measured load evidence stay in B94.

### Live web applications

A framework modelled on Phoenix (issue #1119;
[design](../proposals/actor-webapp.md)). The published `phoenix.js` 1.8.19 is
its channel client.

- **Services and topics:** the actor HTTP server runs supervised
  [services](../design/stdlib/actor-http-services.md) beside its connections,
  and [`std.actor.pubsub`](../design/stdlib/actor-pubsub.md) shards topics over
  them with bounded fan-out and reported losses.
- **Channels:** [`std.actor.webapp`](../design/stdlib/actor-webapp.md) serves
  Phoenix channels, [presence](../design/stdlib/actor-webapp-presence.md) and
  ordinary pages over TCP and TLS, on one or several workers, with blocking
  work for services.
- **Live pages:** [`std.actor.webapp.live`](../design/stdlib/actor-webapp-live.md)
  renders first in HTML and then sends differences, made by
  [segmented templates](../design/stdlib/template-segments.md), to a small
  bundled client.
- **Security:** signed expiring tokens and session cookies, origin checks,
  joins refused without an identity by default, bounded queues and rates, and a
  [logout](../design/stdlib/actor-webapp-logout.md) that reports success only
  when every open socket of the identity has its disconnect.
- **Tests:** byte-level server tests, fault and overload tests, and the real
  `phoenix.js` and live client in Node.js and a headless browser. Lessons:
  [chat with channels](../tutorial/11-concurrency/chat-channels.md) and
  [a live page](../tutorial/11-concurrency/live-pages.md).

### Budget checkpoints, socket waits and blocking offload

- **Budget checkpoints:** ordinary handlers yield inside nested calls and loops
  on guarded stacks with a configurable positive checkpoint budget (default
  1,024; issues #1057–#1060; [design](https://github.com/plentylang/completed-proposals/blob/main/actor-budget-scheduling.md),
  [native probe](https://github.com/plentylang/completed-proposals/blob/main/actor-budget-scheduling/evidence.md)).
- **Blocking-effect checks and socket waits:** the compiler rejects synchronous
  waits reached from [actor callbacks](../design/stdlib/actor.md#blocking-effects),
  including `@may_block` foreign calls. [Socket waits](../design/stdlib/actor.md#waiting-for-socket-io)
  suspend `started`/`receive` inside shared helpers until readiness,
  cancellation or deadline while preserving explicit write watches (issue #1063).
- **Blocking offload (`std.actor.blocking`):** bounded native job registry
  connecting serial actors, pinned homes and event HTTP/HTTPS servers to native
  file/blocking workers, a bounded [numeric HTTP GET adapter](../design/stdlib/http-client.md#numeric-get-for-blocking-workers)
  and an opt-in [native pool](../design/stdlib/actor-blocking.md#native-pools)
  for ordinary worker-thread operations with the normal allocator
  ([reference](../design/stdlib/actor-blocking.md),
  [runtime/model checks](../proposals/actor-blocking-work/runtime.md#native-pool),
  [ownership](../proposals/actor-blocking-work/ownership.md#eligibility-and-api-capability),
  [fetch tutorial](../tutorial/11-concurrency/actor-http-fetch.md)).
  A publication counter lets pinned workers with an attached idle pool take
  cached local tickets without per-checkpoint registry locking (issue #1075),
  cutting four-core idle-attachment overhead from +4.45% to +0.15% on x86-64
  and reaching 3.71× four-worker speedup on native AArch64
  ([results](../development/http/actor-http-resource-pressure.md#native-arm-fixed-work-results)).

### Multicore pinned stages and parallel HTTP/HTTPS

- **Public parallel stages and servers:** [`std.actor`](../design/stdlib/actor.md#parallel-stages)
  exposes explicit-worker pinned stages ([tutorial](../tutorial/11-concurrency/parallel-actors.md)),
  and [`std.actor.http.server`](../design/stdlib/actor-http-server.md#parallel-whole-requests)
  / [streaming](../design/stdlib/actor-http-streaming.md) expose parallel
  whole-request and event TCP/TLS entry points. Pinned workers retain bounded
  home-local checkpoint queues (issue #1072), publish registered counters across
  reused stages (#1066) and handle remote `Stop` and timer-exhaustion retries
  without stranding completions (#1067, #1069, #1071, #1073).
- **Verification and pressure qualification:** TLA+/TLC models and matching
  native regressions cover mailbox retirement/restart, durable worker wakes,
  child handoff, HTTP completion/drain, retry rollback and home-local checkpoint
  queues ([evidence](https://github.com/plentylang/completed-proposals/blob/main/multicore-actors/evidence.md),
  [qualification](https://github.com/plentylang/completed-proposals/blob/main/multicore-actors/qualification.md)). Two-hour
  x86-64 pressure runs reconciled 204.3M whole-request HTTP/HTTPS responses and
  41.3M mixed blocking-file event responses with clean descriptor/thread drain
  (issue #1074; [pressure matrix](../development/http/actor-http-resource-pressure.md)).
  4 KiB native AArch64 qualification passed all twelve pressure stages (3.07× on
  four workers sharing a core with the client) plus pinned stack-guard and host
  signal regressions.

### Actor HTTPS throughput and instruction work

- **Resident state, checkpointing and output queues:**
  [resident parallel actor state](../development/http/actor-http-fixed-routes.md#resident-actor-state)
  keeps admitted nodes in stable activation slots; direct stage-counter
  publication removes per-response credit exchange; [inline checkpoint charging](../development/http/actor-http-fixed-routes.md#inline-checkpoint-charging)
  reduces short-loop overhead (#1076); demand-sized output buffers start at
  4 KiB and grow to a 16 KiB TLS record (#1077–#1078); and handlers can
  [produce fixed-length bodies directly in the response queue](../design/stdlib/actor-http-server.md#produce-a-fixed-length-body-in-the-queue)
  (#1079).
- **Axum comparisons and #1080/#1081 reductions:** the ordinary single-worker
  HTTPS server reached the 80% Axum throughput target across all three x86-64
  routes via connection/buffer reuse and combined head/body TLS writes (#1080).
  Four-worker actor HTTPS reached 97–106% of four-worker Axum on warm
  16-connection traffic, and single-worker actor HTTPS improved 2.48–2.78×
  across three warm routes (#1081) via per-variant enum move metadata and
  register arguments (−16.7% instructions), direct TLS record sends,
  fixed-size callback context witnesses, borrowed byte/TLS buffers, direct
  worker-selector polling and eight-event readiness batching, decoded-request
  delivery into caller storage and line-ending reuse in `std.http.decoder`
  ([TLS comparison](../development/http/actor-http-tls-comparison.md),
  [warmed request profiles](../development/http/actor-https-instructions.md)).

## Typed time and cancellable waits

Delivered B42 (issues #635, #792): database busy timeouts, JWT validation,
cookie lifetimes, HTTP dates and SSE retry hints use `Duration` and
`Timestamp`; WebSocket, SSE, readiness and child deadline waits accept caller
cancellation; and [`std.sync`](../design/stdlib/sync.md#typed-deadline-waits)
provides typed, cancellable channel, future, token and two-channel selection
waits (retaining millisecond primitives as low-level compatibility APIs).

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
stripping, splitting, replacement and list-based separator joining. Joining
measures and copies each part through a byte view, including shared byte lists.
The core implementation is Plenty over shared byte views. Reverse subsequence search
uses the runtime's existing pinned memchr dependency for linear worst-case
time. High bytes and NUL are preserved, owned results remain fallible, and
existing explicit-range `Bytes.find`/`count` calls keep their signatures.
General list-view parity and iterator-based joins are not claimed here.

## Indexed text fields (issue #1141)

[`std.text.fields`](../design/stdlib/text.md#borrowed-fields) retains a single
input loan and an owned list of field ends. Each indexed field borrows through
the collection. This B11 subset uses ordinary view classes. Methods returning
`&strview` on a named class instance support direct text operations such as
`parts.get(i).byte_len()`.

`examples/text_fields_bench.plenty` builds 1,024 comma-terminated fields
and a final empty field, reads the 1,024 lengths twice in permuted order
and drops the result. The manual version stores start and end offsets in a
flat list and reads byte slices. On a Ryzen 7 7840HS, median time per record
over seven runs of 300 records on one core was as follows.

| Method | 3-byte fields | 512-byte fields | Large heap requests with 512-byte fields |
|---|---:|---:|---:|
| `std.text.fields` | 28 µs | 208 µs | 1 (8,208 bytes) |
| `str.split` | 49 µs | 313 µs | 1,025 (573,456 bytes) |
| Manual ranges | 23 µs | 206 µs | 1 (16,400 bytes) |

Heap requests are Valgrind Memcheck totals for one record minus the
`base` run. They exclude small pooled allocations, including collection
headers. With 3-byte fields all three methods made a single large request
because short strings fit inline.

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

B38 delivered [iced desktop events](../design/stdlib/gui-iced.md#desktop-applications)
with owned state, worker wakes, timers, keyboard shortcuts, window settings,
whole-window zoom, styled text, disabled buttons, fill-height scrolling,
draggable splits and [keyed, measured lists](../design/stdlib/gui-iced-widgets/viewport.md).
A root [themer](../design/stdlib/gui-iced-widgets/themer.md) sets the window
background, including the margins. Nested themes apply to their subtrees.
[Styled text](../design/stdlib/gui-iced-widgets/text.md) supports a generic
or named font family per label with a sans-serif default. Linux font discovery
includes desktop exports from XDG data directories.
[Fluid images](../design/stdlib/gui-iced-widgets/image.md) preserve aspect ratio as panels resize and share a bounded pixel budget across the window.
Both GUI drivers pin conservative blocking effects across callback bodies
and state cleanup.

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

## Protocol clients

[`std.net.transport`](../design/stdlib/net-transport.md) (issue #1152) gives
protocol clients one interface over TCP and TLS: a buffered input view, exact
reads, complete writes and an upgrade to TLS on the open connection. The tests
run one generic client over TCP, TLS and upgraded TCP from `main`, a serial
actor and a parallel actor; split its input at every byte; and check timeout,
cancellation, close and reset while connecting, in the handshake, and in reads
and writes. One model-based suite (issue #1173) makes random calls on `Stream`
and the pool's `Lease` and compares each outcome with the documented contract.
Both share `TransportState`, which holds the rules. The remaining work is B103
in the [backlog](../backlog.md).

[`std.net.pool`](../design/stdlib/net-pool.md) (issue #1153) lends
connections to threads and actors from a native registry. The tests share one
connection between a thread and two actors; check the order of waiters, every
failure that must close a connection, and closing with loans outstanding; and
end 1,000 actors in ten states of a loan without leaving a place, descriptor or
memory behind.

Pooled connections can use TLS from the start or after an exchange in plaintext
(issue #1154). Each session has its own bounded memory, so running out closes
one connection instead of stopping the program. The TCP tests also run in both
TLS modes. Others compare certificate errors with `std.tls`, end actors during
the handshake, and sweep the memory of a session from 2 KiB up.

The pool passed its [qualification](../development/connection-pool-qualification.md)
(issue #1155): random loans, failures and traps with 100 seeds in each mode, and
the cost of loans, idle connections and encrypted messages.

[`std.secrets.os_now()`](../design/stdlib/secrets.md#actor-handlers) (issue
#1156) gives actor handlers secret bytes. A test runs it under a system-call
filter that imitates an uninitialized kernel generator.

[`std.crypto.pbkdf2_sha256`](../design/stdlib/crypto-advanced.md#pbkdf2-hmac-sha-256)
(issue #1157) derives SCRAM keys. It runs in short steps, and an actor yields
between them.

[`serve_with` and `serve_scoped_with`](../design/stdlib/actor-http-server.md#factories-with-settings)
(issue #1158), and their parallel variants, build HTTP handlers from a value, so
a handler can hold a pool handle. The functions that take a named factory use
the same path.

The `redis` package (issue #1159) runs commands, pipelines and transactions on
Redis and Valkey. It is Plenty source in its own repository, with no change to
the compiler or `std`. One client passes from `main`, a serial actor and a
parallel actor, over TCP and TLS, against Redis 8.12 and Valkey 9.2. A fuzz
target checks that replies decode alike however they are split.

Its pool (issue #1160) lends clients that are already logged in to threads and
to the handlers of a parallel HTTP server. If a reused connection turns out to
be closed or reset before the first byte of a reply, the command returns `Stale`
and is not repeated. Connections lost later return `Transport`.

### PostgreSQL client

The `postgres` package (issue #1161) connects and logs in to PostgreSQL 15 and 19
with SCRAM-SHA-256, over TCP or TLS. It never continues in plaintext when TLS
was asked for. It added
[`can_start_tls`](../design/stdlib/net-transport.md) to the common transport, so
that a client knows whether its transport was given TLS settings.

It runs parameterized statements and reads rows one at a time into a reused
buffer (issue #1162). Transactions, a pool and cancellation (issue #1163) work
directly and through PgBouncer in transaction mode. When a deadline ends a
query, the client asks the server to stop it over a second connection. For
that, a [pool lease](../design/stdlib/net-pool.md#when-a-connection-is-closed)
keeps its connection open after a timeout until it is dropped.

### MySQL and MariaDB client

The `mysql` package (issue #1164) connects and logs in to MySQL 8.4 and 9.7 and
MariaDB 11.8 and 12.3, over TCP or TLS, with `caching_sha2_password` or
`mysql_native_password`. It never sends a password over an unencrypted
connection: when the server asks for one there, `connect` returns `TlsRequired`.

It runs parameterized statements, with transactions, a pool and cancellation
(issue #1165), under the names and rules of the PostgreSQL client. When a
deadline ends a statement, the client sends `KILL QUERY` over a second
connection. The package needed no change to the compiler, the common transport
or the pool.

### Closed connections

`Database.begin` of the SQL clients and `Database.acquire_checked` of all three
(issue #1180) replace a pooled connection that the server has closed, within the
caller's deadline and token. They repeat only `BEGIN` or a ping, because the
server may have run the request that a `Stale` error reports. Tests end real
sessions while counters are incremented, and no increment runs twice.

### Errors caused by the server's state

`ServerError.is_transient()` of the three clients (issue #1189) tells errors
that a later attempt may not meet, such as a restart, a deadlock or too many
connections, from mistakes in the program. Each package's README lists the
codes. The shop, the relay and the HTTP examples of the PostgreSQL and MySQL
packages answer `503` for the first kind and `500` for the second. If the result
of a `commit` is unknown, the shops answer `500` with a text that says so.

### Statements that wait in PgBouncer

PgBouncer ignores a request to cancel a statement that waits for a server
connection. A PostgreSQL client that gives up therefore closes its connection
directly after the request (issue #1188), and PgBouncer drops the statement. A
pooled connection allows this because an operation after a timeout or a
cancellation closes it. The package's README describes the gap that is left and
how to close it. Tests cover PgBouncer's transaction and session pooling.

### Documentation

A [lesson](../tutorial/11-concurrency/database-handlers.md) builds an HTTP
server with PostgreSQL and a Redis cache, and a
[guide](../design/stdlib/protocol-clients.md) explains how to write another
client (issue #1166). The [packages page](../design/stdlib/client-packages.md)
lists tested servers and compares the pool with PgBouncer. The lesson's program
is `examples/shop_server`. Its `check.sh` runs it against real servers in
Docker, including without Redis and with PostgreSQL suspended.

`examples/shop_server/soak.py` (issue #1176) runs the same program for hours
under load and seven kinds of fault, and compares its sales and resources after
each. The [soak page](../development/database-soak.md) lists the checks, the
defects that they detect, and the results.

### Clients that leave

[`Response.disconnected()`](../design/stdlib/actor-http-server.md#when-the-client-leaves)
(issue #1167) gives a handler a token that the server cancels when the HTTP
client leaves. The worker watches the socket for a hang-up and does not read
from it. The tests cover serial and parallel servers over HTTP and HTTPS, with
closes, resets, half-closes, pipelined input, traps and reused descriptors. The
shop's check confirms that PostgreSQL stops the query.

### Ending one actor

[`kill`](../design/stdlib/actor.md#killing-an-actor) (issue #1168) ends an
actor that is suspended, running, idle or not yet built, on serial and parallel
stages. The parent receives `Exit.Killed`. A pooled connection that the actor
had borrowed is closed and its place freed.

Turns of actors that are never killed run about 100 more instructions on a
serial stage (2%) and 25 on a parallel one (0.3%). The serial cost comes from a
check when mail is accepted and from a larger actor record, whose list length
takes more instructions to compute (issue #1179).

### Text in actor nodes

Actor nodes, and so HTTP factories, handlers and services, can hold
[`str`](../design/stdlib/actor.md#text-in-a-node) on serial and parallel stages
(issue #1181). `spawn` hooks and `duplicate` pass text on by naming it. The
stage then copies what the child shares with its parent into the child's heap,
because the parent's heap can be discarded first. Copies are made before any
replacement, so an exhausted heap leaves nothing half-owned. The message for a
type that a node cannot hold names its field and class.

### Models of the worker sleep and the pool handoff

Two TLA+ models (issue #1174) check these protocols in every order within small
bounds. `verification/tla/actors/worker-kill` covers kills, messages and pauses
against a worker going to sleep. `verification/tla/actors/pool-handoff` covers
returns, cancellation, closing and killed borrowers. Each fault put back into a
model is detected. A worker now checks for all pending work in one place, under
the lock with which it goes to sleep. It ends a killed actor before it starts
another turn.
