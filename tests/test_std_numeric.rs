//! Integration, accuracy, error-propagation and allocation tests for std.numeric
//! (Milestone 1: helpers, special, optimize, integrate, differentiate).
mod support;

fn native(body: &str, expected: &str) {
    native_mode(body, expected, false);
}

fn native_mode(body: &str, expected: &str, optimize: bool) {
    let body = body
        .trim_matches('\n')
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    let source = format!(
        "import std.math as math\nimport std.numeric as num\nimport std.numeric.special as sp\nimport std.numeric.optimize as opt\nimport std.numeric.integrate as integ\nimport std.numeric.differentiate as diff\nfrom std.math import MathError\nfrom std.numeric import NumericError\n\ndef close(a: f64, b: f64, rel: f64 = 1e-12, abs_tol: f64 = 1e-14) -> bool:\n    (a - b).fabs() <= math.max(abs_tol, rel * math.max(a.fabs(), b.fabs()))\n\ndef main() -> Result[(), AllocError | IoError | NumericError | MathError]:\n{body}    Ok(())\n"
    );
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("main.plenty");
    let output = directory.path().join("program");
    std::fs::write(&input, &source).unwrap();
    plenty::compile_file_to_executable_with_options(
        &input,
        &output,
        None,
        &plenty::CompileOptions {
            optimize,
            test_hooks: cfg!(feature = "runtime-checks"),
            ..Default::default()
        },
    )
    .unwrap();
    let result = support::assert_success(std::process::Command::new(output).output().unwrap());
    let actual = String::from_utf8(result.stdout).unwrap();
    let actual = actual
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(actual, expected.trim_matches('\n'), "{source}");
}

#[test]
fn array_helpers_accuracy_and_edges() {
    native(
        r#"
print(num.linspace(0.0, 1.0, 5)?)?
print(num.linspace(3.5, 9.0, 1)?)?
wide = num.linspace(-1e308, 1e308, 5)?
print(wide[0] == -1e308, wide[2] == 0.0, wide[4] == 1e308)?
logs = num.logspace(0.0, 3.0, 4)?
print(close(logs[0], 1.0), close(logs[1], 10.0), close(logs[2], 100.0), close(logs[3], 1000.0))?
logs2 = num.logspace(0.0, 3.0, 4, base=2.0)?
print(close(logs2[3], 8.0))?
empty: list[f64] = []?
print(num.fsum(&empty)?, num.norm(&empty)?, num.dot(&empty, &empty)?, num.polyval(&empty, 2.0)?)?
print(num.fsum(&[1e16, 1.0, -1e16]?)?, num.fsum(&[1.0, 1e100, 1.0, -1e100]?)?)?
print(num.fsum(&[1e308, 1e308, -1e308, -1e308]?)?)?
# Half-even rounding test: 1.0 + 2^-53 + 2^-54 rounds up to 1.0 + 2^-52; 1.0 + 2^-53 rounds to even (1.0).
eps_half = 1.1102230246251565e-16
eps_qtr = 5.551115123125783e-17
print(num.fsum(&[1.0, eps_half]?)? == 1.0, num.fsum(&[1.0, eps_half, eps_qtr]?)? > 1.0)?
cs = num.cumsum(&[1e16, 1.0, -1e16]?)?
print(cs[0] == 1e16, cs[2] == 1.0)?
print(num.diff(&[1.0, 4.0, 9.0, 16.0]?)?, num.diff(&[5.0]?)?, num.diff(&empty)?)?
print(num.dot(&[1e16, 1.0, -1e16]?, &[1.0, 1.0, 1.0]?)?)?
print(close(num.dot(&[1e200]?, &[1e-200]?)?, 1.0))?
print(num.norm(&[3.0, 4.0]?)?, close(num.norm(&[1e300]?)?, 1e300), close(num.norm(&[1e-300]?)?, 1e-300))?
print(close(num.norm(&[1e308, 1e308]?)?, (2.0).sqrt() * 1e308))?
# 2*x^2 - 3*x + 1 at x = 3 -> 10
print(num.polyval(&[2.0, -3.0, 1.0]?, 3.0)?)?
print(num.dot(&[1.0]?, &[1.0, 2.0]?).is_err(), num.fsum(&[1e308, 1e308]?).is_err(), num.fsum(&[f64.NAN]?).is_err())?
print(num.norm(&[1.5e308, 1.5e308]?).is_err(), num.logspace(0.0, 1.0, 2, base=-2.0).is_err())?
"#,
        "[0.0, 0.25, 0.5, 0.75, 1.0]\n[3.5]\nTrue True True\nTrue True True True\nTrue\n0.0 0.0 0.0 0.0\n1.0 2.0\n0.0\nTrue True\nTrue True\n[3.0, 5.0, 7.0] [] []\n1.0\nTrue\n5.0 True True\nTrue\n10.0\nTrue True True\nTrue True",
    );
}

