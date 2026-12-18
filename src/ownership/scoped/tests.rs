use super::*;

// Each helper calls its predecessor twice. Unfolding the call tree would
// visit over a million leaves. The same effect must serve both calls even
// when one argument carries diagnostic evidence from a different site.
#[test]
fn repeated_calls_share_a_summary_at_each_depth() {
    let mut source = String::from("def f0(x: list[i64]) -> list[i64]:\n    x\n");
    for i in 1..=20 {
        let prev = i - 1;
        source.push_str(&format!(
            "\ndef f{i}(x: list[i64]) -> list[i64]:\n    f{prev}(f{prev}(x))\n"
        ));
    }
    source.push_str("\ndef main() -> ():\n    pass\n");
    let mut heap = crate::value::Heap::default();
    let program = crate::frontend::compile(&source, &mut heap).unwrap();
    program.check().unwrap();
    let mut checker = Checker::new(&program.ops, &heap);
    let list = Fact::opaque([(0, Trace::default())].into());
    let effect = checker.infer("f20", vec![list], 1, &[]).unwrap();
    let result = effect.exits[0].result.as_ref().unwrap();
    assert!(result.own.contains_key(&0));
    assert_eq!(checker.cache.len(), 21);
    assert!(checker.cache.values().all(|entries| entries.len() == 1));
}

// A change inside the experiment's helper must invalidate the caller's
// proof, even when the signature and the name of the helper stay the same.
#[test]
fn detachment_follows_the_body_instead_of_trusting_the_name() {
    let prelude = include_str!("../../../experiments/scoped-allocators/support.inc");
    let source = format!(
        r#"{prelude}

def rebuild(a: spike_alloc.Allocator, b: &spike_alloc.Allocator, source: list[str]) -> Result[list[str], AllocError]:
    result = spike_detach(b, &source)?
    drop(source)
    drop(a)
    Ok(result)

def main() -> ():
    pass
"#
    );
    for shallow in [false, true] {
        let body = if shallow {
            source.replace("out.slice_text(name)?", "*name")
        } else {
            source.clone()
        };
        let mut heap = crate::value::Heap::default();
        let program = crate::frontend::compile(&body, &mut heap).unwrap();
        program.check().unwrap();
        let mut checker = Checker::new(&program.ops, &heap);
        let deps: Deps = [(0, Trace::default())].into();
        let args = vec![
            Fact::new(Shape::Arena(0)),
            Fact::new(Shape::Arena(1)),
            Fact {
                own: deps.clone(),
                shape: Shape::List(List::many(deps)),
            },
        ];
        let effect = checker.infer("rebuild", args, 2, &[]);
        assert!(checker.cache.contains_key("spike_detach"));
        if shallow {
            let error = effect.unwrap_err().to_string();
            assert!(
                error.contains("during explicit drop") && error.contains("result[..]"),
                "{error}"
            );
        } else {
            let mut retained = BTreeSet::new();
            for exit in effect.unwrap().exits {
                retained.extend(exit.result.unwrap().all().into_keys());
            }
            assert_eq!(retained, BTreeSet::from([1]));
        }
    }
}

