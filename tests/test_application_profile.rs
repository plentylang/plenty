#![cfg(target_os = "linux")]

use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn run(root: &Path, args: &[&str], code: i32) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_plenty"))
        .current_dir(root)
        .env("PLENTY_CACHE_DIR", root.join("cache"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "{args:?}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn read(root: &Path, name: &str) -> Value {
    serde_json::from_slice(&fs::read(root.join(name)).unwrap()).unwrap()
}

fn site(data: &Value, line: u32) -> &Value {
    let prefix = format!("main.plenty:{line}:");
    data["sites"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(location, _)| location.contains(&prefix))
        .unwrap_or_else(|| panic!("missing {prefix} in {data}"))
        .1
}

#[test]
fn profiles_owned_and_inline_text_at_the_helper_and_compares_successful_runs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let owned = r#"def width(source: &str) -> Result[i64, AllocError]:
    part = source[:8]?
    Ok(len(part))
def main() -> Result[(), IoError | AllocError]:
    source = "0123456789"
    short = source[:7]?
    print(len(short), width(source)?, width(source)?)?
    Ok(())
"#;
    let borrowed = owned.replace("source[:8]?", "&source[:8]");
    fs::write(root.join("main.plenty"), borrowed).unwrap();
    let args = ["profile", "main.plenty", "-o", "base.json"];
    let normal = run(root, &["main.plenty"], 0);
    assert_eq!(normal.stdout, b"7 8 8\n");
    assert_eq!(run(root, &args, 0).stdout, normal.stdout);
    let base = read(root, "base.json");
    assert_eq!(base["version"], 1);
    assert_eq!(base["target"], plenty::native_target());
    assert_eq!(base["totals"]["copied_bytes"], 7, "{base}");
    let short = site(&base, 6);
    assert_eq!(short["text_copies"], 1);
    assert_eq!(short["allocations"], 0);
    let compare = [
        "profile",
        "main.plenty",
        "-o",
        "same.json",
        "--baseline",
        "base.json",
    ];
    run(root, &compare, 0);
    assert_eq!(
        fs::read(root.join("base.json")).unwrap(),
        fs::read(root.join("same.json")).unwrap()
    );
    fs::write(root.join("main.plenty"), owned).unwrap();
    let mut compare = compare;
    compare[3] = "changed.json";
    let changed = run(root, &compare, 2);
    assert_eq!(changed.stdout, normal.stdout);
    assert!(
        String::from_utf8_lossy(&changed.stderr).contains("copied_bytes increased from 7 to 23")
    );
    let data = read(root, "changed.json");
    let row = site(&data, 2);
    assert_eq!(row["text_copies"], 2);
    assert_eq!(row["copied_bytes"], 16);
    assert_eq!(row["allocations"], 2);
    assert_eq!(row["requested_bytes"], 80);
    // Profiling neither contaminates the ordinary cache nor ships its probes.
    run(
        root,
        &["--compile", "main.plenty", "--no-strip", "-o", "plain"],
        0,
    );
    let bytes = fs::read(root.join("plain")).unwrap();
    for marker in ["plenty_profile_swap", "PLENTY_PROFILE_DATA"] {
        assert!(
            !bytes
                .windows(marker.len())
                .any(|part| part == marker.as_bytes())
        );
    }
}

#[test]
fn rejected_growth_is_a_failure_without_successful_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("main.plenty"),
        r#"import std.test
def main() -> Result[(), std.test.TestError | AllocError | IoError]:
    mut xs = [1]?
    std.test.fail_allocations_after(0u32)?
    result = xs.reserve(1024)
    std.test.restore_allocations()?
    std.test.is_err(&result)?
    print(xs)?
    Ok(())
"#,
    )
    .unwrap();
    let out = run(
        root,
        &["profile", "main.plenty", "-o", "run.json", "--test-hooks"],
        0,
    );
    assert_eq!(out.stdout, b"[1]\n");
    let data = read(root, "run.json");
    let growth = site(&data, 5);
    assert_eq!(growth["failed_allocations"], 1);
    assert_eq!(growth["allocations"], 0);
    assert_eq!(growth["requested_bytes"], 0);
}

#[test]
fn concurrent_worker_events_share_one_site() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("main.plenty"),
        r#"def worker() -> Result[(), AllocError]:
    source = "0123456789"
    for i in range(500):
        drop(source[:8]?)
    Ok(())
def main() -> Result[(), AllocError | SpawnError[()]]:
    with spawn(worker).drop_job()? as first:
        with spawn(worker).drop_job()? as second:
            second.join()?
        first.join()?
    Ok(())
"#,
    )
    .unwrap();
    run(root, &["profile", "main.plenty", "-o", "run.json"], 0);
    let data = read(root, "run.json");
    let row = site(&data, 4);
    assert_eq!(row["allocations"], 1000);
    assert_eq!(row["copied_bytes"], 8000);
}

#[test]
fn invalid_comparisons_and_child_errors_do_not_publish_profiles() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("main.plenty"), "def main() -> i32:\n    23i32\n").unwrap();
    fs::write(root.join("broken.json"), "{}").unwrap();
    run(
        root,
        &[
            "profile",
            "main.plenty",
            "-o",
            "run.json",
            "--baseline",
            "broken.json",
        ],
        1,
    );
    run(root, &["profile", "main.plenty", "-o", "broken.json"], 1);
    run(root, &["profile", "main.plenty", "-o", "run.json"], 23);
    assert!(!root.join("run.json").exists());
    assert_eq!(fs::read_to_string(root.join("broken.json")).unwrap(), "{}");
}

#[test]
fn retaining_heap_text_does_not_copy_its_payload() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("main.plenty"),
        r#"def main() -> Result[(), IoError | AllocError]:
    source = "0123456789"
    original = source[:8]?
    retained = copy(&original)?
    print(original, retained)?
    Ok(())
"#,
    )
    .unwrap();
    let out = run(root, &["profile", "main.plenty", "-o", "run.json"], 0);
    assert_eq!(out.stdout, b"01234567 01234567\n");
    let data = read(root, "run.json");
    assert_eq!(data["totals"]["text_copies"], 1);
    assert_eq!(data["totals"]["copied_bytes"], 8);
    assert_eq!(site(&data, 3)["copied_bytes"], 8);
}
