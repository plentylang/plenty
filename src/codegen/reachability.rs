//! Omit unused definitions according to the native artifact contract.
//!
//! Checking has already visited every lowered body. Objects, libraries and
//! dumps keep user definitions and lowered generators as roots, preserving
//! their inspection/debug contract without reconstructing implicit type-driven
//! generator references.
//! Temporary executable objects start at entry operations and C exports so
//! unused definitions contribute neither provider effects nor native imports.
//!
//! A class's `__del__` is live when a live body arms it (`ClassOp::ArmDrop`,
//! issue #506). Release runs the hook only for an instance whose state word
//! was armed, and only `ArmDrop` arms one, so this covers every path that can
//! destroy an instance: fields, containers, payloads, captures, messages, and
//! jobs all hold values some live body constructed. A descriptor of an
//! unarmed class can still be emitted; it then has no hook.
use super::*;

#[cfg(test)]
pub(super) fn prune(ops: &mut Vec<Op>, exports: &[crate::exports::Export]) {
    prune_for_emission(ops, exports, false);
}

#[cfg_attr(feature = "profile", hotpath::measure)]
pub(super) fn prune_for_emission(
    ops: &mut Vec<Op>,
    exports: &[crate::exports::Export],
    executable: bool,
) {
    let dead = crate::op::reachability::dead_definitions(ops, exports, executable);
    // Keep input order. Declaration order controls object symbol numbering.
    ops.retain(|op| !matches!(op, Op::DefineFn(name, _) if dead.contains(name)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::op::{CallableSig, CompiledFn, FnSig};

    fn definition(name: &str, standard: bool, body: Vec<Op>) -> Op {
        Op::DefineFn(
            name.into(),
            Box::new(CompiledFn {
                location: None,
                origins: Arc::new(crate::ownership::Origins {
                    standard_library: standard,
                    ..Default::default()
                }),
                generator: None,
                sig: Arc::new(FnSig {
                    inputs: vec![],
                    outputs: vec![],
                }),
                doc: "".into(),
                body: body.into(),
                locals: Arc::default(),
            }),
        )
    }

    fn names(ops: &[Op]) -> Vec<&str> {
        ops.iter()
            .filter_map(|op| match op {
                Op::DefineFn(name, _) => Some(name.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn removes_unreachable_cycles_and_keeps_transitive_calls_in_source_order() {
        let mut ops = vec![
            definition("std.live", true, vec![Op::TailCall("std.child".into())]),
            definition("std.dead", true, vec![Op::Call("std.other".into())]),
            definition("std.other", true, vec![Op::Call("std.dead".into())]),
            definition("std.child", true, vec![Op::Call("std.live".into())]),
            definition("main", false, vec![Op::Call("std.live".into())]),
        ];
        prune(&mut ops, &[]);
        assert_eq!(names(&ops), ["std.live", "std.child", "main"]);
    }

    #[test]
    fn preserves_user_bodies_implicit_roots_and_exports() {
        let mut generator = definition("std.generator", true, vec![Op::Call("std.helper".into())]);
        let Op::DefineFn(_, f) = &mut generator else {
            unreachable!()
        };
        f.generator = Some(Ty::I64);
        let mut ops = vec![
            definition("std.user_name", false, vec![]),
            generator,
            definition("std.helper", true, vec![]),
            definition("std.export", true, vec![]),
            definition("std.dead", true, vec![]),
        ];
        let exports = [crate::exports::Export {
            may_block: false,
            thread_safe: false,
            host_context: false,
            exact: false,
            function: "std.export".into(),
            name: "export".into(),
            symbol: "export".into(),
            signature: Arc::new(FnSig {
                inputs: vec![],
                outputs: vec![],
            }),
            documentation: String::new(),
        }];
        prune(&mut ops, &exports);
        assert_eq!(
            names(&ops),
            ["std.user_name", "std.generator", "std.helper", "std.export"]
        );
    }

    fn armed(name: &str) -> Op {
        Op::Class(crate::record::ClassOp::ArmDrop(
            crate::nominal::Nominal::new(crate::record::ClassType {
                name: name.into(),
                fields: vec![],
                destructor: Some(crate::record::method(name, "__del__")),
                fallible_init: false,
                copy: false,
                forwards_operators: false,
                storage: false,
                redacted: false,
                no_equality: false,
                quantity: None,
                bounds: None,
                bytes: Default::default(),
                managed: Default::default(),
            }),
        ))
    }

    #[test]
    fn keeps_a_standard_destructor_only_when_a_live_body_arms_its_class() {
        let destructor = |class: &str, helper: &str| {
            definition(
                &crate::record::method(class, "__del__"),
                true,
                vec![Op::Call(helper.into())],
            )
        };
        let mut ops = vec![
            destructor("std.Armed", "std.armed_helper"),
            destructor("std.Unused", "std.unused_helper"),
            destructor("std.Nested", "std.nested_helper"),
            // Arming happens in a std constructor reached only from `main`,
            // inside control flow; the armed destructor arms another class.
            definition(
                "std.make",
                true,
                vec![Op::If {
                    then: vec![armed("std.Armed")].into(),
                    elifs: Arc::default(),
                    otherwise: Arc::default(),
                }],
            ),
            definition("std.unused_make", true, vec![armed("std.Unused")]),
            definition("std.armed_helper", true, vec![armed("std.Nested")]),
            definition("std.unused_helper", true, vec![]),
            definition("std.nested_helper", true, vec![]),
            definition("main", false, vec![Op::Call("std.make".into())]),
        ];
        prune(&mut ops, &[]);
        assert_eq!(
            names(&ops),
            [
                "__plenty_class_std.Armed.__del__",
                "__plenty_class_std.Nested.__del__",
                "std.make",
                "std.armed_helper",
                "std.nested_helper",
                "main"
            ]
        );
    }

    #[test]
    fn follows_indirect_callbacks_and_adapter_calls_inside_control_flow() {
        let signature = Arc::new(CallableSig {
            inputs: vec![],
            output: None,
        });
        let job = Arc::new(crate::executor::Job {
            adapter: "executor_adapter".into(),
            worker: "std.job".into(),
            input: Ty::I64,
            output: Ty::I64,
            closure: None,
            shared: None,
            handle: false,
        });
        let task = Arc::new(crate::threading::Task {
            adapter: "thread_adapter".into(),
            worker: "std.worker".into(),
            inputs: vec![],
            output: Ty::Unit,
            closure: None,
        });
        let callbacks = vec![
            Op::FunctionAddress("std.address".into(), signature.clone()),
            Op::BoxedCallableNew(
                Box::new(Ty::Unit),
                "std.boxed".into(),
                signature,
                crate::op::BoxedMode::Shared,
            ),
            Op::Executor(crate::executor::ExecutorOp::Submit(job, false)),
            Op::Thread(crate::threading::ThreadOp::Start(task, 0, false)),
        ];
        let mut ops = vec![definition(
            "main",
            false,
            vec![Op::Loop {
                condition: Arc::default(),
                body: callbacks.into(),
            }],
        )];
        for name in [
            "std.address",
            "std.boxed",
            "std.job",
            "std.worker",
            "std.dead",
        ] {
            ops.push(definition(name, true, vec![]));
        }
        ops.push(Op::Call("main".into()));
        for executable in [false, true] {
            let mut pruned = ops.clone();
            prune_for_emission(&mut pruned, &[], executable);
            assert_eq!(
                names(&pruned),
                ["main", "std.address", "std.boxed", "std.job", "std.worker"]
            );
        }
    }

    #[test]
    fn real_standard_library_remains_valid_and_deterministic_after_pruning() {
        let source = "import std.http.server\n\ndef main() -> Result[(), IoError]:\n    print(42)?\n    Ok(())\n";
        let mut eager_heap = Heap::default();
        let eager = crate::frontend::compile_eager_std(source, &mut eager_heap).unwrap();
        crate::op::check(&eager.ops).unwrap();

        let mut heap = Heap::default();
        let program = crate::frontend::compile(source, &mut heap).unwrap();
        crate::op::check(&program.ops).unwrap();
        // Lazy embedded std lowering omits unreachable std.http.server bodies
        // before codegen pruning even runs (issue #1112).
        assert!(
            names(&program.ops).len() < names(&eager.ops).len(),
            "lazy lowered {} defs vs eager {}",
            names(&program.ops).len(),
            names(&eager.ops).len()
        );
        assert!(
            !names(&program.ops)
                .iter()
                .any(|name| name.contains("std.http.server.")),
            "unexpected unreachable std.http.server definitions: {:?}",
            names(&program.ops)
        );
        let build = Build {
            prune_user: true,
            ..Build::default()
        };
        let mut ops = program.ops;
        prune_for_emission(&mut ops, &program.exports, true);
        crate::op::check(&ops).unwrap();
        let serial =
            super::super::object_bytes(ops.clone(), &heap, Some(true), &[], None, 1, build.clone())
                .unwrap();
        let parallel =
            super::super::object_bytes(ops, &heap, Some(true), &[], None, 8, build.clone())
                .unwrap();
        assert_eq!(serial, parallel);

        let mut eager_ops = eager.ops;
        prune_for_emission(&mut eager_ops, &eager.exports, true);
        let eager_bytes =
            super::super::object_bytes(eager_ops, &eager_heap, Some(true), &[], None, 1, build)
                .unwrap();
        assert_eq!(serial, eager_bytes);
    }

    #[test]
    fn lazy_std_lowering_matches_eager_pruned_object_bytes_for_concrete_std_calls() {
        let source = r#"import std.math
import std.text
import std.url
import std.time

def main() -> Result[(), AllocError | IoError]:
    print(std.math.gcd(48u64, 18u64))?
    print(std.text.find_in("hello", b"lo").is_some())?
    Ok(())
"#;
        let build = Build {
            prune_user: true,
            ..Build::default()
        };
        let mut lazy_heap = Heap::default();
        let lazy = crate::frontend::compile(source, &mut lazy_heap).unwrap();
        crate::op::check(&lazy.ops).unwrap();
        let mut eager_heap = Heap::default();
        let eager = crate::frontend::compile_eager_std(source, &mut eager_heap).unwrap();
        crate::op::check(&eager.ops).unwrap();
        assert!(names(&lazy.ops).len() < names(&eager.ops).len());
        let lazy_bytes = super::super::object_bytes(
            lazy.ops,
            &lazy_heap,
            Some(true),
            &[],
            None,
            1,
            build.clone(),
        )
        .unwrap();
        let eager_bytes =
            super::super::object_bytes(eager.ops, &eager_heap, Some(true), &[], None, 1, build)
                .unwrap();
        assert_eq!(lazy_bytes, eager_bytes);
    }

    #[test]
    fn lazy_std_lowering_covers_generators_destructors_defaults_and_function_values() {
        let source = r#"import std.cli.fileinput as fileinput
import std.fs
import std.math
import std.tempfile
import std.text

def apply(f: Callable[[u64, u64], u64], a: u64, b: u64) -> u64:
    f(a, b)

def use_lines() -> Result[i64, IoError]:
    mut count = 0
    for item in fileinput.lines()?:
        drop(item)
        unchecked:
            count += 1
    Ok(count)

def main() -> Result[(), IoError | std.fs.FsError | std.text.TextError]:
    wrapper = std.text.text_wrapper()
    drop(wrapper)
    dir = std.tempfile.directory()?
    drop(dir)
    print(apply(std.math.gcd, 48u64, 18u64))?
    if False:
        drop(use_lines()?)
    Ok(())
"#;
        let build = Build {
            prune_user: true,
            ..Build::default()
        };
        let mut lazy_heap = Heap::default();
        let lazy = crate::frontend::compile(source, &mut lazy_heap).unwrap();
        lazy.check().unwrap();
        let mut eager_heap = Heap::default();
        let eager = crate::frontend::compile_eager_std(source, &mut eager_heap).unwrap();
        eager.check().unwrap();
        assert!(names(&lazy.ops).len() < names(&eager.ops).len());
        let lazy_names = names(&lazy.ops);
        assert!(lazy_names.contains(&"std.cli.fileinput.lines"));
        assert!(lazy_names.contains(&"std.cli.fileinput.files"));
        assert!(lazy_names.contains(&"std.math.gcd"));
        assert!(
            lazy_names
                .iter()
                .any(|name| name.ends_with("std.tempfile.TemporaryDirectory.__del__"))
        );
        let mut lazy_ops = lazy.ops;
        prune_for_emission(&mut lazy_ops, &lazy.exports, true);
        let mut eager_ops = eager.ops;
        prune_for_emission(&mut eager_ops, &eager.exports, true);
        // Synthesized `__plenty_generic_N` / `__plenty_call_wrapper_N` indices
        // shift when unreached `std` bodies no longer consume counter slots,
        // so compare the exact pruned definition count, exact concrete symbol
        // list (in order), and determinism across worker counts.
        assert_eq!(names(&lazy_ops).len(), names(&eager_ops).len());
        fn declared_concrete(ops: &[Op]) -> Vec<&str> {
            names(ops)
                .into_iter()
                .filter(|name| {
                    !name.starts_with("__plenty_generic_")
                        && !name.starts_with("__plenty_call_wrapper_")
                        && !name.starts_with("__plenty_frame_call_")
                        && !name.starts_with("__plenty_variant_")
                        && !name.starts_with("__plenty_genexpr_")
                })
                .collect()
        }
        assert_eq!(declared_concrete(&lazy_ops), declared_concrete(&eager_ops));
        let mut lazy_synth: Vec<_> = names(&lazy_ops)
            .into_iter()
            .filter(|name| {
                name.starts_with("__plenty_variant_") || name.starts_with("__plenty_genexpr_")
            })
            .collect();
        let mut eager_synth: Vec<_> = names(&eager_ops)
            .into_iter()
            .filter(|name| {
                name.starts_with("__plenty_variant_") || name.starts_with("__plenty_genexpr_")
            })
            .collect();
        lazy_synth.sort_unstable();
        eager_synth.sort_unstable();
        assert_eq!(lazy_synth, eager_synth);
        let serial = super::super::object_bytes(
            lazy_ops.clone(),
            &lazy_heap,
            Some(true),
            &[],
            None,
            1,
            build.clone(),
        )
        .unwrap();
        let parallel =
            super::super::object_bytes(lazy_ops, &lazy_heap, Some(true), &[], None, 8, build)
                .unwrap();
        assert_eq!(serial, parallel);
    }

    #[test]
    fn executable_roots_keep_callbacks_droppers_and_concrete_generators() {
        let signature = Arc::new(CallableSig {
            inputs: vec![],
            output: None,
        });
        let mut root = definition(
            "main",
            false,
            vec![
                Op::FunctionAddress("callback".into(), signature),
                armed("Resource"),
                Op::Call("generator".into()),
            ],
        );
        let Op::DefineFn(_, function) = &mut root else {
            unreachable!()
        };
        function.locals = vec![crate::generator::ty(
            Ty::I64,
            Some("stored_generator".into()),
        )]
        .into();
        let mut ops = vec![
            root,
            definition("callback", false, vec![]),
            definition(
                &crate::record::method("Resource", "__del__"),
                false,
                vec![Op::Call("drop_helper".into())],
            ),
            definition("drop_helper", false, vec![]),
            definition("generator", false, vec![Op::Call("resume_helper".into())]),
            definition("stored_generator", false, vec![]),
            definition("resume_helper", true, vec![]),
            definition("unused", false, vec![Op::Call("std.optional".into())]),
            definition("std.optional", true, vec![]),
            Op::Call("main".into()),
        ];
        prune_for_emission(&mut ops, &[], true);
        assert_eq!(
            names(&ops),
            [
                "main",
                "callback",
                "__plenty_class_Resource.__del__",
                "drop_helper",
                "generator",
                "stored_generator",
                "resume_helper"
            ]
        );
    }

    fn coff_object(reached: bool, executable: bool, optimize: bool, recursive: bool) -> Vec<u8> {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("native.plentyi"),
            "pub extern def missing() -> () = \"pldf_v1_missing\"\n",
        )
        .unwrap();
        let source = temp.path().join("main.plenty");
        // Recursion keeps the reachability fixture's helper out of the inline
        // planner. An unreferenced inline body may legitimately become a trap
        // stub even in an inspectable object, removing its foreign import.
        let (helper, call) = if recursive {
            (
                "def unused(recur: bool) -> ():\n    if recur:\n        unused(False)\n    native.missing()\n",
                "unused(False)",
            )
        } else {
            ("def unused() -> ():\n    native.missing()\n", "unused()")
        };
        // This link-only entry recurses so it cannot itself be deferred into
        // a trap stub. `entry: None` below emits no `plenty_main` to refer to
        // the user function; exposing its COFF symbol afterward is too late
        // to make its body live in the deferred-body emission pass.
        std::fs::write(
            &source,
            format!(
                "import native\n{helper}def main() -> ():\n    {}\n    main()\n",
                if reached { call } else { "pass" }
            ),
        )
        .unwrap();
        let mut heap = Heap::default();
        let program = Sources::file(&source, None)
            .unwrap()
            .compile(&mut heap)
            .unwrap();
        crate::op::check(&program.ops).unwrap();
        let mut product = super::super::object_module(
            program.ops,
            &heap,
            None,
            &[],
            None,
            2,
            Build {
                prune_user: executable,
                optimize,
                target: Some("x86_64-pc-windows-msvc"),
                ..Default::default()
            },
        )
        .unwrap()
        .finish()
        .unwrap();
        // Expose only the fixture's no-runtime entry, without manufacturing
        // definitions for any import. The bodies use the production pipeline.
        let entry = product.object.symbol_id(b"__plenty_fn_main").unwrap();
        product.object.symbol_mut(entry).scope = cranelift_object::object::SymbolScope::Linkage;
        product.emit().unwrap()
    }

    fn coff_link(bytes: &[u8]) -> std::process::Output {
        use cranelift_object::object as object_writer;
        use object::{Object, ObjectSection, ObjectSymbol};
        let object = object::File::parse(bytes).unwrap();
        let mut runtime = object_writer::write::Object::new(
            object_writer::BinaryFormat::Coff,
            object_writer::Architecture::X86_64,
            object_writer::Endianness::Little,
        );
        let text = runtime.section_id(object_writer::write::StandardSection::Text);
        runtime.set_section_data(text, vec![0xc3], 1);
        // The production pipeline declares the packaged runtime's symbols even
        // when no body refers to them. Supply only those declarations for this
        // non-executed cross-target link; a runtime operation would invalidate
        // this fixture. Never define optional-engine or arbitrary native imports.
        for symbol in object.symbols().filter(|symbol| symbol.is_undefined()) {
            let name = symbol.name().unwrap();
            if !name.starts_with("plenty_") {
                continue;
            }
            assert!(
                !object.sections().any(|section| section
                    .relocations()
                    .any(|(_, relocation)| relocation.target()
                        == object::RelocationTarget::Symbol(symbol.index()))),
                "COFF fixture unexpectedly calls runtime symbol {name}"
            );
            runtime.add_symbol(object_writer::write::Symbol {
                name: name.as_bytes().to_vec(),
                value: 0,
                size: 1,
                kind: object_writer::SymbolKind::Text,
                scope: object_writer::SymbolScope::Linkage,
                weak: false,
                section: object_writer::write::SymbolSection::Section(text),
                flags: object_writer::SymbolFlags::None,
            });
        }
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let sysroot = std::process::Command::new(rustc)
            .args(["--print", "sysroot"])
            .output()
            .unwrap();
        assert!(sysroot.status.success());
        let linker = std::path::Path::new(std::str::from_utf8(&sysroot.stdout).unwrap().trim())
            .join("lib/rustlib")
            .join(crate::target::compiler_host())
            .join("bin")
            .join(if cfg!(windows) {
                "rust-lld.exe"
            } else {
                "rust-lld"
            });
        let temp = tempfile::tempdir().unwrap();
        let input = temp.path().join("program.obj");
        std::fs::write(&input, bytes).unwrap();
        let runtime_path = temp.path().join("runtime-declarations.obj");
        std::fs::write(&runtime_path, runtime.write().unwrap()).unwrap();
        std::process::Command::new(linker)
            .args([
                "-flavor",
                "link",
                "/nodefaultlib",
                "/entry:__plenty_fn_main",
                "/subsystem:console",
                "/opt:ref",
            ])
            .arg(format!(
                "/out:{}",
                temp.path().join("program.exe").display()
            ))
            .arg(input)
            .arg(runtime_path)
            .output()
            .unwrap_or_else(|error| {
                panic!(
                    "COFF link regression requires the Rust toolchain's bundled rust-lld: {error}"
                )
            })
    }

    #[test]
    fn coff_executable_omits_unreached_imports_but_keeps_reached_link_errors() {
        use object::{Object, ObjectSymbol};
        for optimize in [false, true] {
            let inspectable = coff_object(false, false, optimize, true);
            let output = coff_link(&inspectable);
            assert!(
                !output.status.success(),
                "retained COFF helper must reproduce the original failure"
            );
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("pldf_v1_missing"),
                "stderr: {} stdout: {}",
                String::from_utf8_lossy(&output.stderr),
                String::from_utf8_lossy(&output.stdout)
            );
            let bytes = coff_object(false, true, optimize, true);
            let object = object::File::parse(bytes.as_slice()).unwrap();
            assert!(!object.symbols().any(|symbol| {
                symbol
                    .name()
                    .is_ok_and(|name| name == "pldf_v1_missing" || name == "__plenty_fn_unused")
            }));
            let output = coff_link(&bytes);
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let output = coff_link(&coff_object(true, true, optimize, true));
            assert!(
                !output.status.success(),
                "reached missing import must remain a linker error"
            );
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("pldf_v1_missing"),
                "stderr: {} stdout: {}",
                String::from_utf8_lossy(&output.stderr),
                String::from_utf8_lossy(&output.stdout)
            );
        }
    }

    #[test]
    fn coff_inlined_tail_wrappers_keep_reached_foreign_imports() {
        use object::{Object, ObjectSymbol};
        for executable in [false, true] {
            let bytes = coff_object(false, executable, true, false);
            let object = object::File::parse(bytes.as_slice()).unwrap();
            assert!(
                !object
                    .symbols()
                    .any(|symbol| { symbol.name().is_ok_and(|name| name == "pldf_v1_missing") })
            );
            // Inspectable objects retain the unreferenced inline wrapper's
            // symbol as a trap stub; executable pruning removes it altogether.
            assert_eq!(
                object.symbols().any(|symbol| {
                    symbol.name().is_ok_and(|name| name == "__plenty_fn_unused")
                        && !symbol.is_undefined()
                }),
                !executable
            );
            let output = coff_link(&bytes);
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let output = coff_link(&coff_object(true, executable, true, false));
            assert!(
                !output.status.success(),
                "a foreign call reached through an inline tail wrapper must remain a link error"
            );
            assert!(
                String::from_utf8_lossy(&output.stderr).contains("pldf_v1_missing"),
                "stderr: {} stdout: {}",
                String::from_utf8_lossy(&output.stderr),
                String::from_utf8_lossy(&output.stdout)
            );
        }
    }

    #[test]
    fn program_cache_separates_executable_pruning_from_inspectable_objects() {
        use object::{Object, ObjectSymbol};
        let temp = tempfile::tempdir().unwrap();
        let directory = crate::cache::CacheMode::Directory(temp.path().join("cache"));
        let output = temp.path().join("program.o");
        let sources = Sources::Text("def unused() -> i64:\n    42\ndef main() -> ():\n    pass\n");
        for (executable, hit) in [
            (false, false),
            (false, false),
            (false, true),
            (true, false),
            (true, false),
            (true, true),
            (false, true),
            (true, true),
        ] {
            let cache = Cache::open(&directory).unwrap();
            super::super::program_object(
                &sources,
                &output,
                Build {
                    prune_user: executable,
                    cache: Some(cache.clone()),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(cache.stats().program, Some(hit));
            let bytes = std::fs::read(&output).unwrap();
            let object = object::File::parse(bytes.as_slice()).unwrap();
            let retained = object.symbols().any(|symbol| {
                symbol
                    .name()
                    .is_ok_and(|name| name.ends_with("__plenty_fn_unused"))
            });
            assert_eq!(retained, !executable);
        }
    }

    #[test]
    fn executable_pruning_preserves_running_generator_closure_and_destructor() {
        let source = r#"
class Resource:
    value: i64
    def __del__(self) -> ():
        print(self.value).unwrap()
def values() -> Generator[i64]:
    yield 40
    yield 2
def unused() -> i64:
    99
def main() -> Result[(), IoError | OverflowError[i64]]:
    owner = Resource(7)
    mut total = 0
    for value in values():
        total += value
    offset = 10
    callback = def [offset](value: i64) -> Result[i64, OverflowError[i64]]:
        Ok(value + offset)
    print(total, callback(1)?)?
    Ok(())
"#;
        let temp = tempfile::tempdir().unwrap();
        let object = temp.path().join("program.o");
        let executable = temp.path().join(if cfg!(windows) {
            "program.exe"
        } else {
            "program"
        });
        super::super::program_object(
            &Sources::Text(source),
            &object,
            Build {
                prune_user: true,
                ..Default::default()
            },
        )
        .unwrap();
        super::super::link_object(
            &temp,
            &object,
            &executable,
            &crate::CompileOptions::default(),
            false,
        )
        .unwrap();
        let output = std::process::Command::new(executable).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            "42 11\n7\n"
        );
    }
}