#[test]
fn special_gamma_beta_and_digamma() {
    native(
        r#"
# Exact integer factorials and half-integers
print(sp.gamma(1.0)? == 1.0, sp.gamma(5.0)? == 24.0, sp.gamma(10.0)? == 362880.0)?
print(close(sp.gamma(0.5)?, f64.PI.sqrt(), rel=1e-14))?
print(close(sp.gamma(2.5)?, 0.75 * f64.PI.sqrt(), rel=1e-14))?
print(close(sp.gamma(-0.5)?, -2.0 * f64.PI.sqrt(), rel=1e-14))?
print(close(sp.gamma(-1.5)?, (4.0 / 3.0) * f64.PI.sqrt(), rel=1e-14))?
print(close(sp.gamma(150.0)?, 3.8089226376305697e260, rel=1e-13))?
# lgamma including near-1, near-2, and large x
print(sp.lgamma(1.0)? == 0.0, sp.lgamma(2.0)? == 0.0)?
print(close(sp.lgamma(1.0 + 1e-8)?, -0.5772156649015329e-8, rel=1e-7))?
print(close(sp.lgamma(100.0)?, 359.1342053695754, rel=1e-14))?
print(close(sp.lgamma(1e6)?, 12815504.569147611, rel=1e-14))?
# digamma exact identities
print(close(sp.digamma(1.0)?, -0.5772156649015329, rel=1e-14))?
print(close(sp.digamma(0.5)?, -1.9635100260214235, rel=1e-14))?
print(close(sp.digamma(5.0)?, 1.5061176684318005, rel=1e-14))?
print(close(sp.digamma(10.5)?, 2.3030010342976865, rel=1e-14))?
# Reflection identity: psi(1 - x) - psi(x) = pi / tan(pi * x)
print(close(sp.digamma(0.75)? - sp.digamma(0.25)?, f64.PI / (0.25 * f64.PI).tan(), rel=1e-14))?
# beta and lbeta including large parameters without cancellation
print(close(sp.beta(2.0, 3.0)?, 1.0 / 12.0, rel=1e-14))?
print(close(sp.beta(0.5, 0.5)?, f64.PI, rel=1e-14))?
print(close(sp.lbeta(1000.0, 2000.0)?, sp.lgamma(1000.0)? + sp.lgamma(2000.0)? - sp.lgamma(3000.0)?, rel=1e-11))?
print(sp.gamma(0.0).is_err(), sp.gamma(-3.0).is_err(), sp.gamma(172.0).is_err())?
print(sp.lgamma(-2.0).is_err(), sp.digamma(0.0).is_err(), sp.beta(0.0, 1.0).is_err())?
"#,
        "True True True\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue True\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue True True\nTrue True True",
    );
}