// Lower each operation sequence once using real collection and allocator
// types. Vary only the incoming identities. The expected live set is
// computed independently from the concrete sequence of edits.
#[test]
fn small_nested_list_destruction_matches_concrete_ownership() {
    let edits = [
        "pass",
        "drop(xs.pop())",
        "drop(xs.pop(0))",
        "drop(xs.pop(-2))",
        "drop(xs.pop(5))",
        "xs[1] = [2]?",
        "xs.clear()",
        "saved = xs.pop(0)\n    xs.clear()",
    ];
    let mut source = String::from("import std.alloc as alloc\n");
    for (i, edit) in edits.iter().enumerate() {
        for name in ["a", "b"] {
            source.push_str(&format!(r#"
def edit{i}{name}(a: alloc.Allocator, b: alloc.Allocator, base: list[list[i64]], x: list[i64], y: list[i64], z: list[i64]) -> Result[(), AllocError]:
    mut xs = base
    xs.append(x)?
    xs.append(y)?
    xs.append(z)?
    {edit}
    drop({name})
    Ok(())
"#));
        }
    }
    source.push_str("\ndef main() -> ():\n    pass\n");
    let mut heap = crate::value::Heap::default();
    let program = crate::frontend::compile(&source, &mut heap).unwrap();
    program.check().unwrap();
    let owners = |n| Fact::new(Shape::Arena(n));
    let list = |id| Fact {
        own: if id == 0 {
            Deps::new()
        } else {
            [(id, Trace::default())].into()
        },
        shape: Shape::List(List::default()),
    };
    let mut checked = 0;
    for layout in 0..3_usize.pow(4) {
        let outer = layout % 3;
        let [x, y, z] = [3, 9, 27].map(|n| (layout / n) % 3);
        for (i, live) in [
            vec![x, y, z],
            vec![x, y],
            vec![y, z],
            vec![x, z],
            vec![x, y, z],
            vec![x, z],
            vec![],
            vec![x],
        ]
        .iter()
        .enumerate()
        {
            for (id, name) in [(1, "a"), (2, "b")] {
                let func = format!("edit{i}{name}");
                let result = Checker::new(&program.ops, &heap).infer(
                    &func,
                    vec![owners(1), owners(2), list(outer), list(x), list(y), list(z)],
                    3,
                    &[],
                );
                if outer == id || live.contains(&id) {
                    let error = result.unwrap_err().to_string();
                    assert!(
                        error.contains(&format!(
                            "cannot destroy allocator `{name}` during explicit drop"
                        )),
                        "{layout} {func}: {error}"
                    );
                } else if let Err(error) = result {
                    panic!("unnecessary rejection for {layout} {func}: {error}");
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 1296);
}

#[test]
fn counted_prefix_preserves_each_live_element_through_extend_and_edits() {
    let value = |id| Fact::opaque([(id, Trace::default())].into());
    let build = |range: std::ops::Range<usize>| {
        let mut list = List::default();
        for id in range {
            list.append(value(id)).unwrap();
        }
        list
    };
    let covers = |list: &List, ids: &[usize]| {
        assert_eq!(list.len(), Some(ids.len()));
        assert!(list.tail.len() <= 8);
        for (i, id) in ids.iter().enumerate() {
            if let Some(slot) = list.known(Some(i as i64)) {
                assert!(list.tail[slot].all().contains_key(id));
            } else {
                assert!(list.prefix.contains_key(id));
            }
        }
    };
    let mut checked = 0;
    for len in 0..=17 {
        let ids = (0..len).collect::<Vec<_>>();
        for split in 0..=len {
            let mut list = build(0..split);
            list.extend(build(split..len)).unwrap();
            covers(&list, &ids);
            for at in -(len as i64) - 1..=len as i64 {
                let i = if at < 0 { len as i64 + at } else { at } as usize;
                let mut expected = ids.clone();
                let mut after = list.clone();
                let popped = after.pop(Some(at)).unwrap();
                if i < len {
                    let old = expected.remove(i);
                    assert!(popped.payload(1).unwrap().all().contains_key(&old));
                    covers(&after, &expected);
                    expected.insert(i, len);
                    after.insert(Some(i as i64), value(len)).unwrap();
                    covers(&after, &expected);
                    let mut replaced = list.clone();
                    let old_value = replaced.replace(Some(at), value(len)).unwrap();
                    assert!(old_value.all().contains_key(&old));
                    covers(&replaced, &expected);
                } else {
                    assert!(popped.payload(0).is_some());
                    covers(&after, &ids);
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 4218);
}

// Enumerate concrete positions in traversal order. The proof uses
// arithmetic to jump straight to the last few selected positions.
#[test]
fn sliced_suffix_covers_each_transferred_element_in_either_direction() {
    fn expected(len: usize, bounds: copies::Bounds) -> Vec<usize> {
        let n = len as i128;
        let reverse = bounds.step < 0;
        let bound = |v: i64| {
            let at = if v < 0 {
                n + i128::from(v)
            } else {
                i128::from(v)
            };
            if reverse {
                at.clamp(-1, n - 1)
            } else {
                at.clamp(0, n)
            }
        };
        let mut i = bounds.start.map_or(if reverse { n - 1 } else { 0 }, bound);
        let end = bounds.stop.map_or(if reverse { -1 } else { n }, bound);
        let mut out = Vec::new();
        while if reverse { i > end } else { i < end } {
            out.push(i as usize);
            i += i128::from(bounds.step);
        }
        out
    }

    let limits = [
        None,
        Some(i64::MIN),
        Some(-17),
        Some(-9),
        Some(-5),
        Some(-1),
        Some(0),
        Some(1),
        Some(6),
        Some(9),
        Some(16),
        Some(i64::MAX),
    ];
    let mut checked = 0;
    for len in 0..=17 {
        let mut items = List::default();
        for index in 0..len {
            items
                .append(Fact::opaque([(index, Trace::default())].into()))
                .unwrap();
        }
        for start in limits {
            for stop in limits {
                for step in [i64::MIN, -5, -2, -1, 1, 2, 4, i64::MAX] {
                    let bounds = copies::Bounds { start, stop, step };
                    let selected = expected(len, bounds);
                    let mut rows = items.select(Some(bounds));
                    assert_eq!(rows.len(), Some(selected.len()), "{len} {bounds:?}");
                    assert!(rows.tail.len() <= 8);
                    let mut live = rows.contents();
                    for i in len.saturating_sub(8)..len {
                        assert_eq!(
                            live.contains_key(&i),
                            selected.contains(&i),
                            "{len} {bounds:?}"
                        );
                    }
                    for (left, index) in selected.iter().enumerate().rev() {
                        assert!(live.contains_key(index), "{len} {bounds:?} {index}");
                        let popped = rows.pop(Some(-1)).unwrap().payload(1).unwrap();
                        assert!(popped.all().contains_key(index), "{len} {bounds:?} {index}");
                        live = rows.contents();
                        assert_eq!(rows.len(), Some(left));
                    }
                    assert!(live.is_empty(), "{len} {bounds:?}");
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 20_736);
}

// Model a source list containing a separately allocated row and one
// payload. The two containers are rebuilt in the destination. Removing
// both leaves only the shared payload, if any, live. Identity 0 is system.
#[test]
fn nested_copy_places_containers_and_leaves_independently() {
    fn storage(id: usize) -> Deps {
        if id == 0 {
            Deps::new()
        } else {
            [(id, Trace::default())].into()
        }
    }
    fn single(id: usize, item: Fact) -> Fact {
        let mut rows = List::default();
        rows.append(item).unwrap();
        Fact {
            own: storage(id),
            shape: Shape::List(rows),
        }
    }
    fn only_item(value: Fact) -> Fact {
        let Shape::List(mut list) = value.shape else {
            panic!("expected a list")
        };
        list.pop(Some(0)).unwrap().payload(1).unwrap()
    }
    let at = Position {
        file: None,
        line: 1,
        column: 1,
    };
    let mut checked = 0;
    for layout in 0..4_usize.pow(4) {
        let [outer, inner, leaf, out] = [1, 4, 16, 64].map(|n| layout / n % 4);
        for payload in [
            Ty::I64,
            Ty::Str,
            Ty::Shared(Arc::new(Ty::List(Arc::new(Ty::I64)))),
        ] {
            let shared = if payload == Ty::I64 { 0 } else { leaf };
            let ty = Ty::List(Arc::new(Ty::List(Arc::new(payload))));
            let source = single(outer, single(inner, Fact::opaque(storage(shared))));
            let expected: BTreeSet<_> = [out, shared].into_iter().filter(|&id| id != 0).collect();
            for rebuilt in [
                source.copied(&ty, storage(out), &at),
                source.sliced(
                    &ty,
                    storage(out),
                    Some(copies::Bounds {
                        start: None,
                        stop: None,
                        step: -1,
                    }),
                ),
            ] {
                let result = rebuilt.unwrap();
                assert!(result.payload(1).unwrap().all().is_empty());
                let outer = result.payload(0).unwrap();
                assert_eq!(outer.all().into_keys().collect::<BTreeSet<_>>(), expected);
                let row = only_item(outer);
                assert_eq!(row.all().into_keys().collect::<BTreeSet<_>>(), expected);
                let value = only_item(row);
                assert_eq!(
                    value.all().into_keys().collect::<Vec<_>>(),
                    storage(shared).into_keys().collect::<Vec<_>>()
                );
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 1_536);
}

#[test]
fn suffix_edits_cover_concrete_prefix_lengths_and_storage_mixtures() {
    // The oracle edits a concrete Vec, including the out-of-bounds None
    // case. The checker has one abstract prefix shared by every length.
    let storage = |id: usize| {
        if id == 0 {
            Fact::unknown()
        } else {
            Fact::opaque([(id, Trace::default())].into())
        }
    };
    let covers = |deps: &Deps, id| id == 0 || deps.contains_key(&id);
    let mut checked = 0;
    for layout in 0..3_usize.pow(4) {
        let repeated = layout % 3;
        let pattern = [3, 9, 27].map(|n| (layout / n) % 3);
        let mut prefix = List::default();
        let mut body = List::default();
        body.append(storage(repeated)).unwrap();
        prefix.join(&body).unwrap();
        for n in [0, 1, 3, 7, 8, 9, 13] {
            let suffix: Vec<_> = (0..n).map(|i| pattern[i % 3]).collect();
            let mut list = prefix.clone();
            for &id in &suffix {
                list.append(storage(id)).unwrap();
            }
            assert!(list.tail.len() <= 8);
            for len in [0, 1, 5, 12] {
                let mut concrete = vec![repeated; len];
                concrete.extend_from_slice(&suffix);
                for at in [-1, -2, -3, -8, -9, 0, 4] {
                    let i = if at < 0 {
                        concrete.len() as i64 + at
                    } else {
                        at
                    } as usize;
                    for index in [Some(at), None] {
                        let mut after = list.clone();
                        let popped = after.pop(index).unwrap();
                        let mut expected = concrete.clone();
                        if i < concrete.len() {
                            let old = expected.remove(i);
                            let returned = popped.payload(1).unwrap().all();
                            assert!(covers(&returned, old));
                            if index.is_some() && at < 0 && -at <= n.min(8) as i64 {
                                assert_eq!(returned, storage(old).all());
                            }
                            let mut replaced = list.clone();
                            let displaced = replaced.replace(index, storage(3)).unwrap();
                            assert!(covers(&displaced.all(), old));
                            let live = replaced.contents();
                            assert!(live.contains_key(&3));
                            assert!(expected.iter().all(|&id| covers(&live, id)));
                        } else {
                            assert!(popped.payload(0).is_some());
                        }
                        let live = after.contents();
                        assert!(expected.iter().all(|&id| covers(&live, id)));
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(checked, 31_752);
}

// Every equality pattern for two inserted keys and a query can be
// represented with three integers. A fourth input symbol stands for any
// of the three. Compare the typed proof to ordinary map operations both
// when retaining the map and when retaining the result of pop.
#[test]
fn dictionary_key_effects_cover_overwrites_misses_and_unknown_keys() {
    let mut source = String::from("import std.alloc as alloc\n");
    for (name, discarded) in [("keep_map", "saved"), ("keep_item", "items")] {
        source.push_str(&format!(r#"
def {name}(a: alloc.Allocator, i: i64, j: i64, k: i64, x: list[i64], y: list[i64]) -> Result[(), AllocError]:
    mut items: dict[i64, list[i64]] = {{}}?
    items.insert(i, x)?
    items.insert(j, y)?
    saved = items.pop(k)
    drop({discarded})
    drop(a)
    Ok(())
"#));
    }
    source.push_str("\ndef main() -> ():\n    pass\n");
    let mut heap = crate::value::Heap::default();
    let program = crate::frontend::compile(&source, &mut heap).unwrap();
    program.check().unwrap();
    let list = |dependent| {
        let mut item = Fact::new(Shape::List(List::default()));
        if dependent {
            item.own.insert(0, Trace::default());
        }
        item
    };
    let mut checked = 0;
    for pattern in 0..64 {
        let keys = [pattern % 4, pattern / 4 % 4, pattern / 16];
        for (x, y) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut item_live = false;
            let mut map_live = false;
            for inputs in 0..27 {
                let actual = [inputs % 3, inputs / 3 % 3, inputs / 9];
                if keys
                    .iter()
                    .zip(actual)
                    .any(|(&key, n)| key != 3 && key != n)
                {
                    continue;
                }
                let [i, j, k] = actual;
                let mut map = std::collections::BTreeMap::new();
                map.insert(i, x);
                map.insert(j, y);
                item_live |= map.remove(&k).unwrap_or(false);
                map_live |= map.values().any(|&v| v);
            }
            for (name, live) in [("keep_map", map_live), ("keep_item", item_live)] {
                let mut args = vec![Fact::new(Shape::Arena(0))];
                args.extend(keys.map(|i| {
                    if i == 3 {
                        Fact::unknown()
                    } else {
                        Fact::new(Shape::Int(i))
                    }
                }));
                args.extend([list(x), list(y)]);
                let result = Checker::new(&program.ops, &heap).infer(name, args, 1, &[]);
                let case = format!("{name}, keys {keys:?}, backing {x} {y}");
                match result {
                    Ok(_) => assert!(!live, "premature destruction for {case}"),
                    Err(error) => {
                        assert!(
                            error.to_string().contains("cannot destroy allocator `a`"),
                            "{case}: {error}"
                        );
                        assert!(
                            live || keys.contains(&3),
                            "unnecessary rejection for {case}"
                        );
                    }
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 512);
}

// Compare the inferred final position with ordinary list arithmetic. Only
// the last append uses the provider. The checked body is independent of
// the inputs and the largest count must cost no more visits than nine.
#[test]
fn counted_growth_finds_only_the_actual_last_element() {
    type Length = fn(i64) -> i64;
    let bodies: [(&str, Length); 7] = [
        ("xs.append([i]?)?", |n| n),
        ("append(&mut xs, i)?", |n| n),
        ("xs.append([i]?)?\n        xs.append([i]?)?", |n| 2 * n),
        (
            "xs.append([i]?)?\n        xs.append([i]?)?\n        drop(xs.pop())",
            |n| n,
        ),
        (
            "if i == 2:\n            xs.append([i]?)?\n            continue\n        append(&mut xs, i)?",
            |n| n,
        ),
        (
            "if skip(i):\n            continue\n        append(&mut xs, i)?",
            |n| n - i64::from(n > 2),
        ),
        (
            "if i >= 7:\n            continue\n        if i >= 2:\n            xs.append([i]?)?",
            |n| (n.min(7) - 2).max(0),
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
                let last = initial + length(n);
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
    assert_eq!(checked, 1_260);
}

// Compare inferred lengths with the actual sequence of indices. The
// non-unit strides deliberately stop partway through the final step.
#[test]
fn guarded_growth_matches_concrete_iteration() {
    type Added = fn(i64, i64) -> i64;
    let mut bodies: Vec<(String, Added)> = vec![
        (
            "if i == key:\n            continue\n        xs.append(i).unwrap()".into(),
            |i, key| i64::from(i != key),
        ),
        (
            "if i != key:\n            xs.append(i).unwrap()".into(),
            |i, key| i64::from(i != key),
        ),
        (
            "if key == i:\n            xs.append(i).unwrap()\n        xs.append(i).unwrap()".into(),
            |i, key| 1 + i64::from(i == key),
        ),
        (
            "if i == key:\n            xs.append(i).unwrap()\n            xs.append(i).unwrap()\n        else:\n            xs.append(i).unwrap()".into(),
            |i, key| 1 + i64::from(i == key),
        ),
        (
            "if i == key:\n            continue\n        if i == 7:\n            continue\n        xs.append(i).unwrap()".into(),
            |i, key| i64::from(i != key && i != 7),
        ),
        (
            "if i < key:\n            xs.append(i).unwrap()\n        if i >= 0:\n            xs.append(i).unwrap()".into(),
            |i, key| i64::from(i < key) + i64::from(i >= 0),
        ),
        (
            "if i < -8:\n            continue\n        elif i <= key:\n            xs.append(i).unwrap()\n        elif i < 17:\n            xs.append(i).unwrap()\n            xs.append(i).unwrap()".into(),
            |i, key| if i < -8 { 0 } else if i <= key { 1 } else { 2 * i64::from(i < 17) },
        ),
    ];
    let comparisons: [(&str, Added); 9] = [
        ("i < key", |i, key| i64::from(i < key)),
        ("i <= key", |i, key| i64::from(i <= key)),
        ("i > key", |i, key| i64::from(i > key)),
        ("i >= key", |i, key| i64::from(i >= key)),
        ("key < i", |i, key| i64::from(key < i)),
        ("key <= i", |i, key| i64::from(key <= i)),
        ("key > i", |i, key| i64::from(key > i)),
        ("key >= i", |i, key| i64::from(key >= i)),
        ("not (i <= key)", |i, key| i64::from(i > key)),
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
                            expected += added(index, key);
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
    assert_eq!(checked, 8_448);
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

#[test]
fn summarizing_a_ninth_key_preserves_both_stored_and_removed_obligations() {
    let mut table = Table::default();
    for i in 0..9 {
        table
            .insert(
                Some(tables::Key::Int(i)),
                Deps::new(),
                Fact::opaque([(i as usize, Trace::default())].into()),
            )
            .unwrap();
    }
    assert_eq!(table.entries.len(), 8);
    assert_eq!(table.contents().len(), 9);
    // Even if an unknown key aliases a known one, only its own known
    // slot can be discharged. Neither lookup can ignore the overflow.
    let key = tables::Key::Int(0);
    table
        .insert(
            None,
            Deps::new(),
            Fact::opaque([(9, Trace::default())].into()),
        )
        .unwrap();
    assert_eq!(
        table
            .lookup(Some(&key))
            .all()
            .into_keys()
            .collect::<Vec<_>>(),
        [0, 8, 9]
    );
    table
        .insert(Some(key), Deps::new(), Fact::unknown())
        .unwrap();
    assert_eq!(
        table.contents().into_keys().collect::<Vec<_>>(),
        (1..=9).collect::<Vec<_>>()
    );
}

// The concrete dictionary keeps the first key and last value on equality.
// Each of four operands can be any of four equal/different keys, with its
// value either known to the checker or hidden from it. Check the original
// insertion both unconditionally and on either path of a branch.
#[test]
fn stored_keys_and_values_match_concrete_edits_across_joins() {
    use std::collections::BTreeMap;
    let dep = |i| [(i, Trace::default())].into();
    let mut checked = 0;
    for pattern in 0..8_usize.pow(4) {
        let keys = [1, 8, 64, 512].map(|n| (pattern / n) % 8);
        let [first, removed, second, query] = keys.map(|n| n % 4);
        let key = |i: usize| (keys[i] < 4).then_some(tables::Key::Int(keys[i] as i64));
        for (joined, inserted) in [(false, true), (true, true), (true, false)] {
            for update in [false, true] {
                let mut concrete = BTreeMap::new();
                let mut table = Table::default();
                if inserted {
                    concrete.insert(first, (0, 1));
                }
                table.insert(key(0), dep(0), Fact::opaque(dep(1))).unwrap();
                if joined {
                    table.join(&Table::default()).unwrap();
                }
                concrete.remove(&removed);
                table.remove(key(1).as_ref()).unwrap();
                concrete.entry(second).or_insert((2, 3)).1 = 3;
                if update {
                    let mut changes = Table::default();
                    changes
                        .insert(key(2), dep(2), Fact::opaque(dep(3)))
                        .unwrap();
                    table.update(&changes).unwrap();
                } else {
                    table.insert(key(2), dep(2), Fact::opaque(dep(3))).unwrap();
                }
                let present = table.contains(key(3).as_ref());
                let expected = concrete.remove(&query).map(|p| p.1);
                let actual = table.lookup(key(3).as_ref()).all();
                table.remove(key(3).as_ref()).unwrap();
                let live = concrete
                    .values()
                    .flat_map(|&(k, v)| [k, v])
                    .collect::<BTreeSet<_>>();
                let remaining = table.contents().into_keys().collect::<BTreeSet<_>>();
                let exact = !joined && keys.iter().all(|&k| k < 4);
                let case = (keys, joined, inserted, update);
                assert!(present.is_none_or(|b| b == expected.is_some()), "{case:?}");
                // Removing a row never transfers the stored key's backing,
                // even if the spelling or the equality pattern is unknown.
                assert!(actual.keys().all(|id| matches!(id, 1 | 3)), "{case:?}");
                assert!(
                    expected.is_none_or(|id| actual.contains_key(&id)),
                    "{case:?}"
                );
                assert!(live.is_subset(&remaining), "{case:?}");
                assert!(table.len().is_none_or(|n| n == concrete.len()), "{case:?}");
                if exact {
                    assert_eq!(present, Some(expected.is_some()), "{case:?}");
                    assert_eq!(
                        expected.into_iter().collect::<Vec<_>>(),
                        actual.into_keys().collect::<Vec<_>>(),
                        "{case:?}"
                    );
                    assert_eq!(live, remaining, "{case:?}");
                    assert_eq!(table.len(), Some(concrete.len()), "{case:?}");
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 24_576);
}

// Compare the inferred result for each possible resume count with a
// concrete execution. Unknown extra steps require both outcomes. Each
// argument carries its own storage so missing or extra entries show up.
fn check_resume_counts(
    mut source: String,
    counts: usize,
    inputs: Vec<Fact>,
    retained_at: impl Fn(usize) -> std::ops::Range<usize>,
) {
    source.push_str("\ndef main() -> ():\n    pass\n");
    let mut heap = crate::value::Heap::default();
    let program = crate::frontend::compile(&source, &mut heap).unwrap();
    program.check().unwrap();
    let mut checker = Checker::new(&program.ops, &heap);
    for n in 0..counts {
        for extra in [Some(false), Some(true), None] {
            let mut args = inputs.clone();
            args.push(extra.map_or_else(Fact::unknown, |b| Fact::new(Shape::Bool(b))));
            let effect = checker
                .infer(&format!("at{n}"), args, inputs.len(), &[])
                .unwrap();
            let retained = effect
                .exits
                .iter()
                .flat_map(|edge| edge.result.as_ref().unwrap().all().into_keys())
                .collect::<BTreeSet<_>>();
            let mut expected = BTreeSet::new();
            for skip in [false, true] {
                if extra.is_none_or(|known| skip == known) {
                    expected.extend(retained_at(n + usize::from(skip)));
                }
            }
            assert_eq!(retained, expected, "index {n} with extra resume {extra:?}");
        }
    }
}

fn generator_inputs(count: usize) -> (String, Vec<String>, Vec<Fact>) {
    let names = (0..count).map(|i| format!("v{i}")).collect::<Vec<_>>();
    let inputs = names
        .iter()
        .map(|name| format!("{name}: list[i64]"))
        .collect::<Vec<_>>()
        .join(", ");
    let args = (0..count)
        .map(|i| Fact::opaque([(i, Trace::default())].into()))
        .collect();
    (inputs, names, args)
}

#[test]
fn resumed_items_match_concrete_positions_across_conditional_calls() {
    const ITEMS: usize = 12;
    let (inputs, names, args) = generator_inputs(ITEMS);
    let mut source = format!("def make({inputs}) -> Generator[list[i64]]:\n");
    for name in &names {
        source.push_str(&format!("    yield {name}\n"));
    }
    source.push_str(
        "\ndef take(it: &mut Generator[list[i64]]) -> list[i64]:\n    next(it).unwrap()\n",
    );
    for n in 0..ITEMS - 1 {
        source.push_str(&format!(
            "\ndef at{n}({inputs}, extra: bool) -> list[i64]:\n    mut it = make({})\n    if extra:\n        drop(take(&mut it))\n",
            names.join(", ")
        ));
        for _ in 0..n {
            source.push_str("    drop(take(&mut it))\n");
        }
        source.push_str("    take(&mut it)\n");
    }
    // The first eight results are distinct. Later ones share a summary.
    check_resume_counts(source, ITEMS - 1, args, |i| {
        if i < 8 { i..i + 1 } else { 8..ITEMS }
    });
}

#[test]
fn cancelled_and_completed_writes_match_concrete_resume_counts() {
    const WRITES: usize = 11;
    const COUNTS: usize = 13;
    let (inputs, names, mut args) = generator_inputs(WRITES);
    let mut source = format!("def make(out: &mut list[list[i64]], {inputs}) -> Generator[i64]:\n");
    for (i, name) in names.iter().enumerate() {
        source.push_str(&format!(
            "    out.clear()\n    out.append({name}).unwrap()\n"
        ));
        if i + 1 < WRITES {
            source.push_str(&format!("    yield {i}\n"));
        }
    }
    for n in 0..COUNTS {
        source.push_str(&format!(
            "\ndef at{n}(base: list[list[i64]], {inputs}, extra: bool) -> list[list[i64]]:\n    mut out = base\n    mut it = make(&mut out, {})\n    if extra:\n        drop(next(it))\n",
            names.join(", ")
        ));
        for _ in 0..n {
            source.push_str("    drop(next(it))\n");
        }
        source.push_str("    drop(it)\n    out\n");
    }
    let mut original = List::default();
    original
        .append(Fact::opaque([(WRITES, Trace::default())].into()))
        .unwrap();
    args.insert(0, Fact::new(Shape::List(original)));
    // At the eighth resume, later suspensions share the same position.
    // Only the following call can also see a normal return from there.
    check_resume_counts(source, COUNTS, args, |n| match n {
        0 => WRITES..WRITES + 1,
        1..8 => n - 1..n,
        8 => 7..WRITES - 1,
        _ => 7..WRITES,
    });
}
