# `std.linalg` — dense linear algebra

`std.linalg` provides finite `f64` matrices, column vectors, multiplication,
linear solves and decompositions. Storage and the public API are written in
Plenty; the substantial numerical algorithms use faer 0.24.4 through an
[optional shared engine](linalg-engine.md). Constructing, inspecting and
transposing, adding, subtracting and scaling matrices works without installing
that engine.

```plenty linalg
import std.linalg as la

def main() -> Result[(), AllocError | IoError | la.LinalgError]:
    a = la.matrix(2, 2, &[2.0, 1.0, 1.0, 1.0]?)?
    b = la.vector(&[5.0, 3.0]?)?
    x = a.solve(&b)?
    print(x.to_list()?)?
    gram = (a.transpose()? * a)?
    print(gram.rows(), gram.cols(), gram.to_list()?)?
    print((2.0 * a)?.get(0, 0)?)?
    Ok(())
```
```output
[2.0, 1.0]
2 2 [5.0, 3.0, 3.0, 2.0]
4.0
```

## Matrices and vectors

`matrix(rows, cols, values: &[f64])` copies a flat **row-major** view. Both dimensions
must be positive and the list must have exactly `rows * cols` entries.
`vector(values)` creates an `n × 1` matrix by copying; `vector_from(values)`
takes ownership of a `list[f64]` without copying (checking non-empty length and
finiteness). `zeros(rows, cols)`, `identity(n)` and `diagonal(values)` create
common matrices. Inputs must be finite.

`Matrix` stores its values privately in column-major order. `rows()` and
`cols()` return dimensions; `get(row, col)` and mutable `set(row, col, value)`
use zero-based indices and reject negative or out-of-range indices. `to_list()`
returns a row-major copy; `into_list()` consumes the matrix and returns its
backing `list[f64]` without copying when `rows() == 1` or `cols() == 1` (and
otherwise converts to row-major). `transpose()` and `copy(matrix)` allocate
independent copies. Neither returns a borrowed view. Matrices have ordinary
Plenty ownership and can be passed, returned, or stored in other classes.

## Arithmetic

Arithmetic borrows its operands and returns a fresh matrix in
`Result[Matrix, LinalgError]`. Use `(a + b)?`: parentheses put
error propagation around the complete operation. Vectors follow the same rules
because they are one-column matrices.

| Expression | Named equivalent | Meaning |
|---|---|---|
| `(a + b)?` | `a.add(&b)?` | Elementwise addition; identical shapes required |
| `(a - b)?` | `a.subtract(&b)?` | Elementwise subtraction; identical shapes required |
| `(-a)?` | `a.negate()?` | Negate every entry |
| `(a * b)?` | `a.matmul(&b)?` | Matrix product, not elementwise multiplication |
| `(2.0 * a)?` | `a.scale(2.0)?` | Multiply every entry by a finite `f64` scalar |

Scalar multiplication uses **scalar-left** syntax. `a * 2.0` is unsupported:
the current language permits one `__mul__` signature, which Matrix reserves
for matrix products. Use `a.scale(2.0)?` when scalar-right order reads better.
There is no broadcasting, elementwise multiplication, scalar addition, or
matrix division. Nonfinite scale factors return `NonFinite`; nonfinite computed
entries return `Overflow`.

No in-place arithmetic hooks are provided: these operations can fail, whereas
`+=` and similar hooks must return unit. Explicitly assign `a = (a + b)?` or
call a named method. Each operator allocates its own result; chains are not
fused and intermediate results consume storage. Dispatch is a direct borrowed
method call with no dispatch allocation or implicit operand copy, but the
result-producing wrappers are not promised to inline.

## Products, solves and factors

| Operation | Result and contract |
|---|---|
| `a.matmul(&b)` | Matrix product; `a.cols() == b.rows()` |
| `a.solve(&b)` | Solve square `A X = B` with partial-pivot LU; multiple RHS columns supported |
| `a.det()` | Determinant of square `A` via partial-pivot LU with exact power-of-two scaling; returns `0.0` on singular matrices |
| `a.lstsq(&b, rcond=-1.0)` | Minimum-norm linear least squares via thin SVD, returning `Lstsq(solution: Matrix, residuals: list[f64], rank: i64, singular_values: list[f64])`; `rcond < 0` uses `max(m, n) * eps`; nonfinite `rcond` returns `NonFinite` |
| `a.lu()` | Reusable `Lu`; rectangular matrices supported |
| `factor.solve(&b)` | Reuse a square LU factorization |
| `factor.lower()` / `upper()` | Explicit `m × k` unit-lower and `k × n` upper factors; `k = min(m,n)` |
| `factor.permutation()` | Row indices `p` such that `A[p, :] = L U` |
| `a.qr()` | `(q, r)`, full `m × m` orthogonal Q and `m × n` upper-trapezoidal R; `A = Q R` |
| `a.cholesky()` | Lower L with `A = L Lᵀ`; requires symmetric positive-definite A |
| `a.svd()` | `(u, values, v)`, thin factors with k columns; `A = U diag(values) Vᵀ` |
| `a.eigh()` | `(values, vectors)` for symmetric A; eigenvectors are columns and values ascend |
| `a.eig()` | `(real, imag, vectors_real, vectors_imag)` for any square real A; right eigenvectors are columns |

SVD singular values are nonnegative and descending. General eigenvalues have
no promised order. `eig()` represents complex results with separate real and
imaginary parts; it does not require a complex-number scalar type. Decomposition
signs/phases, eigenvalue order in `eig()`, and bases in repeated eigenspaces are
not stable identifiers. Compare residuals rather than exact factor entries.

Every operation preserves its inputs, including on failure. Results own their
storage. `solve` is preferable to forming an explicit inverse; factor once when
solving repeatedly. There are no implicit broadcasting,
indexing overloads, sparse matrices, empty matrices, or GPU operations.

