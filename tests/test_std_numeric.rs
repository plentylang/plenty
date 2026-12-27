//! Integration, accuracy, ULP-bound, error-propagation, ceiling, and allocation
//! tests for std.numeric (Milestones 1–3: helpers, special, optimize,
//! integrate, differentiate, interpolate, fft, ODEs, linprog).
mod support;
use std::path::PathBuf;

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
        "import std.complex as cx\nimport std.linalg as la\nimport std.math as math\nimport std.numeric as num\nimport std.numeric.special as sp\nimport std.numeric.optimize as opt\nimport std.numeric.integrate as integ\nimport std.numeric.differentiate as diff\nimport std.numeric.interpolate as ip\nimport std.numeric.fft as fft\nfrom std.complex import Complex\nfrom std.math import MathError\nfrom std.numeric import NumericError\n\nconst EPS: f64 = 2.220446049250313e-16\n\ndef close(a: f64, b: f64, rel: f64 = 1e-12, abs_tol: f64 = 1e-14) -> bool:\n    (a - b).fabs() <= math.max(abs_tol, rel * math.max(a.fabs(), b.fabs()))\n\ndef within_ulps(a: f64, b: f64, ulps: f64) -> bool:\n    (a - b).fabs() <= ulps * EPS * math.max(1e-300, b.fabs())\n\ndef main() -> Result[(), AllocError | IoError | NumericError | MathError | la.LinalgError]:\n{body}    Ok(())\n"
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
fn array_helpers_accuracy_compression_tiers_and_exact_errors() {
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
# Two-tier fsum overflow fallback preserves tiny terms alongside huge cancellations
print(num.fsum(&[1e308, 1e308, -1e308, -1e308]?)?, num.fsum(&[1e308, 1e308, -1e308, -1e308, 1e-200]?)? == 1e-200)?
# 129-term Shewchuk compression stress test (would exceed 64 partials without Compress)
mut stress: list[f64] = [1.0]?
for k in range(1, 65):
    p = (2.0).pow(f64(53 + 2 * k))
    d = (2.0).pow(f64(2 * k))
    stress.append(p)?
    stress.append(-(p - d))?
print(within_ulps(num.fsum(&stress)?, 4.5370982256125126e38, 1.0))?
# Half-even rounding test: 1.0 + 2^-53 rounds to even (1.0); + 2^-54 rounds up.
eps_half = 1.1102230246251565e-16
eps_qtr = 5.551115123125783e-17
print(num.fsum(&[1.0, eps_half]?)? == 1.0, num.fsum(&[1.0, eps_half, eps_qtr]?)? > 1.0)?
cs = num.cumsum(&[1e16, 1.0, -1e16]?)?
cs_big = num.cumsum(&[1e308, 0.5e308, -1e308, -0.5e308, 1e-200]?)?
print(cs[0] == 1e16, cs[2] == 1.0, cs_big[4] == 1e-200)?
match num.cumsum(&[1e308, 1e308]?):
    case Err(NumericError.Overflow):
        print("cumsum_ovf")?
    case _:
        print("wrong")?
print(num.diff(&[1.0, 4.0, 9.0, 16.0]?)?, num.diff(&[5.0]?)?, num.diff(&empty)?)?
# Per-term magnitude-tiered dot product
print(num.dot(&[1e16, 1.0, -1e16]?, &[1.0, 1.0, 1.0]?)?)?
print(close(num.dot(&[1e200, 1e-200]?, &[1e-200, 1e200]?)?, 2.0, rel=1e-15))?
print(num.dot(&[1e200, -1e200, 1e-200]?, &[1.0, 1.0, 1.0]?)? == 1e-200)?
fmax = 1.7976931348623157e308
print(num.dot(&[fmax, -fmax]?, &[fmax, fmax]?)? == 0.0)?
print(num.norm(&[3.0, 4.0]?)?, close(num.norm(&[1e300]?)?, 1e300), close(num.norm(&[1e-300]?)?, 1e-300))?
print(close(num.norm(&[1e308, 1e308]?)?, (2.0).sqrt() * 1e308))?
print(num.polyval(&[2.0, -3.0, 1.0]?, 3.0)?)?
# Exact error variants for every array helper
mut errs_ok = True
match num.dot(&[1.0]?, &[1.0, 2.0]?):
    case Err(NumericError.Domain):
        pass
    case _:
        errs_ok = False
match num.fsum(&[1e308, 1e308]?):
    case Err(NumericError.Overflow):
        pass
    case _:
        errs_ok = False
match num.fsum(&[f64.NAN]?):
    case Err(NumericError.NonFinite):
        pass
    case _:
        errs_ok = False
match num.norm(&[1.5e308, 1.5e308]?):
    case Err(NumericError.Overflow):
        pass
    case _:
        errs_ok = False
match num.logspace(0.0, 1.0, 2, base=0.0):
    case Err(NumericError.Domain):
        pass
    case _:
        errs_ok = False
match num.logspace(0.0, 400.0, 3):
    case Err(NumericError.Overflow):
        pass
    case _:
        errs_ok = False
match num.linspace(f64.NAN, 1.0, 3):
    case Err(NumericError.NonFinite):
        pass
    case _:
        errs_ok = False
match num.diff(&[-1e308, 1e308]?):
    case Err(NumericError.Overflow):
        pass
    case _:
        errs_ok = False
match num.polyval(&[1e300, 1.0]?, 1e20):
    case Err(NumericError.Overflow):
        pass
    case _:
        errs_ok = False
match num.polyval(&[1.0]?, f64.INF):
    case Err(NumericError.NonFinite):
        pass
    case _:
        errs_ok = False
print(errs_ok)?
"#,
        "[0.0, 0.25, 0.5, 0.75, 1.0]\n[3.5]\nTrue True True\nTrue True True True\nTrue\n0.0 0.0 0.0 0.0\n1.0 2.0\n0.0 True\nTrue\nTrue True\nTrue True True\ncumsum_ovf\n[3.0, 5.0, 7.0] [] []\n1.0\nTrue\nTrue\nTrue\n5.0 True True\nTrue\n10.0\nTrue",
    );
}

#[test]
fn special_gamma_beta_digamma_ulp_bounds_and_errors() {
    native(
        r#"
# Exact integer factorials and half-integers
print(sp.gamma(1.0)? == 1.0, sp.gamma(5.0)? == 24.0, sp.gamma(10.0)? == 362880.0)?
print(within_ulps(sp.gamma(0.5)?, f64.PI.sqrt(), 16.0))?
print(within_ulps(sp.gamma(2.5)?, 0.75 * f64.PI.sqrt(), 16.0))?
print(within_ulps(sp.gamma(-0.5)?, -2.0 * f64.PI.sqrt(), 16.0))?
print(within_ulps(sp.gamma(-1.5)?, (4.0 / 3.0) * f64.PI.sqrt(), 16.0))?
print(within_ulps(sp.gamma(150.0)?, 3.8089226376305697e260, 64.0))?
# Negative subnormal and near-pole values below -170.624 (must not prematurely underflow to 0)
print(close(sp.gamma(-171.5)?, 1.9316265431712e-310, rel=1e-11, abs_tol=0.0))?
print(close(sp.gamma(-172.00000000000003)?, -1.6483265453672062e-298, rel=1e-10, abs_tol=0.0))?
# lgamma exact zeros, near-1/near-2 Taylor, negative reflection, and large x (<= 16 ULP)
print(sp.lgamma(1.0)? == 0.0, sp.lgamma(2.0)? == 0.0)?
print(within_ulps(sp.lgamma(1.0 + 1e-8)?, -5.7721565316885115e-9, 4.0))?
print(within_ulps(sp.lgamma(2.0 + 1e-8)?, 4.22784335753678e-9, 4.0))?
print(within_ulps(sp.lgamma(-3.5)?, -1.3090066849930417, 16.0))?
print(within_ulps(sp.lgamma(100.0)?, 359.1342053695754, 4.0))?
print(within_ulps(sp.lgamma(1e6)?, 12815504.569147611, 4.0))?
# digamma exact identities and reflection
print(within_ulps(sp.digamma(1.0)?, -0.5772156649015329, 8.0))?
print(within_ulps(sp.digamma(0.5)?, -1.9635100260214235, 8.0))?
print(within_ulps(sp.digamma(5.0)?, 1.5061176684318005, 8.0))?
print(within_ulps(sp.digamma(10.5)?, 2.3030010342976865, 8.0))?
print(close(sp.digamma(-0.5)?, 0.03648997397857652, rel=1e-12, abs_tol=1e-14))?
print(within_ulps(sp.digamma(0.75)? - sp.digamma(0.25)?, f64.PI / (0.25 * f64.PI).tan(), 8.0))?
# beta and lbeta against independent 50-digit values including huge parameters
print(within_ulps(sp.beta(2.0, 3.0)?, 1.0 / 12.0, 8.0))?
print(within_ulps(sp.beta(0.5, 0.5)?, f64.PI, 16.0))?
print(within_ulps(sp.lbeta(1000.0, 2000.0)?, -1911.8746142144482, 8.0))?
print(within_ulps(sp.lbeta(1e308, 1e308)?, -1.3862943611198907e308, 8.0))?
# Exact error variants
mut errs = True
match sp.gamma(0.0):
    case Err(NumericError.Domain):
        pass
    case _:
        errs = False
match sp.gamma(-3.0):
    case Err(NumericError.Domain):
        pass
    case _:
        errs = False
match sp.gamma(172.0):
    case Err(NumericError.Overflow):
        pass
    case _:
        errs = False
match sp.gamma(f64.NAN):
    case Err(NumericError.NonFinite):
        pass
    case _:
        errs = False
match sp.lgamma(-2.0):
    case Err(NumericError.Domain):
        pass
    case _:
        errs = False
match sp.digamma(0.0):
    case Err(NumericError.Domain):
        pass
    case _:
        errs = False
match sp.beta(0.0, 1.0):
    case Err(NumericError.Domain):
        pass
    case _:
        errs = False
print(errs)?
"#,
        "True True True\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue True\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue",
    );
}

#[test]
fn special_erf_and_incomplete_gamma_beta_with_inverses() {
    native(
        r#"
# erf / erfc ULP bounds (<= 4 ULP across standard range) and endpoints
print(sp.erf(0.0)? == 0.0, sp.erfc(0.0)? == 1.0, sp.erf(f64.INF)? == 1.0, sp.erfc(-f64.INF)? == 2.0)?
print(sp.erf(-f64.INF)? == -1.0, sp.erfc(f64.INF)? == 0.0, sp.erfc(30.0)? == 0.0, sp.erf(-30.0)? == -1.0)?
print(within_ulps(sp.erf(1.0)?, 0.8427007929497149, 4.0))?
print(within_ulps(sp.erfc(5.0)?, 1.5374597944280348e-12, 4.0))?
print(within_ulps(sp.erfc(10.0)?, 2.088487583762545e-45, 4.0))?
mut erf_ok = True
for y in [-0.999, -0.5, -0.01, 0.01, 0.5, 0.999]?:
    erf_ok = erf_ok and close(sp.erf(sp.erfinv(y)?)?, y, rel=1e-13)
mut erfc_ok = True
for q in [1e-100, 1e-20, 1e-5, 0.2, 0.5, 1.0 - 1e-7, 1.0, 1.5, 1.99]?:
    erfc_ok = erfc_ok and close(sp.erfc(sp.erfcinv(q)?)?, q, rel=1e-13)
# Near q = 1.0: verify erf(erfcinv(q)) == 1 - q to 1e-13 (no cancellation)
q_near1 = 1.0 - 1e-7
erfc_ok = erfc_ok and close(sp.erf(sp.erfcinv(q_near1)?)?, 1.0 - q_near1, rel=1e-13, abs_tol=0.0)
print(erf_ok, erfc_ok)?
print(sp.erfinv(1.0)? == f64.INF, sp.erfinv(-1.0)? == -f64.INF, sp.erfcinv(0.0)? == f64.INF, sp.erfcinv(2.0)? == -f64.INF)?
# gammainc / gammaincc including tiny x, large a Temme asymptotic, and huge a
print(sp.gammainc(2.0, 0.0)? == 0.0, sp.gammainc(2.0, f64.INF)? == 1.0, sp.gammaincc(2.0, 0.0)? == 1.0, sp.gammaincc(2.0, f64.INF)? == 0.0)?
print(close(sp.gammainc(0.5, 1.0)?, 0.8427007929497149, rel=1e-14))?
print(close(sp.gammainc(2.5, 3.0)?, 0.6937810815867216, rel=1e-14))?
print(close(sp.gammainc(5.0, 4.0)?, 0.37116306482012645, rel=1e-14))?
print(close(sp.gammainc(10.0, 12.0)?, 0.7576078383294876, rel=1e-14))?
print(close(sp.gammainc(50.0, 45.0)?, 0.24680203440017026, rel=1e-13))?
print(close(sp.gammaincc(5.0, 15.0)?, 0.000856641210775333, rel=1e-13))?
# Tiny x with a >= 10 (no log1pmx cancellation) and Temme asymptotic at a = 1e8, 1e10
print(close(sp.gammainc(10.0, 1e-15)?, 2.7557319223985865e-157, rel=1e-12, abs_tol=0.0))?
print(close(sp.gammainc(1e8, 1e8)?, 0.5000132980760141, rel=1e-13))?
print(close(sp.gammainc(1e10, 1e10)?, 0.5000013298076014, rel=1e-13))?
print(sp.gammainc(1e306, 1.0)? == 0.0)?
# gammaincinv / gammainccinv including small a < 1 with p > 0.5 and underflow to 0.0
mut ginv_ok = sp.gammaincinv(0.01, 1e-10)? == 0.0
for a in [0.1, 0.2, 0.5, 1.0, 2.5, 10.0, 100.0]?:
    for p in [1e-10, 0.01, 0.25, 0.5, 0.55, 0.6, 0.9, 0.999999]?:
        x = sp.gammaincinv(a, p)?
        ginv_ok = ginv_ok and close(sp.gammainc(a, x)?, p, rel=1e-12)
        xc = sp.gammainccinv(a, p)?
        ginv_ok = ginv_ok and close(sp.gammaincc(a, xc)?, p, rel=1e-12)
ginv_ok = ginv_ok and close(sp.gammainc(0.01, sp.gammaincinv(0.01, 0.9)?)?, 0.9, rel=1e-12)
print(ginv_ok)?
# betainc / betaincinv including tiny x, huge a/b Temme asymptotic, and tiny-a extreme tail
print(sp.betainc(2.0, 3.0, 0.0)? == 0.0, sp.betainc(2.0, 3.0, 1.0)? == 1.0, sp.betaincinv(2.0, 3.0, 0.0)? == 0.0, sp.betaincinv(2.0, 3.0, 1.0)? == 1.0)?
print(close(sp.betainc(2.0, 5.0, 0.3)?, 0.579825, rel=1e-14))?
print(close(sp.betainc(2.0, 5.0, 0.7)?, 0.989065, rel=1e-14))?
print(close(sp.betainc(0.5, 0.5, 0.25)?, 1.0 / 3.0, rel=1e-14))?
print(close(sp.betainc(10.0, 20.0, 0.5)?, 0.9692858271300793, rel=1e-13))?
print(close(sp.betainc(10.0, 10.0, 1.5e-16)?, 5.326980978515618e-154, rel=1e-12, abs_tol=0.0))?
print(sp.betainc(1e200, 1e200, 0.5)? == 0.5, sp.betainc(500.0, 500.0, 0.5)? == 0.5)?
print(close(sp.betainc(1e6, 1e6, 0.501)?, 0.997661150595378, rel=1e-10))?
print(sp.betaincinv(0.01, 100.0, 1e-200)? == 0.0)?
mut binv_ok = True
for pair in [(0.5, 0.5), (1.0, 3.0), (2.0, 5.0), (10.0, 20.0), (50.0, 50.0)]?:
    (a, b) = pair
    for p in [1e-8, 0.01, 0.25, 0.5, 0.75, 0.99]?:
        x = sp.betaincinv(a, b, p)?
        binv_ok = binv_ok and close(sp.betainc(a, b, x)?, p, rel=1e-12)
s_tail = (0.5 * f64.PI * 1e-7).sin()
binv_ok = binv_ok and close(sp.betaincinv(0.5, 0.5, 1.0 - 1e-7)?, 1.0 - s_tail * s_tail, rel=1e-14)
print(binv_ok)?
# Exact error variants
mut errs = True
match sp.erf(f64.NAN):
    case Err(NumericError.NonFinite):
        pass
    case _:
        errs = False
match sp.erfinv(1.1):
    case Err(NumericError.Domain):
        pass
    case _:
        errs = False
match sp.erfcinv(-0.1):
    case Err(NumericError.Domain):
        pass
    case _:
        errs = False
match sp.gammainc(-1.0, 1.0):
    case Err(NumericError.Domain):
        pass
    case _:
        errs = False
match sp.betainc(1.0, 1.0, 1.5):
    case Err(NumericError.Domain):
        pass
    case _:
        errs = False
match sp.betaincinv(1.0, 1.0, f64.NAN):
    case Err(NumericError.NonFinite):
        pass
    case _:
        errs = False
print(errs)?
"#,
        "True True True True\nTrue True True True\nTrue\nTrue\nTrue\nTrue True\nTrue True True True\nTrue True True True\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue True True True\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue True\nTrue\nTrue\nTrue\nTrue",
    );
}

#[test]
fn optimize_scalar_roots_minima_and_all_error_paths() {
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
# Final-iteration convergence in brentq + endpoint zeros + wide finite brackets [-1e308, 1e308]
r_final = opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(x - 0.5)), 0.0, 1.0, max_iterations=1)?
r_ep = opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), 0.0, 1.0)?
r_wide_b = opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), -1e308, 1e308)?
r_wide_c = opt.chandrupatla(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), -1e308, 1e308)?
print(r_final.x[0] == 0.5, r_ep.x[0] == 0.0 and r_ep.iterations == 0, r_wide_b.x[0] == 0.0, r_wide_c.x[0] == 0.0)?
# Multiple root (x - 1)^3 = 0 where Chandrupatla shines
r_flat = opt.chandrupatla(&(def(x: f64) -> Result[f64, MathError]: Ok((x - 1.0) * (x - 1.0) * (x - 1.0))), 0.0, 3.0)?
print(close(r_flat.x[0], 1.0, rel=1e-10))?
# Secant on huge opposite values (must NOT falsely converge to 0.1!)
r_sec_huge = opt.secant(&(def(x: f64) -> Result[f64, MathError]: Ok(0.0 if x == 0.05 else (-1e308 if x < 0.05 else 1e308))), 0.0, 0.1)?
print(close(r_sec_huge.x[0], 0.05, rel=1e-12))?
# Bounded minimization including wide bracket
m1 = opt.minimize_scalar(&(def(x: f64) -> Result[f64, MathError]: Ok((x - 2.0) * (x - 2.0) + 1.0)), 0.0, 5.0)?
m2 = opt.minimize_scalar(&(def(x: f64) -> Result[f64, MathError]: Ok(-math.sin(x)?)), 0.0, f64.PI)?
m_wide = opt.minimize_scalar(&(def(x: f64) -> Result[f64, MathError]: Ok((x * 1e-154) * (x * 1e-154))), -1e308, 1e308, max_iterations=1000)?
print(close(m1.x[0], 2.0, rel=1e-7), close(m1.fun, 1.0, rel=1e-12), close(m2.x[0], 0.5 * f64.PI, rel=1e-7), math.isfinite(m_wide.x[0]))?
# Callback error propagation across ALL 5 solvers
mut cb_ok = True
match opt.brentq(&(def(x: f64) -> Result[f64, MathError]: math.log(x)), -2.0, 2.0):
    case Err(MathError.Domain):
        pass
    case _:
        cb_ok = False
match opt.chandrupatla(&(def(x: f64) -> Result[f64, MathError]: math.log(x)), -2.0, 2.0):
    case Err(MathError.Domain):
        pass
    case _:
        cb_ok = False
match opt.newton(&(def(x: f64) -> Result[(f64, f64), MathError]: Ok((math.log(x)?, 1.0 / x))), -1.0):
    case Err(MathError.Domain):
        pass
    case _:
        cb_ok = False
match opt.secant(&(def(x: f64) -> Result[f64, MathError]: math.log(x)), -2.0, -1.0):
    case Err(MathError.Domain):
        pass
    case _:
        cb_ok = False
match opt.minimize_scalar(&(def(x: f64) -> Result[f64, MathError]: math.log(x)), -2.0, -1.0):
    case Err(MathError.Domain):
        pass
    case _:
        cb_ok = False
print(cb_ok)?
# Synchronized Report(x, fun) on newton Unconverged, plus zero derivative, Domain, NoBracket, NonFinite, Overflow
mut err_ok = True
match opt.newton(&(def(x: f64) -> Result[(f64, f64), MathError]: Ok((x * x - 2.0, 2.0 * x))), 1.0, max_iterations=1):
    case Err(NumericError.Unconverged(rep)):
        err_ok = err_ok and rep.x[0] == 1.5 and rep.fun == 0.25 and rep.iterations == 1
    case _:
        err_ok = False
match opt.newton(&(def(x: f64) -> Result[(f64, f64), MathError]: Ok((x * x + 1.0, 0.0))), 0.0):
    case Err(NumericError.Unconverged(rep)):
        err_ok = err_ok and rep.x[0] == 0.0 and rep.fun == 1.0
    case _:
        err_ok = False
match opt.newton(&(def(x: f64) -> Result[(f64, f64), MathError]: Ok((1e308, 1e-10))), 0.0):
    case Err(NumericError.Overflow):
        pass
    case _:
        err_ok = False
match opt.secant(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), 1.0, 1.0):
    case Err(NumericError.Domain):
        pass
    case _:
        err_ok = False
match opt.secant(&(def(x: f64) -> Result[f64, MathError]: Ok(1.0)), 0.0, 1.0):
    case Err(NumericError.Unconverged(_)):
        pass
    case _:
        err_ok = False
match opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), 2.0, 1.0):
    case Err(NumericError.Domain):
        pass
    case _:
        err_ok = False
match opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(x * x + 1.0)), -1.0, 1.0):
    case Err(NumericError.NoBracket):
        pass
    case _:
        err_ok = False
match opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(f64.NAN if x > 0.2 else -1.0)), 0.0, 1.0):
    case Err(NumericError.NonFinite):
        pass
    case _:
        err_ok = False
match opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(math.cos(x)? - x)), 0.0, 1.0, max_iterations=1):
    case Err(NumericError.Unconverged(rep)):
        err_ok = err_ok and len(rep.x) == 1 and rep.iterations == 1 and rep.evaluations >= 3
    case _:
        err_ok = False
match opt.minimize_scalar(&(def(x: f64) -> Result[f64, MathError]: Ok((x - 2.0) * (x - 2.0))), 0.0, 5.0, max_iterations=1):
    case Err(NumericError.Unconverged(rep)):
        err_ok = err_ok and len(rep.x) == 1 and rep.iterations == 1
    case _:
        err_ok = False
match opt.minimize_scalar(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), 3.0, 1.0):
    case Err(NumericError.Domain):
        pass
    case _:
        err_ok = False
print(err_ok)?
"#,
        "True True\nTrue True\nTrue True\nTrue True True True\nTrue\nTrue\nTrue True True True\nTrue\nTrue",
    );
}

#[test]
fn integrate_quad_singularities_infinite_samples_and_errors() {
    native(
        r#"
# Smooth finite integral
q1 = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.sin(x)), 0.0, f64.PI)?
print(close(q1.value, 2.0, rel=1e-10), q1.subintervals == 1)?
# Integral is @copy
q1_copy = q1
print(q1.value == q1_copy.value)?
# Reversed limits flip sign; equal limits give 0
q1_rev = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.sin(x)), f64.PI, 0.0)?
q_zero = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.sin(x)), 1.0, 1.0)?
print(close(q1_rev.value, -2.0, rel=1e-10), q_zero.value == 0.0, q_zero.evaluations == 0)?
# QUADPACK endpoint singularities: x^{-1/2} and ln(x)/sqrt(x)
q_sing1 = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(1.0 / math.sqrt(x)?)), 0.0, 1.0)?
q_sing2 = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(math.log(x)? / math.sqrt(x)?)), 0.0, 1.0)?
print(close(q_sing1.value, 2.0, rel=1e-10), close(q_sing2.value, -4.0, rel=1e-10))?
# Sharp Lorentzian peak
q_peak = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(1.0 / (1.0 + 100.0 * x * x))), 0.0, 1.0)?
print(close(q_peak.value, 0.1 * (10.0).atan(), rel=1e-8))?
# Infinite limits including reversed infinite limits
q_exp = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.exp(-x)), 0.0, f64.INF)?
q_exp_rev = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.exp(-x)), f64.INF, 0.0)?
q_gauss = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.exp(-x * x)), -f64.INF, f64.INF)?
q_gauss_rev = integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.exp(-x * x)), f64.INF, -f64.INF)?
q_low = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(1.0 / (1.0 + x * x))), -f64.INF, 0.0)?
q_gamma_half = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(math.exp(-x)? / math.sqrt(x)?)), 0.0, f64.INF)?
print(close(q_exp.value, 1.0, rel=1e-8), close(q_exp_rev.value, -1.0, rel=1e-8), close(q_gauss.value, f64.PI.sqrt(), rel=1e-8), close(q_gauss_rev.value, -f64.PI.sqrt(), rel=1e-8))?
print(close(q_low.value, 0.5 * f64.PI, rel=1e-8), close(q_gamma_half.value, f64.PI.sqrt(), rel=1e-8))?
# Iteration-1 roundoff must NOT falsely return Ok with error > atol
q_osc = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(1e10 * math.cos(f64.TAU * x)? + 1.0)), 0.0, 1.0, atol=1e-10, rtol=1e-10, max_subintervals=1)
match q_osc:
    case Err(NumericError.Unconverged(_)):
        print("osc_no_false_ok")?
    case _:
        print("wrong")?
