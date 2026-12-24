use super::*;

fn definition(name: &str, fields: Vec<(String, Ty)>) -> ClassType {
    ClassType {
        name: name.into(),
        fields,
        destructor: None,
        fallible_init: false,
        copy: false,
        forwards_operators: false,
        redacted: false,
        storage: false,
        no_equality: false,
        compare: None,
        quantity: None,
        bounds: None,
        bytes: OnceLock::new(),
        managed: OnceLock::new(),
    }
}

#[test]
fn owned_structural_subtrees_share_storage() {
    let owner = Arc::new(Types::default());
    let node = owner.class("Node");
    node.define(definition("Node", vec![]));
    for inner in [Ty::I64, Ty::Class(node), crate::sum::option(Ty::Str)] {
        let leaf = TyArc::new(inner);
        let nested = TyArc::new(Ty::List(leaf));
        let ty = Ty::Dict(Ty::arc(Ty::Str), nested);
        let Ty::Dict(key, value) = &ty else {
            unreachable!()
        };
        let Ty::Dict(cloned_key, cloned_value) = ty.clone() else {
            unreachable!()
        };
        assert!(TyArc::ptr_eq(key, &cloned_key));
        assert!(TyArc::ptr_eq(value, &cloned_value));
    }
}

#[test]
fn cloning_stored_fields_promotes_all_structural_paths() {
    let wrappers: &[fn(Ty) -> Ty] = &[
        |t| Ty::List(Ty::arc(t)),
        |t| Ty::Array(Ty::arc(t), 4),
        |t| Ty::Slots(Ty::arc(t), 4),
        |t| Ty::Clist(Ty::arc(t)),
        |t| Ty::Iter(Ty::arc(t), 0),
        |t| Ty::Atomic(Ty::arc(t)),
        |t| Ty::Range(Ty::arc(t)),
        |t| Ty::Set(Ty::arc(t)),
        |t| Ty::Box(Ty::arc(t)),
        |t| Ty::Shared(Ty::arc(t)),
        |t| Ty::Future(Ty::arc(t)),
        |t| Ty::Channel(Ty::arc(t), true),
        |t| Ty::Channel(Ty::arc(t), false),
        |t| Ty::Ref(Ty::arc(t), true),
        |t| Ty::Ref(Ty::arc(t), false),
        |t| Ty::Dict(Ty::arc(t), Ty::arc(Ty::I64)),
        |t| Ty::Dict(Ty::arc(Ty::Str), Ty::arc(t)),
        |t| Ty::Callable(Arc::new(crate::op::CallableSig::new(vec![t], None))),
        |t| Ty::Callable(Arc::new(crate::op::CallableSig::new(vec![], Some(t)))),
        |t| {
            Ty::Callable(Arc::new(crate::op::CallableSig::new(
                vec![Ty::I64, t, Ty::Str],
                Some(Ty::Bool),
            )))
        },
        |t| {
            Ty::BoxedCallable(
                Arc::new(crate::op::CallableSig::new(vec![t], None)),
                crate::op::BoxedMode::Shared,
            )
        },
        |t| {
            Ty::BoxedCallable(
                Arc::new(crate::op::CallableSig::new(vec![], Some(t))),
                crate::op::BoxedMode::Once,
            )
        },
    ];
    for wrap in wrappers {
        let owner = Arc::new(Types::default());
        let witness = Arc::downgrade(&owner);
        let node = owner.class("Node");
        let nested = Ty::List(Ty::arc(wrap(Ty::Class(node.clone()))));
        node.define(definition("Node", vec![("next".into(), nested)]));
        let escaped = node.get().fields[0].1.clone();
        drop(node);
        drop(owner);
        assert!(
            witness.upgrade().is_some(),
            "escaped field must own its table"
        );
        let second = escaped.clone();
        assert_eq!(escaped, second);
        drop(escaped);
        assert!(witness.upgrade().is_some());
        drop(second);
        assert!(
            witness.upgrade().is_none(),
            "stored fields must not retain the table"
        );
    }
}

#[test]
fn owned_callable_signatures_share_storage() {
    let owner = Arc::new(Types::default());
    let node = owner.class("Node");
    node.define(definition("Node", vec![]));
    let sig = Arc::new(crate::op::CallableSig::new(
        vec![Ty::Class(node.clone()), Ty::List(Ty::arc(Ty::Str))],
        Some(Ty::Class(node)),
    ));
    for ty in [
        Ty::Callable(sig.clone()),
        Ty::BoxedCallable(sig.clone(), crate::op::BoxedMode::Mut),
    ] {
        let (Ty::Callable(cloned) | Ty::BoxedCallable(cloned, _)) = ty.clone() else {
            unreachable!()
        };
        assert!(Arc::ptr_eq(&sig, &cloned));
    }
}