#[test]
fn special_erf_and_incomplete_gamma_beta_with_inverses() {
    native(
        r#"
# erf / erfc and inverses including deep tails
print(sp.erf(0.0)? == 0.0, sp.erfc(0.0)? == 1.0, sp.erf(f64.INF)? == 1.0, sp.erfc(-f64.INF)? == 2.0)?
print(close(sp.erf(1.0)?, 0.8427007929497149, rel=1e-14))?
print(close(sp.erfc(5.0)?, 1.5374597944280348e-12, rel=1e-14))?
print(close(sp.erfc(10.0)?, 2.088487583762545e-45, rel=1e-14))?
mut erf_ok = True
for y in [-0.999, -0.5, -0.01, 0.01, 0.5, 0.999]?:
    erf_ok = erf_ok and close(sp.erf(sp.erfinv(y)?)?, y, rel=1e-13)
mut erfc_ok = True
for q in [1e-100, 1e-20, 1e-5, 0.2, 0.5, 1.0, 1.5, 1.99]?:
    erfc_ok = erfc_ok and close(sp.erfc(sp.erfcinv(q)?)?, q, rel=1e-13)
print(erf_ok, erfc_ok)?
print(sp.erfinv(1.0)? == f64.INF, sp.erfinv(-1.0)? == -f64.INF, sp.erfcinv(0.0)? == f64.INF, sp.erfcinv(2.0)? == -f64.INF)?
print(sp.erfinv(1.1).is_err(), sp.erfcinv(-0.1).is_err())?
# gammainc / gammaincc against 50-digit reference values
print(close(sp.gammainc(0.5, 1.0)?, 0.8427007929497149, rel=1e-14))?
print(close(sp.gammainc(2.5, 3.0)?, 0.6937810815867216, rel=1e-14))?
print(close(sp.gammainc(5.0, 4.0)?, 0.37116306482012645, rel=1e-14))?
print(close(sp.gammainc(10.0, 12.0)?, 0.7576078383294876, rel=1e-14))?
print(close(sp.gammainc(50.0, 45.0)?, 0.24680203440017026, rel=1e-13))?
print(close(sp.gammaincc(5.0, 15.0)?, 0.000856641210775333, rel=1e-13))?
mut ginv_ok = True
for a in [0.5, 1.0, 2.5, 10.0, 100.0]?:
    for p in [1e-10, 0.01, 0.25, 0.5, 0.9, 0.999999]?:
        x = sp.gammaincinv(a, p)?
        ginv_ok = ginv_ok and close(sp.gammainc(a, x)?, p, rel=1e-12)
        xc = sp.gammainccinv(a, p)?
        ginv_ok = ginv_ok and close(sp.gammaincc(a, xc)?, p, rel=1e-12)
print(ginv_ok)?
# betainc / betaincinv against 50-digit reference values
print(close(sp.betainc(2.0, 5.0, 0.3)?, 0.579825, rel=1e-14))?
print(close(sp.betainc(2.0, 5.0, 0.7)?, 0.989065, rel=1e-14))?
print(close(sp.betainc(0.5, 0.5, 0.25)?, 1.0 / 3.0, rel=1e-14))?
print(close(sp.betainc(10.0, 20.0, 0.5)?, 0.9692858271300793, rel=1e-13))?
# Symmetry and large parameters
print(close(sp.betainc(500.0, 500.0, 0.5)?, 0.5, rel=1e-12))?
mut binv_ok = True
for pair in [(0.5, 0.5), (1.0, 3.0), (2.0, 5.0), (10.0, 20.0), (50.0, 50.0)]?:
    (a, b) = pair
    for p in [1e-8, 0.01, 0.25, 0.5, 0.75, 0.99]?:
        x = sp.betaincinv(a, b, p)?
        binv_ok = binv_ok and close(sp.betainc(a, b, x)?, p, rel=1e-12)
# Near 1 with b=0.5, x itself is accurate to f64 ULP (compare x directly to exact 1 - sin^2(pi*q/2)):
s_tail = (0.5 * f64.PI * 1e-7).sin()
binv_ok = binv_ok and close(sp.betaincinv(0.5, 0.5, 1.0 - 1e-7)?, 1.0 - s_tail * s_tail, rel=1e-14)
print(binv_ok)?
print(sp.gammainc(-1.0, 1.0).is_err(), sp.betainc(1.0, 1.0, 1.5).is_err(), sp.betaincinv(1.0, 1.0, -0.1).is_err())?
"#,
        "True True True True\nTrue\nTrue\nTrue\nTrue True\nTrue True True True\nTrue True\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue True True",
    );
}