# Error paths for quad (callback error, NonFinite, Domain, Unconverged with max_subintervals > 1)
mut q_errs = True
match integ.quad(&(def(x: f64) -> Result[f64, MathError]: math.log(x - 2.0)), 0.0, 1.0):
    case Err(MathError.Domain):
        pass
    case _:
        q_errs = False
match integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(f64.NAN)), 0.0, 1.0):
    case Err(NumericError.NonFinite):
        pass
    case _:
        q_errs = False
match integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), f64.INF, f64.INF):
    case Err(NumericError.Domain):
        pass
    case _:
        q_errs = False
match integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), 0.0, 1.0, atol=f64.INF):
    case Err(NumericError.NonFinite):
        pass
    case _:
        q_errs = False
match integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(1.0 / (1.0 + 1000000.0 * (x - 0.314159) * (x - 0.314159)))), 0.0, 1.0, atol=1e-12, rtol=1e-12, max_subintervals=3):
    case Err(NumericError.Unconverged(rep)):
        q_errs = q_errs and len(rep.x) == 0 and rep.iterations == 3
    case _:
        q_errs = False
print(q_errs)?
# Sample-based trapezoid and simpson (odd, even, non-uniform, decreasing, tiny/huge spacing, edges)
xs = [0.0, 0.5, 1.0, 1.5, 2.0]?
ys_cube = [0.0, 0.125, 1.0, 3.375, 8.0]?
print(close(integ.trapezoid(&ys_cube, &xs)?, 4.25, rel=1e-14), close(integ.trapezoid_uniform(&ys_cube, 0.5)?, 4.25, rel=1e-14))?
print(close(integ.simpson(&ys_cube, &xs)?, 4.0, rel=1e-14), close(integ.simpson_uniform(&ys_cube, 0.5)?, 4.0, rel=1e-14))?
xs_nu = [0.0, 0.4, 1.2, 3.0]?
ys_nu = [0.0, 0.16, 1.44, 9.0]?
xs_dec = [3.0, 1.2, 0.4, 0.0]?
ys_dec = [9.0, 1.44, 0.16, 0.0]?
print(close(integ.simpson(&ys_nu, &xs_nu)?, 9.0, rel=1e-13), close(integ.simpson(&ys_dec, &xs_dec)?, -9.0, rel=1e-13))?
# Tiny/huge spacing in simpson and large y in trapezoid
print(close(integ.simpson(&[1.0, 1.0, 1.0]?, &[0.0, 1e-200, 2e-200]?)?, 2e-200, rel=1e-14, abs_tol=0.0))?
print(close(integ.simpson(&[1e-200, 1e-200, 1e-200]?, &[0.0, 1e200, 2e200]?)?, 2.0, rel=1e-14))?
print(close(integ.trapezoid(&[1e308, 1e308]?, &[0.0, 1.0]?)?, 1e308, rel=1e-14))?
# Duplicate x in simpson(n == 2) -> Domain; mismatched lengths -> Domain
mut s_errs = True
match integ.simpson(&[2.0, 3.0]?, &[1.0, 1.0]?):
    case Err(NumericError.Domain):
        pass
    case _:
        s_errs = False
match integ.simpson(&[1.0, 2.0, 3.0]?, &[0.0, 2.0, 1.0]?):
    case Err(NumericError.Domain):
        pass
    case _:
        s_errs = False
match integ.trapezoid(&[1.0]?, &[0.0, 1.0]?):
    case Err(NumericError.Domain):
        pass
    case _:
        s_errs = False
print(s_errs)?
"#,
        "True True\nTrue\nTrue True True\nTrue True\nTrue\nTrue True True True\nTrue True\nosc_no_false_ok\nTrue\nTrue True\nTrue True\nTrue True\nTrue\nTrue\nTrue\nTrue",
    );
}

#[test]
fn differentiate_orders_edges_and_errors() {
    native(
        r#"
d1 = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: math.exp(x)), 1.0)?
d2 = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: math.exp(x)), 1.0, order=2)?
d3 = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: math.sin(x)), 0.5, order=3)?
d4 = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: Ok(x * x * x * x * x)), 2.0, order=4)?
print(close(d1.value, f64.E, rel=1e-10), close(d2.value, f64.E, rel=1e-8))?
print(close(d3.value, -math.cos(0.5)?, rel=1e-6), close(d4.value, 240.0, rel=1e-6))?
# Large constant function f(x) = 1e308 must not overflow 2*fx0 / 6*fx0
d_const2 = diff.derivative(&(def(_x: f64) -> Result[f64, MathError]: Ok(1e308)), 1.0, order=2)?
d_const4 = diff.derivative(&(def(_x: f64) -> Result[f64, MathError]: Ok(1e308)), 1.0, order=4)?
print(d_const2.value == 0.0, d_const4.value == 0.0)?
# max_steps = 1 returns error = f64.INF (never fabricated 0.0)
d_one = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: Ok(x * x)), 3.0, step=0.01, max_steps=1)?
print(close(d_one.value, 6.0, rel=1e-12), d_one.error == f64.INF)?
# Exact error variants
mut derr = True
match diff.derivative(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), 1e10, step=1e-8):
    case Err(NumericError.Domain):
        pass
    case _:
        derr = False
match diff.derivative(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), 1.0, step=-0.1):
    case Err(NumericError.Domain):
        pass
    case _:
        derr = False
match diff.derivative(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), 1.7e308, order=4):
    case Err(NumericError.Overflow):
        pass
    case _:
        derr = False
match diff.derivative(&(def(x: f64) -> Result[f64, MathError]: Ok(f64.NAN)), 1.0):
    case Err(NumericError.NonFinite):
        pass
    case _:
        derr = False
match diff.derivative(&(def(x: f64) -> Result[f64, MathError]: math.log(x)), -1.0):
    case Err(MathError.Domain):
        pass
    case _:
        derr = False
print(derr)?
"#,
        "True True\nTrue True\nTrue True\nTrue True\nTrue",
    );
}

#[test]
fn differentiate_ceilings_reject_literals_and_trap_dynamic() {
    let err_order = support::check_file_error(
        "import std.numeric.differentiate as diff\nfrom std.numeric import NumericError\ndef main() -> Result[(), NumericError]:\n    drop(diff.derivative(&(def(x: f64) -> Result[f64, NumericError]: Ok(x)), 0.0, order=5))\n    Ok(())\n",
    );
    assert!(
        err_order.contains("4") && err_order.contains("order"),
        "{err_order}"
    );
    let err_steps = support::check_file_error(
        "import std.numeric.differentiate as diff\nfrom std.numeric import NumericError\ndef main() -> Result[(), NumericError]:\n    drop(diff.derivative(&(def(x: f64) -> Result[f64, NumericError]: Ok(x)), 0.0, max_steps=17))\n    Ok(())\n",
    );
    assert!(
        err_steps.contains("16") && err_steps.contains("max_steps"),
        "{err_steps}"
    );
    for (label, call, expected_msg) in [
        (
            "order",
            "n = Positive.try_from(5).unwrap()\n    drop(diff.derivative(&(def(x: f64) -> Result[f64, NumericError]: Ok(x)), 0.0, order=n))",
            "std.numeric.differentiate.derivative: order is above 4",
        ),
        (
            "max_steps",
            "n = Positive.try_from(17).unwrap()\n    drop(diff.derivative(&(def(x: f64) -> Result[f64, NumericError]: Ok(x)), 0.0, max_steps=n))",
            "std.numeric.differentiate.derivative: max_steps is above 16",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join(format!("{label}.plenty"));
        let output = dir.path().join(label);
        std::fs::write(
            &input,
            format!(
                "import std.numeric.differentiate as diff\nfrom std.numeric import NumericError\ndef main() -> ():\n    {call}\n"
            ),
        )
        .unwrap();
        plenty::compile_file_to_executable(&input, &output, None).unwrap();
        let out = std::process::Command::new(output).output().unwrap();
        assert!(!out.status.success(), "{label} should trap");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(expected_msg), "{stderr}");
    }
}

#[cfg(feature = "runtime-checks")]
#[test]
fn zero_allocation_and_allocation_denial_contracts() {
    for optimize in [false, true] {
        native_mode(
            r#"
xs = [1e16, 1.0, -1e16]?
ys = [1.0, 2.0, 1.0]?
grid_x = [0.0, 0.5, 1.0]?
grid_2x = [0.0, 1.0]?
grid_2y = [1.0, 3.0]?
print("__test_fail_allocations_after_0__")?
print("__test_begin_no_allocations__")?
s = num.fsum(&xs)?
d = num.dot(&xs, &ys)?
n = num.norm(&ys)?
p = num.polyval(&ys, 3.0)?
# All 15 special functions must allocate nothing
g = sp.gamma(5.0)?
lg = sp.lgamma(5.0)?
dg = sp.digamma(5.0)?
bt = sp.beta(2.0, 3.0)?
lbt = sp.lbeta(2.0, 3.0)?
er = sp.erf(1.0)?
erc = sp.erfc(1.0)?
eri = sp.erfinv(0.5)?
erci = sp.erfcinv(0.5)?
ig = sp.gammainc(2.5, 3.0)?
igc = sp.gammaincc(2.5, 3.0)?
igi = sp.gammaincinv(2.5, ig)?
igci = sp.gammainccinv(2.5, igc)?
ib = sp.betainc(2.0, 5.0, 0.3)?
ibi = sp.betaincinv(2.0, 5.0, ib)?
# Sample integrators (trapezoid_uniform, simpson including n==2, simpson_uniform) and derivative allocate nothing
tu = integ.trapezoid_uniform(&ys, 0.5)?
su = integ.simpson_uniform(&ys, 0.5)?
sn = integ.simpson(&ys, &grid_x)?
sn2 = integ.simpson(&grid_2y, &grid_2x)?
der = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: math.sin(x)), 1.0)?
# Allocating functions and ALL solvers must fail cleanly with NumericError.Allocation(OutOfMemory)
oom_lin = num.linspace(0.0, 1.0, 4)
oom_log = num.logspace(0.0, 1.0, 4)
oom_cs = num.cumsum(&ys)
oom_df = num.diff(&ys)
oom_tr = integ.trapezoid(&ys, &grid_x)
oom_quad = integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), 0.0, 1.0)
oom_brent = opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(x - 0.5)), 0.0, 1.0)
oom_chand = opt.chandrupatla(&(def(x: f64) -> Result[f64, MathError]: Ok(x - 0.5)), 0.0, 1.0)
oom_newt = opt.newton(&(def(x: f64) -> Result[(f64, f64), MathError]: Ok((x - 0.5, 1.0))), 0.0)
oom_sec = opt.secant(&(def(x: f64) -> Result[f64, MathError]: Ok(x - 0.5)), 0.0, 1.0)
oom_min = opt.minimize_scalar(&(def(x: f64) -> Result[f64, MathError]: Ok((x - 0.5) * (x - 0.5))), 0.0, 1.0)
print("__test_restore_allocations__")?
print("__test_end_no_allocations__")?
print(s == 1.0, d == 2.0, close(n, (6.0).sqrt(), rel=1e-14), p == 16.0)?
print(g == 24.0, close(lg, (24.0).log()), close(dg, 1.5061176684318005), close(bt, 1.0 / 12.0), close(lbt, (1.0 / 12.0).log()))?
print(close(er, 0.8427007929497149), close(erc, 1.0 - er), close(sp.erf(eri)?, 0.5), close(sp.erfc(erci)?, 0.5))?
print(close(igi, 3.0), close(igci, 3.0), close(ibi, 0.3), close(tu, 1.5), close(su, 5.0 / 3.0), close(sn, 5.0 / 3.0), sn2 == 2.0, close(der.value, math.cos(1.0)?, rel=1e-10))?
mut oom_ok = True
match oom_lin:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        pass
    case _:
        oom_ok = False
match oom_log:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        pass
    case _:
        oom_ok = False
match oom_cs:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        pass
    case _:
        oom_ok = False
match oom_df:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        pass
    case _:
        oom_ok = False
match oom_tr:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        pass
    case _:
        oom_ok = False
match oom_quad:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        pass
    case _:
        oom_ok = False
match oom_brent:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        pass
    case _:
        oom_ok = False
match oom_chand:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        pass
    case _:
        oom_ok = False
match oom_newt:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        pass
    case _:
        oom_ok = False
match oom_sec:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        pass
    case _:
        oom_ok = False
match oom_min:
    case Err(NumericError.Allocation(AllocError.OutOfMemory)):
        pass
    case _:
        oom_ok = False
print(oom_ok)?
"#,
            "True True True True\nTrue True True True True\nTrue True True True\nTrue True True True True True True True\nTrue",
            optimize,
        );
    }
}

#[test]
fn round2_numeric_edge_regressions() {
    native(
        r#"
# 1. dot: t_m2 tier must not be dropped when c_0 > 0; mixed-tier cancellation must stay exact
a1 = [1e-140, 9.9e-141]?
b1 = [1e-140, 9.9e-141]?
b1_neg = [1e-140, -9.9e-141]?
a2 = [1e-139, -1e-139, 9e-141]?
b2 = [1e-139, 1e-139 - 1e-155, -9e-141]?
print(close(num.dot(&a1, &b1)?, 1.9801e-280, rel=1e-15, abs_tol=0.0), close(num.dot(&a1, &b1_neg)?, 1.99e-282, rel=1e-14, abs_tol=0.0), close(num.dot(&a2, &b2)?, -8.099999999999814e-281, rel=1e-14, abs_tol=0.0))?
# 2. brentq: post-loop bracket swap must not collapse xc onto xa and falsely report Ok
mut brent_unconv = False
match opt.brentq(&(def(x: f64) -> Result[f64, MathError]: Ok(math.pow(x, 10.0)? - 1e-10)), 0.0, 1.0, xtol=1e-8, max_iterations=2):
    case Err(NumericError.Unconverged(_)):
        brent_unconv = True
    case _:
        pass
print(brent_unconv)?
# 3. special: extreme betaincinv (no lo*hi underflow), subnormal gammaincinv/betaincinv, subnormal a=5e-324 gammainc/betainc
bi1 = sp.betaincinv(1.5, 1e305, 0.1)?
bi2 = sp.betaincinv(2.0, 1e307, 0.1)?
gi_sub = sp.gammaincinv(0.5, 1e-158)?
bi_sub = sp.betaincinv(0.05, 2.0, 1e-16)?
print(close(bi1, 2.9218718707759165e-306, rel=1e-9, abs_tol=0.0), close(bi2, 5.318116083896119e-308, rel=1e-9, abs_tol=0.0))?
print(close(gi_sub, 7.8539817e-317, rel=1e-5, abs_tol=0.0), close(bi_sub, 3.77e-321, rel=0.05, abs_tol=0.0))?
print(sp.gammainc(5e-324, 0.6)? == 1.0, sp.gammaincc(5e-324, 0.6)? == 0.0, sp.betainc(5e-324, 20.0, 0.04)? == 1.0)?
# lgamma near upper finite edge (~2.5563e305)
lg_edge = sp.lgamma(2.5563e305)?
print(math.isfinite(lg_edge) and lg_edge > 1.79e308)?
# 4. simpson: extreme step ratios without r*r = INF or 0*INF = NaN
sy4 = [1.0, 1.0, 1.0, 1.0]?
sx4 = [0.0, 1e-160, 2e-160, 1.0]?
sy3 = [1.0, 1.0, 1.0]?
sx3 = [0.0, 1e-160, 1e160]?
sy3b = [0.0, 0.0, 1.0]?
sx3b = [0.0, 1e-200, 1e150]?
print(close(integ.simpson(&sy4, &sx4)?, 1.0), close(integ.simpson(&sy3, &sx3)?, 1e160), close(integ.simpson(&sy3b, &sx3b)?, 1e150 / 3.0))?
# 5. quad: huge cancelling integrand returns Overflow cleanly (no NaN / trap)
mut quad_ovf = False
match integ.quad(&(def(x: f64) -> Result[f64, MathError]: Ok(1e308 if x < 5.0 else -1e308)), 0.0, 10.0):
    case Err(NumericError.Overflow):
        quad_ovf = True
    case _:
        pass
print(quad_ovf)?
# 6. derivative: step = 1e308 for order=1 without 2*h overflow, plus explicit Overflow checks
d1 = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: Ok(1e-100 * x)), 0.0, order=1, step=1e308)?
d2 = diff.derivative(&(def(x: f64) -> Result[f64, MathError]: Ok(x)), 0.0, order=1, step=1e308)?
print(close(d1.value, 1e-100, rel=1e-12, abs_tol=0.0), close(d2.value, 1.0, rel=1e-12, abs_tol=0.0))?
# 7. Explicit Overflow paths: secant, gammaincinv, trapezoid_uniform, simpson_uniform
mut ovf_all = True
match opt.secant(&(def(x: f64) -> Result[f64, MathError]: Ok(1.0 + 1e-12 * (x / 1e300))), 0.0, 1e300):
    case Err(NumericError.Overflow):
        pass
    case _:
        ovf_all = False
match sp.gammaincinv(1e308, 0.9999999999999999):
    case Err(NumericError.Overflow):
        pass
    case Ok(v):
        if not math.isfinite(v):
            ovf_all = False
    case _:
        ovf_all = False
huge_y = [1e308, 1e308, 1e308]?
match integ.trapezoid_uniform(&huge_y, 10.0):
    case Err(NumericError.Overflow):
        pass
    case _:
        ovf_all = False
match integ.simpson_uniform(&huge_y, 10.0):
    case Err(NumericError.Overflow):
        pass
    case _:
        ovf_all = False
print(ovf_all)?
"#,
        "True True True\nTrue\nTrue True\nTrue True\nTrue True True\nTrue\nTrue True True\nTrue\nTrue True\nTrue",
    );
}

#[test]
fn round3_numeric_edge_regressions() {
    native(
        r#"
# 1. dot: rem_p2 cancelling rem_p1 must clear rem_p1 and preserve exact t_0 residual
p753 = (2.0).pow(753.0)
m465 = -(2.0).pow(465.0)
p1023 = (2.0).pow(1023.0)
mut da = list[f64].with_capacity(262146)?
mut db = list[f64].with_capacity(262146)?
da.append(p753)?
db.append(p753)?
for _ in range(262144):
    da.append(m465)?
    db.append(p1023)?
da.append(1.0)?
db.append(1.0)?
print(num.dot(&da, &db)? == 1.0)?
# 2. fsum: sticky sign-bit tie-breaker when low mixes underflowing and non-underflowing terms
p1012 = (2.0).pow(1012.0)
p959 = (2.0).pow(959.0)
p960 = (2.0).pow(960.0)
sticky_xs = [1e308, 1e308, -1e308, -1e308, p1012, p959, 1e-200]?
print(num.fsum(&sticky_xs)? == p1012 + p960)?
# 3. gammaincinv / gammainccinv / betaincinv: converged roots not discarded; tail creeping eliminated
b_conv = sp.betaincinv(1000.0, 1e6, 0.0001)?
g_conv1 = sp.gammaincinv(1e6, 1e-100)?
g_conv2 = sp.gammainccinv(1e6, 1e-300)?
print(close(sp.betainc(1000.0, 1e6, b_conv)?, 0.0001, rel=1e-11, abs_tol=0.0))?
print(close(sp.gammainc(1e6, g_conv1)?, 1e-100, rel=1e-10, abs_tol=0.0), close(sp.gammaincc(1e6, g_conv2)?, 1e-300, rel=1e-9, abs_tol=0.0))?
g_tail1 = sp.gammainccinv(1.0001, 1e-100)?
b_tail = sp.betaincinv(100.0, 1.0001, 1e-16)?
g_tail2 = sp.gammainccinv(100.0, 1e-300)?
g_tail3 = sp.gammainccinv(1e-10, 1e-300)?
print(close(sp.gammaincc(1.0001, g_tail1)?, 1e-100, rel=1e-10, abs_tol=0.0), close(sp.betainc(100.0, 1.0001, b_tail)?, 1e-16, rel=1e-10, abs_tol=0.0))?
print(close(sp.gammaincc(100.0, g_tail2)?, 1e-300, rel=1e-9, abs_tol=0.0), close(sp.gammaincc(1e-10, g_tail3)?, 1e-300, rel=1e-9, abs_tol=0.0))?
# 4. betainc / betaincinv for huge finite a = b = 1.5e308 (no spurious lbeta Overflow)
print(sp.betainc(1.5e308, 1.5e308, 0.1)? == 0.0, sp.betaincinv(1.5e308, 1.5e308, 0.5)? == 0.5, close(sp.betaincinv(1.5e308, 1.5e308, 0.25)?, 0.5, rel=1e-14))?
# 5. sample integrators: zero integrand / zero dx / pre-scaling overflow
z2 = [0.0, 0.0]?
x_wide = [-1e308, 1e308]?
h3 = [1e308, 1e308, 1e308]?
s3 = [5e307, 5e307, 5e307]?
print(integ.trapezoid(&z2, &x_wide)? == 0.0, integ.trapezoid_uniform(&h3, 0.0)? == 0.0, integ.simpson_uniform(&h3, 0.0)? == 0.0, close(integ.simpson_uniform(&s3, 1.0)?, 1e308))?
"#,
        "True\nTrue\nTrue\nTrue True\nTrue True\nTrue True\nTrue True True\nTrue True True True",
    );
}

#[test]
fn round4_numeric_edge_regressions() {
    native(
        r#"
# 1. fsum / dot: sticky bit must not overpower smaller non-underflowing scaled terms
p1012 = (2.0).pow(1012.0)
p959 = (2.0).pow(959.0)
p960 = (2.0).pow(960.0)
xs_sticky = [1e308, 1e308, -1e308, -1e308, p1012, p959, 1e-160, -1e-200]?
p500 = (2.0).pow(500.0)
p523 = (2.0).pow(523.0)
p470 = (2.0).pow(470.0)
p1023 = (2.0).pow(1023.0)
p971 = (2.0).pow(971.0)
da_s = [p500, p500, 1e-80, -1e-100]?
db_s = [p523, p470, 1e-80, 1e-100]?
print(num.fsum(&xs_sticky)? == p1012 + p960, num.dot(&da_s, &db_s)? == p1023 + p971)?
# 2. betaincinv deep power-law tails (no multi-decade creeping) & skewed root side (no 1-x loss)
bi_22 = sp.betaincinv(2.0, 2.0, 1e-300)?
bi_210 = sp.betaincinv(2.0, 10.0, 1e-300)?
bi_52 = sp.betaincinv(5.0, 2.0, 1e-300)?
bi_62 = sp.betaincinv(6.0, 2.0, 1e-250)?
bi_skew = sp.betaincinv(0.5, 5e15, 0.6)?
print(close(bi_22, 5.773502691896258e-151, rel=1e-12, abs_tol=0.0), close(bi_210, 1.348399724926484e-151, rel=1e-12, abs_tol=0.0))?
print(close(bi_52, 6.988271187715738e-61, rel=1e-12, abs_tol=0.0), close(sp.betainc(6.0, 2.0, bi_62)?, 1e-250, rel=1e-10, abs_tol=0.0))?
print(close(bi_skew, 7.083263008e-17, rel=1e-9, abs_tol=0.0))?
# 3. betainc near x = 1 when a > b (no x - m cancellation)
print(sp.betainc(1e30, 1e16, 0.99999999999999)? == 1.0, close(sp.betainc(1e24, 1e16, 0.99999999)?, 0.06649, rel=1e-3))?
# 4. simpson_uniform subnormal dx + large y; simpson zero integrand on wide finite grids
su_sub = [1e307, 1e307, 1e307]?
su_5 = [1e308, 1e308, 1e308, 1e308, 1e308]?
z2 = [0.0, 0.0]?
xw2 = [-1e308, 1e308]?
z4 = [0.0, 0.0, 0.0, 0.0]?
xw4 = [-1.5e308, -1.2e308, -1e308, 1e308]?
t_small = [1e-100, 1e-100]?
print(close(integ.simpson_uniform(&su_sub, 5e-324)?, 9.881312916824931e-17, rel=1e-12, abs_tol=0.0), close(integ.simpson_uniform(&su_5, 0.2)?, 8e307))?
print(integ.simpson(&z2, &xw2)? == 0.0, integ.simpson(&z4, &xw4)? == 0.0, close(integ.trapezoid(&t_small, &xw2)?, 2e208))?
"#,
        "True True\nTrue True\nTrue True\nTrue\nTrue True\nTrue True\nTrue True True",
    );
}