#[test]
fn promotion_rebuilds_only_the_weak_branch() {
    let owner = Arc::new(Types::default());
    let node = owner.class("Node");
    node.define(definition("Node", vec![]));
    let key = TyArc::new(Ty::List(Ty::arc(Ty::Str)));
    let weak = TyArc::new(Ty::Class(node.weaken()));
    let stored = Ty::Dict(key.share(), weak.share());
    let Ty::Dict(cloned_key, promoted) = stored.clone() else {
        unreachable!()
    };
    assert!(TyArc::ptr_eq(&key, &cloned_key));
    assert!(!TyArc::ptr_eq(&weak, &promoted));
    let Ty::Class(promoted) = promoted.as_ref() else {
        unreachable!()
    };
    assert!(matches!(promoted.0.link, Link::Owned { .. }));
}

#[test]
fn unresolved_enum_edges_are_promoted_without_expanding_definitions() {
    let owner = Arc::new(Types::default());
    let witness = Arc::downgrade(&owner);
    let enumeration = owner.enumeration("Later");
    let field = Ty::List(Ty::arc(Ty::Enum(enumeration.weaken())));
    let escaped = field.clone();
    drop(field);
    drop(enumeration);
    drop(owner);
    assert!(witness.upgrade().is_some());
    let Ty::List(inner) = &escaped else {
        unreachable!()
    };
    let Ty::Enum(enumeration) = inner.as_ref() else {
        unreachable!()
    };
    assert!(enumeration.try_get().is_none());
    drop(escaped);
    assert!(witness.upgrade().is_none());
}

#[test]
fn nested_stored_structural_sums_escape_without_cycles() {
    let owner = Arc::new(Types::default());
    let witness = Arc::downgrade(&owner);
    let node = owner.class("Node");
    let field = Ty::List(Ty::arc(crate::sum::option(Ty::Box(Ty::arc(Ty::Class(
        node.clone(),
    ))))));
    node.define(definition("Node", vec![("next".into(), field)]));
    let escaped = node.get().fields[0].1.clone();
    drop(node);
    drop(owner);
    assert!(escaped.recursive_data());
    assert!(witness.upgrade().is_some());
    drop(escaped);
    assert!(witness.upgrade().is_none());
}

#[test]
fn view_and_boxed_protocol_fields_promote_and_do_not_leak() {
    let make_protocol = |arg: Ty| {
        Ty::BoxedProtocol(Arc::new(crate::boxed::ProtocolType::new(
            "Walker".into(),
            vec![arg.clone()],
            vec![crate::boxed::ProtocolMethod {
                name: "step".into(),
                mutable: false,
                signature: crate::op::CallableSig::new(vec![Ty::I64], Some(arg)),
            }],
        )))
    };
    let wrappers: &[fn(Ty) -> Ty] = &[
        |t| Ty::View(Ty::arc(t), false),
        |t| Ty::View(Ty::arc(t), true),
        |t| Ty::KeyView(Ty::arc(t)),
        |t| Ty::DictView(Ty::arc(t), false),
        |t| Ty::DictView(Ty::arc(t), true),
    ];
    for wrap in wrappers {
        let owner = Arc::new(Types::default());
        let witness = Arc::downgrade(&owner);
        let node = owner.class("Node");
        let original = wrap(Ty::Class(node.clone()));
        node.define(definition("Node", vec![("view".into(), original.clone())]));
        let stored = &node.get().fields[0].1;
        assert!(stored.has_weak());
        assert_eq!(stored, &original);
        let escaped = stored.clone();
        assert!(!escaped.has_weak());
        drop(original);
        drop(node);
        drop(owner);
        assert!(witness.upgrade().is_some());
        drop(escaped);
        assert!(witness.upgrade().is_none());
    }

    let owner = Arc::new(Types::default());
    let witness = Arc::downgrade(&owner);
    let node = owner.class("Node");
    let original = make_protocol(Ty::Class(node.clone()));
    assert!(!original.has_weak());
    node.define(definition("Node", vec![("proto".into(), original.clone())]));
    let stored_def = node.get();
    let stored = &stored_def.fields[0].1;
    assert!(stored.has_weak());
    assert_eq!(stored, &original);
    let escaped = stored.clone();
    assert!(!escaped.has_weak());
    let Ty::BoxedProtocol(first) = &escaped else {
        unreachable!()
    };
    let Ty::BoxedProtocol(second) = escaped.clone() else {
        unreachable!()
    };
    assert!(Arc::ptr_eq(first, &second));
    drop(stored_def);
    drop(original);
    drop(node);
    drop(owner);
    assert!(witness.upgrade().is_some());
    drop(second);
    drop(escaped);
    assert!(witness.upgrade().is_none());
}

#[test]
fn local_sums_without_table_edges_stay_shared_across_weaken_and_clone() {
    let owner = Arc::new(Types::default());
    let node = owner.class("Node");
    let builtins = [
        crate::sum::alloc_error(),
        crate::sum::allocation_result(),
        crate::sum::option(Ty::I64),
        crate::sum::result(Ty::Str, crate::sum::io_error()),
    ];
    let fields = builtins
        .iter()
        .enumerate()
        .map(|(i, ty)| (format!("f{i}"), ty.clone()))
        .collect();
    node.define(definition("Node", fields));
    let stored = node.get();
    for (original, (_, field)) in builtins.iter().zip(&stored.fields) {
        assert!(!field.has_weak());
        let Ty::Enum(orig_nom) = original else {
            unreachable!()
        };
        let Ty::Enum(stored_nom) = field else {
            unreachable!()
        };
        assert!(Arc::ptr_eq(&orig_nom.0, &stored_nom.0));
        let Ty::Enum(cloned_nom) = field.clone() else {
            unreachable!()
        };
        assert!(Arc::ptr_eq(&orig_nom.0, &cloned_nom.0));
    }
}

