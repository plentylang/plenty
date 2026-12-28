//! Indexed substring views over a single text owner.
mod support;

#[test]
fn literal_separator_fields_match_owned_splitting_and_support_random_access() {
    let source = r#"import std.text

def identity(field: &strview) -> &strview:
    field

def check(text: &strview, separator: &strview) -> Result[(), IoError | AllocError | std.text.TextError]:
    parts = std.text.fields(text, separator)?
    owned = text.split(separator)?
    if len(parts) != len(owned):
        print("wrong count")?
    for index in range(len(parts)):
        if identity(parts.get(index)) != owned[index]:
            print("different field", index)?
    Ok(())

def main() -> Result[(), AllocError | IoError | std.text.TextError]:
    check("", ",")?
    check("single", "::")?
    check("::Ada::Bea::::", "::")?
    check("aaaaa", "aa")?
    check("🍇🍇a\0é🍇🍇e\u{301}🍇", "🍇")?
    check("\0a\0\0b\0", "\0")?
    mut source = "xé::abcdefghijklmnop::::🙂y"
    mut sep = "::"
    fields = std.text.fields(&source[1:-1], sep, 4)?
    sep = "!"
    last = fields.get(3)
    first = fields.get(0)
    print(len(fields), last, first, fields.get(1), fields.get(2).byte_len(), last)?
    source = "new"
    print(source, sep, std.text.fields(source, ",")?.get(0).byte_len())?
    match std.text.fields("a,b,c", ",", 2):
        case Err(error):
            print(error)?
        case Ok(_):
            print("too many fields")?
    Ok(())
"#;
    assert_eq!(
        support::run_file_stdout(source),
        "4 🙂 é abcdefghijklmnop 0 🙂\nnew ! 3\nstd.text.TextError.LimitExceeded"
    );
}

#[test]
fn invalid_index_and_empty_separator_trap_at_the_call() {
    for (separator, index, message) in [
        (",", "-1", "Fields.get: index is outside 0..len()"),
        (",", "2", "Fields.get: index is outside 0..len()"),
        ("", "0", "fields: separator must not be empty"),
    ] {
        let source = format!(
            "import std.text\ndef main() -> Result[(), IoError | std.text.TextError]:\n    parts = std.text.fields(\"a,b\", \"{separator}\")?\n    print(parts.get({index}))?\n    Ok(())\n"
        );
        support::assert_file_traps(&source, message);
    }
}

#[test]
fn both_collection_and_derived_field_keep_the_source_borrowed() {
    for body in [
        "source = \"other\"\n    print(len(parts))?",
        "field = parts.get(0)\n    source = \"other\"\n    print(field)?",
        "field = parts.get(0)\n    drop(parts)\n    print(field)?",
        "data = parts.get(0).as_bytes()\n    source = \"other\"\n    print(len(data))?",
    ] {
        let source = format!(
            "import std.text\ndef main() -> Result[(), IoError | std.text.TextError]:\n    mut source = \"a,b\"\n    parts = std.text.fields(source, \",\")?\n    {body}\n    Ok(())\n"
        );
        let error = support::check_file_error(&source);
        assert!(error.contains("borrow"), "{body}: {error}");
    }
}

#[test]
fn a_field_of_a_temporary_index_cannot_escape_the_expression() {
    let source = r#"import std.text

def main() -> Result[(), IoError | std.text.TextError]:
    source = "a,b"
    field = std.text.fields(source, ",")?.get(0)
    print(field)?
    Ok(())
"#;
    let error = support::check_file_error(source);
    assert!(
        error.contains("a reference to a temporary cannot be stored"),
        "{error}"
    );
}

#[test]
fn index_budget_is_independent_of_field_count_and_length() {
    let source = r#"import std.test
import std.text

def main() -> Result[(), AllocError | IoError | std.test.TestError | std.text.TextError]:
    source = "a field longer than seven bytes,".repeat(128)?
    for budget in [0u32, 1u32]?:
        std.test.fail_allocations_after(budget)?
        refused = std.text.fields(source, ",")
        std.test.restore_allocations()?
        match refused:
            case Err(error):
                print(error)?
            case Ok(_):
                print("unexpected success")?
    std.test.fail_allocations_after(2u32)?
    parts = std.text.fields(source, ",")?
    std.test.fail_allocations_after(0u32)?
    for _ in range(3):
        for index in range(128):
            std.test.check(parts.get(index) == "a field longer than seven bytes", "field")?
    std.test.restore_allocations()?
    empty = parts.get(128)
    print(len(parts), empty.byte_len())?
    Ok(())
"#;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.plenty");
    std::fs::write(&path, source).unwrap();
    let executable = dir.path().join("program");
    let options = plenty::CompileOptions {
        test_hooks: true,
        ..Default::default()
    };
    plenty::compile_file_to_executable_with_options(&path, &executable, None, &options).unwrap();
    let output = std::process::Command::new(executable).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let out = String::from_utf8(output.stdout).unwrap();
    assert!(
        out.matches("TextError.Allocation").count() == 2 && out.ends_with("129 0\n"),
        "{out}"
    );
}
