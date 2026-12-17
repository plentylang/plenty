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
    let effect = checker.infer("f20", vec![list], &[(7, None)]).unwrap();
    let result = effect.exits[0].result.as_ref().unwrap();
    assert!(result.own.contains_key(&0));
    assert_eq!(checker.cache.len(), 21);
    assert!(checker.cache.values().all(|entries| entries.len() == 1));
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
                    &[(0, None), (1, None), (2, None)],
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
                let result = Checker::new(&program.ops, &heap).infer(name, args, &[(0, None)]);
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

// Compare the inferred count with direct iteration, including empty,
// non-divisible and descending ranges on both sides of the precision bound.
#[test]
fn short_counts_match_iteration_in_each_direction() {
    let count =
        |start, stop, step| operations::short_range(Some(start), Some(stop), Some(step)).shape;
    for start in -8..=8 {
        for stop in -8..=8 {
            for step in (-6..=6).filter(|n| *n != 0) {
                let mut value = start;
                let mut n = 0;
                while if step > 0 { value < stop } else { value > stop } {
                    n += 1;
                    value += step;
                }
                let expected = if n <= lists::LIMIT {
                    Shape::Remaining(n)
                } else {
                    Shape::Opaque
                };
                assert_eq!(count(start, stop, step), expected, "{start} {stop} {step}");
            }
        }
    }
    assert_eq!(count(i64::MAX, i64::MIN, i64::MIN), Shape::Remaining(2));
    assert_eq!(count(i64::MIN, i64::MAX, 1), Shape::Opaque);
    assert_eq!(count(1, 2, 0), Shape::Opaque);
    assert_eq!(
        operations::short_range(None, Some(0), Some(1)).shape,
        Shape::Opaque
    );
}

#[test]
fn summarizing_a_ninth_key_preserves_both_stored_and_removed_obligations() {
    let mut table = Table::default();
    for i in 0..9 {
        table.insert(
            Some(tables::Key::Int(i)),
            [(i as usize, Trace::default())].into(),
        );
    }
    assert_eq!(table.values.len(), 8);
    assert_eq!(table.contents().len(), 9);
    // Even if an unknown key aliases a known one, only its own known
    // slot can be discharged. Neither lookup can ignore the overflow.
    let key = tables::Key::Int(0);
    table.insert(None, [(9, Trace::default())].into());
    assert_eq!(
        table.lookup(Some(&key)).into_keys().collect::<Vec<_>>(),
        [0, 8, 9]
    );
    table.insert(Some(key), Deps::new());
    assert_eq!(
        table.contents().into_keys().collect::<Vec<_>>(),
        (1..=9).collect::<Vec<_>>()
    );
}
