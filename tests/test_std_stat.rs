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
        "import std.stat as stat\nimport std.random as random\nimport std.math as math\n\ndef close(a: f64, b: f64) -> bool:\n    (a-b).fabs() <= 2e-13 * math.max(1e-300, b.fabs())\n\ndef main() -> Result[(), AllocError | IoError | stat.StatError]:\n{body}    Ok(())\n"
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
print(close(t1.inverse_cdf(0.975)?, 12.70620473617467), close(t2.inverse_cdf(0.975)?, 4.302652729749457))?
print(close(t5.inverse_cdf(0.975)?, 2.570581835636313), close(t10.inverse_cdf(0.975)?, 2.228138851986273))?
print(close(t30.inverse_cdf(0.975)?, 2.042272456301237), close(t100.inverse_cdf(0.975)?, 1.983971518523553))?
print(t5.cdf(0.0)? == 0.5, close(t5.cdf(t5.inverse_cdf(0.975)?)?, 0.975), close(t5.cdf(-t5.inverse_cdf(0.975)?)?, 0.025))?
print(close(t1.pdf(0.0)?, 1.0 / f64.PI))?
# Chi-squared: df=2 is Exponential(rate=0.5)
c2 = stat.chi_squared(2.0)?
c10 = stat.chi_squared(10.0)?
print(c2.pdf(0.0)? == 0.5, close(c2.cdf(2.0)?, 1.0 - (-1.0).exp()), close(c2.inverse_cdf(0.5)?, 2.0 * (2.0).log()))?
print(close(c10.cdf(c10.inverse_cdf(0.95)?)?, 0.95), close(c10.cdf(c10.inverse_cdf(0.01)?)?, 0.01))?
# Fisher F
fdist = stat.fisher_f(5.0, 10.0)?
print(fdist.cdf(0.0)? == 0.0, fdist.cdf(f64.INF)? == 1.0)?
print(close(fdist.cdf(fdist.inverse_cdf(0.95)?)?, 0.95), close(fdist.cdf(fdist.inverse_cdf(0.1)?)?, 0.1))?
# Gamma: Gamma(1, rate) == Exponential(rate)
g1 = stat.gamma(1.0, 2.0)?
g5 = stat.gamma(5.0, 2.0)?
print(close(g1.pdf(1.0)?, 2.0 * (-2.0).exp()), close(g1.cdf(1.0)?, 1.0 - (-2.0).exp()))?
print(close(g5.cdf(g5.inverse_cdf(0.9)?)?, 0.9), close(g5.cdf(g5.inverse_cdf(0.05)?)?, 0.05))?
# Beta: Beta(1, 1) == Uniform(0, 1)
b11 = stat.beta(1.0, 1.0)?
b25 = stat.beta(2.0, 5.0)?
print(b11.pdf(0.3)? == 1.0, b11.cdf(0.3)? == 0.3, b11.inverse_cdf(0.3)? == 0.3)?
print(close(b25.cdf(0.3)?, 0.579825), close(b25.inverse_cdf(0.579825)?, 0.3))?
# Domain and boundary overflow checks
print(stat.student_t(0.0).is_err(), stat.chi_squared(-1.0).is_err(), stat.fisher_f(0.0, 5.0).is_err())?
print(stat.gamma(0.0, 1.0).is_err(), stat.beta(1.0, -1.0).is_err())?
print(stat.chi_squared(1.0)?.pdf(0.0).is_err(), stat.beta(0.5, 0.5)?.pdf(0.0).is_err())?
"#,
        "True True\nTrue True\nTrue True\nTrue True True\nTrue\nTrue True True\nTrue True\nTrue True\nTrue True\nTrue True\nTrue True\nTrue True True\nTrue True\nTrue True True\nTrue True\nTrue True",
    );
}

#[test]
fn binomial_and_poisson_distributions_and_sampling() {
    native(
        r#"
# Binomial(10, 0.5)
b = stat.binomial(10, 0.5)?
print(close(b.pmf(0), 1.0 / 1024.0), close(b.pmf(5), 252.0 / 1024.0), b.pmf(-1) == 0.0, b.pmf(11) == 0.0)?
print(close(b.cdf(5), (1.0 + 10.0 + 45.0 + 120.0 + 210.0 + 252.0) / 1024.0), b.cdf(-1) == 0.0, b.cdf(10) == 1.0)?
print(b.inverse_cdf(0.0)? == 0, b.inverse_cdf(0.5)? == 5, b.inverse_cdf(1.0)? == 10)?
# Poisson(4.0)
p = stat.poisson(4.0)?
print(close(p.pmf(0), (-4.0).exp()), close(p.pmf(4), (256.0 / 24.0) * (-4.0).exp()), p.pmf(-1) == 0.0)?
print(close(p.cdf(2), (-4.0).exp() * (1.0 + 4.0 + 8.0)), p.cdf(-1) == 0.0)?
print(p.inverse_cdf(0.0)? == 0, p.inverse_cdf(0.5)? == 4, p.inverse_cdf(1.0).is_err())?
print(stat.binomial(5, 1.5).is_err(), stat.poisson(0.0).is_err())?
# Empirical moments for new samplers (small + large regimes for Binomial and Poisson)
mut rng = random.seeded(999u64)
t = stat.student_t(10.0)?
g = stat.gamma(3.0, 2.0)?
bt = stat.beta(2.0, 5.0)?
b_small = stat.binomial(10, 0.3)?
b_btpe = stat.binomial(200, 0.3)?
p_small = stat.poisson(5.0)?
p_ptrd = stat.poisson(60.0)?
mut t_sum = 0.0
mut g_sum = 0.0
mut bt_sum = 0.0
mut bs_sum = 0.0
mut bb_sum = 0.0
mut ps_sum = 0.0
mut pp_sum = 0.0
for _ in range(10000):
    t_sum += t.sample(&mut rng)?
    g_sum += g.sample(&mut rng)?
    bt_sum += bt.sample(&mut rng)
    bs_sum += f64(b_small.sample(&mut rng))
    bb_sum += f64(b_btpe.sample(&mut rng))
    ps_sum += f64(p_small.sample(&mut rng)?)
    pp_sum += f64(p_ptrd.sample(&mut rng)?)
# Expected means: t=0, gamma=1.5, beta=2/7~0.2857, b_small=3, b_btpe=60, p_small=5, p_ptrd=60
print((t_sum / 10000.0).fabs() < 0.08, (g_sum / 10000.0 - 1.5).fabs() < 0.06, (bt_sum / 10000.0 - 2.0 / 7.0).fabs() < 0.02)?
print((bs_sum / 10000.0 - 3.0).fabs() < 0.1, (bb_sum / 10000.0 - 60.0).fabs() < 0.4)?
print((ps_sum / 10000.0 - 5.0).fabs() < 0.15, (pp_sum / 10000.0 - 60.0).fabs() < 0.4)?
"#,
        "True True True True\nTrue True True\nTrue True True\nTrue True True\nTrue True\nTrue True True\nTrue True\nTrue True True\nTrue True\nTrue True",
    );
}
