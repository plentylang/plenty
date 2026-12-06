//! The bundled standard library is checked and emitted as ordinary Plenty.
use std::process::Command;

mod support;

fn run(body: &str) -> String {
    run_mode(body, false)
}

fn run_mode(body: &str, optimize: bool) -> String {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("main.plenty");
    std::fs::write(
        &source,
        format!("import std.math as math\ntype Real = Result[f64, math.MathError]\ntype Integer = Result[u64, math.MathError]\ntype Rounded = Result[i64, math.MathError]\ntype Close = Result[bool, math.MathError]\ndef main() -> Result[(), AllocError | IoError | math.MathError | OverflowError[i16] | OverflowError[i32] | OverflowError[i64] | OverflowError[u64]]:\n{body}    Ok(())\n"),
    )
    .unwrap();
    plenty::check_file(&source, None).unwrap();
    let program = dir.path().join("program");
    plenty::compile_file_to_executable_with_options(
        &source,
        &program,
        None,
        &plenty::CompileOptions {
            optimize,
            ..Default::default()
        },
    )
    .unwrap();
    let output = Command::new(program).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn floating_algorithms_and_generic_helpers() {
    assert_eq!(
        run(r#"    print(math.sqrt(9.0)?)?
    print(math.log2(8.0)?)?
    print(math.log10(100.0)?)?
    print(math.log_base(8.0, 2.0)?)?
    print(math.exp2(3.0)?)?
    print(math.expm1(1e-20)? == 1e-20)?
    print(math.log1p(1e-20)? == 1e-20)?
    print(math.isclose(math.cbrt(-8.0)?, -2.0, 1e-14, 0.0)?)?
    print(math.sin(0.0)?)?
    print(math.cos(0.0)?)?
    print(math.tan(0.0)?)?
    print(math.asin(0.0)?)?
    print(math.acos(1.0)?)?
    print(math.atan(0.0)?)?
    print(math.atan2(0.0, 1.0)?)?
    print(math.sinh(0.0)?)?
    print(math.cosh(0.0)?)?
    print(math.tanh(0.0)?)?
    print(math.asinh(0.0)?)?
    print(math.acosh(1.0)?)?
    print(math.atanh(0.0)?)?
    print(math.isclose(math.radians(180.0), f64.PI, 1e-15, 0.0)?)?
    print(math.degrees(f64.PI))?
    print(math.pow(2.0, -3.0)?)?
    print(math.fmod(-7.5, 2.0)?)?
    print(math.floor(-2.5)?)?
    print(math.ceil(-2.5)?)?
    print(math.trunc(-2.5)?)?
    print(math.abs(-7i32)?)?
    print(math.min(3u8, 2u8))?
    print(math.max(3.0f32, 2.0f32))?
    items = [2i16, 3, 4]?
    print(math.sum(&items, 1i16)?)?
    print(math.prod(&items, 1i16)?)?
"#),
        "3.0\n3.0\n2.0\n3.0\n8.0\nTrue\nTrue\nTrue\n0.0\n1.0\n0.0\n0.0\n0.0\n0.0\n0.0\n0.0\n1.0\n0.0\n0.0\n0.0\n0.0\nTrue\n180.0\n0.125\n-1.5\n-3\n-2\n-2\n7\n2\n3.0\n10\n24\n"
    );
}

#[test]
fn round_uses_ties_to_even_and_checked_integer_bounds() {
    let output = run(r#"    print(math.round(2.5)?)?
    print(math.round(3.5)?)?
    print(math.round(-2.5)?)?
    print(math.round(-3.5)?)?
    print(math.round(-0.0)?)?
    print(math.round(-9223372036854775808.0)?)?
    print(math.round(9223372036854775808.0) == Rounded.Err(math.MathError.Overflow))?
    print(math.round(f64.INF) == Rounded.Err(math.MathError.Overflow))?
    print(math.round(f64.NAN) == Rounded.Err(math.MathError.Domain))?
    print((2.5f32).round())?
    print((-3.5f32).round())?
    print((0.0).copysign((-0.1).round()))?
"#);
    assert_eq!(
        output,
        "2\n4\n-2\n-4\n0\n-9223372036854775808\nTrue\nTrue\nTrue\n2.0\n-4.0\n-0.0\n"
    );
}

#[test]
fn quotient_and_remainder_agree_at_integer_edges() {
    let output = run(r#"    print(math.divmod(7, 3)?)?
    print(math.divmod(-7, 3)?)?
    print(math.divmod(7, -3)?)?
    print(math.divmod(-7, -3)?)?
    print(math.divmod(i64.MIN, 1)?)?
    print(math.divmod(u64.MAX, 2u64)?)?
    print(math.divmod(-128i8, 3i8)?)?
    print(math.divmod(255u8, 255u8)?)?
    print(math.divmod(1, 0) == Result[(i64, i64), math.MathError].Err(math.MathError.Domain))?
    print(math.divmod(i64.MIN, -1) == Result[(i64, i64), math.MathError].Err(math.MathError.Overflow))?
    print(math.divmod(i8.MIN, -1i8) == Result[(i8, i8), math.MathError].Err(math.MathError.Overflow))?
"#);
    assert_eq!(
        output,
        "(2, 1)\n(-3, 2)\n(-3, -2)\n(2, -1)\n(-9223372036854775808, 0)\n(9223372036854775807, 1)\n(-43, 1)\n(1, 0)\nTrue\nTrue\nTrue\n"
    );
}

#[test]
fn floating_divmod_preserves_signs_and_recovers_errors() {
    let output = run(r#"    print(math.divmod_float(7.5, 2.0)?)?
    print(math.divmod_float(-7.5, 2.0)?)?
    print(math.divmod_float(7.5, -2.0)?)?
    print(math.divmod_float(-7.5, -2.0)?)?
    print(math.divmod_float(1.0, 0.1)?)?
    q, r = math.divmod_float(-0.0, 2.0)?
    print(q.copysign(q))?
    print(r)?
    q2, r2 = math.divmod_float(0.0, -2.0)?
    print(q2)?
    print(r2)?
    print(math.divmod_float(1.0, 0.0) == Result[(f64, f64), math.MathError].Err(math.MathError.Domain))?
    print(math.divmod_float(f64.INF, 2.0) == Result[(f64, f64), math.MathError].Err(math.MathError.Domain))?
    print(math.divmod_float(f64.NAN, 2.0) == Result[(f64, f64), math.MathError].Err(math.MathError.Domain))?
    print(math.divmod_float(1e308, 1e-308) == Result[(f64, f64), math.MathError].Err(math.MathError.Overflow))?
"#);
    assert_eq!(
        output,
        "(3.0, 1.5)\n(-4.0, 0.5)\n(-4.0, -0.5)\n(3.0, -1.5)\n(9.0, 0.09999999999999995)\n-0.0\n0.0\n-0.0\n-0.0\nTrue\nTrue\nTrue\nTrue\n"
    );
}

#[test]
fn collection_extrema_and_borrowed_iterable_folds() {
    let output = run(r#"    values = [4i16, -2, 7]?
    print(math.min_all(&values).unwrap())?
    print(math.max_all(&values).unwrap())?
    empty: list[i64] = []?
    print(math.min_all(&empty) == Option[i64].Nothing)?
    print(math.max_all(&empty) == Option[i64].Nothing)?
    words = ['z', 'a', 'b']?
    print(math.min_all(&words).unwrap())?
    print(math.max_all(&words).unwrap())?
    zeros = [-0.0, 0.0]?
    print(math.min_all(&zeros).unwrap())?
    print(math.max_all(&zeros).unwrap())?
    interval = range(1, 5)
    print(math.sum(&interval, 0)?)?
    print(math.prod_iter(&interval, 1)?)?
    unique = {2, 3, 4}?
    print(math.sum(&unique, 0)?)?
    print(math.prod_iter(&unique, 1)?)?
    mapping = {2: 'a', 3: 'b'}?
    print(math.sum(&mapping, 0)?)?
    print(math.prod_iter(&mapping, 1)?)?
    print(math.sum(&values, 0i16)?)?
    print(math.prod_iter(&empty, 7)?)?
    print(len(values))?
    print(len(unique))?
    print(len(mapping))?
"#);
    assert_eq!(
        output,
        "-2\n7\nTrue\nTrue\na\nz\n-0.0\n0.0\n10\n24\n9\n24\n5\n6\n9\n7\n3\n3\n2\n"
    );
}

#[test]
fn standard_math_constants_are_values_with_aliases() {
    let output = run(r#"    print(math.pi == f64.PI)?
    print(math.e == f64.E)?
    print(math.tau == f64.TAU)?
    print(math.isinf(math.inf))?
    print(math.isnan(math.nan))?
"#);
    assert_eq!(output, "True\nTrue\nTrue\nTrue\nTrue\n");
}

#[test]
fn recoverable_errors_and_ieee_special_values() {
    assert_eq!(
        run(
            r#"    print(math.sqrt(-1.0) == Real.Err(math.MathError.Domain))?
    print(math.log(0.0) == Real.Err(math.MathError.Domain))?
    print(math.log1p(-1.0) == Real.Err(math.MathError.Domain))?
    print(math.log_base(2.0, 1.0) == Real.Err(math.MathError.Domain))?
    print(math.asin(2.0) == Real.Err(math.MathError.Domain))?
    print(math.acosh(0.0) == Real.Err(math.MathError.Domain))?
    print(math.atanh(1.0) == Real.Err(math.MathError.Domain))?
    print(math.sin(f64.INF) == Real.Err(math.MathError.Domain))?
    print(math.exp(1000.0) == Real.Err(math.MathError.Overflow))?
    print(math.cosh(1000.0) == Real.Err(math.MathError.Overflow))?
    print(math.pow(-2.0, 0.5) == Real.Err(math.MathError.Domain))?
    print(math.pow(0.0, -1.0) == Real.Err(math.MathError.Domain))?
    print(math.pow(2.0, 1024.0) == Real.Err(math.MathError.Overflow))?
    print(math.fmod(1.0, 0.0) == Real.Err(math.MathError.Domain))?
    print(math.floor(f64.NAN) == Rounded.Err(math.MathError.Domain))?
    print(math.ceil(f64.INF) == Rounded.Err(math.MathError.Overflow))?
    print(math.trunc(9223372036854775808.0) == Rounded.Err(math.MathError.Overflow))?
    print(math.trunc(-9223372036854775808.0)? == i64.MIN)?
    print(math.isnan(math.sqrt(f64.NAN)?))?
    print(math.sqrt(f64.INF)?)?
    print(math.exp(-1000.0)?)?
    print(math.isfinite(f64.NAN))?
    print(math.isfinite(f64.INF))?
    print(math.isfinite(0.0))?
    print(math.isinf(-f64.INF))?
    print(math.copysign(1.0, -0.0))?
    print(math.fabs(-0.0))?
    print(math.copysign(1.0, math.sqrt(-0.0)?))?
    print(math.isclose(f64.INF, f64.INF, 1e-9, 0.0)?)?
    print(math.isclose(f64.INF, -f64.INF, f64.INF, f64.INF)?)?
    print(math.isclose(f64.NAN, f64.NAN, 1e-9, 0.0)?)?
    print(math.isclose(1.0, 1.0, -1.0, 0.0) == Close.Err(math.MathError.Domain))?
"#
        ),
        format!(
            "{}inf\n0.0\nFalse\nFalse\nTrue\nTrue\n-1.0\n0.0\n-1.0\nTrue\nFalse\nFalse\nTrue\n",
            "True\n".repeat(19)
        )
    );
}

#[test]
fn nontrivial_float_values_match_reference_and_integer_results_match_wider_oracles() {
    let mut body = String::new();
    let cases = [
        ("exp(0.75)", 0.75f64.exp()),
        ("sin(0.75)", 0.75f64.sin()),
        ("cos(0.75)", 0.75f64.cos()),
        ("tan(0.75)", 0.75f64.tan()),
        ("asin(0.75)", 0.75f64.asin()),
        ("acos(0.75)", 0.75f64.acos()),
        ("atan(0.75)", 0.75f64.atan()),
        ("atan2(0.75, -0.5)", 0.75f64.atan2(-0.5)),
        ("sinh(0.75)", 0.75f64.sinh()),
        ("cosh(0.75)", 0.75f64.cosh()),
        ("tanh(0.75)", 0.75f64.tanh()),
        ("asinh(0.75)", 0.75f64.asinh()),
        ("acosh(1.75)", 1.75f64.acosh()),
        ("atanh(0.75)", 0.75f64.atanh()),
    ];
    for (expr, expected) in cases {
        body.push_str(&format!(
            "    print(math.isclose(math.{expr}?, {expected:?}, 1e-14, 0.0)?)?\n"
        ));
    }
    let mut assertions = cases.len();
    // Pascal's recurrence is independent of the library's cancellation algorithm.
    let mut previous = vec![1u128];
    for n in 1..=70 {
        let mut row = vec![1u128; n + 1];
        for k in 1..n {
            row[k] = previous[k - 1] + previous[k];
        }
        for k in [0, 1, n / 2, n - 1, n] {
            let expected = match u64::try_from(row[k]) {
                Ok(value) => format!("Integer.Ok({value}u64)"),
                Err(_) => "Integer.Err(math.MathError.Overflow)".into(),
            };
            body.push_str(&format!(
                "    print(math.comb({n}u64, {k}u64) == {expected})?\n"
            ));
            assertions += 1;
        }
        previous = row;
    }
    // Test either side of large perfect squares without floating conversion.
    for root in [2u64, 3, 100_000, 4_294_967_294, 4_294_967_295] {
        let square = root * root;
        for (n, expected) in [(square - 1, root - 1), (square, root), (square + 1, root)] {
            body.push_str(&format!(
                "    print(math.isqrt({n}u64) == {expected}u64)?\n"
            ));
            assertions += 1;
        }
    }
    assert_eq!(run(&body), "True\n".repeat(assertions));
}

#[test]
fn generic_helpers_preserve_magnitudes_ties_nan_and_empty_start_values() {
    assert_eq!(
        run(r#"    print(math.abs(5u64)?)?
    print(math.copysign(1.0, math.abs_float(-0.0)))?
    print(math.min(-0.0, 0.0))?
    print(math.isnan(math.min(f64.NAN, 1.0)))?
    print(math.isnan(math.max(1.0, f64.NAN)))?
    empty: list[f64] = []?
    print(math.sum(&empty, 2.5))?
    print(math.prod_float(&empty, 2.5))?
"#),
        "5\n1.0\n-0.0\nTrue\nTrue\n2.5\n2.5\n"
    );
}

#[rstest::rstest]
#[case("f32", false)]
#[case("f64", false)]
#[case("f32", true)]
#[case("f64", true)]
fn extrema_propagate_nan_and_preserve_ordered_values(#[case] ty: &str, #[case] optimize: bool) {
    let mut body = String::new();
    let mut assertions = 0;
    for (index, values) in [
        "NAN, 1.0, 2.0",
        "1.0, NAN, 2.0",
        "1.0, 2.0, NAN",
        "NAN",
        "NAN, NAN",
    ]
    .iter()
    .enumerate()
    {
        let values = values.replace("NAN", &format!("{ty}.NAN"));
        body.push_str(&format!("    values_{index}: list[{ty}] = [{values}]?\n"));
        for operation in ["min", "max"] {
            body.push_str(&format!(
                "    print(math.isnan(f64(math.{operation}_all(&values_{index}).unwrap())))?\n"
            ));
            assertions += 1;
        }
        // The borrowed helpers must leave the input intact.
        body.push_str(&format!(
            "    print(len(values_{index}) == {})?\n",
            values.split(',').count()
        ));
        assertions += 1;
    }
    for operation in ["min", "max"] {
        for pair in [
            format!("{ty}.NAN, 1.0{ty}"),
            format!("1.0{ty}, {ty}.NAN"),
            format!("{ty}.NAN, {ty}.NAN"),
        ] {
            body.push_str(&format!(
                "    print(math.isnan(f64(math.{operation}({pair}))))?\n"
            ));
            assertions += 1;
        }
    }
    body.push_str(&format!(
        "    empty: list[{ty}] = []?\n    singleton = [4.0{ty}]?\n    finite = [2.0{ty}, -3.0, 2.0]?\n    extremes = [{ty}.INF, 0.0{ty}, -{ty}.INF]?\n"
    ));
    for (operation, finite, extreme) in [("min", "-3.0", "-"), ("max", "2.0", "")] {
        body.push_str(&format!(
            "    print(math.{operation}_all(&empty) == Option[{ty}].Nothing)?\n    print(math.{operation}_all(&singleton).unwrap() == 4.0{ty})?\n    print(math.{operation}_all(&finite).unwrap() == {finite}{ty})?\n    print(math.{operation}_all(&extremes).unwrap() == {extreme}{ty}.INF)?\n    print(math.{operation}(-{ty}.INF, {ty}.INF) == {extreme}{ty}.INF)?\n"
        ));
        assertions += 5;
    }
    // IEEE 754-2019 minimum/maximum order -0.0 below 0.0 in either order.
    for (index, first, second) in [(0, "-0.0", "0.0"), (1, "0.0", "-0.0")] {
        body.push_str(&format!(
            "    zeros_{index} = [{first}{ty}, {second}{ty}]?\n"
        ));
        for (operation, sign) in [("min", "-1.0"), ("max", "1.0")] {
            body.push_str(&format!(
                "    print(math.copysign(1.0, f64(math.{operation}_all(&zeros_{index}).unwrap())) == {sign})?\n    print(math.copysign(1.0, f64(math.{operation}({first}{ty}, {second}{ty}))) == {sign})?\n"
            ));
            assertions += 2;
        }
    }
    assert_eq!(run_mode(&body, optimize), "True\n".repeat(assertions));
}

#[rstest::rstest]
#[case(false)]
#[case(true)]
/// Tuple extrema use sorting's total order, so argument order never changes
/// the result and it agrees with `sorted` (issue #616).
fn extrema_keep_tuple_total_order(#[case] optimize: bool) {
    let body = r#"    first = (1.0, f64.NAN)
    last = (2.0, f64.NAN)
    middle = (1.5, 0.0)
    print(math.min(first, middle)[0])?
    print(math.min(middle, last)[0])?
    print(math.max(first, middle)[0])?
    print(math.max(middle, last)[0])?
    tuples = [middle, last, first]?
    print(math.min_all(&tuples).unwrap()[0])?
    print(math.max_all(&tuples).unwrap()[0])?
    nan_fields = [(f64.NAN,), (1.0,)]?
    print(math.min_all(&nan_fields).unwrap()[0])?
    print(math.isnan(math.max_all(&nan_fields).unwrap()[0]))?
    zeros = [(0.0,), (-0.0,)]?
    print(math.min_all(&zeros).unwrap()[0])?
    print(math.max_all(&zeros).unwrap()[0])?
    print(math.min((0.0,), (-0.0,))[0])?
    print(math.min((-0.0,), (0.0,))[0])?
    print(math.max((-0.0,), (0.0,))[0])?
    flipped = [(1.0,), (f64.NAN,)]?
    print(math.min_all(&flipped).unwrap()[0])?
    print(math.isnan(math.max_all(&flipped).unwrap()[0]))?
    ordered = sorted(&tuples)?
    print(math.min_all(&tuples).unwrap()[0] == ordered[0][0])?
    print(math.max_all(&tuples).unwrap()[0] == ordered[-1][0])?
    print(math.min("z", "a"))?
    print(math.max("z", "a"))?
"#;
    assert_eq!(
        run_mode(body, optimize),
        "1.0\n1.5\n1.5\n2.0\n1.0\n2.0\n1.0\nTrue\n-0.0\n0.0\n-0.0\n-0.0\n0.0\n1.0\nTrue\nTrue\nTrue\na\nz\n"
    );
}

#[test]
fn tolerance_comparison_covers_relative_absolute_and_special_input_rules() {
    assert_eq!(
        run(r#"    print(math.isclose(1.0, 1.0000000001, 1e-9, 0.0)?)?
    print(math.isclose(1.0, 1.0001, 1e-9, 0.0)?)?
    print(math.isclose(0.0, 1e-12, 0.0, 1e-10)?)?
    print(math.isclose(0.0, 1e-12, 1e-9, 0.0)?)?
    print(math.isclose(1.0, f64.INF, f64.INF, f64.INF)?)?
    print(math.isclose(1.0, 1.0, f64.NAN, f64.NAN)?)?
    print(math.isclose(1.0, 1.0, 0.0, -1.0) == Close.Err(math.MathError.Domain))?
    print(math.pow(f64.NAN, 0.0)?)?
    print(math.pow(1.0, f64.NAN)?)?
    print(math.pow(0.0, -f64.INF)?)?
"#),
        "True\nFalse\nTrue\nFalse\nFalse\nTrue\nTrue\n1.0\n1.0\ninf\n"
    );
}

#[cfg(feature = "runtime-checks")]
#[test]
fn math_algorithms_and_error_construction_allocate_nothing() {
    let output = run(r#"    values = [2u64, 3, 4]?
    print('__test_begin_no_allocations__')?
    print('__test_fail_allocations_after_0__')?
    root = math.sqrt(4.0)?
    domain = math.sqrt(-1.0)
    overflow = math.exp(1000.0)
    near = math.isclose(1.0, 1.0000000001, 1e-9, 0.0)?
    choose = math.comb(67, 33)?
    integer = math.isqrt(u64.MAX)
    total = math.sum(&values, 0u64)?
    rounded = math.round(3.5)?
    pair = math.divmod(u64.MAX, 2u64)?
    float_pair = math.divmod_float(-7.5, 2.0)?
    lowest = math.min_all(&values).unwrap()
    highest = math.max_all(&values).unwrap()
    interval = range(1, 5)
    folded = math.sum(&interval, 0)?
    product = math.prod_iter(&interval, 1)?
    constant = math.pi
    print('__test_restore_allocations__')?
    print('__test_end_no_allocations__')?
    print(root)?
    print(domain == Real.Err(math.MathError.Domain))?
    print(overflow == Real.Err(math.MathError.Overflow))?
    print(near)?
    print(choose)?
    print(integer)?
    print(total)?
    print(rounded)?
    print(pair)?
    print(float_pair)?
    print(lowest)?
    print(highest)?
    print(folded)?
    print(product)?
    print(constant == f64.PI)?
"#);
    let visible: Vec<_> = output
        .lines()
        .filter(|line| !line.starts_with("__test_"))
        .collect();
    assert_eq!(
        visible.join("\n"),
        "2.0\nTrue\nTrue\nTrue\n14226520737620288370\n4294967295\n9\n4\n(9223372036854775807, 1)\n(-4.0, 0.5)\n2\n4\n10\n24\nTrue"
    );
}

/// B95: `factorial` takes `NonNegative[i64]`, so a negative literal is a
/// compile error rather than `Domain`.
#[test]
fn negative_factorial_literal_is_rejected() {
    let error = support::check_file_error(
        "import std.math as math\ndef main() -> Result[(), AllocError | IoError | math.MathError]:\n    print(math.factorial(-1)?)?\n    Ok(())\n",
    );
    assert!(error.contains("NonNegative"), "{error}");
}

#[test]
fn fixed_width_integer_algorithms_cover_the_range() {
    assert_eq!(
        run(r#"    print(math.factorial(0)?)?
    print(math.factorial(20)?)?
    print(math.factorial(21) == Integer.Err(math.MathError.Overflow))?
    print(math.gcd(0, 0))?
    print(math.gcd(u64.MAX, u64.MAX))?
    print(math.gcd(48, 18))?
    print(math.lcm(0, u64.MAX)?)?
    print(math.lcm(12, 18)?)?
    print(math.lcm(u64.MAX, 2) == Integer.Err(math.MathError.Overflow))?
    print(math.isqrt(0))?
    print(math.isqrt(1))?
    print(math.isqrt(15))?
    print(math.isqrt(16))?
    print(math.isqrt(u64.MAX))?
    print(math.perm(5, 3)?)?
    print(math.perm(5, 6)?)?
    print(math.perm(u64.MAX, 0)?)?
    print(math.perm(u64.MAX, 1)?)?
    print(math.perm(u64.MAX, 2) == Integer.Err(math.MathError.Overflow))?
    print(math.comb(5, 2)?)?
    print(math.comb(5, 6)?)?
    print(math.comb(u64.MAX, 1)?)?
    print(math.comb(67, 33)?)?
    print(math.comb(68, 34) == Integer.Err(math.MathError.Overflow))?
"#),
        "1\n2432902008176640000\nTrue\n0\n18446744073709551615\n6\n0\n36\nTrue\n0\n1\n3\n4\n4294967295\n60\n0\n1\n18446744073709551615\nTrue\n10\n0\n18446744073709551615\n14226520737620288370\nTrue\n"
    );
}

#[test]
fn every_listed_standard_module_imports() {
    // The unknown-module diagnostic and module loading share one table; this
    // keeps the listed names importable (issue #217).
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("main.plenty");
    std::fs::write(&source, "import std.missing\ndef main() -> ():\n    pass\n").unwrap();
    let message = plenty::check_file(&source, None).unwrap_err().to_string();
    let listed = message.split("available modules: ").nth(1).unwrap();
    let names: Vec<_> = listed.lines().next().unwrap().split(", ").collect();
    assert!(names.contains(&"std.db.sqlite"), "{message}");
    // Retained allocators and actor operations intentionally cannot coexist,
    // even in unrelated lowered bodies. Keep both import checks, separately.
    // A module may export a function with the same name as a child module
    // (std.cli.ansi). Give each import its own binding.
    let imports: String = names
        .iter()
        .filter(|name| **name != "std.alloc")
        .enumerate()
        .map(|(index, name)| format!("import {name} as module_{index}\n"))
        .collect();
    std::fs::write(&source, format!("{imports}def main() -> ():\n    pass\n")).unwrap();
    if let Err(error) = plenty::check_file(&source, None) {
        panic!("{error}");
    }
    std::fs::write(&source, "import std.alloc\ndef main() -> ():\n    pass\n").unwrap();
    plenty::check_file(&source, None).unwrap();
}

#[test]
fn std_is_reserved_and_unknown_modules_fail_without_filesystem_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("main.plenty");
    std::fs::write(&source, "import std.missing\ndef main() -> ():\n    pass\n").unwrap();
    assert!(
        plenty::check_file(&source, None)
            .unwrap_err()
            .to_string()
            .contains("unknown standard library module")
    );
    // A `std/` without Plenty files is not a namespace, so it reserves nothing.
    std::fs::create_dir(dir.path().join("std")).unwrap();
    assert!(
        plenty::check_file(&source, None)
            .unwrap_err()
            .to_string()
            .contains("unknown standard library module")
    );
    std::fs::remove_dir(dir.path().join("std")).unwrap();
    for name in ["std/x.plenty", "std.plenty", "std.plentyi"] {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "").unwrap();
        assert!(
            plenty::check_file(&source, None)
                .unwrap_err()
                .to_string()
                .contains("`std` is reserved")
        );
        std::fs::remove_file(&path).unwrap();
        let _ = std::fs::remove_dir(dir.path().join("std"));
    }
}

#[test]
fn aliases_and_diamonds_share_std_nominal_types_and_privacy() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("helper.plenty"), "from std.math import sqrt, MathError\npub def root(x: f64) -> Result[f64, MathError]:\n    sqrt(x)\n").unwrap();
    let source = dir.path().join("main.plenty");
    std::fs::write(&source, "import helper\nimport std.math\nfrom std.math import MathError as Error\ndef main() -> ():\n    value: Result[f64, Error] = helper.root(-1.0)\n    print(value == Result[f64, Error].Err(std.math.MathError.Domain)).unwrap()\n").unwrap();
    let program = dir.path().join("program");
    plenty::compile_file_to_executable(&source, &program, None).unwrap();
    let output = Command::new(program).output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"True\n");
    std::fs::write(
        &source,
        "from std.math import unary_result\ndef main() -> ():\n    pass\n",
    )
    .unwrap();
    assert!(
        plenty::check_file(&source, None)
            .unwrap_err()
            .to_string()
            .contains("private")
    );
}

#[test]
fn relocated_compiler_imports_bundled_std_without_repository_or_rust_tools() {
    let dir = tempfile::tempdir().unwrap();
    let compiler = dir.path().join("compiler");
    support::install_executable(
        std::path::Path::new(env!("CARGO_BIN_EXE_plenty")),
        &compiler,
    );
    let source = dir.path().join("main.plenty");
    std::fs::write(
        &source,
        "from std.math import sqrt\ndef main() -> ():\n    print(sqrt(81.0).unwrap()).unwrap()\n",
    )
    .unwrap();
    let check = Command::new(&compiler)
        .arg("--check")
        .arg(&source)
        .env("PATH", "")
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let compile = Command::new(compiler)
        .arg("--compile")
        .arg(source)
        .arg("-o")
        .arg(dir.path().join("program"))
        .env("PATH", "/usr/bin:/bin")
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let output = Command::new(dir.path().join("program")).output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"9.0\n");
}

#[test]
fn serial_sum_infers_items_preserves_wrappers_and_advances_iterators() {
    let dir = tempfile::tempdir().unwrap();
    let exe = support::compile_file(
        dir.path(),
        r#"
from std.math import sum as total

@newtype
@coerce
class Measure[T]:
    value: T

@newtype
@coerce
class Count:
    n: i64
    def __add__(self, other: i64) -> i64:
        other

class Cursor:
    position: i64
    def next(self: &mut Cursor) -> Option[i8]:
        if self.position >= 2:
            return Nothing
        unchecked:
            self.position += 1
        if self.position == 1:
            return Some(i8.MAX)
        if self.position == 2:
            return Some(1i8)
        Nothing

def first() -> i8:
    print("seed").unwrap()
    1i8

def items() -> list[i8]:
    print("items").unwrap()
    [2i8, 3i8].unwrap()

def prices() -> Generator[f32]:
    yield 1.5f32
    yield 2.0f32

def main() -> Result[(), IoError | AllocError | OverflowError[i64] | OverflowError[i8]]:
    ns = [Count(2), Count(5)]?
    flat: Count = total(&ns)?
    print(flat.n, iter(&ns).sum(Count(10))?.n, ns[0].n)?
    empty: list[Measure[f32]] = []?
    print(total(&empty).value, total(&empty, Measure(-0.0f32)).value)?
    xs = [Measure(1.25f32), Measure(0.5f32)]?
    a: Measure[f32] = iter(&xs).sum()
    print(a.value, total(xs, Measure(1.0f32)).value)?
    counters = [Measure(i8.MAX), Measure(1i8)]?
    match total(&counters):
        case Err(e):
            wrapped: i8 = e.wrapped
            print(wrapped)?
        case Ok(_):
            print("unexpected")?
    mut cursor = Cursor(0)
    print(total(&mut cursor).is_err(), cursor.position)?
    print(total(prices()), total[i8](items())?)?
    print(total(start=first(), items=items())?)?
    print(total(items=items(), start=first())?)?
    integer_sum = total[i8]
    float_sum: Callable[[&list[f32], f32], f32] = total
    wrapper_sum = total[Count]
    print(integer_sum(&[2i8]?, 1i8)?, float_sum(&[1.5f32]?, 2.0f32), wrapper_sum(&ns, Count(3))?.n)?
    print(total[u8](&[1, 2]?, 0).unwrap())?
    values = [1i8, -1i8]?
    print(total(&values, i8.MAX).is_err())?
    print(iter(&values).sum(start=10)?)?
    floats = [1e20f32, -1e20f32]?
    print(total(&floats, 1.0f32), total(&floats) == 0.0f32)?
    Ok(())
"#,
    );
    let output = support::assert_success(Command::new(exe).output().unwrap());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "7 17 2\n0.0 -0.0\n1.75 2.75\n-128\nTrue 2\nitems\n3.5 5\nseed\nitems\n6\nitems\nseed\n6\n3 3.5 10\n3\nTrue\n10\n0.0 True\n"
    );
}

#[test]
fn serial_sum_inferred_results_dispatch_operators_at_the_call_site() {
    let dir = tempfile::tempdir().unwrap();
    let exe = support::compile_file(
        dir.path(),
        r#"
from std.math import sum as total

@newtype
@coerce
class Measure[T]:
    value: T

def seed(value: f32) -> Measure[f32]:
    print(value).unwrap()
    Measure(value)

def main() -> ():
    xs = [Measure(2.0f32)].unwrap()
    both = total(&xs, seed(1.0f32)) + total(&xs, seed(3.0f32))
    print(both.value, (-total(&xs)).value, (-iter(&xs).sum()).value).unwrap()
    floats = [1.5f32].unwrap()
    plain: f32 = total(&floats) + 1.0
    print(plain).unwrap()
"#,
    );
    let output = support::assert_success(Command::new(exe).output().unwrap());
    assert_eq!(output.stdout, b"1.0\n3.0\n8.0 -2.0 -2.0\n2.5\n");
}

#[test]
fn serial_sum_explicit_item_context_reaches_list_producers() {
    let dir = tempfile::tempdir().unwrap();
    let exe = support::compile_file(
        dir.path(),
        r#"
import std.math as math

def empty[T]() -> list[T]:
    print("empty").unwrap()
    [].unwrap()

def singleton[T: KeyType](value: T) -> set[T]:
    {value}.unwrap()

def main() -> ():
    print(math.sum[u8](&empty(), 4).unwrap()).unwrap()
    print(math.sum[u8](&([1].unwrap() if True else [2].unwrap())).unwrap()).unwrap()
    print(math.sum[u8](singleton(3u8)).unwrap()).unwrap()
"#,
    );
    let output = support::assert_success(Command::new(exe).output().unwrap());
    assert_eq!(output.stdout, b"empty\n4\n1\n3\n");
}

#[test]
fn serial_sum_seed_first_infers_generic_newtype_from_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let exe = support::compile_file(
        dir.path(),
        r#"
import std.math as math

@newtype
@coerce
class W[T]:
    value: T

def ones[T](one: T) -> Generator[W[T]]:
    yield W(one)

@newtype
@coerce
class Tagged[Tag]:
    value: f32

def tagged[T](tag: T) -> Generator[Tagged[list[W[T]]]]:
    yield Tagged[list[W[T]]](1.0f32)

def seed[T]() -> Tagged[list[W[T]]]:
    Tagged[list[W[T]]](2.0f32)

def main() -> ():
    a = math.sum(start=W(2), items=ones(1u8)).unwrap()
    b = math.sum(start=W(2.0), items=ones(1.0f32))
    c = math.sum(start=seed(), items=tagged(1u16))
    print(a.value, b.value, c.value).unwrap()
"#,
    );
    let output = support::assert_success(Command::new(exe).output().unwrap());
    assert_eq!(output.stdout, b"3 3.0 3.0\n");
}

#[test]
fn serial_sum_requires_access_to_create_default_zero() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("counts.plenty"),
        r#"
@newtype
@coerce
pub class Count:
    n: u8

pub def count(n: u8) -> Count:
    Count(n)

pub def value(c: &Count) -> u8:
    c.n
"#,
    )
    .unwrap();
    let prelude = "import counts\nimport std.math as math\ndef main() -> ():\n    xs = [counts.count(4u8)].unwrap()\n";
    for call in ["math.sum(&xs)", "iter(&xs).sum()"] {
        let path = dir.path().join("main.plenty");
        std::fs::write(
            &path,
            format!("{prelude}    print({call}.unwrap()).unwrap()\n"),
        )
        .unwrap();
        let err = plenty::check_file(&path, None).unwrap_err().to_string();
        assert!(err.contains("supply a counts.Count start"), "{err}");
    }
    let exe = support::compile_file(
        dir.path(),
        &format!(
            "{prelude}    a = math.sum(&xs, counts.count(3u8)).unwrap()\n    b = iter(&xs).sum(counts.count(2u8)).unwrap()\n    print(counts.value(&a), counts.value(&b)).unwrap()\n"
        ),
    );
    let output = support::assert_success(Command::new(exe).output().unwrap());
    assert_eq!(output.stdout, b"7 6\n");
}

#[test]
fn serial_sum_rejects_custom_addition_and_unsupported_domains() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    let prelude = r#"
import std.math as math
dimension Length("m")
@coerce
@newtype
class Special:
    n: i64
    def __add__(self, other: &Special) -> Special:
        Special(100)
@newtype
class Nominal:
    n: i64
@coerce
@newtype
class Nested:
    value: Special
def main() -> ():
"#;
    for (ty, message) in [
        ("Special", "use fold or try_fold"),
        ("Nominal", "sum requires numeric items"),
        ("Nested", "sum requires numeric items"),
        ("NonZero[i64]", "sum requires numeric items"),
        ("Positive[i64]", "sum requires numeric items"),
        ("NonNegative[i64]", "sum requires numeric items"),
        ("Bounded[u8, 0, 100]", "sum requires numeric items"),
        ("Quantity[f64, Length]", "sum requires numeric items"),
    ] {
        for call in ["math.sum(&xs)", "iter(&xs).sum()"] {
            std::fs::write(
                &path,
                format!("{prelude}    xs: list[{ty}] = [].unwrap()\n    print({call}).unwrap()\n"),
            )
            .unwrap();
            let err = plenty::check_file(&path, None).unwrap_err().to_string();
            assert!(err.contains(message), "{ty}, {call}: {err}");
        }
    }
    let prelude = "import std.math as math\n@newtype\n@coerce\nclass W:\n    n: i64\ndef main() -> ():\n    xs = [W(1)].unwrap()\n";
    for call in ["math.sum(&xs, 1)", "iter(&xs).sum(1)"] {
        std::fs::write(&path, format!("{prelude}    print({call}).unwrap()\n")).unwrap();
        let err = plenty::check_file(&path, None).unwrap_err().to_string();
        assert!(err.contains("expected W, got i64"), "{call}: {err}");
    }
}

#[test]
fn serial_sum_drops_affine_wrappers_once_on_success_and_overflow() {
    let dir = tempfile::tempdir().unwrap();
    let exe = support::compile_file(
        dir.path(),
        r#"
import std.math as math

@coerce
@newtype
class W:
    value: i8
    def __del__(self) -> ():
        print(self.value).unwrap()

def main() -> ():
    xs = [W(1i8), W(2i8)].unwrap()
    got = math.sum(&xs, W(10i8)).unwrap()
    print("got", got.value).unwrap()
    bad = [W(120i8), W(10i8)].unwrap()
    print(math.sum(bad).is_err()).unwrap()
"#,
    );
    let output = support::assert_success(Command::new(exe).output().unwrap());
    assert_eq!(
        output.stdout,
        b"10\n11\ngot 13\n0\n120\n10\n120\nTrue\n13\n1\n2\n"
    );
}
