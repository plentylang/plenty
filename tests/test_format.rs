use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn fmt(path: &Path, args: &[&str], input: &[u8], status: i32) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_plenty"))
        .current_dir(path)
        .arg("fmt")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(status), "{output:?}");
    output
}

fn snapshot(input: &str, want: &str) {
    let path = Path::new("source.p");
    let result = plenty::format_source(path, input).unwrap();
    assert_eq!(result, want);
    assert_eq!(plenty::format_source(path, &result).unwrap(), result);
}

#[test]
fn syntax_and_opaque_tokens() {
    snapshot("", "");
    snapshot("  \r\n", "");
    snapshot("# café  \r\n\n# 😀", "# café\n\n# 😀\n");
    snapshot(
        "def f[T](x:&mut [T],i:i64)->():\n  # attached\n  y=x[ i : -1 : 2 ]\n  a= - i * *p & 0xF_F\n  call( &mut x, & y,def(n:i64)->i64:-n ) ?\n",
        "def f[T](x: &mut [T], i: i64) -> ():\n    # attached\n    y = x[i:-1:2]\n    a = -i * *p & 0xF_F\n    call(&mut x, &y, def(n: i64) -> i64: -n)?\n",
    );
    let header = "#!/usr/bin/env plenty script\r\n---plenty\r\nname = 'demo'  \r\n---\r\n";
    let literal = "\"\"\"  café  \r\n x # y\r\n\"\"\"";
    snapshot(
        &format!("{header}def f()->():\r\n  {literal}\r\n  a=b'''a  \r\nb'''\n  x=f'{{  a = }}'\n"),
        &format!(
            "{header}def f() -> ():\n    {literal}\n    a = b'''a  \r\nb'''\n    x = f'{{  a = }}'\n"
        ),
    );
}

#[test]
fn breaks_and_comment_anchors() {
    snapshot(
        "def f()->():\n  g( # start\n  a+ # plus\n  b, # b\n  # before\n  c,)\n# class\n@copy\nclass C:\n  x:i64",
        "def f() -> ():\n    g(  # start\n        a +  # plus\n        b,  # b\n        # before\n        c,\n    )\n\n# class\n@copy\nclass C:\n    x: i64\n",
    );
    for n in 72..90 {
        let s = "é".repeat(n);
        let flat = format!("    g('{s}', 2,)");
        let want = if flat.chars().count() > 88 {
            format!("    g(\n        '{s}',\n        2,\n    )")
        } else {
            flat
        };
        snapshot(
            &format!("def f()->():\n  g(\n'{s}',2,\n)"),
            &format!("def f() -> ():\n{want}\n"),
        );
    }
}

#[test]
fn traversal_modes_and_failures() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for d in [".git", ".hidden", "target", "src"] {
        fs::create_dir(root.join(d)).unwrap();
        fs::write(root.join(d).join("a.p"), "# x  ").unwrap();
    }
    fs::write(root.join("b.pi"), "opaque   T").unwrap();
    fs::write(root.join("ok.plentyi"), "# ok\n").unwrap();
    let before = fs::metadata(root.join("ok.plentyi"))
        .unwrap()
        .modified()
        .unwrap();
    let out = fmt(root, &["--check", "src", ".", "b.pi"], b"", 1);
    let list = String::from_utf8(out.stdout)
        .unwrap()
        .replace('\\', "/")
        .replace("./", "");
    assert_eq!(list, "b.pi\nsrc/a.p\n");
    let diff = fmt(root, &["--diff"], b"", 1);
    assert!(
        String::from_utf8(diff.stdout)
            .unwrap()
            .contains("+opaque T\n")
    );
    assert_eq!(fs::read_to_string(root.join("b.pi")).unwrap(), "opaque   T");
    fs::write(root.join("bad.plenty"), "def (").unwrap();
    fs::write(root.join("bad.p"), [255]).unwrap();
    let out = fmt(root, &[], b"", 2);
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.contains("bad.plenty") && err.contains("bad.p:"),
        "{err}"
    );
    assert_eq!(
        fs::read_to_string(root.join("bad.plenty")).unwrap(),
        "def ("
    );
    assert_eq!(fs::read_to_string(root.join("b.pi")).unwrap(), "opaque T\n");
    assert_eq!(
        fs::read_to_string(root.join(".hidden/a.p")).unwrap(),
        "# x  "
    );
    assert_eq!(
        fs::metadata(root.join("ok.plentyi"))
            .unwrap()
            .modified()
            .unwrap(),
        before
    );
    let excluded = fmt(root, &["--check", "target", ".hidden", ".git"], b"", 0);
    assert!(excluded.stdout.is_empty());
    fmt(root, &[".hidden/a.p"], b"", 0);
    fmt(root, &["--check", ".hidden/a.p", "src"], b"", 0);
}

