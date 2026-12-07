use plenty::{LibraryKind, LibraryOptions};
use std::process::Command;

fn contract(name: &str) -> String {
    format!(
        "# plenty-interface-format: 1\n# library: {name}\n# target: {}\n# abi: C\n\npub extern def answer() -> i32 = \"{name}_answer\"\n",
        plenty::native_target()
    )
}

fn object(sections: &[(&str, &[u8])]) -> Vec<u8> {
    use cranelift_object::object;
    let mut object = object::write::Object::new(
        object::BinaryFormat::Elf,
        if cfg!(target_arch = "aarch64") {
            object::Architecture::Aarch64
        } else {
            object::Architecture::X86_64
        },
        object::Endianness::Little,
    );
    for (name, data) in sections {
        let section = object.add_section(
            Vec::new(),
            name.as_bytes().to_vec(),
            object::SectionKind::ReadOnlyData,
        );
        object.append_section_data(section, data, 1);
    }
    object.write().unwrap()
}

#[test]
fn extracts_exact_contract_from_static_shared_and_stripped_artifacts() {
    for kind in [LibraryKind::Static, LibraryKind::Shared] {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.plenty");
        std::fs::write(
            &source,
            "export def answer() -> i32 = \"calc_answer\":\n    42\n",
        )
        .unwrap();
        let library = temp.path().join("library");
        let artifacts = plenty::compile_file_to_library(
            &source,
            &library,
            None,
            &LibraryOptions::new("calc", kind),
        )
        .unwrap();
        if kind == LibraryKind::Shared {
            assert!(
                Command::new("strip")
                    .arg("--strip-all")
                    .arg(&library)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        plenty::verify_library_interface(&library, &artifacts.interface).unwrap();
        let verification = Command::new(env!("CARGO_BIN_EXE_plenty"))
            .arg("--verify-interface")
            .arg(&library)
            .arg(&artifacts.interface)
            .output()
            .unwrap();
        assert!(
            verification.status.success(),
            "{}",
            String::from_utf8_lossy(&verification.stderr)
        );
        let expected = std::fs::read_to_string(&artifacts.interface).unwrap();
        let metadata_only = temp.path().join("metadata-only.o");
        std::fs::write(
            &metadata_only,
            object(&[(".plenty.interface.calc", expected.as_bytes())]),
        )
        .unwrap();
        let error = plenty::verify_library_interface(&metadata_only, &artifacts.interface)
            .unwrap_err()
            .to_string();
        assert!(error.contains("not defined/exported"), "{error}");
        let interfaces = plenty::read_library_interfaces(&library).unwrap();
        assert_eq!(interfaces.len(), 1);
        assert_eq!(interfaces[0].name, "calc");
        assert_eq!(interfaces[0].source, expected);
        let output = temp.path().join("extracted.plentyi");
        let result = Command::new(env!("CARGO_BIN_EXE_plenty"))
            .arg("--extract-interface")
            .arg(&library)
            .args(["--library-name", "calc", "-o"])
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(std::fs::read_to_string(&output).unwrap(), expected);
        assert!(plenty::extract_library_interface(&library, "missing", &output).is_err());
        assert_eq!(std::fs::read_to_string(&output).unwrap(), expected);
        assert!(plenty::extract_library_interface(&library, "calc", &library).is_err());
    }
}

#[test]
fn rejects_malformed_ambiguous_and_oversized_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("input.o");
    let valid = contract("calc");
    let cases = [
        (object(&[(".rodata", valid.as_bytes())]), "no embedded"),
        (
            object(&[(".plenty.interface.wrong", valid.as_bytes())]),
            "disagrees",
        ),
        (
            object(&[(
                ".plenty.interface.calc",
                valid.replace("format: 1", "format: 9").as_bytes(),
            )]),
            "unsupported",
        ),
        (object(&[(".plenty.interface.calc", b"\xff")]), "utf-8"),
        (object(&[(".plenty.interface.calc", b"\0")]), "NUL"),
        (
            object(&[(
                ".plenty.interface.calc",
                valid.replace("# abi: C", "# abi: rust").as_bytes(),
            )]),
            "ABI",
        ),
        (
            object(&[
                (".plenty.interface.calc", valid.as_bytes()),
                (".plenty.interface.calc", valid.as_bytes()),
            ]),
            "duplicate",
        ),
        (
            object(&[(".plenty.interface.calc", &vec![b' '; 4 * 1024 * 1024 + 1])]),
            "limit",
        ),
        (b"not an object".to_vec(), "Could not"),
    ];
    for (data, expected) in cases {
        std::fs::write(&path, data).unwrap();
        let error = plenty::read_library_interfaces(&path)
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    }
    let second = contract("other");
    std::fs::write(
        &path,
        object(&[
            (".plenty.interface.other", second.as_bytes()),
            (".plenty.interface.calc", valid.as_bytes()),
        ]),
    )
    .unwrap();
    assert_eq!(
        plenty::read_library_interfaces(&path)
            .unwrap()
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>(),
        ["calc", "other"]
    );
    let thin = temp.path().join("thin.a");
    assert!(
        Command::new("ar")
            .arg("crsT")
            .arg(&thin)
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        plenty::read_library_interfaces(&thin)
            .unwrap_err()
            .to_string()
            .contains("thin")
    );
}

#[test]
fn fingerprints_are_deterministic_and_stale_interfaces_fail_to_link() {
    for kind in [LibraryKind::Static, LibraryKind::Shared] {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.plenty");
        let library = temp.path().join("library");
        let options = LibraryOptions::new("calc", kind);
        // C exports support fieldless errors, not OverflowError's wrapped payload.
        let build = |text: &str| {
            let text = format!("@copy\npub enum ArithmeticError:\n    Overflow\n{text}");
            std::fs::write(&source, text).unwrap();
            plenty::compile_file_to_library(&source, &library, None, &options).unwrap();
            plenty::read_library_interfaces(&library).unwrap().remove(0)
        };
        let assert_boundary = |width: &str| {
            let app = temp.path().join("boundary.plenty");
            std::fs::write(
                &app,
                format!("import calc\ndef main() -> Result[(), IoError | calc.ArithmeticError]:\n    print(calc.answer(40)?)?\n    match calc.answer({width}.MAX):\n        case Err(calc.ArithmeticError.Overflow):\n            print(True)?\n        case Ok(_):\n            print(False)?\n    Ok(())\n"),
            )
            .unwrap();
            let executable = temp.path().join("boundary");
            let compile = plenty::CompileOptions {
                link_args: vec![library.clone().into_os_string()],
                ..Default::default()
            };
            plenty::compile_file_to_executable_with_options(&app, &executable, None, &compile)
                .unwrap();
            let output = Command::new(executable).output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(output.stdout, b"41\nTrue\n");
        };
        let original = build(
            "export def answer(value: i32) -> Result[i32, ArithmeticError] = \"calc_answer\":\n    result = checked:\n        value + 1\n    result.map_error(def(error: OverflowError[i32]) -> ArithmeticError: ArithmeticError.Overflow)\n",
        );
        assert_boundary("i32");
        let changed_body = build(
            "export def answer(renamed: i32) -> Result[i32, ArithmeticError] = \"calc_answer\":\n    \"New author documentation.\"\n    result = checked:\n        renamed + 2\n    result.map_error(def(error: OverflowError[i32]) -> ArithmeticError: ArithmeticError.Overflow)\n",
        );
        assert_eq!(original.fingerprint, changed_body.fingerprint);
        assert_eq!(original.fingerprint.as_ref().unwrap().len(), 64);
        let changed_type = build(
            "export def answer(value: i64) -> Result[i64, ArithmeticError] = \"calc_answer\":\n    result = checked:\n        value + 1\n    result.map_error(def(error: OverflowError[i64]) -> ArithmeticError: ArithmeticError.Overflow)\n",
        );
        assert_ne!(original.fingerprint, changed_type.fingerprint);
        assert_boundary("i64");
        std::fs::write(temp.path().join("calc.plentyi"), original.source).unwrap();
        let error = plenty::verify_library_interface(&library, &temp.path().join("calc.plentyi"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("incompatible interface"), "{error}");
        let app = temp.path().join("main.plenty");
        std::fs::write(
            &app,
            "import calc\ndef main() -> Result[i32, calc.ArithmeticError]:\n    calc.answer(40)\n",
        )
        .unwrap();
        let compile = plenty::CompileOptions {
            link_args: vec![library.into_os_string()],
            ..Default::default()
        };
        let error = plenty::compile_file_to_executable_with_options(
            &app,
            &temp.path().join("caller"),
            None,
            &compile,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("calc_plenty_contract_v1_"), "{error}");
        let tampered = changed_type.source.replace("p0: i64", "p0: i32");
        let object_path = temp.path().join("tampered.o");
        std::fs::write(
            &object_path,
            object(&[(".plenty.interface.calc", tampered.as_bytes())]),
        )
        .unwrap();
        let error = plenty::read_library_interfaces(&object_path)
            .unwrap_err()
            .to_string();
        assert!(error.contains("fingerprint mismatch"), "{error}");
    }
}

#[test]
fn verification_rejects_unfingerprinted_and_modified_source_interfaces() {
    let temp = tempfile::tempdir().unwrap();
    let interface = temp.path().join("calc.plentyi");
    let binary = temp.path().join("input.o");
    let source = contract("calc");
    std::fs::write(&interface, &source).unwrap();
    std::fs::write(
        &binary,
        object(&[(".plenty.interface.calc", source.as_bytes())]),
    )
    .unwrap();
    let error = plenty::verify_library_interface(&binary, &interface)
        .unwrap_err()
        .to_string();
    assert!(error.contains("no compatibility fingerprint"), "{error}");
    let result = Command::new(env!("CARGO_BIN_EXE_plenty"))
        .arg("--verify-interface")
        .arg(&binary)
        .arg(&interface)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("regenerate"));
}

#[test]
fn rejects_other_architecture_even_when_contract_matches() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("wrong.o");
    let contract = contract("calc");
    let mut bytes = object(&[(".plenty.interface.calc", contract.as_bytes())]);
    // ELF64 e_machine; leave the embedded target declaration untouched.
    let machine = if cfg!(target_arch = "aarch64") {
        object::elf::EM_X86_64
    } else {
        object::elf::EM_AARCH64
    };
    bytes[18..20].copy_from_slice(&machine.0.to_le_bytes());
    std::fs::write(&path, bytes).unwrap();
    let error = plenty::read_library_interfaces(&path)
        .unwrap_err()
        .to_string();
    assert!(error.contains("little-endian ELF object"), "{error}");
}

