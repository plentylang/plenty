use super::*;

// Compare the inferred final position with ordinary list arithmetic. Only
// the last append uses the provider. The checked body is independent of
// the inputs and the largest count must cost no more visits than nine.
#[test]
fn counted_growth_finds_only_the_actual_last_element() {
    type Length = fn(i64, i64) -> i64;
    let bodies: [(&str, Length); 11] = [
        ("xs.append([i]?)?", |_, n| n),
        ("append(&mut xs, i)?", |_, n| n),
        ("xs.append([i]?)?\n        xs.append([i]?)?", |_, n| 2 * n),
        (
            "xs.append([i]?)?\n        xs.append([i]?)?\n        drop(xs.pop())",
            |_, n| n,
        ),
        (
            "if i == 2:\n            xs.append([i]?)?\n            continue\n        append(&mut xs, i)?",
            |_, n| n,
        ),
        (
            "if skip(i):\n            continue\n        append(&mut xs, i)?",
            |_, n| n - i64::from(n > 2),
        ),
        (
            "if i >= 7:\n            continue\n        if i >= 2:\n            xs.append([i]?)?",
            |_, n| (n.min(7) - 2).max(0),
        ),
        (
            "if len(xs) == 7:\n            continue\n        append(&mut xs, i)?",
            |initial, n| if initial <= 7 { n.min(7 - initial) } else { n },
        ),
        (
            "if i < 2:\n            continue\n        if len(xs) < 22:\n            append(&mut xs, i)?",
            |initial, n| (n - 2).max(0).min(22 - initial),
        ),
        (
            "if len(xs) >= 7:\n            break\n        append(&mut xs, i)?",
            |initial, n| (7 - initial).max(0).min(n),
        ),
        (
            "append(&mut xs, i)?\n        if i == 6:\n            append(&mut xs, i)?\n            break",
            |_, n| if n >= 7 { 8 } else { n },
        ),
    ];
    let mut source = String::from(
        r#"import std.alloc as alloc
def append(rows: &mut list[list[i64]], i: i64) -> Result[(), AllocError]:
    rows.append([i]?)

def skip(i: i64) -> bool:
    i == 2
"#,
    );
    for (i, (body, _)) in bodies.iter().enumerate() {
        source.push_str(&format!(r#"
def build{i}(a: alloc.Allocator, initial: list[list[i64]], row: list[i64], n: i64, pos: i64) -> Result[(), AllocError]:
    mut xs = initial
    for i in range(n):
        {body}
    xs.append(row)?
    drop(xs.pop(pos))
    drop(a)
    Ok(())
"#));
    }
    source.push_str("\ndef main() -> ():\n    pass\n");
    let mut heap = crate::value::Heap::default();
    let program = crate::frontend::compile(&source, &mut heap).unwrap();
    program.check().unwrap();
    let mut checked = 0;
    for (i, (_, length)) in bodies.iter().enumerate() {
        let name = format!("build{i}");
        for initial in [0, 1, 8, 11] {
            let mut rows = List::default();
            for _ in 0..initial {
                rows.append(Fact::new(Shape::List(List::default())))
                    .unwrap();
            }
            let mut work = None;
            for n in [0, 1, 7, 8, 9, 10, 40, 256, 1_000_000] {
                let last = initial + length(initial, n);
                for pos in [last - 1, last, last + 1, -2, -1] {
                    let mut checker = Checker::new(&program.ops, &heap);
                    let result = checker.infer(
                        &name,
                        vec![
                            Fact::new(Shape::Arena(0)),
                            Fact::new(Shape::List(rows.clone())),
                            Fact {
                                own: [(0, Trace::default())].into(),
                                shape: Shape::List(List::default()),
                            },
                            Fact::new(Shape::Int(n)),
                            Fact::new(Shape::Int(pos)),
                        ],
                        1,
                        &[],
                    );
                    let case = format!("{name} initial={initial} n={n} pos={pos}");
                    if pos == last || pos == -1 {
                        result.unwrap_or_else(|e| panic!("{case}: {e}"));
                    } else {
                        let error = result.unwrap_err().to_string();
                        assert!(
                            error.contains("during explicit drop: `xs["),
                            "{case}: {error}"
                        );
                    }
                    if n >= 9 && pos == last {
                        assert_eq!(*work.get_or_insert(checker.steps), checker.steps, "{case}");
                    }
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 1_980);
}

// Compare inferred lengths with the actual sequence of indices. The
// non-unit strides deliberately stop partway through the final step.
#[test]
fn guarded_growth_matches_concrete_iteration() {
    use std::ops::ControlFlow::{self, Break, Continue};
    type Added = fn(i64, i64, i64) -> ControlFlow<i64, i64>;
    let mut bodies: Vec<(String, Added)> = vec![
        (
            "if i == key:\n            continue\n        xs.append(i).unwrap()".into(),
            |i, key, _| Continue(i64::from(i != key)),
        ),
        (
            "if i != key:\n            xs.append(i).unwrap()".into(),
            |i, key, _| Continue(i64::from(i != key)),
        ),
        (
            "if key == i:\n            xs.append(i).unwrap()\n        xs.append(i).unwrap()".into(),
            |i, key, _| Continue(1 + i64::from(i == key)),
        ),
        (
            "if i == key:\n            xs.append(i).unwrap()\n            xs.append(i).unwrap()\n        else:\n            xs.append(i).unwrap()".into(),
            |i, key, _| Continue(1 + i64::from(i == key)),
        ),
        (
            "if i == key:\n            continue\n        if i == 7:\n            continue\n        xs.append(i).unwrap()".into(),
            |i, key, _| Continue(i64::from(i != key && i != 7)),
        ),
        (
            "if i < key:\n            xs.append(i).unwrap()\n        if i >= 0:\n            xs.append(i).unwrap()".into(),
            |i, key, _| Continue(i64::from(i < key) + i64::from(i >= 0)),
        ),
        (
            "if i < -8:\n            continue\n        elif i <= key:\n            xs.append(i).unwrap()\n        elif i < 17:\n            xs.append(i).unwrap()\n            xs.append(i).unwrap()".into(),
            |i, key, _| Continue(if i < -8 { 0 } else if i <= key { 1 } else { 2 * i64::from(i < 17) }),
        ),
        (
            "if len(xs) == key:\n            continue\n        xs.append(i).unwrap()".into(),
            |_, key, len| Continue(i64::from(len != key)),
        ),
        (
            "if not (key <= len(xs)):\n            xs.append(i).unwrap()".into(),
            |_, key, len| Continue(i64::from(len < key)),
        ),
        (
            "if len(xs) <= key:\n            xs.append(i).unwrap()\n            xs.append(i).unwrap()".into(),
            |_, key, len| Continue(2 * i64::from(len <= key)),
        ),
        (
            "xs.append(i).unwrap()\n        if len(xs) == key:\n            xs.append(i).unwrap()".into(),
            |_, key, len| Continue(1 + i64::from(len + 1 == key)),
        ),
        (
            "before = len(xs)\n        xs.append(i).unwrap()\n        if key < before:\n            xs.append(i).unwrap()".into(),
            |_, key, len| Continue(1 + i64::from(key < len)),
        ),
        (
            "if len(xs) == key:\n            if i > 0:\n                continue\n        xs.append(i).unwrap()".into(),
            |i, key, len| Continue(i64::from(len != key || i <= 0)),
        ),
        (
            "if i < 0:\n            xs.append(i).unwrap()\n        if key > len(xs):\n            xs.append(i).unwrap()".into(),
            |i, key, len| Continue({ let n = i64::from(i < 0); n + i64::from(key > len + n) }),
        ),
        (
            "if len(xs) != key:\n            xs.append(i).unwrap()\n            xs.append(i).unwrap()\n        if i == 7:\n            xs.append(i).unwrap()".into(),
            |i, key, len| Continue(2 * i64::from(len != key) + i64::from(i == 7)),
        ),
        (
            "if i == key:\n            break\n        xs.append(i).unwrap()".into(),
            |i, key, _| if i == key { Break(0) } else { Continue(1) },
        ),
        (
            "if len(xs) >= key:\n            break\n        xs.append(i).unwrap()".into(),
            |_, key, len| if len >= key { Break(0) } else { Continue(1) },
        ),
        (
            "xs.append(i).unwrap()\n        if len(xs) == key:\n            xs.append(i).unwrap()\n            break".into(),
            |_, key, len| if len + 1 == key { Break(2) } else { Continue(1) },
        ),
        (
            "if i < 0:\n            continue\n        if len(xs) == key:\n            break\n        xs.append(i).unwrap()".into(),
            |i, key, len| if i < 0 { Continue(0) } else if len == key { Break(0) } else { Continue(1) },
        ),
        (
            "if len(xs) == key:\n            break\n        xs.append(i).unwrap()\n        if i >= 7:\n            break".into(),
            |i, key, len| if len == key { Break(0) } else if i >= 7 { Break(1) } else { Continue(1) },
        ),
    ];
    let comparisons: [(&str, Added); 9] = [
        ("i < key", |i, key, _| Continue(i64::from(i < key))),
        ("i <= key", |i, key, _| Continue(i64::from(i <= key))),
        ("i > key", |i, key, _| Continue(i64::from(i > key))),
        ("i >= key", |i, key, _| Continue(i64::from(i >= key))),
        ("key < i", |i, key, _| Continue(i64::from(key < i))),
        ("key <= i", |i, key, _| Continue(i64::from(key <= i))),
        ("key > i", |i, key, _| Continue(i64::from(key > i))),
        ("key >= i", |i, key, _| Continue(i64::from(key >= i))),
        ("not (i <= key)", |i, key, _| Continue(i64::from(i > key))),
    ];
    for (condition, added) in comparisons {
        bodies.push((
            format!("if {condition}:\n            xs.append(i).unwrap()"),
            added,
        ));
    }
    let strides = [1i64, 2, -1, -3];
    let mut source = String::new();
    for (d, stride) in strides.iter().enumerate() {
        for (i, (body, ..)) in bodies.iter().enumerate() {
            source.push_str(&format!(
                r#"
def build{d}_{i}(start: i64, stop: i64, key: i64) -> i64:
    mut xs = [101, 102].unwrap()
    for i in range(start, stop, {stride}):
        {body}
    len(xs)
"#
            ));
        }
    }
    source.push_str("\ndef main() -> ():\n    pass\n");
    let mut heap = crate::value::Heap::default();
    let program = crate::frontend::compile(&source, &mut heap).unwrap();
    program.check().unwrap();
    let mut checked = 0;
    for (d, stride) in strides.into_iter().enumerate() {
        for start in [-21, 18] {
            for n in [0, 1, 2, 7, 8, 9, 12, 23, 40] {
                let last = start + (n - 1) * stride;
                let stop = if n == 0 {
                    start
                } else {
                    last + stride.signum()
                };
                let keys = BTreeSet::from([
                    i64::MIN,
                    i64::MAX,
                    2,
                    3,
                    7,
                    10,
                    start - stride,
                    start,
                    start + 1,
                    start + 3 * stride,
                    last,
                    stop,
                ]);
                for key in keys {
                    for (i, (_, added)) in bodies.iter().enumerate() {
                        let mut expected = 2;
                        let mut index = start;
                        while if stride > 0 {
                            index < stop
                        } else {
                            index > stop
                        } {
                            match added(index, key, expected) {
                                Continue(n) => expected += n,
                                Break(n) => {
                                    expected += n;
                                    break;
                                }
                            }
                            index += stride;
                        }
                        let mut checker = Checker::new(&program.ops, &heap);
                        let args = [start, stop, key].map(|n| Fact::new(Shape::Int(n)));
                        let effect = checker
                            .infer(&format!("build{d}_{i}"), args.into(), 0, &[])
                            .unwrap();
                        let result = effect
                            .exits
                            .iter()
                            .map(|edge| edge.result.as_ref().and_then(Fact::integer))
                            .collect::<Vec<_>>();
                        assert_eq!(
                            result,
                            [Some(expected)],
                            "body {i}, range({start}, {stop}, {stride}), key {key}"
                        );
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(checked, 23_519);
}

// The first iteration always appends to xs. If ys has an uncertain
// write, using its initial length to count the other 39 would be wrong.
#[test]
fn growth_loses_a_condition_as_soon_as_its_source_becomes_uncertain() {
    let source = r#"
def build(write: bool) -> i64:
    mut xs: list[i64] = [].unwrap()
    mut ys: list[i64] = [].unwrap()
    for i in range(40):
        if len(ys) == 0:
            xs.append(i).unwrap()
        if write:
            ys.append(i).unwrap()
    len(xs)

def stop_early(stop: bool) -> i64:
    mut xs: list[i64] = [].unwrap()
    for i in range(40):
        if len(xs) == 22:
            if stop:
                break
        xs.append(i).unwrap()
    len(xs)

def main() -> ():
    pass
"#;
    let mut heap = crate::value::Heap::default();
    let program = crate::frontend::compile(source, &mut heap).unwrap();
    program.check().unwrap();
    let mut checker = Checker::new(&program.ops, &heap);
    for (name, shorter) in [("build", 1), ("stop_early", 22)] {
        for (flag, expected) in [
            (Shape::Bool(true), Some(shorter)),
            (Shape::Bool(false), Some(40)),
            (Shape::Opaque, None),
        ] {
            let effect = checker.infer(name, vec![Fact::new(flag)], 0, &[]).unwrap();
            assert_eq!(effect.exits.len(), 1);
            assert_eq!(effect.exits[0].result.as_ref().unwrap().integer(), expected);
        }
    }
}

// Compare the inferred count with direct iteration, including empty,
// non-divisible and descending ranges on both sides of the precision bound.
#[test]
fn range_lengths_match_iteration_in_each_direction() {
    let count =
        |start, stop, step| operations::range_count(Some(start), Some(stop), Some(step)).shape;
    for start in -8..=8 {
        for stop in -8..=8 {
            for step in (-6..=6).filter(|n| *n != 0) {
                let mut value = start;
                let mut n = 0;
                while if step > 0 { value < stop } else { value > stop } {
                    n += 1;
                    value += step;
                }
                let expected = Shape::Remaining(n);
                assert_eq!(count(start, stop, step), expected, "{start} {stop} {step}");
            }
        }
    }
    assert_eq!(count(i64::MAX, i64::MIN, i64::MIN), Shape::Remaining(2));
    assert_eq!(count(i64::MIN, i64::MAX, 1), Shape::Opaque);
    assert_eq!(count(1, 2, 0), Shape::Opaque);
    assert_eq!(
        operations::range_count(None, Some(0), Some(1)).shape,
        Shape::Opaque
    );
}