#[test]
fn optimize_scalar_roots_minima_and_errors() {
    native(
        r#"
# cos(x) = x (Dottie number ~ 0.7390851332151607)
r_brent = opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(math.cos(x)? - x)), 0.0, 1.0)?
r_chand = opt.chandrupatla(&(def(x: f64) -> Result[f64, MathError]: Ok(math.cos(x)? - x)), 0.0, 1.0)?
r_newt = opt.newton(&(def(x: f64) -> Result[(f64, f64), MathError]: Ok((math.cos(x)? - x, -math.sin(x)? - 1.0))), 0.5, xtol=1e-12)?
r_sec = opt.secant(&(def(x: f64) -> Result[f64, MathError]: Ok(math.cos(x)? - x)), 0.0, 1.0, xtol=1e-12)?
dottie = 0.7390851332151607
print(close(r_brent.x[0], dottie, rel=1e-11), close(r_chand.x[0], dottie, rel=1e-11))?
print(close(r_newt.x[0], dottie, rel=1e-11), close(r_sec.x[0], dottie, rel=1e-11))?
print(r_brent.evaluations > 0 and r_brent.evaluations <= 20, r_chand.evaluations > 0 and r_chand.evaluations <= 20)?
# Multiple root (x - 1)^3 = 0 where Chandrupatla shines
r_flat = opt.chandrupatla(&(def(x: f64) -> Result[f64, MathError]: Ok((x - 1.0) * (x - 1.0) * (x - 1.0))), 0.0, 3.0)?
print(close(r_flat.x[0], 1.0, rel=1e-10))?
# Bounded minimization
m1 = opt.minimize_scalar(&(def(x: f64) -> Result[f64, MathError]: Ok((x - 2.0) * (x - 2.0) + 1.0)), 0.0, 5.0)?
print(close(m1.x[0], 2.0, rel=1e-7), close(m1.fun, 1.0, rel=1e-12))?
m2 = opt.minimize_scalar(&(def(x: f64) -> Result[f64, MathError]: Ok(-math.sin(x)?)), 0.0, f64.PI)?
print(close(m2.x[0], 0.5 * f64.PI, rel=1e-7), close(m2.fun, -1.0, rel=1e-12))?
# Callback error propagation (MathError.Domain from log of negative)
err_prop = opt.brentq(&(def(x: f64) -> Result[f64, MathError]: math.log(x)), -2.0, 2.0)
match err_prop:
    case Err(MathError.Domain):
        print("math_domain")?
    case _:
        print("wrong")?
# NonFinite callback detection
nonfin = opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(f64.NAN if x > 0.2 else -1.0)), 0.0, 1.0)
match nonfin:
    case Err(NumericError.NonFinite):
        print("nonfinite")?
    case _:
        print("wrong")?
# NoBracket and Unconverged(Report)
nobrk = opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(x * x + 1.0)), -1.0, 1.0)
match nobrk:
    case Err(NumericError.NoBracket):
        print("nobracket")?
    case _:
        print("wrong")?
unconv = opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(math.cos(x)? - x)), 0.0, 1.0, max_iterations=1)
match unconv:
    case Err(NumericError.Unconverged(rep)):
        print(len(rep.x) == 1, rep.iterations == 1, rep.evaluations >= 3)?
    case _:
        print("wrong")?
"#,
        "True True\nTrue True\nTrue True\nTrue\nTrue True\nTrue True\nmath_domain\nnonfinite\nnobracket\nTrue True True",
    );
}

#[test]
fn integrate_quad_singularities_infinite_and_samples() {
    native(
        r#"
# Smooth finite integral
q1 = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.sin(x)), 0.0, f64.PI)?
print(close(q1.value, 2.0, rel=1e-10), q1.subintervals == 1)?
# Reversed limits flip sign; equal limits give 0
q1_rev = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.sin(x)), f64.PI, 0.0)?
q_zero = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.sin(x)), 1.0, 1.0)?
print(close(q1_rev.value, -2.0, rel=1e-10), q_zero.value == 0.0, q_zero.evaluations == 0)?
# QUADPACK endpoint singularities: x^{-1/2} and ln(x)/sqrt(x)
q_sing1 = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(1.0 / math.sqrt(x)?)), 0.0, 1.0)?
q_sing2 = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(math.log(x)? / math.sqrt(x)?)), 0.0, 1.0)?
print(close(q_sing1.value, 2.0, rel=1e-7), close(q_sing2.value, -4.0, rel=1e-7))?
# Sharp Lorentzian peak
q_peak = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(1.0 / (1.0 + 100.0 * x * x))), 0.0, 1.0)?
print(close(q_peak.value, 0.1 * (10.0).atan(), rel=1e-8))?
# Infinite limits: [0, inf), (-inf, 0], (-inf, inf)
q_exp = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.exp(-x)), 0.0, f64.INF)?
q_gauss = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.exp(-x * x)), -f64.INF, f64.INF)?
q_low = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(1.0 / (1.0 + x * x))), -f64.INF, 0.0)?
q_gamma_half = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(math.exp(-x)? / math.sqrt(x)?)), 0.0, f64.INF)?
print(close(q_exp.value, 1.0, rel=1e-8), close(q_gauss.value, f64.PI.sqrt(), rel=1e-8))?
print(close(q_low.value, 0.5 * f64.PI, rel=1e-8), close(q_gamma_half.value, f64.PI.sqrt(), rel=1e-7))?
# Callback error propagation and Unconverged
cb_err = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.log(x - 2.0)), 0.0, 1.0)
match cb_err:
    case Err(MathError.Domain):
        print("quad_math_err")?
    case _:
        print("wrong")?
