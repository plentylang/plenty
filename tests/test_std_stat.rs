//! Statistical contracts, independently tabulated distributions and RNG draws.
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
        "import std.stat as stat\nimport std.random as random\nimport std.math as math\n\ndef close(a: f64, b: f64, rel: f64 = 2e-13) -> bool:\n    (a-b).fabs() <= rel * math.max(1e-300, b.fabs())\n\ndef main() -> Result[(), AllocError | IoError | stat.StatError]:\n{body}    Ok(())\n"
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
fn descriptive_statistics_and_quantile_conventions() {
    native(
        r#"
data = [4.0, 1.0, 3.0, 2.0]?
print(stat.mean(&data)?, stat.median(&data)?, stat.quantiles(&data)?)?
print(close(stat.pvariance(&data)?, 1.25), close(stat.variance(&data)?, 1.6666666666666667))?
print(close(stat.pstdev(&data)?, 1.118033988749895), close(stat.stdev(&data)?, 1.2909944487358056))?
print(stat.quantile(&data, 0.0)?, stat.quantile(&data, 1.0)?, data)?
singleton = [7.0]?
print(stat.quantiles(&singleton)?, stat.quantiles(&data, 1)?, stat.pvariance(&singleton)?)?
cancel = [1e16, 1.0, -1e16]?
print(close(stat.mean(&cancel)?, 1.0 / 3.0))?
large = [1e308, 1e308]?
wide = [-1e308, 1e308]?
offset = [1e16, 10000000000000002.0]?
print(stat.mean(&large)? == 1e308, stat.median(&wide)? == 0.0, stat.pstdev(&wide)? == 1e308, close(stat.pvariance(&offset)?, 1.0))?
print(str.repr(stat.pvariance(&wide))?)?
"#,
        "2.5 2.5 [1.75, 2.5, 3.25]\nTrue True\nTrue True\n1.0 4.0 [4.0, 1.0, 3.0, 2.0]\n[7.0, 7.0, 7.0] [] 0.0\nTrue\nTrue True True True\nResult[f64, std.stat.StatError].Err(std.stat.StatError.Overflow)",
    );
}

#[test]
fn invalid_data_and_parameters_return_errors() {
    native(
        r#"
empty: list[f64] = []?
one = [1.0]?
bad = [f64.NAN]?
print(str.repr(stat.mean(&empty))?, str.repr(stat.variance(&one))?, str.repr(stat.mean(&bad))?)?
print(str.repr(stat.quantile(&one, -0.1))?, str.repr(stat.quantile(&one, f64.NAN))?)?
print(str.repr(stat.normal(0.0, 0.0))?, str.repr(stat.exponential(-1.0))?, str.repr(stat.uniform(2.0, 1.0))?)?
"#,
        "Result[f64, std.stat.StatError].Err(std.stat.StatError.Empty) Result[f64, std.stat.StatError].Err(std.stat.StatError.InsufficientData) Result[f64, std.stat.StatError].Err(std.stat.StatError.NonFinite)\nResult[f64, std.stat.StatError].Err(std.stat.StatError.Domain) Result[f64, std.stat.StatError].Err(std.stat.StatError.Domain)\nResult[std.stat.Normal, std.stat.StatError].Err(std.stat.StatError.Domain) Result[std.stat.Exponential, std.stat.StatError].Err(std.stat.StatError.Domain) Result[std.stat.Uniform, std.stat.StatError].Err(std.stat.StatError.Domain)",
    );
}

/// B95: `quantiles` takes `n: Positive[i64]`, so zero is a compile error
/// rather than `Domain`.
#[test]
fn zero_quantile_count_literal_is_rejected() {
    let error = support::check_file_error(
        "import std.stat as stat\ndef main() -> Result[(), AllocError | IoError | stat.StatError]:\n    one = [1.0]?\n    drop(stat.quantiles(&one, 0))\n    Ok(())\n",
    );
    assert!(error.contains("Positive"), "{error}");
}

#[test]
fn distribution_values_tails_and_inverses() {
    native(
        r#"
n = stat.normal()?
print(close(n.pdf(0.0)?, 0.3989422804014327), n.cdf(0.0)? == 0.5, close(n.cdf(-1.0)?, 0.15865525393145705))?
print(close(n.cdf(-8.0)?, 6.220960574271784e-16), close(n.cdf(-20.0)?, 2.7536241186063314e-89), close(n.inverse_cdf(0.975)?, 1.959963984540054))?
print(n.cdf(-f64.INF)?, n.cdf(f64.INF)?, n.inverse_cdf(0.0)?, n.inverse_cdf(1.0)?)?
for p in [1e-100, 1e-20, 0.01, 0.2, 0.5, 0.8, 0.99]?:
    print(close(n.cdf(n.inverse_cdf(p)?)?, p))?
u = stat.uniform(2.0, 6.0)?
e = stat.exponential(2.0)?
print(u.pdf(3.0)?, u.cdf(3.0)?, u.inverse_cdf(0.25)?, u.pdf(7.0)?)?
print(close(e.pdf(1.0)?, 0.2706705664732254), close(e.cdf(1.0)?, 0.8646647167633873), close(e.inverse_cdf(0.5)?, 0.34657359027997265))?
print(e.cdf(-1.0)?, e.cdf(f64.INF)?, e.inverse_cdf(1.0)?)?
huge = stat.normal(-1e308, 1e308)?
print(close(huge.cdf(1e308)?, 0.9772498680518208) and n.inverse_cdf(0.5)? == 0.0)?
"#,
        "True True True\nTrue True True\n0.0 1.0 -inf inf\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\nTrue\n0.25 0.25 3.0 0.0\nTrue True True\n0.0 1.0 inf\nTrue",
    );
}