#[test]
fn round5_numeric_edge_regressions() {
    native(
        r#"
# 1. betainc bgrat branch for b >= 1e6 and b >= 1e5*a: 15-digit accuracy and strict monotonicity across x = 1e-12
print(close(sp.betainc(10000.0, 1e16, 1.001e-12)?, 0.5411374629322259, rel=1e-11))?
m_lo = sp.betainc(1000.0, 1e15, 9.99999e-13)?
m_hi = sp.betainc(1000.0, 1e15, 1.000001e-12)?
print(m_hi > m_lo, close(m_hi, 0.5042178587978625, rel=1e-11), close(sp.betainc(2.0, 1e12, 3e-12)?, 0.8008517265294404, rel=1e-12))?
bi_m = sp.betaincinv(1000.0, 1e15, 0.6)?
print(close(sp.betainc(1000.0, 1e15, bi_m)?, 0.6, rel=1e-11))?
# 2. betaincinv for a >= 10, b >= 1e150 in deep lower tails (no 112-decade stall)
bi_h1 = sp.betaincinv(10.0, 1e200, 1e-300)?
bi_h2 = sp.betaincinv(10.0, 1e200, 1e-200)?
print(close(bi_h1, 4.528728688117e-230, rel=1e-9, abs_tol=0.0), close(sp.betainc(10.0, 1e200, bi_h2)?, 1e-200, rel=1e-9, abs_tol=0.0))?
# 3. simpson even-n end-panel >308-decade step ratio without hm1 / hm2 overflow
sx_e = [0.0, 1e-150, 2e-150, 1e160]?
sy_e = [0.0, 1e-300, 2e-300, 1e10]?
print(close(integ.simpson(&sy_e, &sx_e)?, 5e169, rel=1e-12))?
"#,
        "True\nTrue True True\nTrue\nTrue True\nTrue",
    );
}

#[test]
fn round6_numeric_edge_regressions() {
    native(
        r#"
# 1. simpson & simpson_panel: scaled_ratio_prod avoids dy/h underflow AND overflow on extreme grids
sx_lin4 = [0.0, 1e100, 2e100, 1e200]?
sy_lin4 = [0.0, 1e-230, 2e-230, 1e-130]?
sy_stp4 = [0.0, 0.0, 1e-250, 1e-250]?
sx_ovf4 = [0.0, 1e-300, 2e-300, 1e-200]?
sy_ovf4 = [0.0, 0.0, 1e20, 1e20]?
sx_lin3 = [0.0, 1e100, 1e200]?
sy_lin3 = [0.0, 1e-230, 1e-130]?
sy_stp3 = [1e-250, 0.0, 0.0]?
sx_ovf3 = [0.0, 1e-300, 1e-200]?
sy_ovf3 = [1e20, 0.0, 0.0]?
print(close(integ.simpson(&sy_lin4, &sx_lin4)?, 5e69, rel=1e-12), close(integ.simpson(&sy_stp4, &sx_lin4)?, 1.6666666666666666e49, rel=1e-12), close(integ.simpson(&sy_ovf4, &sx_ovf4)?, 1.6666666666666668e-81, rel=1e-12))?
print(close(integ.simpson(&sy_lin3, &sx_lin3)?, 5e69, rel=1e-12), close(integ.simpson(&sy_stp3, &sx_lin3)?, -1.6666666666666666e49, rel=1e-12), close(integ.simpson(&sy_ovf3, &sx_ovf3)?, -1.6666666666666668e-81, rel=1e-12))?
# 2. betainc bgrat: 15-digit accuracy at (999000, 1e11), monotonicity at (0.5, 1e6, thresh), upper-tail symmetry
thresh_999 = (999000.0 + 1.0) / (999000.0 + 1e11 + 2.0)
b999_at = sp.betainc(999000.0, 1e11, thresh_999)?
b999_hi = sp.betainc(999000.0, 1e11, thresh_999 * (1.0 + 1e-14))?
print(close(b999_at, 0.5005321809277867, rel=1e-12), b999_hi >= b999_at and (b999_hi - b999_at) < 1e-10)?
thresh_half = 1.5 / (1e6 + 2.5)
bh_at = sp.betainc(0.5, 1e6, thresh_half)?
bh_hi = sp.betainc(0.5, 1e6, thresh_half * (1.0 + 1e-15))?
print(bh_hi >= bh_at)?
# Symmetric round-trip betainc(1e6, 10, betaincinv(1e6, 10, 3.44595085571e-199))
# Condition number d(ln I)/dx = 1e6 at x = 0.9995 means 1 ULP in x shifts I_x by ~1.1e-10.
p_sym = 3.445950855708877e-199
x_sym = sp.betaincinv(1e6, 10.0, p_sym)?
print(close(x_sym, 1.0 - 5e-4, rel=1e-14) and close(sp.betainc(1e6, 10.0, x_sym)?, p_sym, rel=1e-9, abs_tol=0.0))?
# 3. betainc small b < 1e-4 above thresh (no 1 - betainc_cf cancellation or drop to 0)
print(close(sp.betainc(2.0, 1e-8, 0.8)?, 8.094379123581516e-9, rel=1e-12, abs_tol=0.0), close(sp.betainc(2.0, 1e-12, 0.8)?, 8.094379124340928e-13, rel=1e-12, abs_tol=0.0))?
b20_75 = sp.betainc(2.0, 1e-20, 0.75)?
b20_80 = sp.betainc(2.0, 1e-20, 0.8)?
print(b20_80 > b20_75, close(b20_80, 8.094379124341003e-21, rel=1e-12, abs_tol=0.0), sp.betaincinv(2.0, 1e-20, 1e-18)? > 0.999)?
"#,
        "True True True\nTrue True True\nTrue True\nTrue\nTrue\nTrue True\nTrue True True",
    );
}

#[test]
fn round7_numeric_edge_regressions() {
    native(
        r#"
# 1. bgrat_q: overflowing t_mid near f64.MAX returns exact 1.0 / 0.0 (never NaN)
print(sp.betainc(1e295, 1.7976931348623157e308, 0.4)? == 1.0, sp.betainc(1.7976931348623157e308, 1e295, 0.6)? == 0.0)?
# 2. gammaincc & bgrat_q for a < 1 near u ~ 1: no 1 - gammainc_series cancellation spike
b_m1 = sp.betainc(1e6, 1e-20, 0.999999)?
b_m2 = sp.betainc(1e6, 1e-20, 0.999999000001)?
b_m3 = sp.betainc(1e6, 1e-20, 0.999999000002)?
print(b_m1 < b_m2 and b_m2 < b_m3, close(b_m2, 2.193843022567359e-21, rel=1e-11, abs_tol=0.0))?
print(close(sp.betainc(1e6, 1e-12, 0.999999000001)?, 2.193843022569614e-13, rel=1e-11, abs_tol=0.0))?
print(close(sp.betainc(1e6, 1e-50, (1e6 + 1.0) / (1e6 + 2.0))?, 2.19384670129327e-51, rel=1e-9, abs_tol=0.0))?
# 3. scaled_ratio_prod subnormal den fallback & simpson wide-span paren check
# Note: 1e-320 is a subnormal f64 (~9.9998886718e-321), so exact IEEE integral is -1.6666852215687634e299.
sx_sub3 = [0.0, 1e-320, 1e-10]?
sy_sub3 = [1.0, 0.0, 0.0]?
sx_w4 = [-0.8e308, -0.4e308, 0.0, 0.4e308]?
sy_w4 = [0.0, 0.0, 0.0, 1e-100]?
print(close(integ.simpson(&sy_sub3, &sx_sub3)?, -1.6666852215687634e299, rel=1e-12), close(integ.simpson(&sy_w4, &sx_w4)?, 1.6666666666666667e207, rel=1e-12))?
# 4. Round 8: scaled_ratio_prod ((scale * num) * dy) / den for |dy| < 1 + subnormal den; tiny a/b guards
sx_r8a = [0.0, 1e-320, 1e-5]?
sy_r8a = [1e-5, 0.0, 0.0]?
sx_r8b = [0.0, 5e-324, 1e-5]?
sy_r8b = [1e-15, 0.0, 0.0]?
sx_r8c = [0.0, 1e-320, 2e-320, 1e-5]?
sy_r8c = [0.0, 1e-5, 0.0, 0.0]?
print(close(integ.simpson(&sy_r8a, &sx_r8a)?, -1.6666852215687637e304, rel=1e-12), close(integ.simpson(&sy_r8b, &sx_r8b)?, -3.373370888455178e297, rel=1e-12), close(integ.simpson(&sy_r8c, &sx_r8c)?, -1.666685221568764e304, rel=1e-12))?
print(sp.betainc(5e-324, 1e-5, 0.75)? == 1.0, close(sp.betainc(1e-310, 1e-310, 0.25)?, 0.5, rel=1e-12))?
"#,
        "True True\nTrue True\nTrue\nTrue\nTrue True\nTrue True True\nTrue True",
    );
}

fn native_linalg(body: &str, expected: &str) {
    if std::env::var_os("PLENTY_LINALG_TESTS").is_none() {
        return;
    }
    let engine = PathBuf::from(std::env::var_os("PLENTY_LINALG_ENGINE").expect("engine path"))
        .canonicalize()
        .unwrap();
    let body = body
        .trim_matches('\n')
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    let source = format!(
        "import std.complex as cx\nimport std.linalg as la\nimport std.math as math\nimport std.numeric as num\nimport std.numeric.special as sp\nimport std.numeric.optimize as opt\nimport std.numeric.integrate as integ\nimport std.numeric.differentiate as diff\nimport std.numeric.interpolate as ip\nimport std.numeric.fft as fft\nfrom std.complex import Complex\nfrom std.math import MathError\nfrom std.numeric import NumericError\n\nconst EPS: f64 = 2.220446049250313e-16\n\ndef close(a: f64, b: f64, rel: f64 = 1e-12, abs_tol: f64 = 1e-14) -> bool:\n    (a - b).fabs() <= math.max(abs_tol, rel * math.max(a.fabs(), b.fabs()))\n\ndef main() -> Result[(), AllocError | IoError | NumericError | MathError | la.LinalgError]:\n{body}    Ok(())\n"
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
            linalg_engine: Some(engine.clone()),
            test_hooks: cfg!(feature = "runtime-checks"),
            ..Default::default()
        },
    )
    .unwrap();
    let result = support::assert_success(
        std::process::Command::new(output)
            .env("LD_LIBRARY_PATH", engine.parent().unwrap())
            .output()
            .unwrap(),
    );
    let actual = String::from_utf8(result.stdout).unwrap();
    let actual = actual
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(actual, expected.trim_matches('\n'), "{source}");
}

#[test]
fn milestone2_interpolate_linear_cubic_and_pchip() {
    native(
        r#"
# 1. Linear1D: values, knots, derivative, signed integral, extrapolation policy
lx = [0.0, 1.0, 3.0, 4.0]?
ly = [0.0, 2.0, 6.0, 4.0]?
lin = ip.linear(&lx, &ly)?
print(close(lin.at(0.5)?, 1.0), close(lin.at(2.0)?, 4.0), close(lin.at(4.0)?, 4.0))?
print(close(lin.derivative(0.5)?, 2.0), close(lin.derivative(3.5)?, -2.0))?
print(close(lin.integrate(0.0, 4.0)?, 14.0), close(lin.integrate(4.0, 0.0)?, -14.0), lin.integrate(2.0, 2.0)? == 0.0)?
print(lin.at(-0.5).is_err(), lin.at(4.5).is_err())?
lin_ex = ip.linear(&lx, &ly, extrapolate=True)?
print(close(lin_ex.at(-1.0)?, -2.0), close(lin_ex.at(5.0)?, 2.0))?

# 2. CubicSpline NotAKnot: exact cubic reproduction on non-uniform grid
cx = [0.0, 0.5, 1.8, 3.1, 4.0]?
mut cy: list[f64] = []?
for xp in &cx:
    x = *xp
    cy.append(x * x * x - 2.0 * x * x + 3.0 * x - 1.0)?
sp_nak = ip.cubic_spline(&cx, &cy, boundary=ip.Boundary.NotAKnot)?
grid = [0.25, 1.2, 2.5, 3.7]?
vals = sp_nak.at_all(&grid)?
mut nak_ok = True
for i in range(len(grid)):
    x = grid[i]
    exact = x * x * x - 2.0 * x * x + 3.0 * x - 1.0
    d1_exact = 3.0 * x * x - 4.0 * x + 3.0
    d2_exact = 6.0 * x - 4.0
    if not close(vals[i], exact, rel=1e-11):
        nak_ok = False
    if not close(sp_nak.derivative(x, order=1)?, d1_exact, rel=1e-11):
        nak_ok = False
    if not close(sp_nak.derivative(x, order=2)?, d2_exact, rel=1e-10):
        nak_ok = False
    if not close(sp_nak.derivative(x, order=3)?, 6.0, rel=1e-10):
        nak_ok = False
# Exact integral of x^3 - 2x^2 + 3x - 1 on [0, 4] = 64 - 128/3 + 24 - 4 = 124/3
print(nak_ok, close(sp_nak.integrate(0.0, 4.0)?, 124.0 / 3.0, rel=1e-11))?

# CubicSpline n=2 (linear) and n=3 (exact quadratic)
sp2 = ip.cubic_spline(&[1.0, 3.0]?, &[2.0, 8.0]?)?
sp3 = ip.cubic_spline(&[0.0, 1.0, 3.0]?, &[1.0, 0.0, 10.0]?)?
print(close(sp2.at(2.0)?, 5.0), close(sp3.at(2.0)?, 3.0, rel=1e-12))?

# CubicSpline Natural: zero second derivative at both ends
sp_nat = ip.cubic_spline(&cx, &cy, boundary=ip.Boundary.Natural)?
print(sp_nat.derivative(0.0, order=2)?.fabs() < 1e-11, sp_nat.derivative(4.0, order=2)?.fabs() < 1e-11)?

# CubicSpline Clamped: exact boundary slopes on sin(x)
sx = num.linspace(0.0, f64.PI, 9)?
mut sy: list[f64] = []?
for xp in &sx:
    sy.append(math.sin(*xp)?)?
sp_cl = ip.cubic_spline(&sx, &sy, boundary=ip.Boundary.Clamped(1.0, -1.0))?
print(close(sp_cl.derivative(0.0, order=1)?, 1.0, rel=1e-12), close(sp_cl.derivative(f64.PI, order=1)?, -1.0, rel=1e-12))?
print(close(sp_cl.at(1.0)?, math.sin(1.0)?, rel=1e-4), close(sp_cl.integrate(0.0, f64.PI)?, 2.0, rel=1e-4))?

# 3. PCHIP: monotonicity preservation without overshoot on step data
px = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0]?
py = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]?
pc = ip.pchip(&px, &py)?
mut mono_ok = True
mut prev_v = -1.0
for k in range(51):
    t = f64(k) * 0.1
    v = pc.at(t)?
    if v < -1e-15 or v > 1.0 + 1e-15 or v < prev_v - 1e-14:
        mono_ok = False
    prev_v = v
print(mono_ok, close(pc.at(2.5)?, 0.5, rel=1e-12), close(pc.integrate(0.0, 5.0)?, 2.5, rel=1e-12))?

# Error checks: duplicate/non-increasing knots, short lists, NaN
print(ip.linear(&[1.0]?, &[2.0]?).is_err(), ip.cubic_spline(&[0.0, 1.0, 1.0]?, &[0.0, 1.0, 2.0]?).is_err(), ip.pchip(&[0.0, f64.NAN]?, &[0.0, 1.0]?).is_err())?
# Audit regressions: extreme-scale cubic_spline (tiny & huge h), PCHIP tiny slopes, exact_step at x = -1.0
sc_tiny = ip.cubic_spline(&[0.0, 1e-170, 2e-170, 3e-170]?, &[0.0, 1e-170, 2e-170, 3e-170]?, boundary=ip.Boundary.NotAKnot)?
pc_tiny = ip.pchip(&[0.0, 1e10, 2e10]?, &[0.0, 1e-295, 2e-295]?)?
print(close(sc_tiny.derivative(1.5e-170, order=1)?, 1.0, rel=1e-12), close(pc_tiny.derivative(1e10, order=1)?, 1e-305, rel=1e-12, abs_tol=0.0))?
lin_f = def(v: &list[f64]) -> Result[f64, NumericError]:
    Ok(v[0])
mut h_neg1 = la.zeros(1, 1)?
drop(diff.hessian(&lin_f, &[-1.0]?, &mut h_neg1, step=1e-8)?)
print(h_neg1.get(0, 0)?.fabs() < 1e-12)?
"#,
        "True True True\nTrue True\nTrue True True\nTrue True\nTrue True\nTrue True\nTrue True\nTrue True\nTrue True\nTrue True\nTrue True True\nTrue True True\nTrue True\nTrue",
    );
}

#[test]
fn milestone2_multivariate_differentiation() {
    native(
        r#"
# f(x, y, z) = x^2 * y + sin(y * z) + exp(z)
f = def(v: &list[f64]) -> Result[f64, MathError]:
    Ok(v[0] * v[0] * v[1] + math.sin(v[1] * v[2])? + math.exp(v[2])?)
x = [2.0, 1.5, 0.5]?
mut g = [0.0, 0.0, 0.0]?
ev_g = diff.gradient(&f, &x, &mut g)?
g0 = 2.0 * 2.0 * 1.5
g1 = 4.0 + 0.5 * math.cos(0.75)?
g2 = 1.5 * math.cos(0.75)? + math.exp(0.5)?
print(ev_g == 6, close(g[0], g0, rel=1e-8), close(g[1], g1, rel=1e-8), close(g[2], g2, rel=1e-8))?

mut h = la.zeros(3, 3)?
ev_h = diff.hessian(&f, &x, &mut h)?
h00 = 2.0 * 1.5
h01 = 2.0 * 2.0
h11 = -0.25 * math.sin(0.75)?
h12 = math.cos(0.75)? - 0.75 * math.sin(0.75)?
h22 = -2.25 * math.sin(0.75)? + math.exp(0.5)?
print(ev_h == 19, close(h.get(0, 0)?, h00, rel=1e-5), close(h.get(0, 1)?, h01, rel=1e-5), h.get(0, 1)? == h.get(1, 0)?)?
print(close(h.get(1, 1)?, h11, rel=1e-5), close(h.get(1, 2)?, h12, rel=1e-5), close(h.get(2, 2)?, h22, rel=1e-5))?

# Jacobian of vector function R^2 -> R^3
vec_f = def(v: &list[f64], out: &mut list[f64]) -> Result[(), MathError]:
    out[0] = v[0] * v[1]
    out[1] = math.exp(v[0])? + v[1] * v[1]
    out[2] = math.sin(v[0] + v[1])?
    Ok(())
mut jac = la.zeros(3, 2)?
ev_j = diff.jacobian(&vec_f, &[0.5, 1.0]?, &mut jac)?
print(ev_j == 4, close(jac.get(0, 0)?, 1.0, rel=1e-8), close(jac.get(0, 1)?, 0.5, rel=1e-8))?
print(close(jac.get(1, 0)?, math.exp(0.5)?, rel=1e-8), close(jac.get(1, 1)?, 2.0, rel=1e-8), close(jac.get(2, 0)?, math.cos(1.5)?, rel=1e-8))?

# Callback error propagation and shape checks
bad_f = def(v: &list[f64]) -> Result[f64, MathError]:
    math.log(v[0])
mut g_bad = [0.0]?
match diff.gradient(&bad_f, &[-1.0]?, &mut g_bad):
    case Err(MathError.Domain):
        print("prop_ok")?
    case _:
        print("prop_bad")?
mut wrong_g = [0.0, 0.0]?
print(diff.gradient(&f, &x, &mut wrong_g).is_err())?
"#,
        "True True True True\nTrue True True True\nTrue True True\nTrue True True\nTrue True True\nprop_ok\nTrue",
    );
}

#[test]
fn milestone2_multivariate_minimization_standard_benchmarks() {
    native(
        r#"
# 1. Rosenbrock 2D: More-Garbow-Hillstrom standard problem, minimum at (1, 1), f=0
rosen_f = def(x: &list[f64]) -> Result[f64, NumericError]:
    t1 = 1.0 - x[0]
    t2 = x[1] - x[0] * x[0]
    Ok(t1 * t1 + 100.0 * t2 * t2)

rosen_fg = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:
    t1 = 1.0 - x[0]
    t2 = x[1] - x[0] * x[0]
    g[0] = -2.0 * t1 - 400.0 * x[0] * t2
    g[1] = 200.0 * t2
    Ok(t1 * t1 + 100.0 * t2 * t2)

nm_r = opt.minimize_nelder_mead(&rosen_f, &[-1.2, 1.0]?, xtol=1e-8, ftol=1e-8, max_iterations=2000, max_evaluations=4000)?
print(close(nm_r.x[0], 1.0, rel=1e-5), close(nm_r.x[1], 1.0, rel=1e-5), nm_r.fun < 1e-10)?

bfgs_r = opt.minimize_bfgs(&rosen_fg, &[-1.2, 1.0]?, gtol=1e-7)?
print(close(bfgs_r.x[0], 1.0, rel=1e-6), close(bfgs_r.x[1], 1.0, rel=1e-6), bfgs_r.fun < 1e-12)?

# L-BFGS-B unbounded on Rosenbrock and box-constrained with active upper bound x[0] <= 0.5 -> (0.5, 0.25)
lbfgs_u = opt.minimize_lbfgsb(&rosen_fg, &[-1.2, 1.0]?, &[-f64.INF, -f64.INF]?, &[f64.INF, f64.INF]?, gtol=1e-7, ftol=0.0)?
print(close(lbfgs_u.x[0], 1.0, rel=1e-5), close(lbfgs_u.x[1], 1.0, rel=1e-5), lbfgs_u.fun < 1e-10)?

lbfgs_b = opt.minimize_lbfgsb(&rosen_fg, &[-1.2, 1.0]?, &[-2.0, -2.0]?, &[0.5, 2.0]?, gtol=1e-7, ftol=0.0)?
print(close(lbfgs_b.x[0], 0.5, rel=1e-6), close(lbfgs_b.x[1], 0.25, rel=1e-6), close(lbfgs_b.fun, 0.25, rel=1e-6))?

# 2. Beale 2D: minimum at (3, 0.5), f=0
beale_fg = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:
    r1 = 1.5 - x[0] * (1.0 - x[1])
    r2 = 2.25 - x[0] * (1.0 - x[1] * x[1])
    r3 = 2.625 - x[0] * (1.0 - x[1] * x[1] * x[1])
    g[0] = 2.0 * (r1 * (x[1] - 1.0) + r2 * (x[1] * x[1] - 1.0) + r3 * (x[1] * x[1] * x[1] - 1.0))
    g[1] = 2.0 * (r1 * x[0] + r2 * (2.0 * x[0] * x[1]) + r3 * (3.0 * x[0] * x[1] * x[1]))
    Ok(r1 * r1 + r2 * r2 + r3 * r3)

bfgs_b = opt.minimize_bfgs(&beale_fg, &[1.0, 1.0]?, gtol=1e-8)?
print(close(bfgs_b.x[0], 3.0, rel=1e-5), close(bfgs_b.x[1], 0.5, rel=1e-5), bfgs_b.fun < 1e-10)?

# 3. Powell singular 4D: minimum at (0, 0, 0, 0), f=0
powell_fg = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:
    r1 = x[0] + 10.0 * x[1]
    r2 = (5.0).sqrt() * (x[2] - x[3])
    r3 = (x[1] - 2.0 * x[2]) * (x[1] - 2.0 * x[2])
    r4 = (10.0).sqrt() * (x[0] - x[3]) * (x[0] - x[3])
    g[0] = 2.0 * r1 + 4.0 * (10.0).sqrt() * r4 * (x[0] - x[3])
    g[1] = 20.0 * r1 + 4.0 * r3 * (x[1] - 2.0 * x[2])
    g[2] = 2.0 * (5.0).sqrt() * r2 - 8.0 * r3 * (x[1] - 2.0 * x[2])
    g[3] = -2.0 * (5.0).sqrt() * r2 - 4.0 * (10.0).sqrt() * r4 * (x[0] - x[3])
    Ok(r1 * r1 + r2 * r2 + r3 * r3 + r4 * r4)

bfgs_p = opt.minimize_bfgs(&powell_fg, &[3.0, -1.0, 0.0, 1.0]?, gtol=1e-6)?
print(bfgs_p.fun < 1e-8, bfgs_p.x[0].fabs() < 1e-2, bfgs_p.x[2].fabs() < 1e-2)?

# 4. Box-constrained quadratic with active lower, upper, free, and pinned bounds
quad_fg = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:
    d0 = x[0] - 5.0
    d1 = x[1] + 5.0
    d2 = x[2] - 1.5
    d3 = x[3] - 4.0
    g[0] = 2.0 * d0
    g[1] = 2.0 * d1
    g[2] = 2.0 * d2
    g[3] = 2.0 * d3
    Ok(d0 * d0 + d1 * d1 + d2 * d2 + d3 * d3)

lb_q = opt.minimize_lbfgsb(&quad_fg, &[0.0, 0.0, 0.0, 2.0]?, &[0.0, -2.0, 0.0, 2.0]?, &[3.0, 2.0, 5.0, 2.0]?, gtol=1e-10, ftol=0.0)?
print(close(lb_q.x[0], 3.0, rel=1e-9), close(lb_q.x[1], -2.0, rel=1e-9), close(lb_q.x[2], 1.5, rel=1e-9), close(lb_q.x[3], 2.0, rel=1e-9))?

# 5. Callback error propagation and Unconverged(Report)
fail_f = def(x: &list[f64]) -> Result[f64, MathError]:
    math.log(-1.0)
match opt.minimize_nelder_mead(&fail_f, &[1.0, 2.0]?):
    case Err(MathError.Domain):
        print("nm_prop")?
    case _:
        print("nm_wrong")?
match opt.minimize_bfgs(&rosen_fg, &[-1.2, 1.0]?, gtol=1e-12, max_iterations=1):
    case Err(NumericError.Unconverged(rep)):
        print(len(rep.x) == 2, rep.iterations == 1)?
    case _:
        print("bfgs_wrong")?

# Audit regressions: L-BFGS-B large-|x| proj_grad_inf (no x - g cancellation) & Wolfe long-step doubling
big_x_fg = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:
    d = x[0] - 1000000000100.0
    g[0] = 5e-7 * d
    Ok(2.5e-7 * d * d)
lb_big = opt.minimize_lbfgsb(&big_x_fg, &[1000000000000.0]?, &[-f64.INF]?, &[f64.INF]?, gtol=1e-6, ftol=0.0)?
print((lb_big.x[0] - 1000000000100.0).fabs() < 5.0)?
huber_fg = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:
    d = x[0] - 1e7
    s = (1.0 + d * d).sqrt()
    g[0] = d / s
    Ok(s)
bfgs_h = opt.minimize_bfgs(&huber_fg, &[0.0]?, gtol=1e-6)?
print(close(bfgs_h.x[0], 1e7, rel=1e-5))?
"#,
        "True True True\nTrue True True\nTrue True True\nTrue True True\nTrue True True\nTrue True True\nTrue True True True\nnm_prop\nTrue True\nTrue\nTrue",
    );
}

