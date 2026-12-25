//! Integration, accuracy, ULP-bound, error-propagation, ceiling, and allocation
//! tests for std.numeric (Milestone 1: helpers, special, optimize, integrate, differentiate).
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
        "import std.math as math\nimport std.numeric as num\nimport std.numeric.special as sp\nimport std.numeric.optimize as opt\nimport std.numeric.integrate as integ\nimport std.numeric.differentiate as diff\nfrom std.math import MathError\nfrom std.numeric import NumericError\n\nconst EPS: f64 = 2.220446049250313e-16\n\ndef close(a: f64, b: f64, rel: f64 = 1e-12, abs_tol: f64 = 1e-14) -> bool:\n    (a - b).fabs() <= math.max(abs_tol, rel * math.max(a.fabs(), b.fabs()))\n\ndef within_ulps(a: f64, b: f64, ulps: f64) -> bool:\n    (a - b).fabs() <= ulps * EPS * math.max(1e-300, b.fabs())\n\ndef main() -> Result[(), AllocError | IoError | NumericError | MathError]:\n{body}    Ok(())\n"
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
