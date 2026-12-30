# Numerics extensions (post-core candidates)

**Status: Not implemented.** Unscheduled **B38** follow-up candidates
separated from the completed
[numerics core proposal](https://github.com/plentylang/completed-proposals/blob/main/numerics.md)
(milestones 1–3). Each area below waits on a stated use case and its own
bounded scope before implementation starts.

The shipped core covers [`std.numeric`](../design/stdlib/numeric.md),
[`std.numeric.special`](../design/stdlib/numeric-special.md),
[`std.numeric.optimize`](../design/stdlib/numeric-optimize.md),
[`std.numeric.integrate`](../design/stdlib/numeric-integrate.md),
[`std.numeric.differentiate`](../design/stdlib/numeric-differentiate.md),
[`std.numeric.interpolate`](../design/stdlib/numeric-interpolate.md),
[`std.numeric.fft`](../design/stdlib/numeric-fft.md),
[`std.linalg`](../design/stdlib/linalg.md) and
[`std.stat`](../design/stdlib/stat.md).

## Shared contracts

Any extension added here keeps the core numerics rules:

- **Exchange types:** `f64`, `list[f64]` / `&[f64]`, `Complex`, and
  `la.Matrix`. No new N-dimensional array type; `f32` and generic float code
  wait until there is demand and a numeric protocol to bound them.
- **Fallible callbacks and pre-allocated workspace:** Callbacks return
  `Result[T, E]`, propagate caller errors `E` unchanged, and write vector or
  matrix outputs into solver-owned `&mut` buffers.
- **Explicit non-convergence and allocation failure:** Limit exhaustion returns
  `Err(NumericError.Unconverged(report))` retaining the last state; allocation
  failures report `NumericError.Allocation(AllocError)` without aborting.
- **Explicit randomness and options:** Stochastic solvers take `&mut random.Rng`
  from [`std.random`](../design/stdlib/random.md). Methods are separate
  functions or typed enums, never string names.
- **Plenty first:** Write new algorithms in pure Plenty over `std.linalg`
  unless complexity, security, or measured hot-loop cost justifies an
  allocation-free native kernel under the
  [wrapper policy](standard-library-scope.md#plenty-or-native).

## Candidate areas

### Automatic differentiation (`std.numeric.autodiff`)

Supply derivatives to [Newton's method and the BFGS solvers](../design/stdlib/numeric-optimize.md)
without asking users to maintain a second formula or choose a finite-difference
step. For `1e12 + x*x` at `x = 1`, the default step in
`std.numeric.differentiate.gradient` gives two samples that round to the
same `f64`, yielding a gradient of `0`. Propagating the derivative through
the multiplication and addition gives `2`.

**First milestone — forward mode in pure Plenty.** Follow the
[dual number approach in ForwardDiff](https://juliadiff.org/ForwardDiff.jl/stable/dev/how_it_works/).
An `@copy` class `Dual` carries two `f64` fields, a value and its directional
derivative (the tangent). Arithmetic operators and elementary functions
such as `sin`, `cos`, `exp`, `log` and `sqrt` propagate the tangent by the
chain rule. Scalar operations need no heap storage or compiler changes.

The differentiated callback must accept `Dual` values and use operations
that propagate tangents. Solver inputs and outputs stay in the shared
numeric types. Keep [finite differences](../design/stdlib/numeric-differentiate.md)
available for callbacks that only accept `f64`.

| Proposed operation | Evaluation and storage |
| --- | --- |
| `value_and_derivative` | Seed the input tangent with `1` and return the value and derivative together in one call for `newton`. |
| `jvp` | Seed the input tangents with a direction `v` and write the Jacobian-vector product `J(x)v` in one pass without building the matrix. |
| `value_and_gradient` | Write one gradient entry per pass into the buffer supplied by BFGS or L-BFGS-B. Return the objective value from the first pass. |
| `jacobian` | Write one column per pass into a caller-owned `la.Matrix`. |

For a full gradient or Jacobian with `n` inputs, run the same callback `n`
times, setting one tangent to `1` and the rest to `0` on each pass. Reuse
the dual input and output buffers. Specify how to report undefined derivatives,
including `sqrt` at zero, before fixing the API.

Compare accuracy, elapsed time and allocations against handwritten derivatives
and finite differences on `cos(x) - x` with Newton's method and the
two-variable Rosenbrock function with BFGS. Include the large-offset example
above and check that callback errors propagate unchanged.

For scalar objectives with many inputs, evaluate
[reverse mode](https://docs.jax.dev/en/latest/jacobian-vector-products.html)
separately. It can compute the gradient in one backward pass but needs a plan
for storing or recomputing intermediate values. An explicit, reusable tape
and compiler-generated derivatives are outside the first milestone.

### ODEs and multidimensional integration (`std.numeric.integrate`)

The core ships `quad` (finite and infinite 1-D), sample rules (`trapezoid`,
`simpson`), explicit DOPRI5 `solve_ivp` with dense output, and stiff Radau IIA
`solve_ivp_radau` / `solve_ivp_radau_jac`.

| Candidate | Scope and design questions |
| --- | --- |
| **ODE event detection** | Root-finding along dense-output polynomials during `solve_ivp`, `solve_ivp_radau`, and `solve_ivp_radau_jac`. Needs event callback shape (`g(t, y) -> Result[f64, E]`), crossing-direction filter (rising, falling, either), terminal vs. non-terminal events, and how event times and states are returned in `Solution`. |
| **Boundary-value problems (`solve_bvp`)** | Two-point collocation solver (Kierzenka–Shampine 4th-order Lobatto IIIA, as in SciPy) on an adaptive mesh, with residual and boundary-condition callbacks plus optional analytical Jacobians. Needs `std.linalg` solves (banded or dense) and a mesh-size cap. |
| **Multidimensional quadrature (`dblquad`, `nquad`)** | Nested adaptive `quad` over variable inner bounds, or cubature rules (Genz–Malik) for low-dimensional regions. Must bound total evaluations and propagate inner callback errors cleanly. |
| **Additional ODE methods** | Higher-order explicit pairs (DOP853) or alternative stiff solvers (BDF, Rosenbrock/RODAS4) only when concrete benchmarks show workloads where DOPRI5 and Radau IIA fall short. |

### Constrained, global, and large-scale optimization (`std.numeric.optimize`)

The core ships scalar root/minimization, Nelder–Mead, BFGS, L-BFGS-B,
nonlinear least squares (`least_squares`, `curve_fit`), Powell hybrid `root`,
and two-phase bounded revised simplex `linprog`.

| Candidate | Scope and design questions |
| --- | --- |
| **Constrained nonlinear programming** | General equality and inequality constraints (`c_eq(x) = 0`, `c_ub(x) <= 0`) via SLSQP, trust-region constrained SQP, or augmented Lagrangian over `std.linalg`. Needs explicit constraint-violation reporting on `Unconverged`. |
| **Global and stochastic optimization** | Differential evolution and basin hopping with explicit `&mut random.Rng`, deterministic reproducibility, box bounds, and evaluation budgets. |
| **Interior-point LP** | Primal-dual interior-point `linprog` variant if dense problem sizes outgrow revised simplex. |
| **Mixed-integer LP (MILP)** | Branch-and-bound / cutting-plane solver over `linprog`; substantial scope that should be evaluated against external packages before entering `std`. |

### Interpolation (`std.numeric.interpolate`)

The core ships 1-D linear, cubic spline (natural, clamped, not-a-knot), and
monotone PCHIP interpolation.

| Candidate | Scope and design questions |
| --- | --- |
| **2-D regular-grid interpolation** | Bilinear and bicubic (tensor-product spline) interpolation over rectilinear `(x, y)` grids stored in `la.Matrix`, with reusable evaluator objects. |
| **Smoothing splines** | Penalized cubic smoothing splines with an explicit smoothing parameter `s` or cross-validation score. |
| **Explicit B-spline objects** | Knot-vector B-splines supporting evaluation, derivatives, antiderivatives, and least-squares knot fitting. |

### Special functions (`std.numeric.special`)

The core ships the gamma/digamma/beta family, `erf`/`erfc` with inverses, and
regularized incomplete gamma and beta with inverses.

| Candidate | Scope and design questions |
| --- | --- |
| **Bessel functions** | First and second kinds (`J`, `Y`) and modified kinds (`I`, `K`) for integer and real orders, with documented ULP accuracy bounds over stated ranges. |
| **Elliptic integrals** | Complete and incomplete elliptic integrals of the first and second kinds (`K`, `E`, `F`) via Carlson symmetric forms. |
| **Orthogonal polynomials** | Recurrence evaluation (and optionally Gauss quadrature nodes/weights) for Legendre, Chebyshev, Hermite, and Laguerre polynomials. |

### Higher-dimensional transforms and FFT speed (`std.numeric.fft`)

The core ships 1-D arbitrary-length mixed-radix and Bluestein `fft`/`ifft`,
`rfft`/`irfft`, and frequency grids in pure Plenty.

| Candidate | Scope and design questions |
| --- | --- |
| **2-D FFT** | Separable row/column `fft2`, `ifft2`, `rfft2`, `irfft2` over dense 2-D grids. |
| **DCT and DST** | Type I–IV discrete cosine and sine transforms (`dct`, `idct`, `dst`, `idst`) via FFT reductions. |
| **Measured FFT acceleration** | [`std.simd`](../design/stdlib/simd.md) passes or an allocation-free native kernel writing into caller-allocated buffers (the [bigint pattern](https://github.com/plentylang/completed-proposals/blob/main/bigint.md#original-recommendation)), only if real workloads measure pure-Plenty FFT as a bottleneck. |

### Linear algebra, statistics, signal processing, and spatial search

| Area | Candidates and module placement |
| --- | --- |
| [`std.linalg`](../design/stdlib/linalg.md) | Matrix exponential (`expm`, Padé with scaling and squaring), condition-number estimates (`cond`, `rcond`), and Moore–Penrose pseudoinverse (`pinv`) from SVD. |
| [`std.stat`](../design/stdlib/stat.md) | Classical hypothesis tests (one/two-sample t-tests, χ² goodness-of-fit and contingency, F-test/ANOVA, Kolmogorov–Smirnov), OLS linear-regression summaries (coefficients, standard errors, p-values, R²), and 1-D kernel density estimation (KDE). |
| **Signal processing** (`std.numeric.signal`) | 1-D convolution, FIR/IIR filtering (`lfilter`, zero-phase `filtfilt`), window functions, peak finding, and Welch power spectral density. Must sit under `std.numeric.signal` because [`std.signal`](../design/stdlib/signal.md) already names Unix process signals. |
| **Spatial search** (`std.numeric.spatial`) | Static k-d tree for nearest-neighbor and radius queries, plus pairwise Euclidean/metric distance matrices. |

### Cross-cutting: fixed-size and quantity-aware APIs

- **Fixed-dimension solvers:** Small, stack-allocated problems (3-vectors,
  quaternions, small ODEs) could avoid heap allocation using inline arrays
  (`array[f64, N]`, [value generics](https://github.com/plentylang/completed-proposals/blob/main/value-generics.md)).
  Add only when workloads show list allocation overhead dominates.
- **Quantity-aware wrappers:** Solvers currently operate on plain `f64` and
  callers strip/rewrap [`std.units`](../design/stdlib/units.md) quantities at
  the boundary ([units boundary](https://github.com/plentylang/completed-proposals/blob/main/units-of-measure.md#working-with-the-numeric-libraries)).
  Quantity-generic wrappers wait for concrete ergonomic evidence.

## Out of scope

These remain outside this proposal and require their own designs if ever
revisited:

- **N-dimensional arrays and broadcasting (`ndarray`):** Needs indexing
  overloads, strided views, and a broadcasting model.
- **Sparse matrices and iterative sparse solvers:** Needs a sparse storage
  format and linear-operator contract.
- **Scattered-data interpolation and triangulation:** Delaunay triangulation
  and radial-basis interpolation.
- **Long-tail special functions:** General hypergeometric functions and
  arbitrary-precision special evaluation.
- **Unrelated SciPy subpackages (`ndimage`, `io`, `odr`, `cluster`,
  `datasets`):** [`std.image`](../design/stdlib/image.md) covers images and
  [`std.units`](../design/stdlib/units.md) provides physical constants.

## Acceptance gates

Before implementing any candidate from this page:

1. **Use case and bounded scope:** Write down the user problem, exact
   signatures, error variants, and workspace allocation behavior.
2. **Offline reference fixtures:** Generate expected values from SciPy or
   mpmath in a checked-in fixture so tests run without Python.
3. **Accuracy and edge cases:** Document tolerance semantics and measured
   accuracy; test nonfinite inputs, overflow, domain boundaries, and
   non-convergence reports.
4. **Allocation and callback errors:** Test allocation denial across solver
   workspaces and verify that callback errors propagate unchanged.
5. **Performance evidence (where applicable):** Follow the
   [profiling guide](../development/profiling.md) before adding SIMD or native
   kernels.