#[test]
fn milestone2_ceilings_reject_literals_and_trap_dynamic() {
    let err_cs = support::check_file_error(
        "import std.numeric.interpolate as ip\nfrom std.numeric import NumericError\ndef main() -> Result[(), AllocError | NumericError]:\n    sp = ip.cubic_spline(&[0.0, 1.0]?, &[0.0, 1.0]?)?\n    drop(sp.derivative(0.5, order=4)?)\n    Ok(())\n",
    );
    assert!(err_cs.contains("order") && err_cs.contains("3"), "{err_cs}");

    let err_pc = support::check_file_error(
        "import std.numeric.interpolate as ip\nfrom std.numeric import NumericError\ndef main() -> Result[(), AllocError | NumericError]:\n    pc = ip.pchip(&[0.0, 1.0]?, &[0.0, 1.0]?)?\n    drop(pc.derivative(0.5, order=4)?)\n    Ok(())\n",
    );
    assert!(err_pc.contains("order") && err_pc.contains("3"), "{err_pc}");

    let err_mem = support::check_file_error(
        "import std.numeric.optimize as opt\nfrom std.numeric import NumericError\ndef main() -> Result[(), AllocError | NumericError]:\n    f = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:\n        g[0] = 2.0 * x[0]\n        Ok(x[0] * x[0])\n    drop(opt.minimize_lbfgsb(&f, &[1.0]?, &[-5.0]?, &[5.0]?, memory=65)?)\n    Ok(())\n",
    );
    assert!(
        err_mem.contains("memory") && err_mem.contains("64"),
        "{err_mem}"
    );

    for (label, source, expected_msg) in [
        (
            "cubic_order",
            "import std.numeric.interpolate as ip\nfrom std.numeric import NumericError\ndef main() -> Result[(), AllocError | NumericError]:\n    sp = ip.cubic_spline(&[0.0, 1.0]?, &[0.0, 1.0]?)?\n    n = Positive.try_from(4).unwrap()\n    drop(sp.derivative(0.5, order=n)?)\n    Ok(())\n",
            "std.numeric.interpolate.CubicSpline.derivative: order is above 3",
        ),
        (
            "pchip_order",
            "import std.numeric.interpolate as ip\nfrom std.numeric import NumericError\ndef main() -> Result[(), AllocError | NumericError]:\n    pc = ip.pchip(&[0.0, 1.0]?, &[0.0, 1.0]?)?\n    n = Positive.try_from(4).unwrap()\n    drop(pc.derivative(0.5, order=n)?)\n    Ok(())\n",
            "std.numeric.interpolate.Pchip.derivative: order is above 3",
        ),
        (
            "lbfgsb_memory",
            "import std.numeric.optimize as opt\nfrom std.numeric import NumericError\ndef main() -> Result[(), AllocError | NumericError]:\n    f = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:\n        g[0] = 2.0 * x[0]\n        Ok(x[0] * x[0])\n    m = Positive.try_from(65).unwrap()\n    drop(opt.minimize_lbfgsb(&f, &[1.0]?, &[-5.0]?, &[5.0]?, memory=m)?)\n    Ok(())\n",
            "std.numeric.optimize.minimize_lbfgsb: memory is above 64",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join(format!("{label}.plenty"));
        let output = dir.path().join(label);
        std::fs::write(&input, source).unwrap();
        plenty::compile_file_to_executable(&input, &output, None).unwrap();
        let out = std::process::Command::new(output).output().unwrap();
        assert!(!out.status.success(), "{label} should trap");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(expected_msg), "{stderr}");
    }
}

#[test]
fn milestone2_round2_pure_regressions() {
    native(
        r#"
# 1. Interpolate extreme scales, wide spans, tiny-subinterval integration, PCHIP higher derivs & errors
cs_big = ip.cubic_spline(&[0.0, 1e308]?, &[0.0, 1e308]?)?
cs_slope = ip.cubic_spline(&[0.0, 1e-10, 2e-10, 3e-10]?, &[0.0, 1e298, 2e298, 3e298]?)?
cs_cl_big = ip.cubic_spline(&[0.0, 1e308]?, &[0.0, 0.5e308]?, boundary=ip.Boundary.Clamped(0.0, 0.0))?
cs_ext = ip.cubic_spline(&[-1e308, 0.0]?, &[0.0, 1.0]?, extrapolate=True)?
cs_tiny_int = ip.cubic_spline(&[0.0, 1e308]?, &[1.0, 1.0]?)?
lin_wide = ip.linear(&[0.0, 1.5e308]?, &[1.0, 1.0]?)?
lin_big_dy = ip.linear(&[0.0, 1e308]?, &[-1e308, 1e308]?)?
print(close(cs_big.at(0.5e308)?, 0.5e308, rel=1e-12), close(cs_slope.derivative(1.5e-10, order=1)?, 1e308, rel=1e-11))?
print(cs_cl_big.derivative(1e308, order=1)?.fabs() < 1e-12, close(cs_ext.at(1e308)?, 2.0, rel=1e-12), close(cs_tiny_int.integrate(0.0, 1e-20)?, 1e-20, rel=1e-12, abs_tol=0.0))?
print(close(lin_wide.integrate(1.0e308, 1.5e308)?, 0.5e308, rel=1e-12), close(lin_big_dy.derivative(0.5e308)?, 2.0, rel=1e-12))?
pc3 = ip.pchip(&[0.0, 1.0, 2.0, 3.0]?, &[0.0, 1.0, 8.0, 27.0]?)?
print(math.isfinite(pc3.derivative(1.5, order=2)?), math.isfinite(pc3.derivative(1.5, order=3)?), ip.cubic_spline(&[0.0, 1.0]?, &[0.0, 1.0]?, boundary=ip.Boundary.Clamped(f64.NAN, 0.0)).is_err())?
print(pc3.at(-1.0).is_err(), close(cs_tiny_int.integrate(2.0, 0.0)?, -2.0, rel=1e-12), cs_tiny_int.integrate(1.0, 1.0)? == 0.0)?

# 2. Differentiate extreme-value central_diff/hessian, subnormal step stall, callback E propagation
f_big2 = def(x: f64) -> Result[f64, NumericError]:
    q = x / 10.0
    Ok(1e308 * q * q)
d2_big = diff.derivative(&f_big2, 0.0, order=2, step=10.0, max_steps=1)?
d_sub = diff.derivative(&(def(x: f64) -> Result[f64, NumericError]: Ok(x)), 0.0, order=1, step=5e-324)?
mut h_big = la.zeros(1, 1)?
drop(diff.hessian(&(def(v: &list[f64]) -> Result[f64, NumericError]: Ok(1e308 * (v[0] / 10.0) * (v[0] / 10.0))), &[0.0]?, &mut h_big, step=10.0)?)
print(close(d2_big.value, 2e306, rel=1e-12), not math.isfinite(d_sub.error), close(h_big.get(0, 0)?, 2e306, rel=1e-12))?
mut j_err = la.zeros(1, 1)?
mut h_err = la.zeros(1, 1)?
j_fail = def(v: &list[f64], out: &mut list[f64]) -> Result[(), MathError]:
    out[0] = math.log(-1.0)?
    Ok(())
h_fail = def(v: &list[f64]) -> Result[f64, MathError]:
    math.log(-1.0)
print(diff.jacobian(&j_fail, &[1.0]?, &mut j_err).is_err(), diff.hessian(&h_fail, &[1.0]?, &mut h_err).is_err())?

# 3. Minimization Round 2 regressions:
# - eval_fg resized g -> Domain
shrink_g = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:
    g.clear()
    Ok(x[0] * x[0])
match opt.minimize_bfgs(&shrink_g, &[1.0]?):
    case Err(NumericError.Domain):
        print("bfgs_g_dom")?
    case _:
        print("bfgs_g_bad")?
match opt.minimize_lbfgsb(&shrink_g, &[1.0]?, &[-5.0]?, &[5.0]?):
    case Err(NumericError.Domain):
        print("lbfgs_g_dom")?
    case _:
        print("lbfgs_g_bad")?

# - wolfe_line_search steep 1e16*x^2 (alpha0 = 2.5e-16) and tiny near-zero step
steep_fg = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:
    g[0] = 2e16 * x[0]
    Ok(1e16 * x[0] * x[0])
st_res = opt.minimize_bfgs(&steep_fg, &[0.2]?, gtol=1e-5)?
tiny_near_zero = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, MathError]:
    t = 1e19 * (x[0] - 1e-18)
    ep = math.exp(t)?
    em = math.exp(-t)?
    g[0] = 0.5 * 1e-18 * (ep - em)
    Ok(0.5 * 1e-37 * (ep + em))
tn_res = opt.minimize_bfgs(&tiny_near_zero, &[1.1e-18]?, gtol=1e-25)?
print(st_res.x[0].fabs() < 1e-12, close(tn_res.x[0], 1e-18, rel=1e-6, abs_tol=0.0))?

# - Nelder-Mead max_evaluations enforcement, huge x0 centroid (actually runs iterations), subnormal x0, adaptive=False
nm_cap = opt.minimize_nelder_mead(&(def(v: &list[f64]) -> Result[f64, NumericError]: Ok(v[0] * v[0] + v[1] * v[1] + v[2] * v[2])), &[1.0, 2.0, 3.0]?, max_evaluations=2)
mut nm_cap_ok = False
match nm_cap:
    case Err(NumericError.Unconverged(rep)):
        nm_cap_ok = rep.evaluations == 2
    case _:
        pass
nm_huge = opt.minimize_nelder_mead(&(def(v: &list[f64]) -> Result[f64, NumericError]: Ok((v[0] - 1.5e308).fabs() + (v[1] - 1e308).fabs())), &[1.5e308, 1e308]?, max_iterations=5, xtol=1e300, ftol=1e300)
mut nm_huge_ok = False
match nm_huge:
    case Ok(m):
        nm_huge_ok = m.iterations >= 1 and math.isfinite(m.fun)
    case Err(NumericError.Unconverged(r)):
        nm_huge_ok = r.iterations >= 1 and math.isfinite(r.fun)
    case _:
        pass
nm_sub = opt.minimize_nelder_mead(&(def(v: &list[f64]) -> Result[f64, NumericError]: Ok((v[0] - 1.0) * (v[0] - 1.0))), &[5e-324]?, xtol=1e-6, ftol=1e-6)?
nm_std = opt.minimize_nelder_mead(&(def(v: &list[f64]) -> Result[f64, NumericError]: Ok((v[0] - 2.0) * (v[0] - 2.0) + (v[1] + 1.0) * (v[1] + 1.0))), &[0.0, 0.0]?, adaptive=False)?
print(nm_cap_ok, nm_huge_ok and close(nm_sub.x[0], 1.0, rel=1e-4), close(nm_std.x[0], 2.0, rel=1e-3) and close(nm_std.x[1], -1.0, rel=1e-3))?

# - BFGS / L-BFGS-B callback error propagation and bound validation
fail_fg = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, MathError]:
    g[0] = 0.0
    math.log(-1.0)
mut prop2_ok = True
match opt.minimize_bfgs(&fail_fg, &[1.0]?):
    case Err(MathError.Domain):
        pass
    case _:
        prop2_ok = False
match opt.minimize_lbfgsb(&fail_fg, &[1.0]?, &[-5.0]?, &[5.0]?):
    case Err(MathError.Domain):
        pass
    case _:
        prop2_ok = False
print(prop2_ok, opt.minimize_lbfgsb(&steep_fg, &[1.0]?, &[5.0]?, &[-5.0]?).is_err(), opt.minimize_lbfgsb(&steep_fg, &[1.0]?, &[f64.INF]?, &[f64.INF]?).is_err())?
"#,
        "True True\nTrue True True\nTrue True\nTrue True True\nTrue True True\nTrue True True\nTrue True\nbfgs_g_dom\nlbfgs_g_dom\nTrue True\nTrue True True\nTrue True True",
    );
}