unconv = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(1.0 / (1.0 + 10000.0 * (x - 0.3) * (x - 0.3)))), 0.0, 1.0, max_subintervals=1)
match unconv:
    case Err(NumericError.Unconverged(rep)):
        print(len(rep.x) == 0, rep.iterations == 1)?
    case _:
        print("wrong")?
# Sample-based trapezoid and simpson (odd, even, non-uniform)
xs = [0.0, 0.5, 1.0, 1.5, 2.0]?
ys_cube = [0.0, 0.125, 1.0, 3.375, 8.0]?
print(close(integ.trapezoid(&ys_cube, &xs)?, 4.25, rel=1e-14))?
print(close(integ.trapezoid_uniform(&ys_cube, 0.5)?, 4.25, rel=1e-14))?
# Simpson is exact for cubic polynomials!
print(close(integ.simpson(&ys_cube, &xs)?, 4.0, rel=1e-14))?
print(close(integ.simpson_uniform(&ys_cube, 0.5)?, 4.0, rel=1e-14))?
# Non-uniform even point count on quadratic x^2 over [0, 3] -> integral = 9
xs_nu = [0.0, 0.4, 1.2, 3.0]?
ys_nu = [0.0, 0.16, 1.44, 9.0]?
print(close(integ.simpson(&ys_nu, &xs_nu)?, 9.0, rel=1e-13))?
"#,
        "True True\nTrue True True\nTrue True\nTrue\nTrue True\nTrue True\nquad_math_err\nTrue True\nTrue\nTrue\nTrue\nTrue\nTrue",
    );
}

#[test]
fn differentiate_orders_and_errors() {
    native(
        r#"
d1 = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: math.exp(x)), 1.0)?
d2 = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: math.exp(x)), 1.0, order=2)?
d3 = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: math.sin(x)), 0.5, order=3)?
d4 = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: Ok(x * x * x * x * x)), 2.0, order=4)?
print(close(d1.value, f64.E, rel=1e-10), close(d2.value, f64.E, rel=1e-8))?
print(close(d3.value, -math.cos(0.5)?, rel=1e-6), close(d4.value, 240.0, rel=1e-6))?
print(diff.derivative(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), 0.0, order=5).is_err())?
print(diff.derivative(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), 0.0, max_steps=17).is_err())?
cb = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: math.log(x)), -1.0)
match cb:
    case Err(MathError.Domain):
        print("diff_math_err")?
    case _:
        print("wrong")?
"#,
        "True True\nTrue True\nTrue\nTrue\ndiff_math_err",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn zero_allocation_and_allocation_denial_contracts() {
    for optimize in [false, true] {
        native_mode(
            r#"
xs = [1e16, 1.0, -1e16]?
ys = [1.0, 2.0, 1.0]?
print("__test_fail_allocations_after_0__")?
print("__test_begin_no_allocations__")?
s = num.fsum(&xs)?
d = num.dot(&xs, &ys)?
n = num.norm(&ys)?
p = num.polyval(&ys, 3.0)?
g = sp.gamma(5.0)?
er = sp.erf(1.0)?
ig = sp.gammainc(2.5, 3.0)?
ib = sp.betainc(2.0, 5.0, 0.3)?
ibi = sp.betaincinv(2.0, 5.0, ib)?
der = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: math.sin(x)), 1.0)?
# Allocating calls must fail cleanly with NumericError.Allocation(OutOfMemory)
oom_lin = num.linspace(0.0, 1.0, 4)
oom_quad = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), 0.0, 1.0)
oom_root = opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(x - 0.5)), 0.0, 1.0)
print("__test_restore_allocations__")?
print("__test_end_no_allocations__")?
print(s == 1.0, d == 2.0, close(n, (6.0).sqrt(), rel=1e-14), p == 16.0)?
print(g == 24.0, close(er, 0.8427007929497149, rel=1e-14), close(ibi, 0.3, rel=1e-12), close(der.value, math.cos(1.0)?, rel=1e-10))?
match oom_lin:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        print("lin_oom")?
    case _:
        print("wrong")?
match oom_quad:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        print("quad_oom")?
    case _:
        print("wrong")?
match oom_root:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        print("root_oom")?
    case _:
        print("wrong")?
"#,
            "True True True True\nTrue True True True\nlin_oom\nquad_oom\nroot_oom",
            optimize,
        );
    }
}