## Errors and numerical limits

Operations that can fail only to allocate, such as `to_list` and `transpose`,
return `AllocError`; the others report it as `LinalgError.Allocation(cause)`.
Plenty matrix allocations and native scratch allocations are
fallible. Errors carry no dynamically allocated diagnostic message.

`LinalgError` distinguishes `Shape`, `Bounds`, `NonFinite`, `Singular`,
`NotSymmetric`, `NotPositiveDefinite`, `NoConvergence`, `Overflow`,
`NativePanic`, and `Allocation(AllocError)`. Nonpositive dimensions and products
above `i64.MAX // 16` return `Shape` before allocation; these checks do not
expose primitive arithmetic errors. Internal index arithmetic is bounded by
that validated extent. Invalid indices return `Bounds` before reading or
mutating storage.
Constructors/setters reject NaN and infinity; numerical results containing
NaN or infinity report `Overflow`. Symmetry is checked with exact `f64` equality
between the two triangles; symmetrize deliberately if your data is approximate.

LU reports `Singular` on an exactly zero diagonal pivot at solve time. Near
singularity is **not** reliably diagnosed: a finite result can be inaccurate.
`lstsq` uses thin SVD with a singular-value cutoff (`rcond`) for overdetermined,
underdetermined, and rank-deficient systems; `residuals` holds `||A x_j - b_j||_2^2`
for every right-hand-side column. No automatic conditioning estimate or
pseudoinverse is provided. General eigenvectors of a defective matrix
need not form a basis. Scaling and residual checks remain the caller's numerical
responsibility. Results may differ in their final bits across CPUs/releases.

## Worker threads

Matrices hold only Plenty `f64` lists, and every kernel is
[`@thread_safe`](../facilities/04-interop/trusted-declarations.md#worker-threads),
so matrix operations run on [worker threads](../facilities/03-concurrency/index.md),
including concurrently on one `Shared[Matrix]`. Each call runs sequentially
(`Par::Seq`) on its calling thread. Kernels share only a small mutex-guarded
pool of packing workspaces, never locked while a kernel runs.

## Why Plenty uses a faer fork

Plenty uses [cjrh/faer-rs's caller-workspace branch](https://github.com/cjrh/faer-rs/tree/plenty/fallible-gemm-workspace),
based on [faer 0.24.4 at `0ecd846`](https://github.com/cjrh/faer-rs/commit/0ecd846dc223752fd41e3ea95253b52532156c01).
Upstream's dense, triangular and indexed GEMM dispatches can allocate packing
buffers infallibly inside the `private-gemm-x86` backend. A failure can abort
the process before Plenty can return `AllocError`, even when matrix outputs
and decomposition scratch were allocated fallibly.

The [workspace API change](https://github.com/cjrh/faer-rs/commit/41cf7a6552ae410a6aaf0860081ecf146af9025b)
adds fallible caller-owned packing buffers and a scoped borrow used by all three
dispatches. It avoids initializing the backend's owning thread-local cache,
uses allocation-free cache discovery, and restores nested scopes on unwinding.
On CPUs without the optimized x86 path, scoped calls use allocation-free
nano-gemm. Plenty enters the scope with `Par::Seq`; the fork does not make every
upstream owned/parallel API fallible. Assembly kernels and numerical algorithms
are unchanged. The fork includes the small backend as a path dependency because
part of the change belongs in that separate upstream crate.

Plenty separately reuses these workspaces in a fixed four-slot pool. That
performance optimization is in the engine, not a second fork kernel variant.
It avoids paying for a large reservation on every small operation while keeping
allocation failure recoverable on cold/concurrent misses. See the
[engine contract](linalg-engine.md) for its bounded retained-memory cost.
The earlier approach of disabling optimized GEMM is no longer used.

Measured on the development x86-64 machine, correctness-checked warm matrix
products retained approximately upstream throughput. Seven-sample medians for
16-byte-strided inputs were:

| Square matrix | Fork with workspace reuse | Unmodified faer | Earlier disabled-GEMM workaround |
| --- | ---: | ---: | ---: |
| 32 × 32 | 0.00482 ms | 0.00473 ms | 0.00483 ms |
| 128 × 128 | 0.0947 ms | 0.0942 ms | 0.136 ms |
| 512 × 512 | 4.43 ms | 4.59 ms | 12.12 ms |

These are machine-specific measurements, not a promised speedup over upstream.
The same release compiler, baseline `x86-64` target, wrapper and CPU affinity
were used; matrix creation was outside timing and workspace acquisition was
inside. A separate matched 700-product run at 512 × 512 counted 29.51 billion
user instructions for both fork and upstream, versus 92.04 billion for the
workaround (including identical benchmark setup and validation). This supports
restoring the optimized path rather than attributing the improvement solely to
CPU timing noise. Cold workspace allocation is outside these warm measurements.
The reproducible driver is `plenty-linalg/bench.py`.

The branch is selected in `plenty-linalg/Cargo.toml`; `Cargo.lock` pins the exact
revision, including the backend (currently [8e1e786](https://github.com/cjrh/faer-rs/commit/8e1e7864f2f1d03a0e114b42b4077469ca37a391)). The fork's [design/provenance note](https://github.com/cjrh/faer-rs/blob/plenty/fallible-gemm-workspace/FALLIBLE_GEMM.md)
keeps the source import separate from the API change for upstream review.
The intent is to return to upstream releases when equivalent workspace support
is available. Dependency updates must recheck allocation denial, numerical
residuals, concurrent calls and the non-AVX fallback before changing the pin.

See [the linear algebra lesson](../../tutorial/07-modules/27-linear-algebra.md)
for runnable solve and factorization examples.