#[test]
fn milestone2_round3_and_4_pure_regressions() {
    native(
        r#"
# Round 3 interpolate regressions: Linear1D.at/integrate extreme scales, at_all, Pchip.at_all, CubicSpline cancelling avg & u^2 extrapolation
lin_ext = ip.linear(&[0.0, 10.0]?, &[-1e308, 1e308]?)?
lin_ext_vals = lin_ext.at_all(&[0.0, 5.0, 9.0, 10.0]?)?
lin_opp = ip.linear(&[1e308, 1.5e308]?, &[1.0, 2.0]?, extrapolate=True)?
lin_z = ip.linear(&[0.0, 1e308, 1.5e308]?, &[0.0, 0.0, 0.0]?, extrapolate=True)?
print(close(lin_ext_vals[2], 8e307, rel=1e-12), close(lin_ext_vals[3], 1e308, rel=1e-12), close(lin_ext.integrate(9.0, 10.0)?, 9e307, rel=1e-12))?
print(close(lin_opp.at(-1e308)?, -3.0, rel=1e-12), close(lin_opp.integrate(-1e308, -0.9e308)?, -2.9e307, rel=1e-12), lin_z.integrate(-1e308, 1.5e308)? == 0.0)?
cs_cancel = ip.cubic_spline(&[0.0, 1.0, 2.0]?, &[1.5e308, 1.75e308, 0.9e308]?, boundary=ip.Boundary.NotAKnot)?
cs_u2 = ip.cubic_spline(&[0.0, 1.0, 2.0]?, &[0.0, 0.0, 1e-300]?, boundary=ip.Boundary.NotAKnot, extrapolate=True)?
pc_all = ip.pchip(&[0.0, 1.0, 2.0]?, &[0.0, 1.0, 4.0]?)?.at_all(&[0.5, 1.5]?)?
print(close(cs_cancel.integrate(0.0, 1.0)?, 1.7166666666666667e308, rel=1e-12), close(cs_cancel.integrate(0.5, 1.0)?, 8.895833333333333e307, rel=1e-12), math.isfinite(cs_u2.integrate(1e155, 1e155 + 1e140)?) and len(pc_all) == 2)?

# Round 4 regressions: underflowed Linear1D slope, y=m*x extrapolation across 0, wide cubic integrate split, L-BFGS-B zero-move guard
lin_uf = ip.linear(&[0.0, 1e300]?, &[-1e-100, 1e-100]?)?
lin_yx = ip.linear(&[1e308, 1.5e308]?, &[1e308, 1.5e308]?, extrapolate=True)?
lin_2x = ip.linear(&[0.5e308, 0.75e308]?, &[1e308, 1.5e308]?, extrapolate=True)?
cs_zero_wide = ip.cubic_spline(&[0.0, 1.0]?, &[0.0, 0.0]?, extrapolate=True)?
f_stuck = def(x: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:
    g[0] = 2e-40 * x[0]
    Ok(1e-40 * x[0] * x[0])
lbfgs_stuck = opt.minimize_lbfgsb(&f_stuck, &[1e40]?, &[-f64.INF]?, &[f64.INF]?)
print(lin_uf.at(0.5e300)?.fabs() < 1e-112, close(lin_yx.at(-1e308)?, -1e308, rel=1e-12) and close(lin_2x.at(-0.5e308)?, -1e308, rel=1e-12), cs_zero_wide.integrate(-1e308, 1e308)? == 0.0 and lbfgs_stuck.is_err())?

# Round 5 regressions: Linear1D quarter-scaled extrapolation & underflowed-slope extrapolation without cancellation
lin_q1 = ip.linear(&[1.0, 2.0]?, &[-1.5e308, -0.5e308]?, extrapolate=True)?
lin_q2 = ip.linear(&[1.0e308, 1.5e308]?, &[0.5e308, 1.5e308]?, extrapolate=True)?
lin_q3 = ip.linear(&[-1.1e308, -1.0e308]?, &[-1.75e308, -1.6e308]?, extrapolate=True)?
lin_uf_ex = ip.linear(&[0.0, 1e115]?, &[1e-200, 1e-200 + 1.450517638564143e-216]?, extrapolate=True)?
print(close(lin_q1.at(4.0)?, 1.5e308, rel=1e-12) and close(lin_q2.at(0.1e308)?, -1.3e308, rel=1e-12), close(lin_q3.at(1.2e308)?, 1.7e308, rel=1e-12), close(lin_uf_ex.at(1e135)?, 1.450517759929779e-196, rel=1e-12, abs_tol=0.0))?
"#,
        "True True True\nTrue True True\nTrue True True\nTrue True True\nTrue True True",
    );
}

/// Many starting points, as rounding decides whether the cost rises a little
/// at the minimum. It did for more than half of these.
#[test]
fn a_fit_at_its_minimum_converges_with_linalg_engine() {
    native_linalg(
        r#"
# NIST StRD Misra1a.
xs = [77.6, 114.9, 141.1, 190.8, 239.9, 289.0, 332.8, 378.4, 434.8, 477.3, 536.8, 593.1, 689.1, 760.0]?
ys = [10.07, 14.73, 17.94, 23.93, 29.61, 35.18, 40.02, 44.82, 50.76, 55.05, 61.01, 66.40, 75.47, 81.78]?
model = def(x: f64, p: &list[f64]) -> Result[f64, MathError]:
    Ok(p[0] * (1.0 - math.exp(-p[1] * x)?))
for tol in [1e-10, 1e-12]?:
    for i in range(100):
        fit = opt.curve_fit(&model, &xs, &ys, &[500.0 + 0.01 * f64(i), 0.0001]?, ftol=tol, xtol=tol, gtol=tol)?
        if not close(fit.x[0], 238.94212918, rel=1e-6) or not close(fit.x[1], 5.5015643181e-4, rel=1e-6):
            print("inaccurate", i, fit.x[0], fit.x[1])?
print("done")?
"#,
        "done",
    );
}

/// Closed forms, but any use of `roots` links the engine for higher degrees.
#[test]
fn milestone2_low_degree_roots_with_linalg_engine() {
    native_linalg(
        r#"
# 1. Degrees 0, 1, 2 + leading/trailing zeros
(r0_re, r0_im) = num.roots(&[5.0]?)?
(r1_re, r1_im) = num.roots(&[0.0, 2.0, -6.0, 0.0]?)?
(r2_re, r2_im) = num.roots(&[1.0, 0.0, 4.0]?)?
print(len(r0_re) == 0, len(r1_re) == 2, close(r1_re[0], 3.0), r1_re[1] == 0.0)?
print(len(r2_re) == 2, r2_re[0].fabs() < 1e-15, close(r2_im[0].fabs(), 2.0))?

# 2. Degree-2 extreme real_part & Kahan quadratic cancellation
(k_re, k_im) = num.roots(&[94906265.625, -189812534.0, 94906268.375]?)?
r_lo = math.min(k_re[0], k_re[1])
r_hi = math.max(k_re[0], k_re[1])
print(close(r_lo, 1.0, rel=1e-14), close(r_hi, 1.0000000289759583, rel=1e-14), k_im[0] == 0.0)?
(cr_re, cr_im) = num.roots(&[1.0, 1e-200, 1e300]?)?
print(close(cr_re[0], -5e-201, rel=1e-12, abs_tol=0.0), close(cr_im[0].fabs(), 1e150, rel=1e-12, abs_tol=0.0))?
"#,
        "True True True True\nTrue True True\nTrue True True\nTrue True",
    );
}

#[test]
fn milestone2_polyfit_and_roots_with_linalg_engine() {
    native_linalg(
        r#"
# 1. polyfit on exact cubic y = 2x^3 - 3x^2 + 0.5x - 1
xs = [-2.0, -1.0, 0.0, 1.0, 2.0, 3.0]?
mut ys: list[f64] = []?
for xp in &xs:
    x = *xp
    ys.append(2.0 * x * x * x - 3.0 * x * x + 0.5 * x - 1.0)?
c = num.polyfit(&xs, &ys, 3)?
print(close(c[0], 2.0, rel=1e-11), close(c[1], -3.0, rel=1e-11), close(c[2], 0.5, rel=1e-11), close(c[3], -1.0, rel=1e-11))?

# Large x scaling without intermediate x^d overflow
big_x = [1e50, 2e50, 3e50, 4e50]?
big_y = [2.0, 4.0, 6.0, 8.0]?
big_c = num.polyfit(&big_x, &big_y, 1)?
print(close(big_c[0], 2e-50, rel=1e-11), big_c[1].fabs() < 1e-11)?

# 2. Polynomial roots for degree >= 3 (real roots [1, 2, 3, 4] and complex x^4 + 1 = 0)
# (x - 1)(x - 2)(x - 3)(x - 4) = x^4 - 10x^3 + 35x^2 - 50x + 24
coeffs = [1.0, -10.0, 35.0, -50.0, 24.0]?
(re, im) = num.roots(&coeffs)?
mut roots_ok = len(re) == 4
for i in range(4):
    if im[i].fabs() > 1e-9:
        roots_ok = False
    if num.polyval(&coeffs, re[i])?.fabs() > 1e-8:
        roots_ok = False
print(roots_ok)?

# x^4 + 1 = 0: four roots at (+-1 +- i) / sqrt(2)
(cre, cim) = num.roots(&[1.0, 0.0, 0.0, 0.0, 1.0]?)?
inv_s2 = 1.0 / (2.0).sqrt()
mut c_ok = len(cre) == 4
for i in range(4):
    if not close(cre[i].fabs(), inv_s2, rel=1e-10) or not close(cim[i].fabs(), inv_s2, rel=1e-10):
        c_ok = False
print(c_ok)?
"#,
        "True True True True\nTrue True\nTrue\nTrue",
    );
}

#[test]
fn milestone2_least_squares_nist_strd_and_root_with_linalg_engine() {
    native_linalg(
        r#"
# 1. NIST StRD Misra1a (certified: b1 = 238.94212918, b2 = 5.5015643181e-4,
#    RSS = 0.12455138894, sd(b1) = 2.7070075241, sd(b2) = 7.2668688436e-6)
mx = [77.6, 114.9, 141.1, 190.8, 239.9, 289.0, 332.8, 378.4, 434.8, 477.3, 536.8, 593.1, 689.1, 760.0]?
my = [10.07, 14.73, 17.94, 23.93, 29.61, 35.18, 40.02, 44.82, 50.76, 55.05, 61.01, 66.40, 75.47, 81.78]?
misra_model = def(x: f64, p: &list[f64]) -> Result[f64, MathError]:
    Ok(p[0] * (1.0 - math.exp(-p[1] * x)?))
misra = opt.curve_fit(&misra_model, &mx, &my, &[500.0, 0.0001]?, ftol=1e-12, xtol=1e-12, gtol=1e-12)?
misra_rss = misra.residual_norm * misra.residual_norm
print(close(misra.x[0], 238.94212918, rel=1e-6), close(misra.x[1], 5.5015643181e-4, rel=1e-6), close(misra_rss, 0.12455138894, rel=1e-6))?
match misra.covariance:
    case Some(cov):
        sd0 = cov.get(0, 0)?.sqrt()
        sd1 = cov.get(1, 1)?.sqrt()
        print(close(sd0, 2.7070075241, rel=1e-4), close(sd1, 7.2668688436e-6, rel=1e-4))?
    case Nothing:
        print("missing_cov")?

# 2. NIST StRD DanWood (certified: b1 = 0.76886226176, b2 = 3.8604055871, RSS = 4.3173084083e-3)
dx = [1.309, 1.471, 1.490, 1.565, 1.611, 1.680]?
dy = [2.138, 3.421, 3.597, 4.340, 4.882, 5.660]?
dw_model = def(x: f64, p: &list[f64]) -> Result[f64, MathError]:
    Ok(p[0] * x.pow(p[1]))
dw = opt.curve_fit(&dw_model, &dx, &dy, &[1.0, 5.0]?, ftol=1e-12, xtol=1e-12, gtol=1e-12)?
print(close(dw.x[0], 0.76886226176, rel=1e-6), close(dw.x[1], 3.8604055871, rel=1e-6))?

# 3. Bounded least_squares (Trust-Region Reflective): active upper bound on Rosenbrock
rosen_res = def(x: &list[f64], r: &mut list[f64]) -> Result[(), NumericError]:
    r[0] = 10.0 * (x[1] - x[0] * x[0])
    r[1] = 1.0 - x[0]
    Ok(())
lo_b = [-2.0, -2.0]?
hi_b = [0.5, 2.0]?
trf = opt.least_squares(&rosen_res, &[-1.2, 1.0]?, 2, lower=Some(&lo_b[:]), upper=Some(&hi_b[:]), ftol=1e-12, xtol=1e-12, gtol=1e-12)?
print(close(trf.x[0], 0.5, rel=1e-6), close(trf.x[1], 0.25, rel=1e-6))?

# Unbounded least_squares on Rosenbrock reaches (1, 1)
lm = opt.least_squares(&rosen_res, &[-1.2, 1.0]?, 2, ftol=1e-12, xtol=1e-12, gtol=1e-12)?
print(close(lm.x[0], 1.0, rel=1e-7), close(lm.x[1], 1.0, rel=1e-7), lm.residual_norm < 1e-8)?

# 4. Multivariate root (Powell hybrid): nonlinear system and rootless system
sys_f = def(x: &list[f64], out: &mut list[f64]) -> Result[(), MathError]:
    out[0] = x[0] * x[0] + x[1] * x[1] - 1.0
    out[1] = x[0] - x[1]
    Ok(())
sol = opt.root(&sys_f, &[2.0, 0.5]?, xtol=1e-11, ftol=1e-11)?
inv_s2 = 1.0 / (2.0).sqrt()
print(close(sol.x[0], inv_s2, rel=1e-9), close(sol.x[1], inv_s2, rel=1e-9), sol.fun < 1e-10)?

# Rootless system MUST return Unconverged, never false Ok
no_root = def(x: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = x[0] * x[0] + 1.0
    out[1] = x[1] * x[1] + 1.0
    Ok(())
match opt.root(&no_root, &[1.0, 1.0]?, max_iterations=50):
    case Err(NumericError.Unconverged(rep)):
        print(rep.fun >= 1.0)?
    case _:
        print("false_ok")?
# Audit regressions:
# - roots extreme quadratic/quartic scaling & balancing without underflow
(qr_re, qr_im) = num.roots(&[1e200, 0.0, -1e-200]?)?
(qi_re, qi_im) = num.roots(&[1e-200, 0.0, 1e200]?)?
(q4_re, q4_im) = num.roots(&[1e200, 0.0, 0.0, -1e-200]?)?
print(close(qr_re[0].fabs(), 1e-200, rel=1e-12, abs_tol=0.0), qr_im[0] == 0.0)?
print(qi_re[0] == 0.0, close(qi_im[0].fabs(), 1e200, rel=1e-12, abs_tol=0.0))?
mut q4_mag_ok = len(q4_re) == 3
for i in range(3):
    mag = (q4_re[i] * q4_re[i] + q4_im[i] * q4_im[i]).sqrt()
    if not close(mag, 4.641588833612779e-134, rel=1e-10, abs_tol=0.0):
        q4_mag_ok = False
print(q4_mag_ok)?
# - polyfit zero y with tiny x, large y without lstsq residual overflow, extreme x^2 scaling
pf_zero = num.polyfit(&[0.0, 1e-200, 2e-200]?, &[0.0, 0.0, 0.0]?, 2)?
pf_bigy = num.polyfit(&[0.0, 1.0, 2.0]?, &[1e160, 2e160, 4e160]?, 1)?
pf_ext = num.polyfit(&[0.0, 1e200, 2e200]?, &[0.0, 1e100, 4e100]?, 2)?
print(pf_zero[0] == 0.0 and pf_zero[2] == 0.0, close(pf_bigy[0], 1.5e160, rel=1e-10), close(pf_ext[0], 1e-300, rel=1e-10, abs_tol=0.0))?
# - root with tiny rootless residual (5e-10 > ftol=1e-12) must NOT false-converge
tiny_no_root = def(x: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = x[0] * x[0] + 5e-10
    out[1] = x[1]
    Ok(())
match opt.root(&tiny_no_root, &[1.0, 1.0]?, xtol=1e-12, ftol=1e-12, max_iterations=100):
    case Err(NumericError.Unconverged(_)):
        print("tiny_unconv")?
    case _:
        print("tiny_false_ok")?
"#,
        "True True True\nTrue True\nTrue True\nTrue True\nTrue True True\nTrue True True\nTrue\nTrue True\nTrue True\nTrue\nTrue True True\ntiny_unconv",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn milestone2_zero_allocation_and_allocation_denial() {
    native(
        r#"
# Pre-build interpolants and inputs before enabling zero-allocation check.
xs = [0.0, 1.0, 2.0, 3.0]?
ys = [0.0, 1.0, 8.0, 27.0]?
lin = ip.linear(&xs, &ys)?
sp_c = ip.cubic_spline(&xs, &ys)?
pc = ip.pchip(&xs, &ys)?
owned_v = [1.0, 2.0, 3.0]?

print("__test_fail_allocations_after_0__")?
print("__test_begin_no_allocations__")?
# Zero-copy vector_from and 1-D into_list allocate nothing.
mv = la.vector_from(owned_v)?
back = mv.into_list()?
# Interpolant scalar queries allocate nothing.
lv = lin.at(1.5)?
ld = lin.derivative(1.5)?
li = lin.integrate(0.0, 3.0)?
sv = sp_c.at(1.5)?
sd = sp_c.derivative(1.5, order=2)?
si = sp_c.integrate(0.0, 3.0)?
pv = pc.at(1.5)?
pd = pc.derivative(1.5, order=1)?
pi = pc.integrate(0.0, 3.0)?
print("__test_restore_allocations__")?
print("__test_end_no_allocations__")?
print(len(back) == 3, close(lv, 4.5), close(ld, 7.0), close(li, 22.5))?
print(close(sv, 3.375, rel=1e-12), close(sd, 9.0, rel=1e-12), close(si, 20.25, rel=1e-12))?
print(pv > 1.0 and pv < 8.0, pd > 0.0, pi > 0.0)?

# Allocation denial produces NumericError.Allocation cleanly for Milestone 2 constructors & solvers.
mut g_buf = [0.0, 0.0]?
mut j_buf = la.zeros(2, 2)?
mut h_buf = la.zeros(2, 2)?
x2 = [1.0, 2.0]?
lo2 = [-5.0, -5.0]?
hi2 = [5.0, 5.0]?
f_obj = def(v: &list[f64]) -> Result[f64, NumericError]:
    Ok(v[0] * v[0] + v[1] * v[1])
fg_obj = def(v: &list[f64], g: &mut list[f64]) -> Result[f64, NumericError]:
    g[0] = 2.0 * v[0]
    g[1] = 2.0 * v[1]
    Ok(v[0] * v[0] + v[1] * v[1])
fv_obj = def(v: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = v[0]
    out[1] = v[1]
    Ok(())

mut denied_ok = True
print("__test_fail_allocations_after_0__")?
match ip.linear(&xs, &ys):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied_ok = False
print("__test_fail_allocations_after_0__")?
match ip.cubic_spline(&xs, &ys):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied_ok = False
print("__test_fail_allocations_after_0__")?
match ip.pchip(&xs, &ys):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied_ok = False
print("__test_fail_allocations_after_0__")?
match diff.gradient(&f_obj, &x2, &mut g_buf):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied_ok = False
print("__test_fail_allocations_after_0__")?
match diff.jacobian(&fv_obj, &x2, &mut j_buf):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied_ok = False
print("__test_fail_allocations_after_0__")?
match diff.hessian(&f_obj, &x2, &mut h_buf):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied_ok = False
print("__test_fail_allocations_after_0__")?
match opt.minimize_nelder_mead(&f_obj, &x2):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied_ok = False
print("__test_fail_allocations_after_0__")?
match opt.minimize_bfgs(&fg_obj, &x2):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied_ok = False
print("__test_fail_allocations_after_0__")?
match opt.minimize_lbfgsb(&fg_obj, &x2, &lo2, &hi2):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied_ok = False
print("__test_restore_allocations__")?
print(denied_ok)?
"#,
        "True True True True\nTrue True True\nTrue True True\nTrue",
    );
}

#[test]
fn milestone2_round2_linalg_regressions() {
    native_linalg(
        r#"
# 1. polyfit subnormal scales & precision
pf_sub = num.polyfit(&[0.0, 1e-315]?, &[0.0, 1e-315]?, 1)?
pf_sub2 = num.polyfit(&[1e-323, 3e-323]?, &[0.0, 5e-324]?, 1)?
print(close(pf_sub[0], 1.0, rel=1e-12), close(pf_sub2[0], 0.25, rel=1e-12))?

# 2. roots degree >= 3 intermediate large coefficient
(r3_re, r3_im) = num.roots(&[1.0, -1e240, 2.0, -1e-240]?)?
mut max_r3 = 0.0
for i in range(len(r3_re)):
    max_r3 = math.max(max_r3, (r3_re[i] * r3_re[i] + r3_im[i] * r3_im[i]).sqrt())
print(len(r3_re) == 3, close(max_r3, 1e240, rel=1e-10))?

# 3. curve_fit sigma weighting, absolute_sigma, bounds, m == n covariance, sigma errors & callback E
cf_x = [0.0, 1.0, 2.0, 3.0]?
cf_y = [1.0, 3.0, 5.0, 10.0]?
cf_sig = [0.1, 0.1, 0.1, 10.0]?
lin_m = def(x: f64, p: &list[f64]) -> Result[f64, MathError]:
    Ok(p[0] * x + p[1])
# Down-weighting outlier at x=3 recovers slope ~2.0, intercept ~1.0
cf_w = opt.curve_fit(&lin_m, &cf_x, &cf_y, &[0.0, 0.0]?, sigma=Some(&cf_sig[:]))?
cf_abs = opt.curve_fit(&lin_m, &cf_x, &cf_y, &[0.0, 0.0]?, sigma=Some(&cf_sig[:]), absolute_sigma=True)?
print(close(cf_w.x[0], 2.0, rel=1e-2), close(cf_w.x[1], 1.0, rel=1e-2), cf_abs.covariance.is_some())?
# Bounded curve_fit clamps slope <= 1.5
cf_lo = [-10.0, -10.0]?
cf_hi = [1.5, 10.0]?
cf_bnd = opt.curve_fit(&lin_m, &cf_x, &cf_y, &[0.0, 0.0]?, lower=Some(&cf_lo[:]), upper=Some(&cf_hi[:]))?
print(close(cf_bnd.x[0], 1.5, rel=1e-5))?
# m == n: absolute_sigma=False gives Nothing covariance; absolute_sigma=True gives Some
cf_eq_rel = opt.curve_fit(&lin_m, &[0.0, 1.0]?, &[1.0, 3.0]?, &[0.0, 0.0]?)?
cf_eq_abs = opt.curve_fit(&lin_m, &[0.0, 1.0]?, &[1.0, 3.0]?, &[0.0, 0.0]?, absolute_sigma=True)?
print(cf_eq_rel.covariance.is_none(), cf_eq_abs.covariance.is_some())?
bad_sig0 = [0.0, 1.0]?
bad_sign = [f64.NAN, 1.0]?
print(opt.curve_fit(&lin_m, &[0.0, 1.0]?, &[1.0, 3.0]?, &[0.0, 0.0]?, sigma=Some(&bad_sig0[:])).is_err(), opt.curve_fit(&lin_m, &[0.0, 1.0]?, &[1.0, 3.0]?, &[0.0, 0.0]?, sigma=Some(&bad_sign[:])).is_err())?

# 4. least_squares extreme scales, rank-deficient covariance, resized buffer, callback E
f_ls_big_j = def(x: &list[f64], r: &mut list[f64]) -> Result[(), NumericError]:
    r[0] = 1e200 * (x[0] - 1e-200)
    Ok(())
f_ls_big_cost = def(x: &list[f64], r: &mut list[f64]) -> Result[(), NumericError]:
    r[0] = x[0] - 1.5e154
    Ok(())
f_ls_rank_def = def(x: &list[f64], r: &mut list[f64]) -> Result[(), NumericError]:
    r[0] = x[0] + x[1] - 2.0
    r[1] = 2.0 * (x[0] + x[1] - 2.0)
    Ok(())
ls_big_j = opt.least_squares(&f_ls_big_j, &[0.0]?, 1)?
ls_big_cost = opt.least_squares(&f_ls_big_cost, &[3.0e154]?, 1)?
ls_rank_def = opt.least_squares(&f_ls_rank_def, &[0.0, 0.0]?, 2)?
print(close(ls_big_j.x[0], 1e-200, rel=1e-6, abs_tol=0.0), close(ls_big_cost.x[0], 1.5e154, rel=1e-10), ls_rank_def.covariance.is_none())?

# 5. root extreme scales (no infinite loop on 0.5*x - 1e308, large J, large x0=1e80), resized buf & callback E
f_r_no_hang = def(x: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = 0.5 * x[0] - 1e308
    Ok(())
f_r_big_j = def(x: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = 1e200 * (x[0] - 1.0)
    Ok(())
f_r_big_x = def(x: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = x[0] * x[0] - 1.0
    Ok(())
r_no_hang = opt.root(&f_r_no_hang, &[1e308]?, max_iterations=10)
r_big_j = opt.root(&f_r_big_j, &[0.0]?)?
r_big_x = opt.root(&f_r_big_x, &[1e80]?)?
print(r_no_hang.is_err(), close(r_big_j.x[0], 1.0, rel=1e-10), close(r_big_x.x[0].fabs(), 1.0, rel=1e-8))?

# Resized buffer -> Domain, callback MathError propagation for least_squares, curve_fit, root
shrink_r = def(x: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out.clear()
    Ok(())
fail_r = def(x: &list[f64], out: &mut list[f64]) -> Result[(), MathError]:
    out[0] = math.log(-1.0)?
    Ok(())
fail_m = def(x: f64, p: &list[f64]) -> Result[f64, MathError]:
    math.log(-1.0)
mut errs_ok = True
match opt.least_squares(&shrink_r, &[1.0]?, 1):
    case Err(NumericError.Domain):
        pass
    case _:
        errs_ok = False
match opt.root(&shrink_r, &[1.0]?):
    case Err(NumericError.Domain):
        pass
    case _:
        errs_ok = False
match opt.least_squares(&fail_r, &[1.0]?, 1):
    case Err(MathError.Domain):
        pass
    case _:
        errs_ok = False
match opt.root(&fail_r, &[1.0]?):
    case Err(MathError.Domain):
        pass
    case _:
        errs_ok = False
match opt.curve_fit(&fail_m, &[1.0]?, &[1.0]?, &[1.0]?):
    case Err(MathError.Domain):
        pass
    case _:
        errs_ok = False
print(errs_ok)?

# 6. Round 3 regressions: least_squares/curve_fit starting on 0.0 bound, small x0, large-scale optimum from 0.0;
#    root from small nonzero x0; Fit fields asserted.
f_x5 = def(x: &list[f64], r: &mut list[f64]) -> Result[(), NumericError]:
    r[0] = x[0] - 5.0
    Ok(())
b0_lo = [0.0]?
b0_hi = [10.0]?
b2_lo = [0.0, 0.0]?
b2_hi = [10.0, 10.0]?
ls_b0 = opt.least_squares(&f_x5, &[0.0]?, 1, lower=Some(&b0_lo[:]), upper=Some(&b0_hi[:]))?
cf_b0 = opt.curve_fit(&lin_m, &[0.0, 1.0, 2.0]?, &[1.0, 3.0, 5.0]?, &[0.0, 0.0]?, lower=Some(&b2_lo[:]), upper=Some(&b2_hi[:]))?
f_x1 = def(x: &list[f64], r: &mut list[f64]) -> Result[(), NumericError]:
    r[0] = x[0] - 1.0
    Ok(())
ls_small = opt.least_squares(&f_x1, &[1e-9]?, 1)?
f_x1e9 = def(x: &list[f64], r: &mut list[f64]) -> Result[(), NumericError]:
    r[0] = x[0] - 1e7
    r[1] = 1e8
    Ok(())
ls_large = opt.least_squares(&f_x1e9, &[0.0]?, 2)?
print(close(ls_b0.x[0], 5.0, rel=1e-8), ls_b0.fun < 1e-16 and len(ls_b0.residuals) == 1 and ls_b0.iterations >= 1 and ls_b0.evaluations >= 2, close(cf_b0.x[0], 2.0, rel=1e-6) and close(cf_b0.x[1], 1.0, rel=1e-6))?
print(close(ls_small.x[0], 1.0, rel=1e-8), close(ls_large.x[0], 1e7, rel=1e-6))?
r_tiny1 = opt.root(&f_x1, &[1e-18]?)?
r_tiny2 = opt.root(&f_r_big_x, &[1e-11]?)?
print(close(r_tiny1.x[0], 1.0, rel=1e-8), close(r_tiny2.x[0].fabs(), 1.0, rel=1e-8))?

# 7. Round 4 regressions: TRF overflow-free Cauchy step & huge multi-component x0
f_trf_big = def(x: &list[f64], r: &mut list[f64]) -> Result[(), NumericError]:
    d0 = x[0] - 1e85
    d1 = x[1] - 1e85
    r[0] = 1e10 * (d0 + d1) - 2e100
    r[1] = 1e10 * (d0 + 2.0 * d1) - 1e100
    Ok(())
f_trf_dec = def(x: &list[f64], r: &mut list[f64]) -> Result[(), NumericError]:
    r[0] = 1e10 * (x[0] - 1e85) - 2e100
    r[1] = 1e10 * (x[1] - 1e85) + 1e100
    Ok(())
t_lo = [0.0, 1e85]?
t_hi = [1e200, 1e200]?
ls_trf_big = opt.least_squares(&f_trf_big, &[1e85, 1e85]?, 2, lower=Some(&t_lo[:]), upper=Some(&t_hi[:]))?
ls_trf_dec = opt.least_squares(&f_trf_dec, &[1e85, 1e85]?, 2, lower=Some(&t_lo[:]), upper=Some(&t_hi[:]))?
f_huge2 = def(x: &list[f64], r: &mut list[f64]) -> Result[(), NumericError]:
    r[0] = 1e-155 * (x[0] - 1.4e308)
    r[1] = 1e-155 * (x[1] - 1.4e308)
    Ok(())
ls_huge2 = opt.least_squares(&f_huge2, &[1.5e308, 1.5e308]?, 2)?
print(ls_trf_big.fun < 1e200 and close(ls_trf_dec.x[0], 2e90 + 1e85, rel=1e-5) and close(ls_trf_dec.x[1], 1e85, rel=1e-5), close(ls_huge2.x[0], 1.4e308, rel=1e-10) and close(ls_huge2.x[1], 1.4e308, rel=1e-10))?
"#,
        "True True\nTrue True\nTrue True True\nTrue\nTrue True\nTrue True\nTrue True True\nTrue True True\nTrue\nTrue True True\nTrue True\nTrue True\nTrue True",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn milestone2_linalg_allocation_denial() {
    native_linalg(
        r#"
xs = [0.0, 1.0, 2.0, 3.0]?
ys = [1.0, 2.0, 5.0, 10.0]?
c4 = [1.0, -10.0, 35.0, -50.0, 24.0]?
p0 = [1.0, 1.0]?
r_fn = def(x: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = x[0] - 1.0
    out[1] = x[1] - 2.0
    Ok(())
m_fn = def(t: f64, p: &list[f64]) -> Result[f64, NumericError]:
    Ok(p[0] * t + p[1])
mut denied = True
print("__test_fail_allocations_after_0__")?
match num.polyfit(&xs, &ys, 2):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_fail_allocations_after_0__")?
match num.roots(&c4):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_fail_allocations_after_0__")?
match opt.least_squares(&r_fn, &p0, 2):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_fail_allocations_after_0__")?
match opt.curve_fit(&m_fn, &xs, &ys, &p0):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_fail_allocations_after_0__")?
match opt.root(&r_fn, &p0):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_restore_allocations__")?
print(denied)?
"#,
        "True",
    );
}

#[test]
fn milestone3_fft_complex_real_arbitrary_lengths_and_errors() {
    native(
        r#"
# 1. Complex FFT/IFFT across radix-2, 5-smooth Stockham, prime Bluestein, and mixed composite lengths
lengths = [1, 2, 3, 4, 5, 6, 7, 8, 11, 12, 13, 15, 16, 17, 24, 29, 30, 35, 60, 64, 97]?
mut all_rt_ok = True
mut all_dft_ok = True
mut all_parseval_ok = True
for lp in &lengths:
    n = *lp
    mut x: list[Complex] = []?
    mut energy_x = 0.0
    for k in range(n):
        re = (f64(k) * 0.73 + 0.25).sin()
        im = (f64(k) * 1.19 - 0.4).cos()
        x.append(Complex(re, im))?
        energy_x = energy_x + re * re + im * im
    spec = fft.fft(&x)?
    back = fft.ifft(&spec)?
    if len(spec) != n or len(back) != n:
        all_rt_ok = False
    mut energy_spec = 0.0
    for k in range(n):
        if not close(back[k].re, x[k].re, rel=1e-11, abs_tol=1e-12) or not close(back[k].im, x[k].im, rel=1e-11, abs_tol=1e-12):
            all_rt_ok = False
        energy_spec = energy_spec + spec[k].re * spec[k].re + spec[k].im * spec[k].im
    if not close(energy_spec, f64(n) * energy_x, rel=1e-11, abs_tol=1e-12):
        all_parseval_ok = False
    # Check against naive DFT on small lengths (covers radix-2, Stockham 3/5, and Bluestein primes)
    if n <= 17:
        for k in range(n):
            mut sre = 0.0
            mut sim = 0.0
            for j in range(n):
                ang = -2.0 * f64.PI * f64(j * k) / f64(n)
                c = ang.cos()
                s = ang.sin()
                sre = sre + x[j].re * c - x[j].im * s
                sim = sim + x[j].re * s + x[j].im * c
            if not close(spec[k].re, sre, rel=1e-11, abs_tol=1e-12) or not close(spec[k].im, sim, rel=1e-11, abs_tol=1e-12):
                all_dft_ok = False
print(all_rt_ok, all_dft_ok, all_parseval_ok)?

# 2. Real FFT / IRFFT for even & odd lengths, explicit n vs default n, ignored DC/Nyquist imag
r_lengths = [1, 2, 5, 7, 8, 12, 14, 15, 29]?
mut rfft_ok = True
for lp in &r_lengths:
    n = *lp
    mut rx: list[f64] = []?
    for k in range(n):
        rx.append((f64(k) * 0.61 + 0.1).cos() + 0.5 * (f64(k) * 1.37).sin())?
    rs = fft.rfft(&rx)?
    if len(rs) != (n // 2) + 1:
        rfft_ok = False
    np = Positive.try_from(n).unwrap()
    rb = fft.irfft(&rs, n=Some(np))?
    if len(rb) != n:
        rfft_ok = False
    for k in range(n):
        if not close(rb[k], rx[k], rel=1e-11, abs_tol=1e-12):
            rfft_ok = False
    if n >= 2 and (n % 2) == 0:
        rb_def = fft.irfft(&rs)?
        if len(rb_def) != n or not close(rb_def[0], rx[0], rel=1e-11, abs_tol=1e-12):
            rfft_ok = False
print(rfft_ok)?

# Ignored DC/Nyquist imaginary parts in irfft
noisy_spec = [Complex(4.0, 999.0), Complex(0.0, 0.0), Complex(0.0, -777.0)]?
ir_noisy = fft.irfft(&noisy_spec)?
print(len(ir_noisy) == 4, close(ir_noisy[0], 1.0) and close(ir_noisy[3], 1.0))?

# 3. fftfreq and rfftfreq exact values
f4 = fft.fftfreq(4, d=1.0)?
f5 = fft.fftfreq(5, d=0.5)?
rf5 = fft.rfftfreq(5, d=0.5)?
print(close(f4[0], 0.0) and close(f4[1], 0.25) and close(f4[2], -0.5) and close(f4[3], -0.25), close(f5[2], 0.8) and close(f5[3], -0.8), len(rf5) == 3 and close(rf5[2], 0.8))?

# 4. Extreme scaling (1e305, 1e-305, zeros) and error contracts
big_c = [Complex(1e305, 0.0), Complex(-1e305, 0.0), Complex(1e305, 0.0), Complex(-1e305, 0.0)]?
big_rt = fft.ifft(&fft.fft(&big_c)?)?
tiny_c = [Complex(1e-305, 0.0), Complex(0.0, 1e-305), Complex(-1e-305, 0.0)]?
tiny_rt = fft.ifft(&fft.fft(&tiny_c)?)?
z_out = fft.fft(&[Complex(0.0, 0.0), Complex(0.0, 0.0), Complex(0.0, 0.0)]?)?
print(close(big_rt[0].re, 1e305, rel=1e-12), close(tiny_rt[1].im, 1e-305, rel=1e-12, abs_tol=0.0), z_out[0].re == 0.0 and z_out[2].im == 0.0)?

empty_c: list[Complex] = []?
empty_f: list[f64] = []?
print(fft.fft(&empty_c).is_err(), fft.rfft(&empty_f).is_err(), fft.fft(&[Complex(f64.NAN, 0.0)]?).is_err(), fft.irfft(&[Complex(1.0, 0.0)]?).is_err(), fft.fftfreq(4, d=0.0).is_err())?
"#,
        "True True True\nTrue\nTrue True\nTrue True True\nTrue True True\nTrue True True True True",
    );
}

#[test]
fn milestone3_solve_ivp_dopri5_pure_plenty() {
    native(
        r#"
# 1. Exponential decay forward and backward + trivial t0 == t1
decay = def(_t: f64, y: &list[f64], dydt: &mut list[f64]) -> Result[(), NumericError]:
    dydt[0] = -0.5 * y[0]
    Ok(())
sol_fwd = integ.solve_ivp(&decay, 0.0, 4.0, &[2.0]?, rtol=1e-9, atol=1e-12)?
y_end = sol_fwd.y[0][len(sol_fwd.t) - 1]
sol_bwd = integ.solve_ivp(&decay, 4.0, 0.0, &[y_end]?, rtol=1e-9, atol=1e-12)?
y_back = sol_bwd.y[0][len(sol_bwd.t) - 1]
sol_triv = integ.solve_ivp(&decay, 1.5, 1.5, &[3.0]?)?
print(close(y_end, 2.0 * math.exp(-2.0)?, rel=1e-7), close(y_back, 2.0, rel=1e-6), len(sol_triv.t) == 1 and sol_triv.steps == 0 and sol_triv.y[0][0] == 3.0)?

# 2. Harmonic oscillator with dense-output t_eval (both forward and backward)
osc = def(_t: f64, y: &list[f64], dydt: &mut list[f64]) -> Result[(), NumericError]:
    dydt[0] = y[1]
    dydt[1] = -y[0]
    Ok(())
te = num.linspace(0.0, 2.0 * f64.PI, 25)?
sol_osc = integ.solve_ivp(&osc, 0.0, 2.0 * f64.PI, &[1.0, 0.0]?, rtol=1e-9, atol=1e-11, t_eval=Some(&te[:]))?
mut osc_ok = len(sol_osc.t) == 25 and len(sol_osc.y) == 2
for i in range(25):
    if not close(sol_osc.y[0][i], te[i].cos(), rel=1e-6, abs_tol=1e-7) or not close(sol_osc.y[1][i], -te[i].sin(), rel=1e-6, abs_tol=1e-7):
        osc_ok = False
te_rev = [2.0, 1.0, 0.0]?
sol_rev = integ.solve_ivp(&osc, 2.0, 0.0, &[(2.0).cos(), -(2.0).sin()]?, rtol=1e-9, atol=1e-11, t_eval=Some(&te_rev[:]))?
print(osc_ok, len(sol_rev.t) == 3 and close(sol_rev.y[0][2], 1.0, rel=1e-6) and sol_rev.y[1][2].fabs() < 1e-6)?

# 3. Lotka-Volterra conserved invariant + max_step / first_step
lv = def(_t: f64, y: &list[f64], dydt: &mut list[f64]) -> Result[(), NumericError]:
    dydt[0] = 1.5 * y[0] - 1.0 * y[0] * y[1]
    dydt[1] = 1.0 * y[0] * y[1] - 3.0 * y[1]
    Ok(())
sol_lv = integ.solve_ivp(&lv, 0.0, 15.0, &[10.0, 5.0]?, rtol=1e-9, atol=1e-11, max_step=0.5, first_step=0.05)?
v0 = 1.0 * 10.0 - 3.0 * math.log(10.0)? + 1.0 * 5.0 - 1.5 * math.log(5.0)?
last_i = len(sol_lv.t) - 1
x_end = sol_lv.y[0][last_i]
p_end = sol_lv.y[1][last_i]
v1 = 1.0 * x_end - 3.0 * math.log(x_end)? + 1.0 * p_end - 1.5 * math.log(p_end)?
print(close(v1, v0, rel=1e-6), sol_lv.steps >= 30 and sol_lv.jacobian_evaluations == 0 and sol_lv.lu_decompositions == 0)?

# 4. Errors: max_steps -> Unconverged, callback E propagation, resized dydt -> Domain, bad t_eval -> Domain
mut errs_ok = True
match integ.solve_ivp(&osc, 0.0, 100.0, &[1.0, 0.0]?, max_steps=3):
    case Err(NumericError.Unconverged(rep)):
        if rep.iterations != 3 or len(rep.x) != 2:
            errs_ok = False
    case _:
        errs_ok = False
fail_rhs = def(_t: f64, _y: &list[f64], out: &mut list[f64]) -> Result[(), MathError]:
    out[0] = math.log(-1.0)?
    Ok(())
match integ.solve_ivp(&fail_rhs, 0.0, 1.0, &[1.0]?):
    case Err(MathError.Domain):
        pass
    case _:
        errs_ok = False
shrink_rhs = def(_t: f64, _y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out.clear()
    Ok(())
match integ.solve_ivp(&shrink_rhs, 0.0, 1.0, &[1.0]?):
    case Err(NumericError.Domain):
        pass
    case _:
        errs_ok = False
bad_te = [0.5, 0.2]?
out_te = [0.0, 2.0]?
print(errs_ok, integ.solve_ivp(&decay, 0.0, 1.0, &[1.0]?, t_eval=Some(&bad_te[:])).is_err(), integ.solve_ivp(&decay, 0.0, 1.0, &[1.0]?, t_eval=Some(&out_te[:])).is_err())?
"#,
        "True True True\nTrue True\nTrue True\nTrue True True",
    );
}

#[test]
fn milestone3_solve_ivp_radau_stiff_with_linalg_engine() {
    native_linalg(
        r#"
# 1. Hairer's Robertson stiff chemical kinetics problem on [0, 1e5]
# Certified at t = 40:  y1 = 0.71582706871936, y2 = 9.18553476e-6, y3 = 0.28416374574588
# Certified at t = 1e5: y1 = 0.01786592114212, y2 = 7.274751e-8,   y3 = 0.98213400611037
rob_rhs = def(_t: f64, y: &list[f64], dydt: &mut list[f64]) -> Result[(), NumericError]:
    dydt[0] = -0.04 * y[0] + 1.0e4 * y[1] * y[2]
    dydt[1] = 0.04 * y[0] - 1.0e4 * y[1] * y[2] - 3.0e7 * y[1] * y[1]
    dydt[2] = 3.0e7 * y[1] * y[1]
    Ok(())
rob_jac = def(_t: f64, y: &list[f64], j: &mut la.Matrix) -> Result[(), la.LinalgError]:
    j.set(0, 0, -0.04)?
    j.set(0, 1, 1.0e4 * y[2])?
    j.set(0, 2, 1.0e4 * y[1])?
    j.set(1, 0, 0.04)?
    j.set(1, 1, -1.0e4 * y[2] - 6.0e7 * y[1])?
    j.set(1, 2, -1.0e4 * y[1])?
    j.set(2, 0, 0.0)?
    j.set(2, 1, 6.0e7 * y[1])?
    j.set(2, 2, 0.0)?
    Ok(())
rob_te = [0.0, 0.4, 4.0, 40.0, 400.0, 4000.0, 40000.0, 1.0e5]?
sol_fd = integ.solve_ivp_radau(&rob_rhs, 0.0, 1.0e5, &[1.0, 0.0, 0.0]?, rtol=1e-7, atol=1e-11, t_eval=Some(&rob_te[:]))?
sol_an = integ.solve_ivp_radau_jac(&rob_rhs, &rob_jac, 0.0, 1.0e5, &[1.0, 0.0, 0.0]?, rtol=1e-7, atol=1e-11, t_eval=Some(&rob_te[:]))?
mass_fd = sol_fd.y[0][7] + sol_fd.y[1][7] + sol_fd.y[2][7]
mass_an = sol_an.y[0][7] + sol_an.y[1][7] + sol_an.y[2][7]
print(close(sol_fd.y[0][3], 0.71582706871936, rel=1e-4) and close(sol_fd.y[0][7], 0.01786592114212, rel=1e-4), close(sol_fd.y[1][7], 7.274751e-8, rel=1e-4), close(mass_fd, 1.0, rel=1e-12))?
print(close(sol_an.y[0][7], 0.01786592114212, rel=1e-4), close(sol_an.y[2][7], 0.98213400611037, rel=1e-4), close(mass_an, 1.0, rel=1e-12))?
print(sol_an.steps < 500, sol_an.jacobian_evaluations > 0, sol_an.lu_decompositions > 0)?

# 2. Stiff linear ODE with exact closed-form solution: y' = -1000*y + 3000 - 2000*exp(-t), y(0) = 0
stiff_lin = def(t: f64, y: &list[f64], dydt: &mut list[f64]) -> Result[(), MathError]:
    dydt[0] = -1000.0 * y[0] + 3000.0 - 2000.0 * math.exp(-t)?
    Ok(())
sol_sl = integ.solve_ivp_radau(&stiff_lin, 0.0, 5.0, &[0.0]?, rtol=1e-8, atol=1e-10)?
y_sl = sol_sl.y[0][len(sol_sl.t) - 1]
exact_sl = 3.0 - (2000.0 / 999.0) * math.exp(-5.0)? - (997.0 / 999.0) * math.exp(-5000.0)?
print(close(y_sl, exact_sl, rel=1e-6), sol_sl.steps < 250)?

# 3. Hairer's stiff Van der Pol oscillator (mu = 1000) on [0, 3000]
vdp_rhs = def(_t: f64, y: &list[f64], dydt: &mut list[f64]) -> Result[(), NumericError]:
    dydt[0] = y[1]
    dydt[1] = 1000.0 * (1.0 - y[0] * y[0]) * y[1] - y[0]
    Ok(())
sol_vdp = integ.solve_ivp_radau(&vdp_rhs, 0.0, 3000.0, &[2.0, 0.0]?, rtol=1e-6, atol=1e-9)?
vdp_last = len(sol_vdp.t) - 1
print(sol_vdp.steps < 3000, sol_vdp.y[0][vdp_last].fabs() <= 2.1 and sol_vdp.y[0][vdp_last] < -1.0)?

# 4. Backward stiff integration (rapid exponential decay)
bwd_rhs = def(_t: f64, y: &list[f64], dydt: &mut list[f64]) -> Result[(), NumericError]:
    dydt[0] = 50.0 * y[0]
    Ok(())
sol_sbwd = integ.solve_ivp_radau(&bwd_rhs, 1.0, 0.0, &[1.0]?, rtol=1e-7, atol=1e-10)?
print(close(sol_sbwd.y[0][len(sol_sbwd.t) - 1], math.exp(-50.0)?, rel=1e-4, abs_tol=1e-11))?
"#,
        "True True True\nTrue True True\nTrue True True\nTrue True\nTrue True\nTrue",
    );
}

#[test]
fn milestone3_linprog_simplex_and_errors_with_linalg_engine() {
    native_linalg(
        r#"
# 1. Classic 2D inequality LP: min -x - 2y s.t. x + y <= 4, x <= 2, y <= 3, x, y >= 0
# Optimum: x = 1, y = 3, fun = -7, slack = [0, 1, 0]
a1 = la.matrix(3, 2, &[1.0, 1.0, 1.0, 0.0, 0.0, 1.0]?)?
b1 = [4.0, 2.0, 3.0]?
r1 = opt.linprog(&[-1.0, -2.0]?, a_ub=Some(&a1), b_ub=Some(&b1[:]))?
print(close(r1.x[0], 1.0, rel=1e-8) and close(r1.x[1], 3.0, rel=1e-8), close(r1.fun, -7.0, rel=1e-8), close(r1.slack[0], 0.0, abs_tol=1e-8) and close(r1.slack[1], 1.0, rel=1e-8))?

# 2. Mixed a_ub + a_eq + negative RHS + boxed/free/upper-only/fixed bounds
# min 2x0 - 3x1 + x2 - x3
# s.t. x0 + x1 <= 6, -x0 - x1 <= -2 (i.e. x0 + x1 >= 2), x1 + x2 = 4, x3 fixed at 3
# bounds: x0 in [-1, 5], x1 in [-inf, 4], x2 free (-inf, +inf), x3 in [3, 3]
# Since x1 + x2 = 4 => x2 = 4 - x1, obj = 2x0 - 4x1 + 4 - 3 = 2x0 - 4x1 + 1.
# Want min x0 and max x1: x1 = 4, x0 >= 2 - 4 = -2 & x0 >= -1 => x0 = -1, x2 = 0, x3 = 3, fun = -2 - 16 + 1 = -17.
a2_ub = la.matrix(2, 4, &[1.0, 1.0, 0.0, 0.0, -1.0, -1.0, 0.0, 0.0]?)?
b2_ub = [6.0, -2.0]?
a2_eq = la.matrix(1, 4, &[0.0, 1.0, 1.0, 0.0]?)?
b2_eq = [4.0]?
lo2 = [-1.0, -f64.INF, -f64.INF, 3.0]?
hi2 = [5.0, 4.0, f64.INF, 3.0]?
r2 = opt.linprog(&[2.0, -3.0, 1.0, -1.0]?, a_ub=Some(&a2_ub), b_ub=Some(&b2_ub[:]), a_eq=Some(&a2_eq), b_eq=Some(&b2_eq[:]), lower=Some(&lo2[:]), upper=Some(&hi2[:]))?
print(close(r2.x[0], -1.0, rel=1e-8) and close(r2.x[1], 4.0, rel=1e-8) and close(r2.x[2], 0.0, abs_tol=1e-8) and close(r2.x[3], 3.0, rel=1e-8), close(r2.fun, -17.0, rel=1e-8), r2.residual[0].fabs() < 1e-8)?

# 3. Beale's famous cycling LP (tests Bland anti-cycling; exact optimum = -1.25 at x = [1, 0, 1, 0])
# min -0.75 x0 + 20 x1 - 0.5 x2 + 6 x3
# s.t. 0.25 x0 - 8 x1 - x2 + 9 x3 <= 0
#      0.5  x0 - 12 x1 - 0.5 x2 + 3 x3 <= 0
#      x2 <= 1, x >= 0
a_beale = la.matrix(3, 4, &[0.25, -8.0, -1.0, 9.0, 0.5, -12.0, -0.5, 3.0, 0.0, 0.0, 1.0, 0.0]?)?
b_beale = [0.0, 0.0, 1.0]?
r_beale = opt.linprog(&[-0.75, 20.0, -0.5, 6.0]?, a_ub=Some(&a_beale), b_ub=Some(&b_beale[:]))?
print(close(r_beale.fun, -1.25, rel=1e-7), close(r_beale.x[0], 1.0, rel=1e-7) and close(r_beale.x[2], 1.0, rel=1e-7))?

# 4. Redundant equality constraints
a_red = la.matrix(2, 2, &[1.0, 1.0, 2.0, 2.0]?)?
b_red = [3.0, 6.0]?
r_red = opt.linprog(&[1.0, 2.0]?, a_eq=Some(&a_red), b_eq=Some(&b_red[:]))?
print(close(r_red.x[0], 3.0, rel=1e-8) and close(r_red.x[1], 0.0, abs_tol=1e-8), close(r_red.fun, 3.0, rel=1e-8))?

# 5. Box-only LP + Infeasible, Unbounded, and Domain/NonFinite error variants
box_lo = [1.0, -2.0]?
box_hi = [4.0, 5.0]?
lp_box = opt.linprog(&[2.0, -3.0]?, lower=Some(&box_lo[:]), upper=Some(&box_hi[:]))?
print(close(lp_box.x[0], 1.0) and close(lp_box.x[1], 5.0), close(lp_box.fun, -13.0), lp_box.iterations == 0)?
a_inf = la.matrix(2, 2, &[1.0, 1.0, -1.0, -1.0]?)?
b_inf = [1.0, -3.0]?
a_unb = la.matrix(1, 2, &[1.0, -1.0]?)?
b_unb = [1.0]?
mut lp_errs = True
match opt.linprog(&[1.0, 1.0]?, a_ub=Some(&a_inf), b_ub=Some(&b_inf[:])):
    case Err(NumericError.Infeasible):
        pass
    case _:
        lp_errs = False
match opt.linprog(&[-1.0, -1.0]?, a_ub=Some(&a_unb), b_ub=Some(&b_unb[:])):
    case Err(NumericError.Unbounded):
        pass
    case _:
        lp_errs = False
match opt.linprog(&[1.0, 1.0]?, a_ub=Some(&a_unb)):
    case Err(NumericError.Domain):
        pass
    case _:
        lp_errs = False
match opt.linprog(&[f64.NAN]?):
    case Err(NumericError.NonFinite):
        pass
    case _:
        lp_errs = False
print(lp_errs)?
"#,
        "True True True\nTrue True True\nTrue True\nTrue True\nTrue True True\nTrue",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn milestone3_allocation_denial() {
    native(
        r#"
cs = [Complex(1.0, 0.0), Complex(2.0, 0.0), Complex(3.0, 0.0), Complex(4.0, 0.0)]?
rs = [1.0, 2.0, 3.0, 4.0]?
y0_a = [1.0]?
rhs = def(_t: f64, y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = -y[0]
    Ok(())
mut denied = True
print("__test_fail_allocations_after_0__")?
match fft.fft(&cs):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_fail_allocations_after_0__")?
match fft.ifft(&cs):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_fail_allocations_after_0__")?
match fft.rfft(&rs):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_fail_allocations_after_0__")?
match fft.irfft(&cs):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_fail_allocations_after_0__")?
match fft.fftfreq(4):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_fail_allocations_after_0__")?
match fft.rfftfreq(4):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_fail_allocations_after_0__")?
match integ.solve_ivp(&rhs, 0.0, 1.0, &y0_a):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_restore_allocations__")?
print(denied)?
"#,
        "True",
    );

    native_linalg(
        r#"
y0_b = [1.0]?
c2_b = [-1.0, -2.0]?
rhs = def(_t: f64, y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = -y[0]
    Ok(())
jac = def(_t: f64, _y: &list[f64], j: &mut la.Matrix) -> Result[(), la.LinalgError]:
    j.set(0, 0, -1.0)?
    Ok(())
a = la.matrix(1, 2, &[1.0, 1.0]?)?
b = [2.0]?
mut denied = True
print("__test_fail_allocations_after_0__")?
match integ.solve_ivp_radau(&rhs, 0.0, 1.0, &y0_b):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_fail_allocations_after_0__")?
match integ.solve_ivp_radau_jac(&rhs, &jac, 0.0, 1.0, &y0_b):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_fail_allocations_after_0__")?
match opt.linprog(&c2_b):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_fail_allocations_after_0__")?
match opt.linprog(&c2_b, a_ub=Some(&a), b_ub=Some(&b[:])):
    case Err(NumericError.Allocation(_)):
        pass
    case _:
        denied = False
print("__test_restore_allocations__")?
print(denied)?
"#,
        "True",
    );
}

#[test]
fn milestone3_round1_regressions_pure() {
    native(
        r#"
# 1. DT1: max_step = -f64.INF -> NonFinite; max_step = -1.0 -> Domain
zero_rhs = def(_t: f64, _y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = 0.0
    Ok(())
mut dt1_ok = True
match integ.solve_ivp(&zero_rhs, 0.0, 1.0, &[1.0]?, max_step=-f64.INF):
    case Err(NumericError.NonFinite):
        pass
    case _:
        dt1_ok = False
match integ.solve_ivp(&zero_rhs, 0.0, 1.0, &[1.0]?, max_step=-1.0):
    case Err(NumericError.Domain):
        pass
    case _:
        dt1_ok = False

# 2. D1: t1 - t0 overflows f64 ([-1.5e308, 1.5e308]) terminates cleanly without hanging
sol_huge = integ.solve_ivp(&zero_rhs, -1.5e308, 1.5e308, &[1.0]?)?
d1_ok = sol_huge.y[0][len(sol_huge.t) - 1] == 1.0 and sol_huge.t[len(sol_huge.t) - 1] == 1.5e308

# 3. D2: subnormal first_step rejection terminates with Unconverged (no infinite loop)
steep_rhs = def(t: f64, _y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = 100000.0 if t > 0.0 else 0.0
    Ok(())
mut d2_ok = False
match integ.solve_ivp(&steep_rhs, 0.0, 1e-315, &[0.0]?, atol=1e-321, first_step=5e-324):
    case Err(NumericError.Unconverged(_)):
        d2_ok = True
    case _:
        pass

# 4. D3: dense output interpolation overflow returns Err(NumericError.Overflow)
ovf_rhs = def(t: f64, _y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = 0.08e308 * (1.0 - 2.0 * t)
    Ok(())
te_half = [0.5]?
mut d3_ok = False
match integ.solve_ivp(&ovf_rhs, 0.0, 1.0, &[1.78e308]?, first_step=1.0, t_eval=Some(&te_half[:])):
    case Err(NumericError.Overflow):
        d3_ok = True
    case _:
        pass

# 5. D4: strict right-endpoint domain boundary (no 1-ULP overshoot past t1)
edge_rhs = def(t: f64, _y: &list[f64], out: &mut list[f64]) -> Result[(), MathError]:
    out[0] = 0.001 * math.sqrt(0.2 - t)?
    Ok(())
sol_edge = integ.solve_ivp(&edge_rhs, -0.1, 0.2, &[1.0]?, rtol=1e-6, atol=1e-9)?
d4_ok = sol_edge.t[len(sol_edge.t) - 1] == 0.2 and sol_edge.y[0][len(sol_edge.t) - 1] > 1.0

# 6. Large-horizon transient [0, 1e15] needs tiny steps near t=0 (would fail old max(|t|,|t1|) min_step)
# Exact solution of y' = -y / (1 + t^2), y(0) = 1 is y(t) = exp(-atan(t)) -> exp(-pi/2)
decay_t = def(t: f64, y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = -y[0] / (1.0 + t * t)
    Ok(())
sol_long = integ.solve_ivp(&decay_t, 0.0, 1e15, &[1.0]?, rtol=1e-6, atol=1e-10)?
long_ok = sol_long.t[len(sol_long.t) - 1] == 1e15 and close(sol_long.y[0][len(sol_long.t) - 1], math.exp(-0.5 * f64.PI)?, rel=1e-4)

# 7. FFT NB: rfft vs naive DFT on even (10) & odd (9) real signals + fftfreq overflow/domain
mut rfft_dft_ok = True
r_lens = [9, 10]?
for lp in &r_lens:
    n = *lp
    mut rx: list[f64] = []?
    for k in range(n):
        rx.append((f64(k) * 0.73 + 0.2).cos() - 0.3 * (f64(k) * 1.19).sin())?
    got = fft.rfft(&rx)?
    for k in range((n // 2) + 1):
        mut re = 0.0
        mut im = 0.0
        for j in range(n):
            ang = -2.0 * f64.PI * f64(k) * f64(j) / f64(n)
            re = re + rx[j] * ang.cos()
            im = im + rx[j] * ang.sin()
        if not close(got[k].re, re, rel=1e-11, abs_tol=1e-11) or not close(got[k].im, im, rel=1e-11, abs_tol=1e-11):
            rfft_dft_ok = False
mut fft_err_ok = True
match fft.fftfreq(4, d=1e-310):
    case Err(NumericError.Overflow):
        pass
    case _:
        fft_err_ok = False
match fft.rfftfreq(4, d=-1.0):
    case Err(NumericError.Domain):
        pass
    case _:
        fft_err_ok = False
match fft.irfft(&[Complex(1.0, 0.0), Complex(2.0, 0.0)]?, n=Some(5)):
    case Err(NumericError.Domain):
        pass
    case _:
        fft_err_ok = False

print(dt1_ok, d1_ok, d2_ok, d3_ok, d4_ok, long_ok, rfft_dft_ok, fft_err_ok)?
"#,
        "True True True True True True True True",
    );
}

#[test]
fn milestone3_round1_regressions_radau_and_linprog() {
    native_linalg(
        r#"
# 1. R1 & DT1 & D4 on Radau: [-1.5e308, 1.5e308], max_step=-inf, strict endpoint
zero_rhs = def(_t: f64, _y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = 0.0
    Ok(())
sol_rhuge = integ.solve_ivp_radau(&zero_rhs, -1.5e308, 1.5e308, &[1.0]?)?
r1_ok = sol_rhuge.y[0][len(sol_rhuge.t) - 1] == 1.0 and sol_rhuge.t[len(sol_rhuge.t) - 1] == 1.5e308
mut r_err_ok = True
match integ.solve_ivp_radau(&zero_rhs, 0.0, 1.0, &[1.0]?, max_step=-f64.INF):
    case Err(NumericError.NonFinite):
        pass
    case _:
        r_err_ok = False
edge_rhs = def(t: f64, _y: &list[f64], out: &mut list[f64]) -> Result[(), MathError]:
    out[0] = 0.001 * math.sqrt(0.2 - t)?
    Ok(())
sol_redge = integ.solve_ivp_radau(&edge_rhs, -0.1, 0.2, &[1.0]?, rtol=1e-6, atol=1e-9)?
r_edge_ok = sol_redge.t[len(sol_redge.t) - 1] == 0.2 and sol_redge.y[0][len(sol_redge.t) - 1] > 1.0

# 2. R2: Stiff-onset ODE where Jacobian was reused with rate <= 0.001, then must refresh
onset_rhs = def(t: f64, y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    drive = 1e8 * (t - 0.5) * (t - 0.5) if t > 0.5 else 0.0
    out[0] = -1e10 * t * y[0] + drive
    Ok(())
sol_onset = integ.solve_ivp_radau(&onset_rhs, 0.0, 1.0, &[0.0]?, first_step=0.5, rtol=1e-5, atol=1e-8)?
r2_ok = sol_onset.t[len(sol_onset.t) - 1] == 1.0 and sol_onset.steps > 0

# 3. DT3: Radau callback EF/EJ propagation, nonfinite Jacobian, max_steps, nonzero backward stiff
fail_rhs = def(_t: f64, _y: &list[f64], out: &mut list[f64]) -> Result[(), MathError]:
    out[0] = math.log(-1.0)?
    Ok(())
ok_jac = def(_t: f64, _y: &list[f64], j: &mut la.Matrix) -> Result[(), la.LinalgError]:
    j.set(0, 0, -1.0)?
    Ok(())
fail_jac = def(_t: f64, _y: &list[f64], j: &mut la.Matrix) -> Result[(), la.LinalgError]:
    j.set(5, 5, 0.0)?
    Ok(())
nan_jac = def(_t: f64, _y: &list[f64], j: &mut la.Matrix) -> Result[(), la.LinalgError]:
    j.set(0, 0, f64.NAN)?
    Ok(())
mut dt3_ok = True
match integ.solve_ivp_radau_jac(&fail_rhs, &ok_jac, 0.0, 1.0, &[1.0]?):
    case Err(MathError.Domain):
        pass
    case _:
        dt3_ok = False
match integ.solve_ivp_radau_jac(&zero_rhs, &fail_jac, 0.0, 1.0, &[1.0]?):
    case Err(la.LinalgError.Bounds):
        pass
    case _:
        dt3_ok = False
match integ.solve_ivp_radau_jac(&zero_rhs, &nan_jac, 0.0, 1.0, &[1.0]?):
    case Err(la.LinalgError.NonFinite):
        pass
    case _:
        dt3_ok = False
stiff_long = def(_t: f64, y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = -y[0]
    Ok(())
sol_rlong = integ.solve_ivp_radau(&stiff_long, 0.0, 1e15, &[1.0]?, rtol=1e-6, atol=1e-10)?
if sol_rlong.t[len(sol_rlong.t) - 1] != 1e15 or sol_rlong.y[0][len(sol_rlong.t) - 1].fabs() > 1e-9:
    dt3_ok = False
osc = def(_t: f64, y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = y[1]
    out[1] = -y[0]
    Ok(())
match integ.solve_ivp_radau(&osc, 0.0, 50.0, &[1.0, 0.0]?, max_steps=2):
    case Err(NumericError.Unconverged(rep)):
        if rep.iterations != 2 or len(rep.x) != 2:
            dt3_ok = False
    case _:
        dt3_ok = False
bwd2_rhs = def(_t: f64, y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = 2.0 * y[0]
    Ok(())
sol_bwd2 = integ.solve_ivp_radau(&bwd2_rhs, 1.0, 0.0, &[1.0]?, rtol=1e-8, atol=1e-11)?
bwd2_ok = close(sol_bwd2.y[0][len(sol_bwd2.t) - 1], math.exp(-2.0)?, rel=1e-6)

print(r1_ok, r_err_ok, r_edge_ok, r2_ok, dt3_ok, bwd2_ok)?
"#,
        "True True True True True True",
    );

    native_linalg(
        r#"
# 4. L1: tight tol=1e-13 without Harris tol_feas floor violation
a_l1 = la.matrix(3, 2, &[1.0, 1.0, 1.0, 0.0, 0.0, 1.0]?)?
b_l1 = [4.0, 2.0, 3.0]?
r_l1 = opt.linprog(&[-1.0, -2.0]?, a_ub=Some(&a_l1), b_ub=Some(&b_l1[:]), tol=1e-13)?
l1_ok = close(r_l1.x[0], 1.0, rel=1e-11) and close(r_l1.x[1], 3.0, rel=1e-11) and close(r_l1.fun, -7.0, rel=1e-11)

# 5. L2: Infeasible row alongside huge RHS row and unbounded variable -> Infeasible (not Unbounded)
a_l2 = la.matrix(3, 3, &[0.0, 1.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0]?)?
b_l2 = [1e10, 1.0, -2.0]?
mut l2_ok = False
match opt.linprog(&[0.0, 0.0, -1.0]?, a_ub=Some(&a_l2), b_ub=Some(&b_l2[:])):
    case Err(NumericError.Infeasible):
        l2_ok = True
    case _:
        pass

# 6. L3: Small-scale A (1e-15), small-scale c (-1e-10), and small-scale Phase I equality (1e-10)
a_l3a = la.matrix(1, 1, &[1e-15]?)?
b_l3a = [1e-15]?
r_l3a = opt.linprog(&[-1.0]?, a_ub=Some(&a_l3a), b_ub=Some(&b_l3a[:]))?
a_l3b = la.matrix(1, 1, &[1.0]?)?
b_l3b = [10.0]?
r_l3b = opt.linprog(&[-1e-10]?, a_ub=Some(&a_l3b), b_ub=Some(&b_l3b[:]))?
a_l3c = la.matrix(1, 1, &[1e-10]?)?
b_l3c = [1e-5]?
r_l3c = opt.linprog(&[1.0]?, a_eq=Some(&a_l3c), b_eq=Some(&b_l3c[:]))?
l3_ok = close(r_l3a.x[0], 1.0, rel=1e-8) and close(r_l3b.x[0], 10.0, rel=1e-8) and close(r_l3c.x[0], 1e5, rel=1e-8)

# 7. L4 & L5: Ratio overflow and basis solve overflow both return NumericError.Overflow
a_l4 = la.matrix(1, 1, &[1e-5]?)?
b_l4 = [1e308]?
a_l5 = la.matrix(1, 1, &[1e-200]?)?
b_l5 = [1e200]?
mut l45_ok = True
match opt.linprog(&[-1.0]?, a_ub=Some(&a_l4), b_ub=Some(&b_l4[:])):
    case Err(NumericError.Overflow):
        pass
    case _:
        l45_ok = False
match opt.linprog(&[1.0]?, a_eq=Some(&a_l5), b_eq=Some(&b_l5[:])):
    case Err(NumericError.Overflow):
        pass
    case _:
        l45_ok = False

# 8. Linprog NBs: max_iterations Unconverged, all-fixed feasible/infeasible, >25-pivot eta refactor
mut nb_ok = True
match opt.linprog(&[-1.0, -2.0]?, a_ub=Some(&a_l1), b_ub=Some(&b_l1[:]), max_iterations=1):
    case Err(NumericError.Unconverged(rep)):
        if rep.iterations != 1 or len(rep.x) != 2:
            nb_ok = False
    case _:
        nb_ok = False
fix_b = [1.0, 2.0]?
r_fix = opt.linprog(&[3.0, 4.0]?, a_ub=Some(&a_l1), b_ub=Some(&b_l1[:]), lower=Some(&fix_b[:]), upper=Some(&fix_b[:]))?
if not close(r_fix.fun, 11.0, rel=1e-12) or r_fix.iterations != 0:
    nb_ok = False
fix_bad = [3.0, 3.0]?
match opt.linprog(&[3.0, 4.0]?, a_ub=Some(&a_l1), b_ub=Some(&b_l1[:]), lower=Some(&fix_bad[:]), upper=Some(&fix_bad[:])):
    case Err(NumericError.Infeasible):
        pass
    case _:
        nb_ok = False

# 30-variable LP forcing >= 30 pivots (crossing LP_ETA_LIMIT = 25)
mut a30 = la.zeros(30, 30)?
mut b30: list[f64] = []?
mut c30: list[f64] = []?
for i in range(30):
    a30.set(i, i, 1.0)?
    if i > 0:
        a30.set(i, i - 1, 0.1)?
    b30.append(1.0 + 0.1 * f64(i))?
    c30.append(-1.0 - 0.01 * f64(i))?
r30 = opt.linprog(&c30, a_ub=Some(&a30), b_ub=Some(&b30[:]))?
eta_ok = r30.iterations >= 30 and len(r30.x) == 30 and r30.fun < -50.0

print(l1_ok, l2_ok, l3_ok, l45_ok, nb_ok, eta_ok)?
"#,
        "True True True True True True",
    );
}

#[test]
fn milestone3_round2_regressions() {
    native(
        r#"
# 1. ODE-1 (DOPRI5): unreconciled h != t_new - t at large |t| (t0 = 1e16)
unit_rhs = def(_t: f64, _y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = 1.0
    Ok(())
sol_16 = integ.solve_ivp(&unit_rhs, 1e16, 1e16 + 1000.0, &[0.0]?, rtol=1e-12, atol=1e-12)?
te_16 = [1e16 + 20.0, 1e16 + 22.0, 1e16 + 2200.0]?
sol_16b = integ.solve_ivp(&unit_rhs, 1e16, 1e16 + 2200.0, &[0.0]?, rtol=1e-12, atol=1e-12, max_step=22.9, t_eval=Some(&te_16[:]))?
ok1 = close(sol_16.y[0][len(sol_16.t) - 1], 1000.0, rel=1e-12)
ok2 = close(sol_16b.y[0][0], 20.0, rel=1e-12) and close(sol_16b.y[0][1], 22.0, rel=1e-12) and close(sol_16b.y[0][2], 2200.0, rel=1e-12)
print(ok1, ok2)?
"#,
        "True True",
    );

    native_linalg(
        r#"
# 2. ODE-1 (Radau): large |t| step reconciliation (t0 = 1e16)
unit_rhs = def(_t: f64, _y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = 1.0
    Ok(())
sol_r16 = integ.solve_ivp_radau(&unit_rhs, 1e16, 1e16 + 2200.0, &[0.0]?, rtol=1e-12, atol=1e-12, max_step=22.9)?
r16_ok = close(sol_r16.y[0][len(sol_r16.t) - 1], 2200.0, rel=1e-12)

# 3. ODE-2 (Radau): rapidly dropping stiffness must NOT lock in stale J via k == 0 convergence
# y'(t) = -1e21 / (1 + exp(1000 * (t - 0.5))) * y + 1.0, y(0) = 0 -> y(1) ~= 0.45798
drop_rhs = def(t: f64, y: &list[f64], out: &mut list[f64]) -> Result[(), MathError]:
    arg = 1000.0 * (t - 0.5)
    g = if arg > 700.0:
        0.0
    elif arg < -700.0:
        1e21
    else:
        1e21 / (1.0 + math.exp(arg)?)
    out[0] = -g * y[0] + 1.0
    Ok(())
sol_drop = integ.solve_ivp_radau(&drop_rhs, 0.0, 1.0, &[0.0]?, rtol=1e-3, atol=1e-6, max_step=0.05)?
y_drop = sol_drop.y[0][len(sol_drop.t) - 1]
drop_ok = close(y_drop, 0.45797875, rel=0.05) and sol_drop.jacobian_evaluations > 1

# 4. LP-1: mixed-scale constraints (1a: -1e12 & 1, 1b: Phase I, 1c: upper bound, 1d: both blocking)
a1a = la.matrix(2, 1, &[-1e12, 1.0]?)?
b1a = [1.0, 1.0]?
r1a = opt.linprog(&[-1.0]?, a_ub=Some(&a1a), b_ub=Some(&b1a[:]))?
a1b = la.matrix(2, 1, &[-1e12, -1.0]?)?
b1b = [1.0, -1.0]?
r1b = opt.linprog(&[1.0]?, a_ub=Some(&a1b), b_ub=Some(&b1b[:]))?
u1c = [2.0]?
r1c = opt.linprog(&[-1.0]?, a_ub=Some(&a1a), b_ub=Some(&b1a[:]), upper=Some(&u1c[:]))?
a1d = la.matrix(2, 1, &[1e12, 1.0]?)?
b1d = [1e13, 1.0]?
r1d = opt.linprog(&[-1.0]?, a_ub=Some(&a1d), b_ub=Some(&b1d[:]))?
lp1_ok = close(r1a.x[0], 1.0, rel=1e-9) and close(r1b.x[0], 1.0, rel=1e-9) and close(r1c.x[0], 1.0, rel=1e-9) and close(r1d.x[0], 1.0, rel=1e-9)

# 5. LP-2: wide cost scale [-1e14, -1.0] on decoupled constraints (bounded & unbounded)
a2a = la.matrix(2, 2, &[1.0, 0.0, 0.0, 1.0]?)?
b2a = [1.0, 1.0]?
r2a = opt.linprog(&[-1e14, -1.0]?, a_ub=Some(&a2a), b_ub=Some(&b2a[:]))?
a2b = la.matrix(2, 2, &[1.0, 0.0, 0.0, -1.0]?)?
mut lp2_unb = False
match opt.linprog(&[-1e14, -1.0]?, a_ub=Some(&a2b), b_ub=Some(&b2a[:])):
    case Err(NumericError.Unbounded):
        lp2_unb = True
    case _:
        pass
lp2_ok = close(r2a.x[0], 1.0, rel=1e-9) and close(r2a.x[1], 1.0, rel=1e-9) and lp2_unb

# 6. LP-3: artificial cleanup and Phase II zero-bounded leftover artificials
a3 = la.matrix(2, 3, &[1e-5, -2e6, 0.0, 0.0, -1.0, -0.5]?)?
b3 = [1.0, 0.0]?
r3a = opt.linprog(&[0.0, 0.0, -1.0]?, a_eq=Some(&a3), b_eq=Some(&b3[:]))?
u3b = [f64.INF, f64.INF, 10.0]?
r3b = opt.linprog(&[0.0, 0.0, -1.0]?, a_eq=Some(&a3), b_eq=Some(&b3[:]), upper=Some(&u3b[:]))?
lp3_ok = close(r3a.x[0], 1e5, rel=1e-8) and r3a.x[1].fabs() < 1e-8 and r3a.x[2].fabs() < 1e-8 and close(r3b.x[0], 1e5, rel=1e-8) and r3b.x[2].fabs() < 1e-8

print(r16_ok, drop_ok, lp1_ok, lp2_ok, lp3_ok)?
"#,
        "True True True True True",
    );

    native_linalg(
        r#"
# Round 3 linprog regressions:
# 1. R3-LP1: BTRAN rounding noise on zero-cost column must not cause false Unbounded
a_r3_1 = la.matrix(3, 4, &[7.0, -1.0, 5.0, 0.0, 1.0, 3.0, -15.0, 0.0, 0.0, 0.0, 1.0, -1.0]?)?
b_r3_1 = [7.0, 1.0, 1.0]?
r_r3_1 = opt.linprog(&[1.0, 0.0, 0.0, 0.0]?, a_eq=Some(&a_r3_1), b_eq=Some(&b_r3_1[:]))?
r3_1_ok = close(r_r3_1.fun, 1.0, rel=1e-9) and close(r_r3_1.x[0], 1.0, rel=1e-9)

# 2. R3-LP2: Relative tol_piv rejects LU noise on large d_inf -> Unbounded (not Singular)
eps0 = 5.0 / 33554432.0
a_r3_2 = la.matrix(3, 4, &[1.0, 15.0, -35.0, 0.0, 0.0, 3.0, -7.0, 0.0, 0.0, -3.0, 7.0 + eps0, -1.0]?)?
b_r3_2 = [1.0, 0.0, 3.0 * eps0]?
mut r3_2_ok = False
match opt.linprog(&[0.0, 0.0, 0.0, -1.0]?, a_eq=Some(&a_r3_2), b_eq=Some(&b_r3_2[:])):
    case Err(NumericError.Unbounded):
        r3_2_ok = True
    case _:
        pass

# 3. R3-LP3: Shifted variable with large |lo| and small hi ([-1e9, 0.0]) at upper bound
a_r3_3 = la.matrix(1, 1, &[0.7]?)?
b_r3_3 = [0.0]?
lo_r3_3 = [-1e9]?
hi_r3_3 = [0.0]?
r_r3_3 = opt.linprog(&[1.0]?, a_eq=Some(&a_r3_3), b_eq=Some(&b_r3_3[:]), lower=Some(&lo_r3_3[:]), upper=Some(&hi_r3_3[:]))?
r3_3_ok = r_r3_3.x[0].fabs() < 1e-9 and r_r3_3.fun.fabs() < 1e-9

print(r3_1_ok, r3_2_ok, r3_3_ok)?
"#,
        "True True True",
    );

    native_linalg(
        r#"
# Round 4 linprog regressions:
# 1. R4-B1a & B1b: Clean cancellation in c_B^T d (unbounded & bounded)
a_r4_1 = la.matrix(2, 3, &[1.0, -1.0, 0.0, 0.0, 1.0, -1.0]?)?
b_r4_1a = [2.0, 1.0]?
c_r4_1 = [-1e10, 1e10 - 10.0, 0.0]?
mut r4_1a_ok = False
match opt.linprog(&c_r4_1, a_eq=Some(&a_r4_1), b_eq=Some(&b_r4_1a[:])):
    case Err(NumericError.Unbounded):
        r4_1a_ok = True
    case _:
        pass
b_r4_1b = [0.0, 0.0]?
u_r4_1b = [f64.INF, f64.INF, 1e9]?
r_r4_1b = opt.linprog(&c_r4_1, a_eq=Some(&a_r4_1), b_eq=Some(&b_r4_1b[:]), upper=Some(&u_r4_1b[:]))?
r4_1b_ok = close(r_r4_1b.fun, -1e10, rel=1e-9) and close(r_r4_1b.x[2], 1e9, rel=1e-9)

# 2. R4-B2a & B2b: Small exact d[i] entries in Phase II and Phase I
a_r4_2a = la.matrix(2, 3, &[2.0, 0.0, -1e-13, 0.0, 2.0, 1.0]?)?
b_r4_2a = [0.0, 2.0]?
r_r4_2a = opt.linprog(&[-1e16, 0.0, 0.0]?, a_eq=Some(&a_r4_2a), b_eq=Some(&b_r4_2a[:]))?
r4_2a_ok = close(r_r4_2a.fun, -1000.0, rel=1e-9) and close(r_r4_2a.x[2], 2.0, rel=1e-9)

a_r4_2b = la.matrix(2, 3, &[2.0, 0.0, 1e-13, 0.0, 2.0, 1.0]?)?
b_r4_2b = [1.0, 5e12]?
u_r4_2b = [0.25, f64.INF, f64.INF]?
r_r4_2b = opt.linprog(&[0.0, 0.0, 0.0]?, a_eq=Some(&a_r4_2b), b_eq=Some(&b_r4_2b[:]), upper=Some(&u_r4_2b[:]))?
r4_2b_ok = close(r_r4_2b.x[0], 0.25, rel=1e-9) and close(r_r4_2b.x[2], 5e12, rel=1e-9)

# 3. R4-B3: Degenerate zero basic variable alongside large basic variable (||y_b||_inf = 1e10)
a_r4_3 = la.matrix(2, 2, &[9.0, 7.0, 4.0, 3.0]?)?
b_r4_3 = [7e10, 3e10]?
r_r4_3 = opt.linprog(&[1.0, 1.0]?, a_eq=Some(&a_r4_3), b_eq=Some(&b_r4_3[:]))?
r4_3_ok = r_r4_3.x[0].fabs() < 1e-9 and close(r_r4_3.x[1], 1e10, rel=1e-9)

print(r4_1a_ok, r4_1b_ok, r4_2a_ok, r4_2b_ok, r4_3_ok)?
"#,
        "True True True True True",
    );

    native_linalg(
        r#"
# Round 5 linprog regressions:
# 1. R5-B1A: Well-conditioned integer LP with LU noise in d[1] -> bounded fun = 1.0 (not Unbounded)
a_r5_1a = la.matrix(3, 4, &[-43.0, 11.0, 11.0, 1.0, -3.0, 5.0, 1.0, 0.0, -21.0, 35.0, 2.0, 0.0]?)?
b_r5_1a = [78.0, 48.0, 331.0]?
r_r5_1a = opt.linprog(&[0.0, 0.0, 1.0, 0.0]?, a_eq=Some(&a_r5_1a), b_eq=Some(&b_r5_1a[:]))?
r5_1a_ok = close(r_r5_1a.fun, 1.0, rel=1e-9) and close(r_r5_1a.x[2], 1.0, rel=1e-9)

# 2. R5-B1B: Exact small blocking entry d[1] = 1e-13 on B = I_2 -> bounded fun = 0.0 (not Unbounded)
a_r5_1b = la.matrix(2, 3, &[1.0, 0.0, -1.0, 0.0, 1.0, 1e-13]?)?
b_r5_1b = [1.0, 1.0]?
r_r5_1b = opt.linprog(&[0.0, 1.0, 0.0]?, a_eq=Some(&a_r5_1b), b_eq=Some(&b_r5_1b[:]))?
r5_1b_ok = r_r5_1b.fun.fabs() < 1e-9 and close(r_r5_1b.x[2], 1e13, rel=1e-9)

# 3. R5-B2: Large negative lower / positive upper bounds straddling 0 without shift cancellation
a_r5_2a = la.matrix(1, 1, &[1.0]?)?
b_r5_2a = [10.0]?
lo_2a = [-1e16]?
hi_2a = [1.0]?
r_r5_2a = opt.linprog(&[-1.0]?, a_ub=Some(&a_r5_2a), b_ub=Some(&b_r5_2a[:]), lower=Some(&lo_2a[:]), upper=Some(&hi_2a[:]))?
b_r5_2b = [1.0]?
hi_2b = [1e16]?
r_r5_2b = opt.linprog(&[0.0]?, a_eq=Some(&a_r5_2a), b_eq=Some(&b_r5_2b[:]), lower=Some(&lo_2a[:]), upper=Some(&hi_2b[:]))?
b_r5_2c = [-1.0]?
hi_2c = [0.0]?
r_r5_2c = opt.linprog(&[0.0]?, a_eq=Some(&a_r5_2a), b_eq=Some(&b_r5_2c[:]), lower=Some(&lo_2a[:]), upper=Some(&hi_2c[:]))?
r5_2_ok = close(r_r5_2a.x[0], 1.0, rel=1e-12) and close(r_r5_2b.x[0], 1.0, rel=1e-12) and close(r_r5_2c.x[0], -1.0, rel=1e-12)

# 4. R5-B3: Cancelling |a_ij * x_j| > f64.MAX in lp_eval_constraints
a_r5_3 = la.matrix(2, 2, &[3e155, -7e155, 3.0, 7.0]?)?
b_r5_3 = [0.0, 1e155]?
r_r5_3 = opt.linprog(&[0.0, 0.0]?, a_eq=Some(&a_r5_3), b_eq=Some(&b_r5_3[:]))?
r5_3_ok = close(r_r5_3.x[0], 1e155 / 6.0, rel=1e-12) and close(r_r5_3.x[1], 1e155 / 14.0, rel=1e-12)

print(r5_1a_ok, r5_1b_ok, r5_2_ok, r5_3_ok)?
"#,
        "True True True True",
    );

    native_linalg(
        r#"
# Round 6 linprog regressions:
# 1. R6-B1A & B1B: Split-variable complementarity when y- is at LP_AT_UPPER
a_r6_1 = la.matrix(2, 2, &[1.0, -0.5, 1.0, 0.0]?)?
b_r6_1a = [-1e20, 10000.0]?
lo_r6_1 = [-1e20, 0.0]?
r_r6_1a = opt.linprog(&[-1.0, 0.0]?, a_ub=Some(&a_r6_1), b_ub=Some(&b_r6_1a[:]), lower=Some(&lo_r6_1[:]))?
b_r6_1b = [-1e20, 8000.0]?
r_r6_1b = opt.linprog(&[-1.0, 0.0]?, a_ub=Some(&a_r6_1), b_ub=Some(&b_r6_1b[:]), lower=Some(&lo_r6_1[:]))?
r6_1_ok = close(r_r6_1a.x[0], 10000.0, rel=1e-9) and close(r_r6_1b.x[0], 8000.0, rel=1e-9)

# 2. R6-B2: Harris tol_feas scaled by row equilibration factor on slacks
a_r6_2 = la.matrix(2, 2, &[1e10, 1e-2, 0.0, 1.0]?)?
b_r6_2 = [0.0, 50.0]?
r_r6_2 = opt.linprog(&[0.0, -1.0]?, a_ub=Some(&a_r6_2), b_ub=Some(&b_r6_2[:]))?
r6_2_ok = r_r6_2.x[0].fabs() < 1e-9 and r_r6_2.x[1].fabs() < 1e-9 and r_r6_2.fun.fabs() < 1e-9

# 3. R6-B3A & B3B: Row equilibration must not underflow tiny a_ij or tiny b_i to 0
a_r6_3a = la.matrix(1, 2, &[1e300, 1e-290]?)?
b_r6_3a = [1.0]?
u_r6_3a = [1e300, f64.INF]?
r_r6_3a = opt.linprog(&[0.0, -1.0]?, a_ub=Some(&a_r6_3a), b_ub=Some(&b_r6_3a[:]), upper=Some(&u_r6_3a[:]))?
a_r6_3b = la.matrix(1, 2, &[1e300, 1.0]?)?
b_r6_3b = [1e-100]?
r_r6_3b = opt.linprog(&[0.0, 0.0]?, a_eq=Some(&a_r6_3b), b_eq=Some(&b_r6_3b[:]), tol=1e-105)?
r_r6_3c = opt.linprog(&[0.0, -1.0]?, a_ub=Some(&a_r6_3b), b_ub=Some(&b_r6_3b[:]))?
r6_3_ok = close(r_r6_3a.x[1], 1e290, rel=1e-9) and close(r_r6_3b.x[1], 1e-100, rel=1e-9) and close(r_r6_3c.x[1], 1e-100, rel=1e-9)

# 4. R6-B4A, B4B, B4C: Rounding-level lp_price tolerance on clean pi^T a_j cancellation
a_r6_4a = la.matrix(2, 3, &[1.0, 0.0, -1.0, 0.0, 1.0, -1.0]?)?
b_r6_4 = [1.0, 1.0]?
c_r6_4 = [1e9, -1e9, -1.0]?
mut r6_4a_ok = False
match opt.linprog(&c_r6_4, a_eq=Some(&a_r6_4a), b_eq=Some(&b_r6_4[:])):
    case Err(NumericError.Unbounded):
        r6_4a_ok = True
    case _:
        pass
a_r6_4b = la.matrix(2, 3, &[1.0, 0.0, 1.0, 0.0, 1.0, 1.0]?)?
r_r6_4b = opt.linprog(&c_r6_4, a_eq=Some(&a_r6_4b), b_eq=Some(&b_r6_4[:]))?
a_r6_4c = la.matrix(2, 2, &[1.0, -1.0, -(1.0 - 1e-10), 1.0]?)?
r_r6_4c = opt.linprog(&[0.0, 0.0]?, a_eq=Some(&a_r6_4c), b_eq=Some(&b_r6_4[:]))?
x0_4c = 2.0 / (1.0 - (1.0 - 1e-10))
r6_4_ok = r6_4a_ok and close(r_r6_4b.fun, -1.0, rel=1e-9) and close(r_r6_4c.x[0], x0_4c, rel=1e-8)

# 5. Subnormal pivot Harris pass 1 fallback (Row 0 has y_b == 0.0, sd = 1e-320; Row 1 pivots cleanly at sd = 1.0)
a_r6_5 = la.matrix(2, 2, &[1.0, 1e-320, 0.0, 1.0]?)?
b_r6_5 = [0.0, 0.0]?
r_r6_5 = opt.linprog(&[0.0, -1.0]?, a_ub=Some(&a_r6_5), b_ub=Some(&b_r6_5[:]))?
r6_5_ok = r_r6_5.x[0] == 0.0 and r_r6_5.x[1] == 0.0

print(r6_1_ok, r6_2_ok, r6_3_ok, r6_4_ok, r6_5_ok)?
"#,
        "True True True True True",
    );

    native_linalg(
        r#"
# Round 7 linprog regressions:
# 1. R7-B1: Structural column col_feas_scale + iterative refinement in lp_factor_and_yb
a_r7_1 = la.matrix(2, 3, &[2e20, 0.0, 0.5e20, 0.0, 2.0, 1.0]?)?
b_r7_1 = [2.0, 2e-12]?
r_r7_1 = opt.linprog(&[0.0, 0.0, -1.0]?, a_eq=Some(&a_r7_1), b_eq=Some(&b_r7_1[:]))?
r7_1_ok = r_r7_1.x[0].fabs() < 1e-25 and close(r_r7_1.x[2], 4e-20, rel=1e-9)

# 2. R7-B2a & B2b: Mixed-sign overflow in pi . a_j resolves via exact dot() (unbounded & bounded)
a_r7_2a = la.matrix(4, 5, &[1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 1.0, -1.0]?)?
b_r7_2 = [0.1, 0.1, 0.1, 0.1]?
c_r7_2a = [1.2e308, 1.2e308, -1.5e308, -1.5e308, 0.0]?
mut r7_2a_ok = False
match opt.linprog(&c_r7_2a, a_eq=Some(&a_r7_2a), b_eq=Some(&b_r7_2[:])):
    case Err(NumericError.Unbounded):
        r7_2a_ok = True
    case _:
        pass
a_r7_2b = la.matrix(4, 5, &[1.0, 0.0, 0.0, 0.0, 1.5, 0.0, 1.0, 0.0, 0.0, 1.5, 0.0, 0.0, 1.0, 0.0, -1.5, 0.0, 0.0, 0.0, 1.0, -1.5]?)?
c_r7_2b = [-0.8e308, -0.8e308, -0.85e308, -0.85e308, 0.0]?
r_r7_2b = opt.linprog(&c_r7_2b, a_eq=Some(&a_r7_2b), b_eq=Some(&b_r7_2[:]))?
r7_2_ok = r7_2a_ok and close(r_r7_2b.x[4], 0.1 / 1.5, rel=1e-9) and close(r_r7_2b.fun, -3.4e307, rel=1e-9)

# 3. R7-B3: Artificial cleanup skips tiny-entry column that would amplify residual out of bounds
a_r7_3 = la.matrix(2, 3, &[49.0, 1.0, -1e-11, 245.0, 5.0, 0.0]?)?
b_r7_3 = [1.0, 5.0]?
r_r7_3 = opt.linprog(&[1.0, 1.0, 1.0]?, a_eq=Some(&a_r7_3), b_eq=Some(&b_r7_3[:]))?
r7_3_ok = close(r_r7_3.x[0], 1.0 / 49.0, rel=1e-9) and r_r7_3.x[1].fabs() < 1e-9 and r_r7_3.x[2].fabs() < 1e-9

# 4. R7-B4 / R8-B1: Macroscopic ratio underflow reports Overflow (never false Infeasible or silent wrong Ok)
a_r7_4_ub = la.matrix(2, 3, &[1.565e203, 0.0, 0.0, 1.0e205, 0.0, 0.0]?)?
b_r7_4_ub = [1.565, 1.0]?
a_r7_4_eq = la.matrix(2, 3, &[1.0e208, -1.0e308, 0.0, 0.0, 1.0e286, -1.0e308]?)?
b_r7_4_eq = [1e2, 1e-21]?
mut r7_4_ok = False
match opt.linprog(&[0.0, 0.0, -1.0]?, a_ub=Some(&a_r7_4_ub), b_ub=Some(&b_r7_4_ub[:]), a_eq=Some(&a_r7_4_eq), b_eq=Some(&b_r7_4_eq[:]), tol=1e-20):
    case Err(NumericError.Overflow):
        r7_4_ok = True
    case _:
        pass

# 5. R7-NB2: Finite opposite-sign costs[j] - pi_a overflow in lp_price
a_r7_5 = la.matrix(1, 2, &[1.0, 1.0]?)?
b_r7_5 = [1.0]?
r_r7_5 = opt.linprog(&[-1.5e308, 1.5e308]?, a_ub=Some(&a_r7_5), b_ub=Some(&b_r7_5[:]))?
r7_5_ok = close(r_r7_5.x[0], 1.0, rel=1e-12) and r_r7_5.x[1] == 0.0

print(r7_1_ok, r7_2_ok, r7_3_ok, r7_4_ok, r7_5_ok)?
"#,
        "True True True True True",
    );

    native_linalg(
        r#"
# Round 8 linprog regressions:
# 1. R8-B1: Degenerate within-tolerance underflow pivots cleanly (optimum, Unbounded, Phase I feasible),
#    while unbypassable macroscopic underflow reports Overflow rather than silent wrong Ok.
a_r8_1a = la.matrix(1, 2, &[1e200, -1e200]?)?
b_r8_1a = [1e-200]?
u_r8_1a = [1.0, 1.0]?
r_r8_1a = opt.linprog(&[-2.0, 1.0]?, a_ub=Some(&a_r8_1a), b_ub=Some(&b_r8_1a[:]), upper=Some(&u_r8_1a[:]))?
mut r8_1b_ok = False
match opt.linprog(&[-2.0, 1.0]?, a_ub=Some(&a_r8_1a), b_ub=Some(&b_r8_1a[:])):
    case Err(NumericError.Unbounded):
        r8_1b_ok = True
    case _:
        pass
a_r8_1c = la.matrix(2, 2, &[1e200, -1e200, 1.0, 0.0]?)?
b_r8_1c = [1e-200, 1.0]?
r_r8_1c = opt.linprog(&[0.0, 0.0]?, a_eq=Some(&a_r8_1c), b_eq=Some(&b_r8_1c[:]))?
a_r8_1d_ub = la.matrix(2, 4, &[1.565e203, 0.0, 0.0, -1.565e203, 1.0e205, 0.0, 0.0, -1.0e205]?)?
b_r8_1d_ub = [1.565, 1.0]?
a_r8_1d_eq = la.matrix(2, 4, &[1.0e208, -1.0e308, 0.0, 0.0, 0.0, 1.0e286, -1.0e308, 0.0]?)?
b_r8_1d_eq = [1e2, 1e-21]?
mut r8_1d_ok = False
match opt.linprog(&[0.0, 0.0, -1e200, 1.0]?, a_ub=Some(&a_r8_1d_ub), b_ub=Some(&b_r8_1d_ub[:]), a_eq=Some(&a_r8_1d_eq), b_eq=Some(&b_r8_1d_eq[:]), tol=1e-20):
    case Err(NumericError.Overflow):
        r8_1d_ok = True
    case _:
        pass
r8_1_ok = (
    close(r_r8_1a.x[0], 1.0, rel=1e-9)
    and close(r_r8_1a.x[1], 1.0, rel=1e-9)
    and close(r_r8_1a.fun, -1.0, rel=1e-9)
    and r8_1b_ok
    and close(r_r8_1c.x[0], 1.0, rel=1e-9)
    and close(r_r8_1c.x[1], 1.0, rel=1e-9)
    and r8_1d_ok
)

# 2. R8-B2A: Sequential artificial cleanup updates y_b and scales feasibility by col_feas_scale
a_r8_2a = la.matrix(2, 2, &[-1.0, 0.0, -1.0, -1e-6]?)?
b_r8_2a = [1e-10, 0.0]?
r_r8_2a = opt.linprog(&[0.0, 1e6]?, a_eq=Some(&a_r8_2a), b_eq=Some(&b_r8_2a[:]))?
a_r8_2b = la.matrix(2, 2, &[-1.0, 0.0, 1.0, -1e-6]?)?
r_r8_2b = opt.linprog(&[0.0, 0.0]?, a_eq=Some(&a_r8_2b), b_eq=Some(&b_r8_2a[:]))?
r_r8_2b2 = opt.linprog(&[0.0, -1.0]?, a_eq=Some(&a_r8_2b), b_eq=Some(&b_r8_2a[:]))?
a_r8_2c = la.matrix(2, 2, &[-1.0, 0.0, 1e12, 1e12]?)?
b_r8_2c = [0.9e-9, 0.0]?
r_r8_2c = opt.linprog(&[0.0, 0.0]?, a_eq=Some(&a_r8_2c), b_eq=Some(&b_r8_2c[:]))?
r8_2a_ok = (
    r_r8_2a.x[0].fabs() < 1e-9
    and r_r8_2a.x[1].fabs() < 1e-9
    and r_r8_2a.fun.fabs() < 1e-3
    and r_r8_2b.x[0].fabs() < 1e-9
    and r_r8_2b.x[1].fabs() < 1e-9
    and r_r8_2b2.x[0].fabs() < 1e-9
    and r_r8_2b2.x[1].fabs() < 1e-9
    and r_r8_2c.x[0].fabs() < 1e-9
    and r_r8_2c.x[1].fabs() < 1e-9
)

# 3. R8-B2B: Phase II retained-artificial replacement skips dead-end ill-conditioned swap
#    but still allows swap when another column unlocks Unbounded/bounded movement.
a_r8_2d = la.matrix(2, 3, &[49.0, 1.0, -1e-11, 245.0, 5.0, 0.0]?)?
b_r8_2d = [1.0, 5.0]?
r_r8_2d = opt.linprog(&[1.0, 1.0, -1.0]?, a_eq=Some(&a_r8_2d), b_eq=Some(&b_r8_2d[:]))?
a_r8_2e = la.matrix(2, 4, &[49.0, 1.0, -1e-11, 1e-11, 245.0, 5.0, 0.0, 0.0]?)?
mut r8_2e_ok = False
match opt.linprog(&[1.0, 1.0, -1.0, 0.0]?, a_eq=Some(&a_r8_2e), b_eq=Some(&b_r8_2d[:])):
    case Err(NumericError.Unbounded):
        r8_2e_ok = True
    case _:
        pass
a_r8_2f = la.matrix(3, 4, &[49.0, 1.0, -1e-11, 1e-11, 245.0, 5.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]?)?
b_r8_2f = [1.0, 5.0, 1000.0]?
r_r8_2f = opt.linprog(&[1.0, 1.0, 0.0, 0.0]?, a_eq=Some(&a_r8_2f), b_eq=Some(&b_r8_2f[:]))?
r8_2f_ok = close(r_r8_2f.x[0], 1.0 / 49.0, rel=1e-9) and close(r_r8_2f.x[2], 1000.0, rel=1e-4) and close(r_r8_2f.x[3], 1000.0, rel=1e-9)
r8_2b_ok = close(r_r8_2d.x[0], 1.0 / 49.0, rel=1e-9) and r_r8_2d.x[1].fabs() < 1e-9 and r_r8_2d.x[2].fabs() < 1e-9 and r8_2e_ok and r8_2f_ok

# 4. R8-B3: Multi-step iterative refinement with sub-ulp suppression handles disparate RHS scales
a_r8_3 = la.matrix(2, 3, &[2e20, 0.0, 0.5e20, 0.0, 3.0, 1.0]?)?
b_r8_3a = [2.0, 2e6]?
r_r8_3a = opt.linprog(&[0.0, 0.0, -1.0]?, a_eq=Some(&a_r8_3), b_eq=Some(&b_r8_3a[:]))?
b_r8_3b = [2.0, 2e12]?
r_r8_3b = opt.linprog(&[0.0, 0.0, -1.0]?, a_eq=Some(&a_r8_3), b_eq=Some(&b_r8_3b[:]))?
b_r8_3c = [2.0, 2e30]?
r_r8_3c = opt.linprog(&[0.0, 0.0, -1.0]?, a_eq=Some(&a_r8_3), b_eq=Some(&b_r8_3c[:]))?
r8_3_ok = (
    close(r_r8_3a.x[2], 4e-20, rel=1e-9)
    and close(r_r8_3b.x[2], 4e-20, rel=1e-9)
    and close(r_r8_3c.x[2], 4e-20, rel=1e-9)
)

print(r8_1_ok, r8_2a_ok, r8_2b_ok, r8_3_ok)?
"#,
        "True True True True",
    );
}

#[test]
fn linprog_phase_one_respects_zero_artificials() {
    native_linalg(
        r#"
# Reversing the equality cannot change the feasible segment x = y in [1e-12, 1].
a = la.matrix(1, 2, &[-1e12, 0.0]?)?
b = [-1.0]?
f = [0.0]?
upper = [1.0, 1.0]?
for sign in [1.0, -1.0]?:
    e = la.matrix(1, 2, &[sign, -sign]?)?
    sol = opt.linprog(&[-1.0, 0.0]?, a_ub=Some(&a), b_ub=Some(&b[:]), a_eq=Some(&e), b_eq=Some(&f[:]), upper=Some(&upper[:]))?
    print(close(sol.x[0], 1.0), close(sol.x[1], 1.0), close(sol.fun, -1.0))?
"#,
        "True True True\nTrue True True",
    );
}

#[test]
fn linprog_preserves_reduced_cost_after_exact_cancellation() {
    native_linalg(
        r#"
# On x = y = z the first two costs cancel, leaving -z along the feasible ray.
e = la.matrix(2, 3, &[1.0, 0.0, -1.0, 0.0, 1.0, -1.0]?)?
f = [0.0, 0.0]?
c = [1e14, -1e14, -1.0]?
match opt.linprog(&c, a_eq=Some(&e), b_eq=Some(&f[:])):
    case Err(NumericError.Unbounded):
        print(True)?
    case _:
        print(False)?
upper = [f64.INF, f64.INF, 2.0]?
sol = opt.linprog(&c, a_eq=Some(&e), b_eq=Some(&f[:]), upper=Some(&upper[:]))?
print(close(sol.x[2], 2.0), close(sol.fun, -2.0))?
# Also exercise cancellation between the entering cost and the basic cost.
pair = la.matrix(1, 2, &[1.0, -1.0]?)?
match opt.linprog(&[1e14, -1e14 - 1.0]?, a_eq=Some(&pair), b_eq=Some(&f[0:1])):
    case Err(NumericError.Unbounded):
        print(True)?
    case _:
        print(False)?
"#,
        "True\nTrue True\nTrue",
    );
}

#[test]
fn linprog_mixed_scale_blocking_directions() {
    native_linalg(
        r#"
# A zero slack blocks x even though a tiny x would allow y to reach its upper bound.
a = la.matrix(2, 2, &[1.0, 0.0, -1e12, 1.0]?)?
b = [0.0, 0.0]?
upper = [1.0, 1.0]?
sol = opt.linprog(&[0.0, -1.0]?, a_ub=Some(&a), b_ub=Some(&b[:]), upper=Some(&upper[:]))?
print(sol.x[0] == 0.0, sol.x[1] == 0.0)?

# The equality forces x across zero as y increases to its minimum of 0.75.
a2 = la.matrix(2, 2, &[0.0, -4.0, 3.0, -3e12]?)?
b2 = [-3.0, 0.0]?
e = la.matrix(1, 2, &[-4e12, -3.0]?)?
f = [-1.0]?
lo = [-3.0, -3.0]?
hi = [2.0, 5.0]?
sol2 = opt.linprog(&[2.0, 1.0]?, a_ub=Some(&a2), b_ub=Some(&b2[:]), a_eq=Some(&e), b_eq=Some(&f[:]), lower=Some(&lo[:]), upper=Some(&hi[:]))?
print(close(sol2.x[0], -3.125e-13, abs_tol=1e-24), close(sol2.x[1], 0.75))?

# x is pinned at its lower bound. LU roundoff must not block movement in y.
a3 = la.matrix(2, 2, &[4e12, 3.0, 3.0, 0.0]?)?
b3 = [-4.0, -3.0]?
lo3 = [-1.0, -4.0]?
hi3 = [5.0, 3.0]?
sol3 = opt.linprog(&[1.0, 4.0]?, a_ub=Some(&a3), b_ub=Some(&b3[:]), lower=Some(&lo3[:]), upper=Some(&hi3[:]))?
print(close(sol3.fun, -17.0))?

# The homogeneous direction equation for x is exact even when the LU
# solve for the two active inequalities leaves a tiny nonzero component.
a4 = la.matrix(2, 2, &[4.0, -4.0, 2.0, 4.0]?)?
b4 = [2.0, 4.0]?
e4 = la.matrix(1, 2, &[1.0, 0.0]?)?
f4 = [1.0]?
sol4 = opt.linprog(&[-2.0, 1.0]?, a_ub=Some(&a4), b_ub=Some(&b4[:]), a_eq=Some(&e4), b_eq=Some(&f4[:]))?
print(close(sol4.fun, -1.5))?
"#,
        "True True\nTrue True\nTrue\nTrue",
    );
}

#[test]
fn gamma_upper_tail_survives_rounding_of_the_lower_tail_to_one() {
    native(
        r#"
# Q(a,x) / a tends to the exponential integral E1(x) as a approaches zero.
q = 1.8229239584193906e-20
print(close(sp.gammaincc(1e-20, 0.1)?, q, abs_tol=0.0), close(sp.gammainccinv(1e-20, q)?, 0.1))?
q_far = 2.2968129363450304e-18
print(close(sp.gammaincc(1e-20, 1e-100)?, q_far, abs_tol=0.0), close(sp.gammainccinv(1e-20, q_far)?, 1e-100, abs_tol=0.0))?
"#,
        "True True\nTrue True",
    );
}

#[test]
fn jacobian_evaluations_respect_the_residual_budget() {
    native_linalg(
        r#"
f = def(x: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    # The second perturbation must never be attempted with a budget of two.
    if x[1] != 0.0:
        return Err(NumericError.Domain)
    out[0] = x[0] - 1.0
    out[1] = x[1] - 2.0
    Ok(())
x0 = [0.0, 0.0]?
match opt.root(&f, &x0, max_evaluations=2):
    case Err(NumericError.Unconverged(r)):
        print(r.evaluations, r.iterations)?
    case _:
        print("root overran")?
match opt.least_squares(&f, &x0, 2, max_evaluations=2):
    case Err(NumericError.Unconverged(r)):
        print(r.evaluations, r.iterations)?
    case _:
        print("least squares overran")?
fixed = opt.least_squares(&f, &x0, 2, lower=Some(&x0[:]), upper=Some(&x0[:]), max_evaluations=1)?
print(fixed.evaluations)?
one = def(x: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = x[0] - 1.0
    Ok(())
match opt.root(&one, &[0.0]?, max_evaluations=2):
    case Err(NumericError.Unconverged(r)):
        print(r.evaluations, r.iterations)?
    case _:
        print("no budget for trial")?
model = def(t: f64, x: &list[f64]) -> Result[f64, NumericError]:
    Ok(t * x[0])
# The last residual evaluation finds the minimizer. Its covariance needs one more.
match opt.curve_fit(&model, &[1.0]?, &[1.0]?, &[0.0]?, max_evaluations=3):
    case Err(NumericError.Unconverged(r)):
        print(r.evaluations, close(r.x[0], 1.0))?
    case _:
        print("curve fit overran")?
fit = opt.curve_fit(&model, &[1.0]?, &[1.0]?, &[0.0]?, absolute_sigma=True, max_evaluations=4)?
print(fit.evaluations, fit.covariance.is_some())?
"#,
        "2 0\n2 0\n1\n2 0\n3 True\n4 True",
    );
}

#[test]
fn curve_fit_weights_avoid_intermediate_overflow() {
    native_linalg(
        r#"
model = def(t: f64, x: &list[f64]) -> Result[f64, NumericError]:
    Ok(t * x[0])
tiny = [1e-310]?
big = [1e308]?
a = opt.curve_fit(&model, &tiny, &[2e-310]?, &[0.0]?, sigma=Some(&tiny[:]))?
b = opt.curve_fit(&model, &big, &[-1e308]?, &[1.0]?, sigma=Some(&big[:]))?
print(close(a.x[0], 2.0, rel=1e-9), close(b.x[0], -1.0))?
"#,
        "True True",
    );
}

#[test]
fn ode_rounded_step_lengths_obey_max_step_in_both_directions() {
    native_linalg(
        r#"
unit = def(_t: f64, _y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = 1.0
    Ok(())
# Here a step of 2.34 rounds up to 2.375, including at the final endpoint.
s = integ.solve_ivp(&unit, 1e15, 1e15 + 9.5, &[0.0]?, max_step=2.34, first_step=2.34)?
r = integ.solve_ivp_radau(&unit, 1e15 + 9.5, 1e15, &[0.0]?, max_step=2.34, first_step=2.34)?
mut bounded = True
for i in range(1, len(s.t)):
    bounded = bounded and s.t[i] - s.t[i - 1] <= 2.34
for i in range(1, len(r.t)):
    bounded = bounded and r.t[i - 1] - r.t[i] <= 2.34
print(bounded, close(s.y[0][len(s.t) - 1], 9.5), close(r.y[0][len(r.t) - 1], -9.5))?
"#,
        "True True True",
    );
}

#[test]
fn interpolants_preserve_knots_and_tiny_secants() {
    native(
        r#"
x = [0.0, 1.0]?
y = [1e20, 1.0]?
s = ip.cubic_spline(&x, &y)?
p = ip.pchip(&x, &y)?
print(s.at(1.0)? == 1.0, p.at_all(&x)?[1] == 1.0)?
# The slope rounds to the least positive f64. The values have full precision.
wide = [0.0, 1e308]?
tiny = [0.0, 7e-16]?
lin = ip.linear(&wide, &tiny)?
spl = ip.cubic_spline(&wide, &tiny)?
pc = ip.pchip(&wide, &tiny)?
print(close(lin.at(2.5e307)?, 1.75e-16, abs_tol=0.0), close(spl.at(2.5e307)?, 1.75e-16, abs_tol=0.0), close(pc.at(2.5e307)?, 1.75e-16, abs_tol=0.0))?
flat = ip.linear(&wide, &[5e-324, 5e-324]?)?
print(close(flat.integrate(0.0, 1e308)?, 5e-324 * 1e308, abs_tol=0.0))?
"#,
        "True True\nTrue True True\nTrue",
    );
}

#[test]
fn sample_areas_preserve_subnormal_widths_and_heights() {
    native(
        r#"
area = 5e-324 * 1e308
wide = [0.0, 1e308]?
low = [5e-324, 5e-324]?
print(integ.trapezoid(&low, &wide)? == area, integ.simpson(&low, &wide)? == area)?
print(integ.trapezoid_uniform(&low, 1e308)? == area, integ.simpson_uniform(&low, 1e308)? == area)?
narrow = [0.0, 5e-324]?
high = [1e308, 1e308]?
print(integ.trapezoid(&high, &narrow)? == area, integ.simpson(&high, &narrow)? == area)?
grid = [0.0, 5e-324, 1e-323, 1.5e-323]?
samples = [0.0, 1e308, 0.0, 0.0]?
print(close(integ.simpson(&samples[:3], &grid[:3])?, area * (4.0 / 3.0), abs_tol=0.0), close(integ.simpson(&samples, &grid)?, area * 1.25, abs_tol=0.0))?
"#,
        "True True\nTrue True\nTrue True\nTrue True",
    );
}

#[test]
fn ode_step_correction_survives_a_subnormal_half_spacing() {
    native(
        r#"
unit = def(_t: f64, _y: &list[f64], out: &mut list[f64]) -> Result[(), NumericError]:
    out[0] = 1.0
    Ok(())
t = 4.708979534525607e-308
h = 2.7911483e-317
s = integ.solve_ivp(&unit, t, t + 3.0 * h, &[0.0]?, max_step=h, first_step=h)?
print(s.t[1] > t, s.t[1] - t <= h, s.t[len(s.t) - 1] == t + 3.0 * h)?
"#,
        "True True True",
    );
}