#[test]
fn exported_handle_destructor_keeps_its_inferred_blocking_contract() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("handle.plenty");
    let archive = dir.path().join("handle.a");
    for (destructor, blocks) in [("pass", false), ("sleep(&seconds(0))", true)] {
        std::fs::write(&source, format!(
            "from std.time import seconds, sleep\nclass Owner:\n    value: i64\n    def __del__(self) -> ():\n        {destructor}\nexport def create() -> Result[Owner, AllocError] = \"handle_create\":\n    Ok(Owner(7))\ndef field(owner: &Owner) -> i64:\n    owner.value\nexport def view(owner: &Owner) -> i64 = \"handle_view\":\n    field(owner)\n"
        )).unwrap();
        let options = LibraryOptions::new("handle", LibraryKind::Static);
        let artifacts = plenty::compile_file_to_library(&source, &archive, None, &options).unwrap();
        let fixed = std::fs::read_to_string(artifacts.interface).unwrap();
        let dynamic = plenty::runtime_interface_source(&source, None, "handle").unwrap();
        assert!(
            !fixed.contains("@may_block\nextern def _plenty_c_view("),
            "{fixed}"
        );
        for (contract, name) in [(fixed, "_plenty_drop_Owner"), (dynamic, "_destroy_Owner")] {
            assert_eq!(
                contract.contains(&format!("@may_block\nextern def {name}(")),
                blocks,
                "{contract}"
            );
        }
    }
}

