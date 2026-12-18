use super::*;

mod ranges;

// All inputs have the same possible tags and providers. Only a common
// origin, preserved on both sides of the join, permits narrowing a copy.
#[test]
fn matching_one_copy_refines_only_the_copies_that_survived_both_paths() {
    let mut event = Fact::variant(0, "Empty", Fact::unknown());
    for (id, name) in ["First", "Second"].into_iter().enumerate() {
        let value = Fact::opaque([(id, Trace::default())].into());
        event.join(&Fact::variant(id + 1, name, value)).unwrap();
    }
    let mut cases = 0;
    for sources in [[0, 0, 0], [0, 0, 1], [0, 1, 0], [0, 1, 1], [0, 1, 2]] {
        let mut initial = State {
            locals: vec![Operand::new(event.clone()); 3],
            ..State::default()
        };
        for (i, source) in sources.into_iter().enumerate() {
            let mut item = initial.read(source, i).unwrap();
            item.place = None;
            initial.locals.push(item);
        }
        let overwrite = |mask: usize| {
            let mut state = initial.clone();
            for i in 0..3 {
                if mask & (1 << i) != 0 {
                    state
                        .replace(&memory::Place::local(3 + i), event.clone())
                        .unwrap();
                }
            }
            state
        };
        for left in 0..8 {
            for right in 0..8 {
                let mut joined = overwrite(left);
                joined.join(&overwrite(right)).unwrap();
                for tested in 0..3 {
                    for tag in 0..3 {
                        let mut path = joined.clone();
                        let item = path.read(3 + tested as u8, 4).unwrap();
                        path.refine_tag(&item, tag).unwrap();
                        for other in 0..3 {
                            let both = (1 << tested) | (1 << other);
                            let same = tested == other
                                || (sources[tested] == sources[other]
                                    && (left | right) & both == 0);
                            let actual = &path.locals[3 + other].value;
                            assert_eq!(actual.tag(), same.then_some(tag));
                            let wanted = match (same, tag) {
                                (false, _) => vec![0, 1],
                                (true, 0) => vec![],
                                (true, _) => vec![tag - 1],
                            };
                            assert_eq!(actual.all().into_keys().collect::<Vec<_>>(), wanted);
                            cases += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 8640);
}

// Change only the call that publishes a string. The helper's name,
// signature, template, writer and field operations are identical.
#[test]
fn formatted_text_follows_the_generated_helpers_actual_finish_call() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("publish.arena");
    std::fs::write(&path, r#"import std.alloc as alloc
import std.fmt as fmt
import std.io as io

def independent(provider: &alloc.Allocator, output: &fmt.Formatter[io.Cursor]) -> Result[str, fmt.FormatError]:
    fmt.finish_in(&alloc.system(), output)

def main() -> Result[(), AllocError | IoError]:
    a = budget(4096)?
    text = with use(&a):
        f"this is the long key {42:04d}"?
    drop(a)
    print(text)?
    Ok(())
"#).unwrap();
    let mut heap = Heap::default();
    let mut program = crate::frontend::Sources::Scoped {
        path: &path,
        graph: None,
        specialize: true,
    }
    .compile(&mut heap)
    .unwrap();
    program.check().unwrap();
    let error = check(&program.ops, &heap).unwrap_err().to_string();
    assert!(error.contains("`text` depends"), "{error}");

    let mut changed = 0;
    let functions = Checker::new(&program.ops, &heap).functions;
    let original = functions
        .iter()
        .find_map(|(&name, f)| {
            calls::display(name, f)
                .starts_with("std.fmt.finish_in[")
                .then(|| name.to_owned())
        })
        .unwrap();
    for op in &mut program.ops {
        if let Op::DefineFn(_, f) = op
            && matches!(
                f.origins.scoped_source.as_deref(),
                Some(Source::Format {
                    scratch: Some(0),
                    parts: Some(_)
                })
            )
        {
            for operation in Arc::make_mut(&mut f.body) {
                if let Op::Call(name) | Op::TailCall(name) = operation
                    && *name == original
                {
                    *name = "independent".into();
                    changed += 1;
                }
            }
        }
    }
    assert_eq!(changed, 1);
    program.check().unwrap();
    let mut checker = Checker::new(&program.ops, &heap);
    checker.infer("main", Vec::new(), 0, &[]).unwrap();
    assert!(checker.cache.contains_key("independent"));
}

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

// Vary registration storage, the share kept for later requests and
// the label independently, without changing the constructor signature.
#[test]
fn provider_setup_tracks_the_bootstrap_and_actual_state_fields() {
    let prelude = include_str!("../../../experiments/scoped-allocators/support.inc");
    let source = format!(
        r#"{prelude}

def build(parent: &spike_alloc.Allocator, label: str) -> Result[spike_alloc.Allocator, AllocError]:
    spike_trace(parent, label, 0)

def main() -> ():
    pass
"#
    );
    let original = "spike_alloc.allocator(parent, SpikeTrace(parent.share(), label, fail_at, 0))";
    assert_eq!(source.matches(original).count(), 1);
    for mask in 0..8 {
        let bootstrap = if mask & 1 == 0 {
            "&spike_alloc.system()"
        } else {
            "parent"
        };
        let share = if mask & 2 == 0 {
            "spike_alloc.system()"
        } else {
            "parent.share()"
        };
        let label = if mask & 4 == 0 { "\"fixed\"" } else { "label" };
        let registration =
            format!("spike_alloc.allocator({bootstrap}, SpikeTrace({share}, {label}, fail_at, 0))");
        let mut heap = crate::value::Heap::default();
        let program =
            crate::frontend::compile(&source.replace(original, &registration), &mut heap).unwrap();
        program.check().unwrap();
        let mut checker = Checker::new(&program.ops, &heap);
        let args = vec![
            Fact::new(Shape::Arena(0)),
            Fact::opaque([(1, Trace::default())].into()),
        ];
        let effect = checker.infer("build", args, 2, &[]).unwrap();
        assert!(checker.cache.contains_key("spike_trace"));
        let mut tags = BTreeSet::new();
        for exit in effect.exits {
            let result = exit.result.unwrap();
            if let Some(owner) = result.payload(0) {
                tags.insert(0);
                assert!(matches!(owner.shape, Shape::Arena(2)), "{registration}");
                let deps = owner.all();
                assert_eq!(deps.contains_key(&0), mask & 3 != 0, "{registration}");
                assert_eq!(deps.contains_key(&1), mask & 4 != 0, "{registration}");
            }
            if let Some(error) = result.payload(1) {
                tags.insert(1);
                assert!(
                    !error.controls() && error.all().is_empty(),
                    "{registration}"
                );
            }
        }
        assert_eq!(tags, BTreeSet::from([0, 1]));
    }
}

#[test]
fn rejected_registration_returns_the_original_fields_in_either_error() {
    let prelude = include_str!("../../../experiments/scoped-allocators/support.inc");
    let source = format!("{prelude}\ndef main() -> ():\n    pass\n");
    let mut heap = crate::value::Heap::default();
    let program = crate::frontend::compile(&source, &mut heap).unwrap();
    program.check().unwrap();
    let mut checker = Checker::new(&program.ops, &heap);
    // The preallocated blocks in this invocation come from another
    // provider. Setup uses the system for registration itself.
    let blocks = Fact {
        own: Deps::new(),
        shape: Shape::List(List::many([(0, Trace::default())].into())),
    };
    let state = Fact::fields([
        ("blocks".into(), blocks),
        ("label".into(), Fact::new(Shape::Int(7))),
        ("fail_at".into(), Fact::new(Shape::Int(3))),
        ("calls".into(), Fact::new(Shape::Int(0))),
    ]);
    let effect = checker
        .infer("spike_register", vec![state.clone()], 1, &[])
        .unwrap();
    assert_eq!(effect.exits.len(), 2);
    let error = effect
        .exits
        .iter()
        .find_map(|edge| edge.result.as_ref()?.payload(1))
        .unwrap();
    let Shape::Variants(arms) = error.shape else {
        panic!("missing registration errors")
    };
    assert_eq!(arms[&0].1.field(0), state);
    assert!(arms[&0].1.field(1).all().is_empty());
    assert_eq!(arms[&1].1, state);
}

#[test]
fn constructor_cannot_relabel_a_share_as_a_fresh_owner() {
    let prelude = include_str!("../../../experiments/scoped-allocators/support.inc");
    let source = format!("{prelude}\ndef main() -> ():\n    pass\n");
    let body = source.replace("spike_alloc.budget(parent, size)", "Ok(parent.share())");
    let mut heap = crate::value::Heap::default();
    let program = crate::frontend::compile(&body, &mut heap).unwrap();
    program.check().unwrap();
    let mut checker = Checker::new(&program.ops, &heap);
    let args = vec![Fact::new(Shape::Arena(0)), Fact::unknown()];
    let error = checker
        .infer("spike_budget", args, 1, &[])
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("must return a newly registered allocator"),
        "{error}"
    );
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

// Compare every possible length on the two incoming paths. Storage
// for an ID, a shared name and a blob must not leak between fields.
#[test]
fn summarized_record_fields_keep_disjoint_providers_across_loop_joins() {
    fn build(len: usize) -> List {
        let mut list = List::default();
        for i in 0..len {
            let from = |id| Fact::opaque([(id, Trace::default())].into());
            list.append(Fact::fields([
                ("id".into(), Fact::new(Shape::Int(i as i64))),
                ("name".into(), from(2 * i)),
                ("photo".into(), from(2 * i + 1)),
            ]))
            .unwrap();
        }
        list
    }
    let mut checked = 0;
    for len in 1..=17 {
        for other in 0..=len {
            let mut rows = build(len);
            rows.join(&build(other)).unwrap();
            let mut reversed = rows.clone();
            reversed.reverse().unwrap();
            let mut sorted = rows.clone();
            sorted.forget_order().unwrap();
            for (list, backwards) in [(&rows, false), (&reversed, true), (&sorted, false)] {
                for i in 0..len {
                    let pos = if backwards { len - 1 - i } else { i };
                    for index in [Some(pos as i64), Some(pos as i64 - len as i64), None] {
                        let mut after = list.clone();
                        let popped = after.pop(index).unwrap().payload(1).unwrap();
                        assert!(popped.field(0).all().is_empty());
                        for col in 0..2 {
                            let deps = popped.field(col + 1).all();
                            assert!(
                                deps.contains_key(&(2 * i + col)),
                                "{len} {other} {i} {index:?}"
                            );
                            assert!(deps.keys().all(|id| id % 2 == col));
                        }
                        let live = after.contents();
                        assert!((0..2 * len).all(|id| id / 2 == i || live.contains_key(&id)));
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(checked, 17_442);
}

// Inspect both typed exits from the generated append helper with an
// empty destination. An error must discard all pending fields, even if
// a previous column already allocated storage.
#[test]
fn sqlite_decoder_only_publishes_reserved_fields_on_success() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("experiments/scoped-allocators/cases/sqlite_rows.arena");
    let mut heap = Heap::default();
    let program = crate::frontend::Sources::Scoped {
        path: &path,
        graph: None,
        specialize: true,
    }
    .compile(&mut heap)
    .unwrap();
    program.check().unwrap();
    let mut checker = Checker::new(&program.ops, &heap);
    checker.infer("main", Vec::new(), 0, &[]).unwrap();
    let mut exits = BTreeSet::new();
    for (&name, entries) in &checker.cache {
        if contracts::family(calls::display(name, checker.functions[name]))
            != "std.db.sqlite.rows.append_or_move"
        {
            continue;
        }
        for entry in entries {
            let input = &entry.args[0];
            if !matches!(&input.shape, Shape::List(rows) if rows.len() == Some(0)) {
                continue;
            }
            assert_eq!(input.own.len(), 1);
            let id = *input.own.keys().next().unwrap();
            for exit in &entry.effect.exits {
                let tag = exit.result.as_ref().unwrap().tag().unwrap();
                let (0, written) = &exit.writes[0] else {
                    panic!("expected destination write")
                };
                let Shape::List(rows) = &written.shape else {
                    panic!("expected rows")
                };
                assert!(rows.pending.is_none());
                assert_eq!(written.own, input.own);
                if tag == 0 {
                    assert_eq!(rows.len(), Some(1));
                    let row = &rows.tail[0];
                    assert!(row.field(0).all().is_empty());
                    assert!(row.field(1).all().contains_key(&id));
                    assert!(row.field(2).all().contains_key(&id));
                } else {
                    assert_eq!(written, input);
                }
                exits.insert(tag);
            }
        }
    }
    assert_eq!(exits, [0, 1].into());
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
                assert!(list.prefix.deps().contains_key(id));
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
fn exchanges_and_reversals_cover_each_row_on_both_sides_of_the_summary() {
    let mut checked = 0;
    for len in 0..=17 {
        let mut items = List::default();
        for id in 0..len {
            items
                .append(Fact::opaque([(id, Trace::default())].into()))
                .unwrap();
        }
        let n = len as i64;
        let position = |i: i64| if i < 0 { n + i } else { i };
        for left in -n - 1..=n {
            for right in -n - 1..=n {
                let mut rows = items.clone();
                rows.swap(Some(left), Some(right)).unwrap();
                let mut ids = (0..len).collect::<Vec<_>>();
                let (i, j) = (position(left), position(right));
                if (0..n).contains(&i) && (0..n).contains(&j) {
                    ids.swap(i as usize, j as usize);
                }
                for _ in 0..2 {
                    assert_eq!(rows.len(), Some(len));
                    for (at, id) in ids.iter().enumerate() {
                        if let Some(slot) = rows.known(Some(at as i64)) {
                            let actual = rows.tail[slot].all();
                            assert!(actual.contains_key(id));
                            if len <= 8 {
                                assert_eq!(actual.len(), 1);
                            }
                        } else {
                            assert!(rows.prefix.deps().contains_key(id));
                        }
                    }
                    ids.reverse();
                    rows.reverse().unwrap();
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 8_436);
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
                    let mut owner = items.clone();
                    owner.reorder_view(Some(bounds), &rows).unwrap();
                    assert_eq!(owner.len(), Some(len));
                    for at in 0..len {
                        let slot = owner.known(Some(at as i64));
                        let deps =
                            slot.map_or_else(|| owner.prefix.deps(), |i| owner.tail[i].all());
                        if selected.contains(&at) {
                            for id in &selected {
                                assert!(deps.contains_key(id), "{len} {bounds:?} {at} {id}");
                            }
                        } else {
                            assert!(deps.contains_key(&at));
                            if at >= len.saturating_sub(8) {
                                assert_eq!(deps.len(), 1, "{len} {bounds:?} {at}");
                            }
                        }
                    }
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