#[test]
fn sampling_has_fixed_draw_counts_and_atomic_overflow() {
    native(
        r#"
mut actual = random.seeded(42u64)
mut oracle = random.seeded(42u64)
u = stat.uniform()?
n = stat.normal()?
e = stat.exponential()?
print(u.sample(&mut actual) == oracle.next_f64())?
first = oracle.next_f64()
second = oracle.next_f64()
print(close(n.sample(&mut actual)?, (-2.0 * (-first).log1p()).sqrt() * (f64.TAU * second).cos()))?
print(close(e.sample(&mut actual)?, -(-oracle.next_f64()).log1p()), actual.state() == oracle.state())?
tiny = stat.exponential(5e-324)?
saved = actual.state()
match tiny.sample(&mut actual):
    case Err(error):
        print(error, actual.state() == saved)?
    case Ok(_):
        print("unexpected success")?
"#,
        "True\nTrue\nTrue True\nstd.stat.StatError.Overflow True",
    );
}

#[test]
fn normal_cdf_matches_independent_erfc_table_across_algorithm_boundary() {
    // Values generated independently with Python math.erfc(z / sqrt(2))/2.
    native(
        r#"
positions = [0.001, 0.1, 0.5, 0.9, 0.999, 1.0, 1.001, 1.1, 1.5, 2.0, 3.0, 4.0, 6.0, 10.0, 15.0, 25.0, 30.0, 35.0, 37.0]?
expected = [0.49960105778608893, 0.460172162722971, 0.30853753872598694, 0.1840601253467595, 0.15889734564131833, 0.15865525393145707, 0.15841340419228006, 0.13566606094638267, 0.06680720126885809, 0.022750131948179216, 0.0013498980316300957, 3.167124183311997e-5, 9.865876450377014e-10, 7.619853024160595e-24, 3.6709661993128594e-51, 3.056696706382875e-138, 4.906713927148764e-198, 1.1249107064725532e-268, 5.725571222525139e-300]?
n = stat.normal()?
mut correct = True
for index in range(len(positions)):
    correct = correct and close(n.cdf(-positions[index])?, expected[index])
print(correct)?
"#,
        "True",
    );
}