#[test]
fn nested_sqlite_owners_carry_native_cleanup_into_prebuilt_interfaces() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("db.plenty");
    let archive = dir.path().join("db.a");
    let handles = [
        ("Database", "sqlite.Connection", true),
        ("Query", "sqlite.Statement", true),
        ("Pending", "sqlite.Transaction", true),
        // A user-chosen class name and ordinary byte storage have no SQLite cleanup.
        ("Transaction", "Bytes", false),
    ];
    let mut library = String::from("import std.db.sqlite as sqlite\nfrom std.bytes import Bytes\n");
    for (name, field, _) in handles {
        let function = name.to_lowercase();
        library.push_str(&format!(
            "pub class {name}:\n    owner: {field}\nexport def retire_{function}(value: {name}) -> () = \"db_retire_{function}\":\n    drop(value)\n"
        ));
    }
    std::fs::write(&source, library).unwrap();
    let options = LibraryOptions::new("db", LibraryKind::Static);
    let artifacts = plenty::compile_file_to_library(&source, &archive, None, &options).unwrap();
    let fixed = std::fs::read_to_string(artifacts.interface).unwrap();
    let dynamic = plenty::runtime_interface_source(&source, None, "db").unwrap();
    for (name, _, blocks) in handles {
        for (contract, symbol) in [
            (&fixed, format!("_plenty_c_retire_{}", name.to_lowercase())),
            (&fixed, format!("_plenty_drop_{name}")),
            (&dynamic, format!("_destroy_{name}")),
        ] {
            assert!(
                contract.contains(&format!("extern def {symbol}(")),
                "{contract}"
            );
            assert_eq!(
                contract.contains(&format!("@may_block\nextern def {symbol}(")),
                blocks,
                "{contract}"
            );
        }
    }
}
