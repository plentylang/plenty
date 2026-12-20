use super::*;

/// These fixtures deliberately mark compiled functions as embedded code:
/// real std algorithms should not gain contrived callback-then-trap paths
/// merely to exercise diagnostic context restoration.
/// Each division-by-zero suite deliberately opts out of recoverable arithmetic:
/// these tests require the guarded trap itself and its exact caller provenance.
fn fixture(source: &str) -> String {
    fixture_with_optimization(source, true)
}

fn fixture_with_optimization(source: &str, optimize: bool) -> String {
    let mut heap = Heap::default();
    let mut program = crate::frontend::compile(source, &mut heap).unwrap();
    for op in &mut program.ops {
        if let Op::DefineFn(name, f) = op {
            let origins = Arc::make_mut(&mut f.origins);
            origins.standard_library =
                name.starts_with("standard_") || name.starts_with("__plenty_class_Standard");
            origins.trap_file = Some(if origins.standard_library {
                "std/fixture.plenty".into()
            } else {
                "user.plenty".into()
            });
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join("program");
    compile_ops_to_executable(
        program.ops,
        &heap,
        &executable,
        program.returns_status,
        &crate::CompileOptions {
            optimize,
            ..Default::default()
        },
        false,
    )
    .unwrap();
    let output = std::process::Command::new(executable).output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(1),
        "program terminated with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    // On Windows the allocator callback note can end in CRLF after LF-only trap lines.
    String::from_utf8(output.stderr)
        .unwrap()
        .replace("\r\n", "\n")
}

#[test]
fn nested_standard_helpers_restore_the_caller_after_a_tail_calling_callback() {
    let error = fixture(
        "def standard_identity(n: i64) -> i64:\n    n\ndef callback(n: i64) -> i64:\n    standard_identity(n)\ndef standard_forward(n: i64) -> i64:\n    callback(n)\ndef standard_inner(n: i64) -> i64:\n    unchecked: # Deliberately exercise the division trap, not an Err return.\n        n // 0\ndef standard_outer(n: i64) -> i64:\n    value = standard_forward(n)\n    standard_inner(value)\ndef main() -> Result[(), IoError]:\n    print(standard_outer(1))?\n    Ok(())\n",
    );
    assert_eq!(
        error,
        "error: std/fixture.plenty:9:9: division by zero\nnote: called from user.plenty:14:11\n"
    );
}

#[test]
fn a_standard_generator_reports_the_resume_site() {
    let error = fixture(
        "def standard_values() -> Generator[i64]:\n    yield 1\n    unchecked: # Deliberately trap while resuming this generator.\n        yield 1 // 0\ndef main() -> Result[(), IoError]:\n    for n in standard_values():\n        print(n)?\n    Ok(())\n",
    );
    assert!(
        error.starts_with("error: std/fixture.plenty:4:15: division by zero\n"),
        "{error}"
    );
    assert!(
        error.ends_with("note: called from user.plenty:6:14\n"),
        "{error}"
    );
}

/// Issue #366: std calls to context-preserving callees save nothing, so these
/// cases check that every path that can still change the context restores it.
#[test]
fn nested_preserving_standard_helpers_keep_the_user_caller() {
    let error = fixture(
        "def standard_inner(n: i64) -> i64:\n    unchecked: # Deliberately exercise the division trap, not an Err return.\n        n // 0\ndef standard_count(n: i64, total: i64) -> i64:\n    if n == 0:\n        return total\n    # This fixture calls count(3, 0): recursive states are (2,3), (1,5), (0,6).\n    args = checked:\n        (n - 1, total + n)\n    next_n, next_total = args.unwrap()\n    standard_count(next_n, next_total)\ndef standard_mid(n: i64) -> i64:\n    value = standard_count(n, 0)\n    standard_inner(value)\ndef standard_outer(n: i64) -> i64:\n    value = standard_mid(n)\n    # Unreachable: standard_mid always traps before returning a value.\n    result = checked:\n        value + 1\n    result.unwrap()\ndef main() -> Result[(), IoError]:\n    print(standard_outer(3))?\n    Ok(())\n",
    );
    assert_eq!(
        error,
        "error: std/fixture.plenty:3:9: division by zero\nnote: called from user.plenty:22:11\n"
    );
}

#[test]
fn a_standard_trap_after_an_indirect_callback_returns_names_the_original_caller() {
    let error = fixture(
        "def standard_identity(n: i64) -> i64:\n    n\ndef callback(n: i64) -> i64:\n    standard_identity(n)\ndef standard_inner(n: i64) -> i64:\n    unchecked: # Deliberately exercise the division trap, not an Err return.\n        n // 0\ndef standard_apply(f: &BoxedCallable[[i64], i64], n: i64) -> i64:\n    value = f(n)\n    standard_inner(value)\ndef main() -> Result[(), AllocError | IoError]:\n    g = BoxedCallable(callback)?\n    print(standard_apply(&g, 1))?\n    Ok(())\n",
    );
    assert_eq!(
        error,
        "error: std/fixture.plenty:7:9: division by zero\nnote: called from user.plenty:13:11\n"
    );
}

#[test]
fn a_standard_trap_inside_a_callback_names_the_callback() {
    let error = fixture(
        "def standard_inner(n: i64) -> i64:\n    unchecked: # Deliberately exercise the division trap, not an Err return.\n        n // 0\ndef callback(n: i64) -> i64:\n    # Unreachable addition: standard_inner always traps.\n    result = checked:\n        standard_inner(n) + 1\n    result.unwrap()\ndef standard_apply(f: &BoxedCallable[[i64], i64], n: i64) -> i64:\n    f(n)\ndef main() -> Result[(), AllocError | IoError]:\n    g = BoxedCallable(callback)?\n    print(standard_apply(&g, 1))?\n    Ok(())\n",
    );
    assert_eq!(
        error,
        "error: std/fixture.plenty:3:9: division by zero\nnote: called from user.plenty:7:9\n"
    );
}

#[test]
fn a_destructor_that_tail_calls_std_does_not_leak_its_site() {
    let error = fixture(
        "def standard_touch(n: i64) -> ():\n    # The destructor passes 1 here; preserve its plain tail-call ABI.\n    result = checked:\n        n + 1\n    m = result.unwrap()\nclass Guard:\n    n: i64\n    def __del__(self) -> ():\n        standard_touch(self.n)\ndef standard_make(n: i64) -> i64:\n    guard = Guard(n)\n    guard.n\ndef standard_outer(n: i64) -> i64:\n    value = standard_make(n)\n    unchecked: # Deliberately trap after the destructor has returned.\n        value // 0\ndef main() -> Result[(), IoError]:\n    print(standard_outer(1))?\n    Ok(())\n",
    );
    assert_eq!(
        error,
        "error: std/fixture.plenty:16:9: division by zero\nnote: called from user.plenty:18:11\n"
    );
}

/// Issue #750: a user release of a type whose destruction can run compiled
/// code still names its site, directly and through a container; releases of
/// strings and plain collections before it skip the bookkeeping. A
/// scope-end release reports the statement that ends the scope.
#[rstest::rstest]
#[case::direct("    guard = StandardGuard(0)\n")]
#[case::in_a_list("    guards = [StandardGuard(0)]?\n")]
fn a_trap_in_a_standard_destructor_names_the_user_release(#[case] owner: &str) {
    let source = format!(
        "class StandardGuard:\n    n: i64\n    def __del__(self) -> ():\n        unchecked: # Deliberately trap while destroying the guard.\n            m = 1 // self.n\ndef main() -> Result[(), AllocError | IoError]:\n    names = [\"a\"]?\n    print(names)?\n{owner}    Ok(())\n"
    );
    let error = fixture(&source);
    assert_eq!(
        error,
        "error: std/fixture.plenty:5:17: division by zero\nnote: called from user.plenty:10:5\n"
    );
}

#[test]
fn a_sort_key_that_tail_calls_std_does_not_leak_its_site() {
    let error = fixture(
        "def standard_identity(n: i64) -> i64:\n    n\ndef key(n: &i64) -> i64:\n    standard_identity(*n)\ndef standard_sort(n: i64) -> Result[i64, AllocError]:\n    mut values = [3, 1, 2]?\n    values.sort_by_key(key)\n    result = unchecked: # n - n is zero; deliberately trap after sorting.\n        values[0] // (n - n)\n    Ok(result)\ndef main() -> Result[(), AllocError | IoError]:\n    print(standard_sort(1)?)?\n    Ok(())\n",
    );
    assert_eq!(
        error,
        "error: std/fixture.plenty:9:9: division by zero\nnote: called from user.plenty:12:11\n"
    );
}

#[test]
fn a_standard_trap_after_advancing_a_user_generator_names_the_original_caller() {
    let error = fixture(
        "def standard_identity(n: i64) -> i64:\n    n\ndef values() -> Generator[i64]:\n    yield standard_identity(1)\ndef standard_sum(n: i64) -> i64:\n    mut total = 0\n    for v in values():\n        # values yields exactly one item, 1; assert this bounded sum locally.\n        result = checked:\n            total + v\n        total = result.unwrap()\n    unchecked: # With n=1, deliberately divide by zero after the resume.\n        total // (total - n)\ndef main() -> Result[(), IoError]:\n    print(standard_sum(1))?\n    Ok(())\n",
    );
    assert_eq!(
        error,
        "error: std/fixture.plenty:13:9: division by zero\nnote: called from user.plenty:15:11\n"
    );
}

#[test]
fn arm_source_table_aliases_preserve_record_and_file_offsets() {
    use cranelift_object::object::{SymbolScope, write::SymbolSection};
    use object::{Object, ObjectSection, ObjectSymbol};

    for target in crate::target::NATIVE_TARGETS
        .iter()
        .filter(|target| target.arch == "aarch64")
    {
        let isa = super::super::baseline_isa(target.triple, "backtracking", "none", false).unwrap();
        let mut module = ObjectModule::new(
            cranelift_object::ObjectBuilder::new(
                isa,
                "site-aliases",
                cranelift_module::default_libcall_names(),
            )
            .unwrap(),
        );
        let mut table = Table::default();
        let records = [
            ((Some("main.plenty".into()), 3, 5, false), None),
            ((Some("std/picking.plenty".into()), 2, 5, true), None),
            ((Some("main.plenty".into()), 7, 9, false), None),
        ];
        let mut aliases = Vec::new();
        for (i, record) in records.iter().enumerate() {
            let (data, offset) = table
                .append(&mut module, std::slice::from_ref(record))
                .unwrap();
            assert_eq!(offset, (i * RECORD) as i64);
            let (alias, addend) = table.address(&mut module, data, offset).unwrap();
            assert_eq!(addend, 0);
            assert_eq!(alias == data, i == 0);
            aliases.push(alias);
        }
        let placed = table.define(&mut module).unwrap();
        let mut product = module.finish();
        placed.resolve(&mut product).unwrap();
        let first = aliases[0];
        let table_symbol = product.object.symbol(product.data_symbol(first));
        let section = table_symbol.section;
        let base = table_symbol.value;
        let mut names = Vec::new();
        for (i, alias) in aliases.into_iter().enumerate() {
            let symbol = product.object.symbol(product.data_symbol(alias));
            assert!(matches!(symbol.section, SymbolSection::Section(_)));
            assert_eq!(symbol.section, section);
            assert_eq!(symbol.value, base + (i * RECORD) as u64);
            assert_eq!(symbol.scope, SymbolScope::Compilation);
            names.push(symbol.name.clone());
        }
        let bytes = product.emit().unwrap();
        let object = object::File::parse(bytes.as_slice()).unwrap();
        assert_eq!(object.format(), target.object_format);
        let symbols: Vec<_> = names
            .iter()
            .map(|name| {
                object
                    .symbols()
                    .find(|symbol| symbol.name_bytes().unwrap() == name)
                    .unwrap()
            })
            .collect();
        let section = object
            .section_by_index(symbols[0].section_index().unwrap())
            .unwrap();
        let bytes = section.data().unwrap();
        for (i, ((file, line, column, standard_library), _)) in records.iter().enumerate() {
            let symbol = &symbols[i];
            let offset = usize::try_from(symbol.address() - section.address()).unwrap();
            let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            assert_eq!(word(offset), *line);
            assert_eq!(word(offset + 4), *column);
            assert_eq!(word(offset + 12), u32::from(*standard_library));
            let name_offset = offset + word(offset + 8) as usize;
            let name_length = word(name_offset) as usize;
            assert_eq!(
                &bytes[name_offset + 4..name_offset + 4 + name_length],
                file.as_ref().unwrap().as_bytes()
            );
            if object.format() == object::BinaryFormat::MachO && i != 0 {
                // A linker must retain these addresses in the table's atom:
                // trap entries use numeric offsets from its first record,
                // and file names use relocation-free offsets from each record.
                assert!(
                    matches!(symbol.flags(), object::SymbolFlags::MachO { n_desc, .. }
                    if n_desc.contains(object::macho::N_ALT_ENTRY)),
                    "{}",
                    target.triple
                );
            }
        }
    }
}

/// A std record inlined into user code names its caller by a nonzero,
/// record-aligned distance, which the runtime cannot mistake for the 0 (user)
/// or 1 (read the caller context) markers. The same position without a caller
/// keeps its own record.
#[test]
fn inlined_standard_records_name_their_caller_by_distance() {
    let user = |line| (Some(Arc::<str>::from("main.plenty")), line, 5, false);
    let std_site = (Some(Arc::<str>::from("std/bytes.plenty")), 48, 13, true);
    let mut sites = Sites::default();
    assert_eq!(sites.record(user(3), None), 0);
    assert_eq!(sites.record(std_site.clone(), Some(user(7))), 32);
    assert_eq!(sites.record(std_site.clone(), Some(user(3))), 48);
    assert_eq!(sites.record(std_site.clone(), Some(user(7))), 32);
    assert_eq!(sites.record(std_site.clone(), None), 64);
    let records = sites.into_records();
    assert_eq!(
        records
            .iter()
            .map(|(_, caller)| *caller)
            .collect::<Vec<_>>(),
        [None, None, Some(-16), Some(-48), None]
    );
}

/// Exercise real checked call graphs, including std-marked fixture helpers.
fn fixture_context_calls(source: &str) -> usize {
    fixture_context_calls_with_optimization(source, true)
}

fn fixture_context_calls_with_optimization(source: &str, optimize: bool) -> usize {
    let mut heap = Heap::default();
    let mut program = crate::frontend::compile(source, &mut heap).unwrap();
    for op in &mut program.ops {
        if let Op::DefineFn(name, function) = op {
            let origins = Arc::make_mut(&mut function.origins);
            origins.standard_library = name.starts_with("standard_");
            origins.trap_file = Some(if origins.standard_library {
                "std/fixture.plenty".into()
            } else {
                "user.plenty".into()
            });
        }
    }
    let dump = dump_program(
        program.ops,
        &heap,
        program.returns_status,
        optimize,
        crate::CompileOptions::default().cpu,
        1,
        &DumpOptions {
            stages: vec![DumpStage::Clif],
            standard_library: true,
            filter: Some("user_entry".into()),
        },
    )
    .unwrap();
    dump.files
        .iter()
        .find(|(name, _)| name == "clif.txt")
        .unwrap()
        .1
        .matches("plenty_caller_enter")
        .count()
}

#[test]
fn transitive_code_free_owned_values_need_no_caller_context() {
    let source = r#"
def standard_leaf(value: str) -> Result[str, i64]:
    Ok(value)
def standard_middle(value: str) -> Result[str, i64]:
    standard_leaf(value)
def user_entry(value: str) -> Result[str, i64]:
    standard_middle(value)
def main() -> ():
    value = user_entry("hello")
"#;
    for optimize in [false, true] {
        assert_eq!(fixture_context_calls_with_optimization(source, optimize), 0);
    }
}

#[test]
fn safe_recursive_components_qualify_but_a_trap_propagates_to_all_callers() {
    let source = r#"
def standard_a(value: i64, again: bool) -> i64:
    if again:
        return standard_b(value, False)
    value
def standard_b(value: i64, again: bool) -> i64:
    standard_a(value, again)
def user_entry(value: i64) -> i64:
    standard_a(value, True)
def main() -> ():
    value = user_entry(7)
"#;
    for optimize in [false, true] {
        assert_eq!(fixture_context_calls_with_optimization(source, optimize), 0);
    }
    let trapping = source.replace(
        "    value\ndef standard_b",
        "    unchecked:\n        value // 0\ndef standard_b",
    );
    assert!(fixture_context_calls(&trapping) > 0);
}

#[test]
fn indirect_calls_and_destructor_capable_locals_keep_caller_context() {
    let indirect = r#"
def leaf() -> i64:
    7
def standard_apply(callback: Callable[[], i64]) -> i64:
    callback()
def user_entry() -> i64:
    standard_apply(leaf)
def main() -> ():
    value = user_entry()
"#;
    assert!(fixture_context_calls(indirect) > 0);
    let owned = r#"
class Guard:
    value: i64
    def __del__(self) -> ():
        print("drop").unwrap()
def standard_owned(value: i64) -> i64:
    guard = Guard(value)
    guard.value
def user_entry(value: i64) -> i64:
    standard_owned(value)
def main() -> ():
    value = user_entry(7)
"#;
    assert!(fixture_context_calls(owned) > 0);
}

#[test]
fn text_index_queries_keep_the_callers_trap_context() {
    let source = r#"
def standard_text(value: &str, index: i64) -> str:
    value[index]
def user_entry(value: &str, index: i64) -> str:
    standard_text(value, index)
def main() -> ():
    value = user_entry("hello", 0)
"#;
    // An optimized inlined copy can use its own site records instead.
    assert!(fixture_context_calls_with_optimization(source, false) > 0);
}

/// A std body that only inserts into a hash table needs no caller context,
/// even when a key or value is owned text: its release runs no Plenty code.
/// An emitted-code performance guard rather than a behavior contract; codegen
/// changes may update it by design (see book/src/development/emitted-code.md).
#[test]
fn plain_hash_inserts_need_no_caller_context() {
    let source = r#"
def standard_put(table: &mut dict[i64, i64], key: i64) -> Result[(), AllocError]:
    table.insert(key, key)
def standard_add(names: &mut set[str], name: str) -> Result[(), AllocError]:
    names.add(name)
def user_entry(table: &mut dict[i64, i64], names: &mut set[str]) -> Result[(), AllocError]:
    standard_put(table, 1)?
    standard_add(names, "a")
def main() -> Result[(), AllocError]:
    mut table = dict[i64, i64]()?
    mut names = set[str]()?
    user_entry(&mut table, &mut names)?
    Ok(())
"#;
    for optimize in [false, true] {
        assert_eq!(fixture_context_calls_with_optimization(source, optimize), 0);
    }
}

/// The insert in `standard_put` enters no caller context, so growth calls a
/// Plenty allocator with whatever context is current. The allocator is user
/// code: a std trap inside it names the allocator's own call, and its tail
/// call into std (`self.root.block`) must not leak into a later std trap.
const GROWING_POLICY: &str = r#"import std.alloc as alloc

pub class Budget:
    root: alloc.Allocator
    left: i64
    pub def allocate(self: &mut Budget, request: &alloc.Layout) -> Result[alloc.ByteBlock, AllocError]:
        if self.left == 0:
            standard_divide(self.left)
        unchecked:
            self.left -= 1
        self.root.block(request)
    pub def release(self: &mut Budget, storage: alloc.ByteBlock) -> ():
        drop(storage)

def standard_divide(n: i64) -> i64:
    unchecked: # Deliberately exercise the division trap, not an Err return.
        n // 0
def standard_put(table: &mut dict[i64, i64], key: i64) -> Result[(), AllocError]:
    table.insert(key, key)
def standard_put_then_trap(table: &mut dict[i64, i64], key: i64) -> Result[i64, AllocError]:
    standard_put(table, key)?
    Ok(standard_divide(key))
"#;

#[test]
fn a_trap_in_an_allocator_under_an_elided_insert_names_the_allocator() {
    let error = fixture(&format!(
        "{GROWING_POLICY}def main() -> Result[(), AllocError | IoError]:\n    root = alloc.system()\n    out = alloc.allocator(&root, Budget(root.share(), 0)).unwrap()\n    mut table = with use(&out):\n        dict[i64, i64]()?\n    print(standard_put(&mut table, 1)?)?\n    Ok(())\n"
    ));
    assert_eq!(
        error,
        "error: std/fixture.plenty:17:9: division by zero\nnote: called from user.plenty:8:13\nnote: allocator callback traps are process-fatal\n"
    );
}

#[test]
fn an_allocator_tail_call_does_not_leak_past_an_elided_insert() {
    let error = fixture(&format!(
        "{GROWING_POLICY}def main() -> Result[(), AllocError | IoError]:\n    root = alloc.system()\n    out = alloc.allocator(&root, Budget(root.share(), 100)).unwrap()\n    mut table = with use(&out):\n        dict[i64, i64]()?\n    print(standard_put_then_trap(&mut table, 1)?)?\n    Ok(())\n"
    ));
    assert_eq!(
        error,
        "error: std/fixture.plenty:17:9: division by zero\nnote: called from user.plenty:28:11\n"
    );
}

#[test]
fn view_iteration_checks_the_entire_loop_before_eliding_the_context() {
    let source = r#"
def standard_scan(data: &[u8]) -> bool:
    for byte in data:
        if byte == 0u8:
            return False
    True
def user_entry(data: &[u8]) -> bool:
    standard_scan(data)
def main() -> ():
    found = user_entry(b"abc")
"#;
    let indexed = source.replace("byte == 0u8", "data[10] == *byte");
    for optimize in [false, true] {
        assert_eq!(fixture_context_calls_with_optimization(source, optimize), 0);
        // A checked access inside the loop requires a caller when not inlined.
        if !optimize {
            assert!(fixture_context_calls_with_optimization(&indexed, optimize) > 0);
        }
    }
}

#[test]
fn a_trap_in_a_standard_loop_names_the_call_that_reached_it() {
    let source = r#"def standard_scan(data: &[u8], divisor: i64) -> i64:
    for byte in data:
        if byte == 97u8:
            unchecked: # Exercise the trap and its caller note.
                return 1 // divisor
    0
def main() -> Result[(), IoError]:
    print(standard_scan(b"a", 1))?
    print(standard_scan(b"ba", 0))?
    Ok(())
"#;
    for optimize in [false, true] {
        assert_eq!(
            fixture_with_optimization(source, optimize),
            "error: std/fixture.plenty:5:24: division by zero\nnote: called from user.plenty:9:11\n"
        );
    }
}

#[test]
fn loop_conditions_and_residual_cleanup_participate_in_both_caller_proofs() {
    // Test the dependency walk independently of frontend simplifications.
    let Ty::Enum(option) = crate::sum::option(Ty::I64) else {
        unreachable!()
    };
    let body = [Op::Loop {
        condition: Arc::from([Op::Call("condition".into())]),
        body: Arc::from([Op::Try {
            source: Box::new(option.clone()),
            target: Box::new(option),
            cleanup: Arc::from([Op::Call("cleanup".into())]),
        }]),
    }];
    let sig = FnSig {
        inputs: vec![],
        outputs: vec![],
    };
    for allow_traps in [false, true] {
        for reader in [None, Some("condition"), Some("cleanup")] {
            assert_eq!(
                safe_caller_body(
                    &body,
                    &sig,
                    &[],
                    allow_traps,
                    ProviderEffects::default(),
                    &mut |name| Some(name) != reader,
                ),
                reader.is_none()
            );
        }
    }
}