#[test]
fn stdin_is_pure_and_rejects_invalid_combinations() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str], input: &[u8], code| fmt(dir.path(), args, input, code);
    let output = run(&["--stdin-filename", "missing.pi", "-"], b"opaque   T", 0);
    assert_eq!(output.stdout, b"opaque T\n");
    assert!(output.stderr.is_empty());
    assert!(run(&["-"], b"opaque T", 2).stdout.is_empty());
    assert!(run(&["-"], &[255], 2).stdout.is_empty());
    for args in [
        &["--diff", "--check"][..],
        &["--check", "-"],
        &["-", "."],
        &["--stdin-filename", "x.p"],
        &["--bogus"],
    ] {
        run(args, b"", 2);
    }
    let deep = format!(
        "def f()->():\n    {}1{}",
        "(".repeat(2000),
        ")".repeat(2000)
    );
    assert!(run(&["-"], deep.as_bytes(), 2).stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn executable_and_symlinks() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("script.p");
    fs::write(&file, "#!/bin/plenty\r\n# hi ").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o751)).unwrap();
    symlink(&file, root.join("link.p")).unwrap();
    symlink(root, root.join("loop")).unwrap();
    fmt(root, &["link.p"], b"", 2);
    fmt(root, &["loop/"], b"", 2);
    fmt(root, &["loop/script.p"], b"", 2);
    fmt(root, &[], b"", 0);
    assert!(root.join("link.p").is_symlink());
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o751
    );
    assert_eq!(fs::read_to_string(file).unwrap(), "#!/bin/plenty\r\n# hi\n");
}

#[test]
fn declarations_patterns_and_numeric_receivers() {
    snapshot(
        "pub protocol P[T]:\n  def get(self,x:array[i64,4])->T:\n    pass\ndef pick(x:i64)->i64:\n  match x:\n    case - 1:\n      2 .pow(3)\n    case _:\n      x",
        "pub protocol P[T]:\n    def get(self, x: array[i64, 4]) -> T:\n        pass\n\ndef pick(x: i64) -> i64:\n    match x:\n        case -1:\n            2 .pow(3)\n        case _:\n            x\n",
    );
}

#[test]
fn mutate_token_boundaries_and_require_stable_accepted_output() {
    let path = Path::new("mutated.p");
    let seed = "def f(x:&[i64])->():\n  g(x[1:-2],&x, f'{x=}', b'a')? # end\n";
    // Insert at every byte boundary of an ASCII seed, including inside
    // literals. Invalid inputs must return an error without a panic.
    let mut accepted = 0;
    for i in 0..=seed.len() {
        for insertion in [
            " ", "  ", "\n", "\r\n", "# 😀\n", "-", "&", "!", "(", "'", ".", ",", "\t", "😀",
        ] {
            let mut mutated = seed.to_string();
            mutated.insert_str(i, insertion);
            if let Ok(first) = plenty::format_source(path, &mutated) {
                accepted += 1;
                assert_eq!(
                    plenty::format_source(path, &first).unwrap(),
                    first,
                    "{mutated:?}"
                );
            }
        }
    }
    assert!(accepted > 100);
}

#[test]
fn source_tree_is_idempotent() {
    fn check(dir: &Path) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let ty = entry.file_type().unwrap();
            if ty.is_dir() {
                check(&path);
            } else if ty.is_file()
                && matches!(
                    path.extension().and_then(|e| e.to_str()),
                    Some("plenty" | "p" | "plentyi" | "pi")
                )
            {
                let source = fs::read_to_string(&path).unwrap();
                let first = plenty::format_source(&path, &source)
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                assert_eq!(
                    plenty::format_source(&path, &first).unwrap(),
                    first,
                    "{}",
                    path.display()
                );
            }
        }
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    check(&repo.join("stdlib"));
    check(&repo.join("examples"));
}

#[test]
fn syntax_sensitive_assertion_gaps_are_preserved() {
    let source = "def assert(x: bool) -> ():\n  pass\ndef main()->():\n  assert (False)\n  pass\n";
    let formatted = plenty::format_source(Path::new("assert.p"), source).unwrap();
    for program in [source, &formatted] {
        let diagnostic = plenty::check_source(program).unwrap_err().to_string();
        assert!(
            diagnostic.contains("static assertion failed"),
            "{diagnostic}"
        );
    }
    snapshot(
        "def f()->():\n  assert  (False)\n  assert(True)\n  pass\n",
        "def f() -> ():\n    assert (False)\n    assert(True)\n    pass\n",
    );
    snapshot(
        "enum E:\n  assert (T)\n  A\nenum F:\n  assert(T)\n",
        "enum E:\n    assert (T)\n    A\n\nenum F:\n    assert(T)\n",
    );
    snapshot("\r\n\r\n#! ordinary comment\r\n", "\n#! ordinary comment\n");
}

#[test]
fn std_declarations_work_from_inside_std() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("std");
    fs::create_dir(&root).unwrap();
    let text = "def f(n: Positive[i64] __max(10)) -> ():\n    pass\n";
    fs::write(root.join("a.p"), text).unwrap();
    fmt(&root, &["--check"], b"", 0);
    let result = fmt(&root, &["--stdin-filename", "a.p", "-"], text.as_bytes(), 0);
    assert_eq!(result.stdout, text.as_bytes());
}