#[test]
fn seeded_sampling_has_expected_empirical_moments() {
    native(
        r#"
mut rng = random.seeded(12345u64)
n = stat.normal()?
e = stat.exponential()?
mut normal_sum = 0.0
mut normal_squares = 0.0
mut exponential_sum = 0.0
for index in range(20000):
    x = n.sample(&mut rng)?
    normal_sum += x
    normal_squares += x*x
    exponential_sum += e.sample(&mut rng)?
print((normal_sum / 20000.0).fabs() < 0.05, (normal_squares / 20000.0 - 1.0).fabs() < 0.06, (exponential_sum / 20000.0 - 1.0).fabs() < 0.05)?
"#,
        "True True True",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn scalar_statistics_allocate_nothing_and_sorting_is_fallible() {
    for optimize in [false, true] {
        native_mode(
            r#"
data = [1.0, 2.0, 3.0]?
mut rng = random.seeded(7u64)
n = stat.normal()?
print("__test_fail_allocations_after_0__")?
print("__test_begin_no_allocations__")?
average = stat.mean(&data)?
spread = stat.stdev(&data)?
sample = n.sample(&mut rng)?
middle = stat.median(&data)
print("__test_restore_allocations__")?
print("__test_end_no_allocations__")?
print(average, spread, math.isfinite(sample))?
match middle:
    case Err(error):
        print(error)?
    case Ok(_):
        print("unexpected success")?
"#,
            "2.0 1.0 True\nstd.stat.StatError.Allocation(AllocError.OutOfMemory)",
            optimize,
        );
    }
}

#[test]
fn quantile_count_extent_preserves_capacity_overflow_cause() {
    for optimize in [false, true] {
        native_mode(
            r#"
data = [1.0, 2.0]?
print(str.repr(stat.quantiles(&data, 9223372036854775807))?)?
print(stat.quantile(&data, 0.0)?, stat.quantile(&data, 1.0)?, stat.quantile(&data, 0.5)?)?
"#,
            "Result[list[f64], std.stat.StatError].Err(std.stat.StatError.Allocation(AllocError.CapacityOverflow))\n1.0 2.0 1.5",
            optimize,
        );
    }
}

#[test]
fn student_t_chi_squared_f_gamma_beta_distributions() {
    native(
        r#"
# Student's t critical values at 97.5% (two-sided 95% CI, unblocking geom_smooth)
t1 = stat.student_t(1.0)?
t2 = stat.student_t(2.0)?
t5 = stat.student_t(5.0)?
t10 = stat.student_t(10.0)?
t30 = stat.student_t(30.0)?
t100 = stat.student_t(100.0)?
t_huge = stat.student_t(1e17)?
print(close(t1.inverse_cdf(0.975)?, 12.70620473617467), close(t2.inverse_cdf(0.975)?, 4.302652729749457))?
print(close(t5.inverse_cdf(0.975)?, 2.570581835636313), close(t10.inverse_cdf(0.975)?, 2.228138851986273))?
print(close(t30.inverse_cdf(0.975)?, 2.042272456301237), close(t100.inverse_cdf(0.975)?, 1.983971518523553))?
print(t5.cdf(0.0)? == 0.5, close(t5.cdf(t5.inverse_cdf(0.975)?)?, 0.975), close(t5.cdf(-t5.inverse_cdf(0.975)?)?, 0.025))?
print(close(t1.pdf(0.0)?, 1.0 / f64.PI), close(t1.pdf(1.0)?, 0.5 / f64.PI))?
# Large-df StudentT and Cauchy extreme tail (must not cancel!)
print(close(t_huge.cdf(1.0)?, 0.8413447460685429), close(t_huge.inverse_cdf(0.975)?, 1.959963984540054))?
print(close(t1.inverse_cdf(1e-20)?, -1.0 / (f64.PI * 1e-20)))?
# Chi-squared: df=2 is Exponential(rate=0.5); small df < 1 inverse_cdf; huge df cdf/pdf
c2 = stat.chi_squared(2.0)?
c10 = stat.chi_squared(10.0)?
c_small = stat.chi_squared(0.5)?
c_huge = stat.chi_squared(2e8)?
c_giant = stat.chi_squared(1e308)?
print(c2.pdf(0.0)? == 0.5, close(c2.pdf(2.0)?, 0.5 * (-1.0).exp()), close(c2.cdf(2.0)?, 1.0 - (-1.0).exp()), close(c2.inverse_cdf(0.5)?, 2.0 * (2.0).log()))?
print(close(c10.cdf(c10.inverse_cdf(0.95)?)?, 0.95), close(c_small.cdf(c_small.inverse_cdf(0.55)?)?, 0.55))?
print(close(c_huge.cdf(2e8)?, 0.5000132980760141), c_giant.cdf(1.0)? == 0.0, c_giant.pdf(1.0)? == 0.0)?
# Fisher F including extreme skew and huge d2
fdist = stat.fisher_f(5.0, 10.0)?
f_wide = stat.fisher_f(2.0, 1e200)?
f_skew_hi = stat.fisher_f(1e20, 1.0)?
f_skew_lo = stat.fisher_f(1.0, 1e20)?
print(fdist.cdf(0.0)? == 0.0, fdist.cdf(f64.INF)? == 1.0, close(f_wide.pdf(1e-200)?, 1.0))?
print(close(fdist.cdf(fdist.inverse_cdf(0.95)?)?, 0.95), close(fdist.cdf(fdist.inverse_cdf(0.1)?)?, 0.1))?
print(close(f_skew_hi.inverse_cdf(0.5)?, 2.198109338317732, rel=1e-12), close(f_skew_lo.inverse_cdf(0.6)?, 0.7083263008007935, rel=1e-12))?
# Gamma: shape=1, shape=5, shape<1 inverse, shape>=10 Stirling pdf, huge shape
g1 = stat.gamma(1.0, 2.0)?
g5 = stat.gamma(5.0, 2.0)?
g20 = stat.gamma(20.0, 2.0)?
g_small = stat.gamma(0.2, 1.0)?
g_giant = stat.gamma(1e308, 1.0)?
print(close(g1.pdf(1.0)?, 2.0 * (-2.0).exp()), close(g1.cdf(1.0)?, 1.0 - (-2.0).exp()))?
print(close(g5.cdf(g5.inverse_cdf(0.9)?)?, 0.9), close(g_small.cdf(g_small.inverse_cdf(0.6)?)?, 0.6))?
print(g20.pdf(10.0)? > 0.0, g_giant.cdf(1.0)? == 0.0, g_giant.pdf(1.0)? == 0.0)?
# Beta: Beta(1, 1), Beta(2, 5), huge shape without cancellation
b11 = stat.beta(1.0, 1.0)?
b25 = stat.beta(2.0, 5.0)?
b_huge = stat.beta(1e16, 1e16)?
print(b11.pdf(0.3)? == 1.0, b11.cdf(0.3)? == 0.3, b11.inverse_cdf(0.3)? == 0.3)?
print(close(b25.pdf(0.3)?, 30.0 * 0.3 * (0.7).pow(4.0)), close(b25.cdf(0.3)?, 0.579825), close(b25.inverse_cdf(0.579825)?, 0.3))?
print(close(b_huge.pdf(0.5)?, 112837916.70955126, rel=1e-12))?
# Exact error variants including subnormal df = 5e-324 rejection
mut errs = True
match stat.student_t(0.0):
    case Err(stat.StatError.Domain):
        pass
    case _:
        errs = False
match stat.student_t(5e-324):
    case Err(stat.StatError.Domain):
        pass
    case _:
        errs = False
match stat.chi_squared(5e-324):
    case Err(stat.StatError.Domain):
        pass
    case _:
        errs = False
match stat.fisher_f(5e-324, 2.0):
    case Err(stat.StatError.Domain):
        pass
    case _:
        errs = False
match stat.gamma(0.0, 1.0):
    case Err(stat.StatError.Domain):
        pass
    case _:
        errs = False
match stat.beta(1.0, -1.0):
    case Err(stat.StatError.Domain):
        pass
    case _:
        errs = False
match stat.chi_squared(1.0)?.pdf(0.0):
    case Err(stat.StatError.Overflow):
        pass
    case _:
        errs = False
match stat.beta(0.5, 0.5)?.pdf(0.0):
    case Err(stat.StatError.Overflow):
        pass
    case _:
        errs = False
print(errs)?
"#,
        "True True\nTrue True\nTrue True\nTrue True True\nTrue True\nTrue True\nTrue\nTrue True True True\nTrue True\nTrue True True\nTrue True True\nTrue True\nTrue True\nTrue True\nTrue True\nTrue True True\nTrue True True\nTrue True True\nTrue\nTrue",
    );
}

#[test]
fn binomial_and_poisson_distributions_and_sampling() {
    native(
        r#"
# Binomial(10, 0.5) plus edge cases n=0, p=0, p=1, huge n, tiny p
b = stat.binomial(10, 0.5)?
print(close(b.pmf(0), 1.0 / 1024.0), close(b.pmf(5), 252.0 / 1024.0), b.pmf(-1) == 0.0, b.pmf(11) == 0.0)?
print(close(b.cdf(5), (1.0 + 10.0 + 45.0 + 120.0 + 210.0 + 252.0) / 1024.0), b.cdf(-1) == 0.0, b.cdf(10) == 1.0)?
print(b.inverse_cdf(0.0)? == 0, b.inverse_cdf(0.5)? == 5, b.inverse_cdf(1.0)? == 10)?
b_zero = stat.binomial(0, 0.5)?
b_p0 = stat.binomial(10, 0.0)?
b_p1 = stat.binomial(10, 1.0)?
print(b_zero.pmf(0) == 1.0, b_p0.cdf(0) == 1.0, b_p1.inverse_cdf(0.5)? == 10)?
# Large-n Binomial PMF without cancellation and tiny-p CDF/inverse_cdf without 1 - p rounding
b_big = stat.binomial(10000000000000000, 0.5)?
print(close(b_big.pmf(5000000000000000), 7.978845608028653e-9, rel=1e-11))?
b_tiny = stat.binomial(1000000000000000000, 5e-18)?
print(close(b_tiny.cdf(0), (-5.0).exp(), rel=1e-11), close(b_tiny.cdf(2), 0.1246520194830811, rel=1e-11), b_tiny.inverse_cdf(0.5)? == 5)?
# Poisson(4.0), Stirling PMF k >= 10, large rate = 1e8 CDF & inverse_cdf
p = stat.poisson(4.0)?
print(close(p.pmf(0), (-4.0).exp()), close(p.pmf(4), (256.0 / 24.0) * (-4.0).exp()), p.pmf(-1) == 0.0)?
print(close(p.cdf(2), (-4.0).exp() * (1.0 + 4.0 + 8.0)), p.cdf(-1) == 0.0)?
print(p.inverse_cdf(0.0)? == 0, p.inverse_cdf(0.5)? == 4)?
p_big = stat.poisson(1e8)?
print(close(p_big.cdf(100000000), 0.5000265961519927, rel=1e-11), p_big.inverse_cdf(0.5)? == 100000000)?
p_huge = stat.poisson(1e16)?
mut perrs = True
match p.inverse_cdf(1.0):
    case Err(stat.StatError.Overflow):
        pass
    case _:
        perrs = False
match p_huge.inverse_cdf(0.5):
    case Err(stat.StatError.Overflow):
        pass
    case _:
        perrs = False
match stat.binomial(5, 1.5):
    case Err(stat.StatError.Domain):
        pass
    case _:
        perrs = False
match stat.poisson(0.0):
    case Err(stat.StatError.Domain):
        pass
    case _:
        perrs = False
print(perrs)?
# Empirical moments and edge-regime sampling (all 7 new distributions)
mut rng = random.seeded(999u64)
t = stat.student_t(10.0)?
c = stat.chi_squared(6.0)?
fdist = stat.fisher_f(8.0, 12.0)?
g = stat.gamma(3.0, 2.0)?
g_lt1 = stat.gamma(0.4, 1.0)?
bt = stat.beta(2.0, 5.0)?
bt_tiny = stat.beta(1e-4, 1e-4)?
bt_huge = stat.beta(1e308, 1e308)?
b_small = stat.binomial(10, 0.3)?
b_btpe = stat.binomial(200, 0.3)?
b_flip = stat.binomial(200, 0.7)?
b_imax_tiny = stat.binomial(9223372036854775807, 1e-18)?
b_imax_half = stat.binomial(9223372036854775807, 0.5)?
p_small = stat.poisson(5.0)?
p_ptrd = stat.poisson(60.0)?
p_large = stat.poisson(1e14)?
mut t_sum = 0.0
mut c_sum = 0.0
mut f_sum = 0.0
mut g_sum = 0.0
mut glt1_sum = 0.0
mut bt_sum = 0.0
mut bs_sum = 0.0
mut bb_sum = 0.0
mut bf_sum = 0.0
mut btiny_sum = 0.0
mut ps_sum = 0.0
mut pp_sum = 0.0
for _ in range(10000):
    t_sum += t.sample(&mut rng)?
    c_sum += c.sample(&mut rng)?
    f_sum += fdist.sample(&mut rng)?
    g_sum += g.sample(&mut rng)?
    glt1_sum += g_lt1.sample(&mut rng)?
    bt_sum += bt.sample(&mut rng)
    bs_sum += f64(b_small.sample(&mut rng))
    bb_sum += f64(b_btpe.sample(&mut rng))
    bf_sum += f64(b_flip.sample(&mut rng))
    btiny_sum += f64(b_tiny.sample(&mut rng))
    ps_sum += f64(p_small.sample(&mut rng)?)
    pp_sum += f64(p_ptrd.sample(&mut rng)?)
# Check Beta(1e-4, 1e-4) is U-shaped (not piled at 0.5) and Beta(1e308, 1e308) is ~0.5 (not 0.0)
mut tiny_mid = 0
for _ in range(500):
    v = bt_tiny.sample(&mut rng)
    if v > 0.1 and v < 0.9:
        unchecked:
            tiny_mid += 1
v_huge = bt_huge.sample(&mut rng)
# Check Binomial(i64.MAX, ...) does not trap and Poisson(1e14) is near 1e14
v_imax1 = b_imax_tiny.sample(&mut rng)
v_imax2 = b_imax_half.sample(&mut rng)
v_plarge = p_large.sample(&mut rng)?
# Expected means: t=0, c=6, f=12/10=1.2, g=1.5, glt1=0.4, bt=2/7, bs=3, bb=60, bf=140, btiny=5, ps=5, pp=60
print((t_sum / 10000.0).fabs() < 0.08, (c_sum / 10000.0 - 6.0).fabs() < 0.15, (f_sum / 10000.0 - 1.2).fabs() < 0.06)?
print((g_sum / 10000.0 - 1.5).fabs() < 0.06, (glt1_sum / 10000.0 - 0.4).fabs() < 0.05, (bt_sum / 10000.0 - 2.0 / 7.0).fabs() < 0.02)?
print((bs_sum / 10000.0 - 3.0).fabs() < 0.1, (bb_sum / 10000.0 - 60.0).fabs() < 0.4, (bf_sum / 10000.0 - 140.0).fabs() < 0.4, (btiny_sum / 10000.0 - 5.0).fabs() < 0.15)?
print((ps_sum / 10000.0 - 5.0).fabs() < 0.15, (pp_sum / 10000.0 - 60.0).fabs() < 0.4)?
print(tiny_mid < 20, (v_huge - 0.5).fabs() < 1e-12, v_imax1 >= 0, v_imax2 > 0, (f64(v_plarge) - 1e14).fabs() < 1e9)?
# Atomic RNG rollback on Overflow for fallible new samplers
saved_g = rng.state()
match stat.gamma(1.0, 5e-324)?.sample(&mut rng):
    case Err(stat.StatError.Overflow):
        print(rng.state() == saved_g)?
    case _:
        print("wrong")?
saved_p = rng.state()
match stat.poisson(1e20)?.sample(&mut rng):
    case Err(stat.StatError.Overflow):
        print(rng.state() == saved_p)?
    case _:
        print("wrong")?
"#,
        "True True True True\nTrue True True\nTrue True True\nTrue True True\nTrue\nTrue True True\nTrue True True\nTrue True\nTrue True\nTrue True\nTrue\nTrue True True\nTrue True True\nTrue True True True\nTrue True\nTrue True True True True\nTrue\nTrue",
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn new_distributions_allocate_nothing() {
    for optimize in [false, true] {
        native_mode(
            r#"
mut rng = random.seeded(11u64)
t = stat.student_t(5.0)?
c = stat.chi_squared(5.0)?
fdist = stat.fisher_f(5.0, 10.0)?
g = stat.gamma(3.0, 2.0)?
bt = stat.beta(2.0, 5.0)?
bn = stat.binomial(50, 0.3)?
ps = stat.poisson(40.0)?
print("__test_fail_allocations_after_0__")?
print("__test_begin_no_allocations__")?
r1 = t.cdf(1.5)? + t.inverse_cdf(0.9)? + t.sample(&mut rng)?
r2 = c.cdf(4.0)? + c.inverse_cdf(0.9)? + c.sample(&mut rng)?
r3 = fdist.cdf(2.0)? + fdist.inverse_cdf(0.9)? + fdist.sample(&mut rng)?
r4 = g.cdf(2.0)? + g.inverse_cdf(0.9)? + g.sample(&mut rng)?
r5 = bt.cdf(0.3)? + bt.inverse_cdf(0.5)? + bt.sample(&mut rng)
r6 = bn.pmf(15) + bn.cdf(15) + f64(bn.inverse_cdf(0.5)?) + f64(bn.sample(&mut rng))
r7 = ps.pmf(40) + ps.cdf(40) + f64(ps.inverse_cdf(0.5)?) + f64(ps.sample(&mut rng)?)
print("__test_restore_allocations__")?
print("__test_end_no_allocations__")?
print(math.isfinite(r1 + r2 + r3 + r4 + r5 + r6 + r7))?
"#,
            "True",
            optimize,
        );
    }
}

#[test]
fn round2_stat_edge_regressions() {
    native(
        r#"
mut rng = random.seeded(2026u64)
# 1. Beta extreme-underflow sampling polarity
bt_hi = stat.beta(1e-310, 1e-320)?
bt_lo = stat.beta(1e-320, 1e-310)?
mut s_hi = 0.0
mut s_lo = 0.0
for _ in range(200):
    s_hi += bt_hi.sample(&mut rng)
    s_lo += bt_lo.sample(&mut rng)
print(s_hi / 200.0 > 0.9, s_lo / 200.0 < 0.1)?
# 2. Binomial BTPE Stirling else-branch mean and variance (n=1000, p=0.4 -> mean=400, var=240)
b_btpe = stat.binomial(1000, 0.4)?
mut m1 = 0.0
mut m2 = 0.0
for _ in range(20000):
    v = f64(b_btpe.sample(&mut rng))
    m1 += v
    m2 += (v - 400.0) * (v - 400.0)
emp_mean = m1 / 20000.0
emp_var = m2 / 20000.0
print((emp_mean - 400.0).fabs() < 0.8, (emp_var - 240.0).fabs() < 12.0)?
# 3. Binomial.pmf large-n tiny-p (small k and k >= 10) without cancellation
b_p5a = stat.binomial(1000000000000000, 5e-15)?
b_p5b = stat.binomial(1000000000000000000, 5e-18)?
b_p20 = stat.binomial(1000000000000000000, 1e-17)?
print(close(b_p5a.pmf(5), 0.1754673697678507, rel=1e-9), close(b_p5b.pmf(5), 0.1754673697678507, rel=1e-9), close(b_p20.pmf(20), 0.0018660813139987594, rel=1e-9))?
# 4. Binomial.cdf and inverse_cdf deep lower tail (no 1 - betainc wipeout)
print(close(b_btpe.cdf(259), 5.523899594122469e-21, rel=1e-9), b_btpe.inverse_cdf(1e-20)? == 260)?
# 5. FisherF extreme skew pdf/cdf and large-x pdf without log(1-u) cancellation or 0/0
f_inf1 = stat.fisher_f(1e308, 10.0)?
f_inf2 = stat.fisher_f(10.0, 1e308)?
f_tail = stat.fisher_f(2.0, 20.0)?
f_zeroz = stat.fisher_f(1e308, 1e-300)?
print(close(f_inf1.pdf(1.0)?, 0.8773368488392536, rel=1e-11), close(f_inf2.pdf(1.0)?, 0.8773368488392536, rel=1e-11))?
print(close(f_inf1.cdf(1.0)?, 0.4404932850652124, rel=1e-11), close(f_inf2.cdf(1.0)?, 0.5595067149347877, rel=1e-11))?
print(close(f_tail.pdf(5e16)?, 2.0479999999999953e-173, rel=1e-10), f_zeroz.pdf(1e300)? == 0.0)?
# 6. FisherF tiny df sampling (no 0/0 NaN -> Overflow; advance RNG on Overflow since rollback preserves state)
f_tiny = stat.fisher_f(0.001, 0.001)?
mut f_ok = 0
for _ in range(50):
    match f_tiny.sample(&mut rng):
        case Ok(v):
            if math.isfinite(v) and v >= 0.0:
                unchecked:
                    f_ok += 1
        case Err(stat.StatError.Overflow):
            drop(rng.next_u64())
        case _:
            f_ok = -999
print(f_ok > 5)?
# 7. Atomic RNG rollback on Overflow for StudentT, ChiSquared, FisherF
saved_t = rng.state()
match stat.student_t(1e-300)?.sample(&mut rng):
    case Err(stat.StatError.Overflow):
        print(rng.state() == saved_t)?
    case _:
        print("wrong")?
c_max = stat.chi_squared(1.7976931348623157e308)?
print(math.isfinite(c_max.sample(&mut rng)?))?
saved_f = rng.state()
match stat.fisher_f(1.0, 1e-300)?.sample(&mut rng):
    case Err(stat.StatError.Overflow):
        print(rng.state() == saved_f)?
    case _:
        print("wrong")?
"#,
        "True True\nTrue True\nTrue True True\nTrue True\nTrue True\nTrue True\nTrue True\nTrue\nTrue\nTrue\nTrue",
    );
}

#[test]
fn round3_stat_edge_regressions() {
    native(
        r#"
# 1. FisherF.pdf skewed mode for 1e6 <= ratio <= 1e16 (no cancellation)
# For F(d1, d2) with d1 << d2 or d2 << d1, at x=1: pdf(1) ~ sqrt(min(d1, d2) / (4*pi))
f_12_20 = stat.fisher_f(1e12, 1e20)?
f_16_24 = stat.fisher_f(1e16, 1e24)?
f_24_16 = stat.fisher_f(1e24, 1e16)?
f_20_28 = stat.fisher_f(1e20, 1e28)?
f_28_20 = stat.fisher_f(1e28, 1e20)?
print(close(f_12_20.pdf(1.0)?, 282094.79177387814, rel=1e-7), close(f_16_24.pdf(1.0)?, 28209479.177387815, rel=1e-7), close(f_24_16.pdf(1.0)?, 28209479.177387815, rel=1e-7))?
print(close(f_20_28.pdf(1.0)?, 2820947917.7387815, rel=1e-7), close(f_28_20.pdf(1.0)?, 2820947917.7387815, rel=1e-7))?
# 2. FisherF.inverse_cdf lower and upper tails across d1 > d2 and d1 <= d2
f_100_50 = stat.fisher_f(100.0, 50.0)?
q_lo = f_100_50.inverse_cdf(1e-20)?
f_1_1 = stat.fisher_f(1.0, 1.0)?
q_hi1 = f_1_1.inverse_cdf(1.0 - 1e-9)?
f_half = stat.fisher_f(0.5, 0.5)?
q_hi2 = f_half.inverse_cdf(0.99999)?
print(q_lo > 0.1 and close(f_100_50.cdf(q_lo)?, 1e-20, rel=1e-10), close(q_hi1, 4.052847345693511e17, rel=1e-6), math.isfinite(q_hi2) and q_hi2 > 1e18)?
# 3. Binomial.cdf and inverse_cdf deep lower tail when p < 1e-4
b_1e7 = stat.binomial(10000000, 1e-5)?
b_1e9 = stat.binomial(1000000000, 1e-5)?
b_1e18 = stat.binomial(1000000000000000000, 1e-16)?
print(close(b_1e7.cdf(20), 1.904947207951e-22, rel=1e-9), b_1e7.inverse_cdf(1e-20)? == 23, b_1e9.inverse_cdf(1e-20)? == 9088)?
print(close(b_1e18.cdf(20), 1.905558742030e-22, rel=1e-9), b_1e18.inverse_cdf(1e-20)? == 23)?
# 4. Beta(1.5e308, 1.5e308) pdf/cdf/inverse_cdf without lbeta Overflow
bt_max = stat.beta(1.5e308, 1.5e308)?
print(bt_max.pdf(0.1)? == 0.0, bt_max.cdf(0.1)? == 0.0, close(bt_max.inverse_cdf(0.25)?, 0.5, rel=1e-14))?
# 5. StudentT subnormal inverse_cdf without sqrt overflow, and log-space Gamma/StudentT sampling
t_15 = stat.student_t(1.5)?
t_sub = t_15.inverse_cdf(1e-232)?
mut rng = random.seeded(42u64)
g_log = stat.gamma(0.001, 1e-200)?
mut g_pos = 0
for _ in range(30):
    match g_log.sample(&mut rng):
        case Ok(v):
            if v > 0.0 and math.isfinite(v):
                unchecked:
                    g_pos += 1
        case Err(stat.StatError.Overflow):
            drop(rng.next_u64())
        case _:
            g_pos = -999
print(math.isfinite(t_sub) and t_sub < -1e150, g_pos > 3)?
"#,
        "True True True\nTrue True\nTrue True True\nTrue True True\nTrue True\nTrue True True\nTrue True",
    );
}

#[test]
fn round4_stat_edge_regressions() {
    native(
        r#"
# 1. Beta pdf/cdf near x = 1 when a > b (no x - m cancellation)
bt_30 = stat.beta(1e30, 1e16)?
bt_24 = stat.beta(1e24, 1e16)?
print(bt_30.pdf(0.99999999999999)? == 0.0, bt_30.cdf(0.99999999999999)? == 1.0, close(bt_24.cdf(0.99999999)?, 0.06649, rel=1e-3))?
# 2. FisherF.inverse_cdf extreme skew lower tail + asymmetric root-side split
f_20_10 = stat.fisher_f(1e20, 10.0)?
f_1_16 = stat.fisher_f(1.0, 1e16)?
f_16_1 = stat.fisher_f(1e16, 1.0)?
f_1_001 = stat.fisher_f(1.0, 0.01)?
print(close(f_20_10.inverse_cdf(1e-20)?, 0.0843586832, rel=1e-7), close(f_1_16.inverse_cdf(0.6)?, 0.7083263008, rel=1e-7))?
print(close(f_16_1.inverse_cdf(0.45)?, 1.7523819100590246, rel=1e-10), math.isfinite(f_1_001.inverse_cdf(0.4)?) and f_1_001.inverse_cdf(0.4)? > 1e40)?
# 3. StudentT.inverse_cdf for df < 1 (root-side split + log-u underflow)
t_001 = stat.student_t(0.01)?
t_0001 = stat.student_t(0.001)?
t_00015 = stat.student_t(0.0015)?
print(close(t_001.inverse_cdf(0.4)?, -2.4646e8, rel=1e-3), close(t_0001.inverse_cdf(0.49)?, -9.399e6, rel=1e-3))?
q_tiny_t = t_00015.inverse_cdf(0.25)?
print(math.isfinite(q_tiny_t) and q_tiny_t < -1e195)?
# 4. Binomial.cdf and inverse_cdf for 1e-12 <= p < 1e-6 with large k (no 1 - p loss)
b_18 = stat.binomial(1000000000000000000, 2e-10)?
b_5e15 = stat.binomial(5000000000000000, 1e-9)?
print(close(b_18.cdf(199900000), 7.6573142e-13, rel=1e-5), close(b_5e15.cdf(4999999), 0.499940529, rel=1e-6), b_5e15.inverse_cdf(0.5)? == 5000000)?
# 5. Binomial BTPE large-n small-q unbiased mean (no z - w rounding bias)
mut rng = random.seeded(777u64)
b_btpe_big = stat.binomial(1000000000000000000, 1e-16)?
mut b_sum = 0.0
for _ in range(20000):
    b_sum += f64(b_btpe_big.sample(&mut rng))
print((b_sum / 20000.0 - 100.0).fabs() < 0.35)?
# 6. Small-df / small-shape continuous CDF tails (no discontinuous cliff to 0/1)
print(close(t_0001.cdf(-1e160)?, 0.3445, rel=1e-2), close(t_0001.cdf(1e160)?, 0.6555, rel=1e-2))?
f_s1 = stat.fisher_f(0.001, 1.0)?
f_s2 = stat.fisher_f(0.001, 0.001)?
g_s = stat.gamma(0.001, 1e-200)?
c_s = stat.chi_squared(0.001)?
print(close(f_s1.cdf(1e-302)?, 0.7034, rel=1e-2), close(f_s2.cdf(1e-305)?, 0.3519, rel=1e-2), close(f_s2.cdf(1e305)?, 0.6481, rel=1e-2))?
print(close(g_s.cdf(1e-200)?, 0.3983, rel=1e-2), g_s.inverse_cdf(0.4)? > 1e-205, close(c_s.cdf(5e-324)?, 0.689, rel=1e-2))?
"#,
        "True True True\nTrue True\nTrue True\nTrue True\nTrue\nTrue True True\nTrue\nTrue True\nTrue True True\nTrue True True",
    );
}

#[test]
fn round5_stat_edge_regressions() {
    native(
        r#"
# 1. FisherF.inverse_cdf lower tail when mid_p < p <= 0.5 (no power-law corruption or Overflow)
f_1000 = stat.fisher_f(1000.0, 500.0)?
q_f15 = f_1000.inverse_cdf(1e-15)?
q_f13 = f_1000.inverse_cdf(1e-13)?
q_f11 = f_1000.inverse_cdf(1e-11)?
f_1e6 = stat.fisher_f(1e6, 5e5)?
f_huge = stat.fisher_f(1.5e308, 1e308)?
print(close(q_f15, 0.5496198033, rel=1e-8), q_f15 < q_f13 and q_f13 < q_f11, close(f_1e6.inverse_cdf(1e-15)?, 0.980, rel=1e-2))?
print(close(f_huge.inverse_cdf(1e-15)?, 1.0, rel=1e-12))?
# 2. StudentT.cdf lower tails for df >= 100 and moderate |x| (no 1 - ib cancellation)
print(close(stat.student_t(200.0)?.cdf(-10.0)?, 1.188742e-19, rel=1e-5), close(stat.student_t(1000.0)?.cdf(-10.0)?, 8.335351e-23, rel=1e-5))?
print(close(stat.student_t(1e6)?.cdf(-10.0)?, 7.639305e-24, rel=1e-5), close(stat.student_t(1e14)?.cdf(-10.0)?, 7.619853e-24, rel=1e-5), close(stat.student_t(100.0)?.cdf(-9.0)?, 7.680385e-15, rel=1e-5))?
# 3. StudentT.inverse_cdf deep tails for df >= 200 (no 1 - two_q Overflow)
print(close(stat.student_t(200.0)?.inverse_cdf(1e-20)?, -10.365731871756132, rel=1e-11), close(stat.student_t(1000.0)?.inverse_cdf(1e-20)?, -9.467044815255939, rel=1e-11))?
print(close(stat.student_t(1000.0)?.inverse_cdf(1e-100)?, -23.930617087826455, rel=1e-11), close(stat.student_t(1e6)?.inverse_cdf(1e-17)?, -8.493948545044175, rel=1e-11))?
# 4. FisherF.cdf lower tails when d1 > d2 + extreme-skew underflow guards
print(close(f_1000.cdf(0.52)?, 1.800433e-18, rel=1e-5), close(stat.fisher_f(1e6, 1e5)?.cdf(0.94)?, 1.081862e-40, rel=1e-5))?
print(close(stat.fisher_f(1000.0, 100.0)?.cdf(0.35)?, 1.246747e-16, rel=1e-5), close(stat.fisher_f(0.001, 1e15)?.cdf(1e-321)?, 0.6886, rel=1e-2), close(stat.fisher_f(10.0, 1e-16)?.cdf(1e308)?, 3.73365e-14, rel=1e-3))?
# 5. Binomial.cdf monotonicity and accuracy for p = 1e-12, 1e-11 with b < 1e6
b_12 = stat.binomial(1000000000000000000, 1e-12)?
b_11 = stat.binomial(100000000000000000, 1e-11)?
print(close(b_12.cdf(999950), 0.480327, rel=1e-4), b_12.cdf(999950) < b_12.cdf(999980) and b_12.cdf(999980) < b_12.cdf(999995), b_12.inverse_cdf(0.5)? == 1000000)?
print(b_11.cdf(999980) < b_11.cdf(999990) and b_11.cdf(999995) < 0.5)?
"#,
        "True True True\nTrue\nTrue True\nTrue True True\nTrue True\nTrue True\nTrue True\nTrue True True\nTrue True True\nTrue",
    );
}

#[test]
fn round6_stat_edge_regressions() {
    native(
        r#"
# 1. StudentT.cdf small df at |x| <= 1 (no r*r overflow / NonFinite and no 0.5 cliff)
t_310 = stat.student_t(1e-310)?
t_16 = stat.student_t(1e-16)?
print(close(t_310.cdf(-1.0)?, 0.5, rel=1e-10), close(t_310.cdf(1.0)?, 0.5, rel=1e-10))?
c_m1 = t_16.cdf(-1.0)?
c_m1001 = t_16.cdf(-1.001)?
c_p1 = t_16.cdf(1.0)?
c_p1001 = t_16.cdf(1.001)?
print(close(c_m1, 0.5, rel=1e-10), c_m1001 <= c_m1 and c_p1 <= c_p1001)?
# 2. Binomial.cdf and inverse_cdf for p near 1 (1 - 1e-12, 1 - 1e-13) strictly monotone
n18 = 1000000000000000000
b_hi12 = stat.binomial(1000000000000000000, 1.0 - 1e-12)?
b_hi13 = stat.binomial(1000000000000000000, 1.0 - 1e-13)?
print(b_hi12.cdf(n18 - 999978) < b_hi12.cdf(n18 - 999977), b_hi12.cdf(n18 - 999978) < 0.501 and b_hi12.cdf(n18 - 999978) > 0.499)?
q_hi12 = b_hi12.inverse_cdf(0.5)?
q_hi12_m1 = unchecked:
    q_hi12 - 1
print(b_hi12.cdf(q_hi12) >= 0.5 and b_hi12.cdf(q_hi12_m1) < 0.5)?
print(b_hi13.cdf(n18 - 100032) < b_hi13.cdf(n18 - 100031), b_hi13.cdf(b_hi13.inverse_cdf(0.5)?) >= 0.5)?
# 3. FisherF.inverse_cdf subnormal v with small ratio stays finite (no (1-v)/v overflow)
f_subv = stat.fisher_f(2e6, 2e-4)?
q_subv = f_subv.inverse_cdf(0.068)?
print(math.isfinite(q_subv) and q_subv > 1e300)?
"#,
        "True True\nTrue True\nTrue True\nTrue\nTrue True\nTrue",
    );
}

#[test]
fn round7_stat_edge_regressions() {
    native(
        r#"
# 1. FisherF.inverse_cdf: underflow below 5e-324 in p <= 0.5 overflows cleanly or uses exact log-v power law
f_ovf1 = stat.fisher_f(2e12, 2e-4)?
f_ovf2 = stat.fisher_f(1e13, 1e-3)?
mut ovf_ok = True
match f_ovf1.inverse_cdf(0.5):
    case Err(stat.StatError.Overflow):
        pass
    case _:
        ovf_ok = False
match f_ovf2.inverse_cdf(0.5):
    case Err(stat.StatError.Overflow):
        pass
    case _:
        ovf_ok = False
q_fin = f_ovf2.inverse_cdf(0.301004)?
f_subv = stat.fisher_f(2e6, 2e-4)?
print(ovf_ok, close(q_fin, 1e308, rel=1e-2), close(f_subv.inverse_cdf(0.068)?, 1.234588e302, rel=1e-3))?
# 2. Binomial.cdf for n > 2^53 and p = 1 - 1e-16: no f64(k) quantization cliff to 0.0
n_max = 9223372036854775807
b_max = stat.binomial(9223372036854775807, 1.0 - 1e-16)?
c_m1 = b_max.cdf(n_max - 1535)
c_m2 = b_max.cdf(n_max - 1534)
n_2e18 = 2000000000000000000
b_2e18 = stat.binomial(2000000000000000000, 1.0 - 1e-16)?
print(c_m1 > 0.0 and c_m2 > c_m1, b_2e18.cdf(n_2e18 - 383) > b_2e18.cdf(n_2e18 - 384))?
# 3. FisherF.cdf log_r > 700 with b << a < 1.0 (no ln_a_beta_stat cancellation)
f_tiny_ab = stat.fisher_f(2e-50, 2e-66)?
c_lo = f_tiny_ab.cdf(1e287)?
c_hi = f_tiny_ab.cdf(1e290)?
print(c_hi >= c_lo * 0.9, close(c_hi, 1e-16, rel=1e-2))?
# 4. Round 8: ln_a_beta_stat cancellation-free for a <= 1e-3 across b < 1 and 1 <= b < 10
f_r8a = stat.fisher_f(0.9, 1e-16)?
mut r8_ovf = True
match f_r8a.inverse_cdf(3.76e-14):
    case Err(stat.StatError.Overflow):
        pass
    case _:
        r8_ovf = False
f_r8b = stat.fisher_f(1.4, 2e-16)?
f_r8c = stat.fisher_f(1.998, 2e-16)?
f_r8d = stat.fisher_f(16.0, 1.7e-15)?
match f_r8c.inverse_cdf(7.472e-14):
    case Err(stat.StatError.Overflow):
        pass
    case _:
        r8_ovf = False
match f_r8d.inverse_cdf(6.33e-13):
    case Err(stat.StatError.Overflow):
        pass
    case _:
        r8_ovf = False
print(r8_ovf, close(f_r8b.inverse_cdf(7.45e-14)?, 2.66e307, rel=2e-2), close(f_r8c.inverse_cdf(7.457e-14)?, 7.16e307, rel=2e-2), close(f_r8d.inverse_cdf(6.31e-13)?, 3.57e307, rel=2e-2))?
"#,
        "True True True\nTrue True\nTrue True\nTrue True True True",
    );
}