#[test]
fn with_display_name_updates_or_clears_cached_weak_entry() {
    let owner = Arc::new(Types::default());
    let node = owner.class("m__Node");
    // Prime the cached weak entry while `node` is uniquely owned.
    assert_eq!(node.weaken().display_name(), "m__Node");
    let renamed = node.with_display_name("Node".into());
    assert_eq!(renamed.display_name(), "Node");
    assert_eq!(renamed.weaken().display_name(), "Node");
    assert_eq!(renamed.weaken().clone().display_name(), "Node");

    // Passing the canonical name clears the display override on both strong and weak handles.
    let cleared = renamed.with_display_name("m__Node".into());
    assert_eq!(cleared.display_name(), "m__Node");
    assert_eq!(cleared.weaken().display_name(), "m__Node");
}

#[test]
fn weakened_and_promoted_types_have_identical_equality_and_hashes() {
    use std::hash::{DefaultHasher, Hash, Hasher};

    let hash_of = |ty: &Ty| {
        let mut h = DefaultHasher::new();
        ty.hash(&mut h);
        h.finish()
    };

    let owner = Arc::new(Types::default());
    let node = owner.class("Node");
    let cases = [
        Ty::Class(node.clone()),
        Ty::List(Ty::arc(Ty::Class(node.clone()))),
        crate::sum::option(Ty::Class(node.clone())),
        Ty::Callable(Arc::new(crate::op::CallableSig::new(
            vec![Ty::Class(node.clone())],
            Some(Ty::List(Ty::arc(Ty::Class(node.clone())))),
        ))),
        Ty::BoxedProtocol(Arc::new(crate::boxed::ProtocolType::new(
            "P".into(),
            vec![Ty::Class(node.clone())],
            vec![crate::boxed::ProtocolMethod {
                name: "f".into(),
                mutable: false,
                signature: crate::op::CallableSig::new(vec![Ty::Class(node.clone())], None),
            }],
        ))),
    ];
    let fields = cases
        .iter()
        .enumerate()
        .map(|(i, ty)| (format!("f{i}"), ty.clone()))
        .collect();
    node.define(definition("Node", fields));
    let stored = node.get();
    for (original, (_, weak)) in cases.iter().zip(&stored.fields) {
        assert!(weak.has_weak());
        assert_eq!(weak, original);
        assert_eq!(hash_of(weak), hash_of(original));
        let promoted = weak.clone();
        assert!(!promoted.has_weak());
        assert_eq!(&promoted, original);
        assert_eq!(hash_of(&promoted), hash_of(original));
    }
}

#[test]
fn weakening_mixed_weak_and_owned_callables_and_protocols_does_not_leak() {
    let owner = Arc::new(Types::default());
    let witness = Arc::downgrade(&owner);
    let node = owner.class("Node");
    let weak_first = Ty::Callable(Arc::new(crate::op::CallableSig::new(
        vec![Ty::Class(node.weaken()), Ty::Class(node.clone())],
        Some(Ty::Class(node.weaken())),
    )));
    let owned_first = Ty::Callable(Arc::new(crate::op::CallableSig::new(
        vec![Ty::Class(node.clone()), Ty::Class(node.weaken())],
        None,
    )));
    let mixed_proto = Ty::BoxedProtocol(Arc::new(crate::boxed::ProtocolType::new(
        "Mix".into(),
        vec![Ty::Class(node.weaken()), Ty::Class(node.clone())],
        vec![
            crate::boxed::ProtocolMethod {
                name: "already_weak".into(),
                mutable: false,
                signature: crate::op::CallableSig::new(vec![Ty::Class(node.weaken())], None),
            },
            crate::boxed::ProtocolMethod {
                name: "owned".into(),
                mutable: false,
                signature: crate::op::CallableSig::new(vec![Ty::Class(node.clone())], None),
            },
            crate::boxed::ProtocolMethod {
                name: "trailing_weak".into(),
                mutable: false,
                signature: crate::op::CallableSig::new(vec![], Some(Ty::Class(node.weaken()))),
            },
        ],
    )));
    node.define(definition(
        "Node",
        vec![
            ("a".into(), weak_first),
            ("b".into(), owned_first),
            ("c".into(), mixed_proto),
        ],
    ));
    let escaped: Vec<Ty> = node.get().fields.iter().map(|(_, t)| t.clone()).collect();
    drop(node);
    drop(owner);
    assert!(witness.upgrade().is_some());
    assert!(escaped.iter().all(|t| !t.has_weak()));
    drop(escaped);
    assert!(
        witness.upgrade().is_none(),
        "weakening mixed weak/owned signatures must not promote siblings"
    );
}
