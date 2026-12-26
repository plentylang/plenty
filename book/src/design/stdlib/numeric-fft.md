# `std.numeric.fft`

`std.numeric.fft` computes one-dimensional complex and real discrete Fourier
transforms in O(n log n) time for any positive length, together with DFT
frequency-bin grids. All transforms are written in pure Plenty using
[`std.complex.Complex`](complex.md) and require no native engine.

```plenty
import std.numeric.fft as fft
from std.complex import Complex
from std.numeric import NumericError

def main() -> Result[(), AllocError | IoError | NumericError]:
    # Real signal of length 4: DC = 10, bin 1 = -2 + 2i, Nyquist = -2.
    signal = [1.0, 2.0, 3.0, 4.0]?
    spectrum = fft.rfft(&signal)?
    print(len(spectrum), (spectrum[0].re - 10.0).fabs() < 1e-12)?
    print((spectrum[1].re + 2.0).fabs() < 1e-12 and (spectrum[1].im - 2.0).fabs() < 1e-12)?
    rebuilt = fft.irfft(&spectrum)?
    print((rebuilt[3] - 4.0).fabs() < 1e-12)?
    # Non-power-of-two complex round-trip and frequency grid.
    pts = [Complex(1.0, 0.0), Complex(0.0, 1.0), Complex(-1.0, 0.0), Complex(0.0, -1.0), Complex(2.0, 0.5)]?
    spec_c = fft.fft(&pts)?
    back = fft.ifft(&spec_c)?
    print((back[4].re - 2.0).fabs() < 1e-12 and (back[4].im - 0.5).fabs() < 1e-12)?
    print(fft.rfftfreq(4, d=1.0)?)?
    Ok(())
```
```output
3 True
True
True
True
[0.0, 0.25, 0.5]
```

## Signatures

```plenty fragment
pub def fft(x: &[Complex]) -> Result[list[Complex], NumericError]
pub def ifft(x: &[Complex]) -> Result[list[Complex], NumericError]
pub def rfft(x: &[f64]) -> Result[list[Complex], NumericError]
pub def irfft(x: &[Complex], n: Option[Positive[i64]] = Nothing) -> Result[list[f64], NumericError]
pub def fftfreq(n: Positive[i64], d: f64 = 1.0) -> Result[list[f64], NumericError]
pub def rfftfreq(n: Positive[i64], d: f64 = 1.0) -> Result[list[f64], NumericError]
```

All transform inputs are borrowed (`&[Complex]` or `&[f64]`) without copying
the caller's slice. Every function allocates its returned list and, for
non-power-of-two transforms or real-packing buffers, temporary working lists.

## Behavior and normalization

Normalization matches NumPy and SciPy: forward transforms (`fft`, `rfft`) are
unnormalized and inverse transforms (`ifft`, `irfft`) divide by the signal
length `n`, so `ifft(&fft(&x)?)?` and `irfft(&rfft(&x)?, n=Some(n))?` recover
`x`.

| Function | Formula / ordering | Output length | Allocation |
|---|---|---|---|
| `fft(x)` | `X[k] = ∑_{j=0}^{n-1} x[j] · exp(-2πi · j · k / n)` | `len(x)` | Output list; scratch lists for non-power-of-two lengths |
| `ifft(x)` | `x[j] = (1/n) · ∑_{k=0}^{n-1} X[k] · exp(+2πi · j · k / n)` | `len(x)` | Output list; scratch lists for non-power-of-two lengths |
| `rfft(x)` | Non-negative frequency bins `X[0..=(n // 2)]` of real input `x` (DC imaginary part is `0.0`; Nyquist imaginary part is `0.0` when `n` is even) | `(len(x) // 2) + 1` | Output list plus half-size (even `n`) or full-size (odd `n`) work buffer |
| `irfft(x, n)` | Real inverse DFT of Hermitian half-spectrum `x`; ignores `x[0].im` and, for even output length `m`, `x[m // 2].im` | `m = n.get()` when `Some(n)`, else `2 * (len(x) - 1)` | Output list plus half-size (even `m`) or full-size (odd `m`) work buffer |
| `fftfreq(n, d)` | `[0, 1, ..., (n - 1) // 2, -(n // 2), ..., -1]` divided by `n · d` | `n.get()` | Output list of length `n` |
| `rfftfreq(n, d)` | `[0, 1, ..., n // 2]` divided by `n · d` | `(n.get() // 2) + 1` | Output list of length `(n // 2) + 1` |

### Arbitrary lengths and scaling

- **Algorithm dispatch**: length `1` copies directly; powers of two use
  in-place iterative Cooley–Tukey radix-2; 5-smooth lengths (products of 2, 3,
  and 5) use Stockham auto-sort mixed-radix passes; all other lengths use
  Bluestein's chirp-z transform with exact modular phase reduction
  `(k² mod 2n)` so all lengths run in O(n log n) time with full `f64` phase
  precision.
- **Real transforms**: even lengths pack pairs `(x[2k], x[2k + 1])` into a
  length-`n // 2` complex transform and unpack via Hermitian symmetry; odd
  lengths run the length-`n` complex transform directly.
- **Extreme magnitudes**: inputs whose maximum component magnitude exceeds
  `1e100` or lies below `1e-100` are scaled by that maximum before
  transforming and rescaled afterward, preventing intermediate overflow on
  large values and preserving precision on subnormal values. All-zero inputs
  return zeros directly.

## Errors and limits

Errors use [`NumericError`](numeric.md#shared-types):

- `NumericError.Domain`: empty input `x` in `fft`, `ifft`, `rfft`, or `irfft`;
  `irfft` with `n=Nothing` and `len(x) < 2`, overflowing `2 * (len(x) - 1)`,
  or `n=Some(m)` when `len(x) != (m // 2) + 1`; `d <= 0.0` in `fftfreq` or
  `rfftfreq`; or a Bluestein padded length exceeding `i64.MAX`.
- `NumericError.NonFinite`: any NaN or infinite real or imaginary component in
  `x` (checked across all elements of `x`, including ignored DC and Nyquist
  imaginary parts in `irfft`), or nonfinite `d` in `fftfreq` / `rfftfreq`.
- `NumericError.Overflow`: finite inputs whose transformed output or computed
  frequency bin is not representable as a finite `f64`.
- `NumericError.Allocation(AllocError)`: output or workspace allocation
  failed.

## Acknowledgements

- Power-of-two transforms follow J. W. Cooley & J. W. Tukey, "An algorithm for the machine calculation of complex Fourier series", *Mathematics of Computation* 19(90), 297–301 (1965).
- Mixed-radix (2, 3, 5) autosort transforms follow T. G. Stockham Jr. (1966) and P. N. Swarztrauber, "Vectorizing the FFTs", in *Parallel Computations* (Academic Press, 1982).
- Arbitrary-length chirp-z transforms follow L. I. Bluestein, "A linear filtering approach to the computation of discrete Fourier transform", *IEEE Transactions on Audio and Electroacoustics* 18(4), 451–455 (1970).
- Function names, normalization (`unnormalized` forward, `1/n` inverse), `irfft` DC/Nyquist imaginary-part handling, and frequency-bin ordering follow [NumPy `numpy.fft`](https://numpy.org/doc/stable/reference/routines.fft.html) and [SciPy `scipy.fft`](https://docs.scipy.org/doc/scipy/reference/fft.html).
