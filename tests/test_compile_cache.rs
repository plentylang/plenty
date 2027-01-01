//! The compiled-function cache (issue #144) and the program cache (issue
//! #317), through the `plenty` binary: objects built from them are identical
//! to uncached ones, concurrent compilers share a directory safely, damage
//! degrades to compiling, edits invalidate, and the controls work. Every test uses a directory of its own: nothing here depends on the
//! suite's shared cache, and nothing here changes it.
mod support;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The compiler, with the suite's own cache settings removed: each test sets
/// exactly the ones it is about.
fn plenty() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_plenty"));
    for variable in ["PLENTY_CACHE", "PLENTY_CACHE_DIR", "PLENTY_CACHE_LIMIT"] {
        command.env_remove(variable);
    }
    command
}

const PROGRAM: &str = "import std.json

def total(items: &list[i64]) -> Result[i64, OverflowError[i64]]:
    mut sum = 0
    for item in items:
        sum = sum + item
    Ok(sum)

def main() -> Result[(), AllocError | IoError | OverflowError[i64]]:
    items = [1, 2, 3]?
    print(total(&items)?)?
    table: dict[str, i64] = {}?
    print(table)?
    Ok(())
";

/// A compiler run: how the cache was configured, and what it produced.
struct Run {
    output: Output,
    object: Vec<u8>,
}

impl Run {
    fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.output.stderr).into_owned()
    }

    /// `(hits, misses)` from `--cache-stats`. Functions of one program can
    /// share a stencil, so even a cold run has hits: one worker's entry
    /// serves another's identical function. The sum is the function count.
    fn counts(&self) -> (u64, u64) {
        let stderr = self.stderr();
        let line = stderr
            .lines()
            .find(|line| line.starts_with("compile cache: "))
            .unwrap_or_else(|| panic!("no cache stats in {stderr:?}"));
        let number = |suffix: &str| -> u64 {
            line.split(", ")
                .map(|part| part.trim_start_matches("compile cache: "))
                .find_map(|part| part.strip_suffix(suffix))
                .unwrap_or_else(|| panic!("no {suffix:?} in {line:?}"))
                .parse()
                .unwrap()
        };
        (number(" hits"), number(" misses"))
    }
}

/// Emit an object for `source` with the cache in `cache` (`None`: off).
fn emit(dir: &Path, source: &str, cache: Option<&Path>, args: &[&str]) -> Run {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    // The source file's name reaches the object, so every run uses the same
    // name in a directory of its own.
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let run = dir.join(format!("run{n}"));
    std::fs::create_dir(&run).unwrap();
    let program = run.join("program.plenty");
    let object = run.join("program.o");
    std::fs::write(&program, source).unwrap();
    let mut command = plenty();
    command.args(["--cache-stats", "--emit-object"]);
    command.arg(&program).arg("-o").arg(&object).args(args);
    match cache {
        Some(cache) => command.env("PLENTY_CACHE_DIR", cache),
        None => command.env("PLENTY_CACHE", "off"),
    };
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let object = std::fs::read(&object).unwrap();
    Run { output, object }
}

fn entries(cache: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for shard in std::fs::read_dir(cache.join("fn")).unwrap().flatten() {
        for file in std::fs::read_dir(shard.path()).unwrap().flatten() {
            found.push(file.path());
        }
    }
    found.sort();
    found
}

#[test]
fn warm_cache_reproduces_the_uncached_object_without_misses() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let off = emit(dir.path(), PROGRAM, None, &[]);
    assert!(off.stderr().contains("compile cache: off"));
    // Each run has its own entry file, so no program entry serves it; a
    // program entry would be the only write.
    let only_functions = &["--no-program-cache"];
    let cold = emit(dir.path(), PROGRAM, Some(&cache), only_functions);
    let (hits, misses) = cold.counts();
    assert!(misses > hits, "{}", cold.stderr());
    assert!(entries(&cache).len() as u64 <= misses);
    let warm = emit(dir.path(), PROGRAM, Some(&cache), only_functions);
    assert_eq!(warm.counts(), (hits + misses, 0), "{}", warm.stderr());
    assert!(off.object == cold.object, "a cold cache changed the object");
    assert!(off.object == warm.object, "a warm cache changed the object");

    // Entries are read-only data: the warm run wrote nothing.
    let stderr = warm.stderr();
    assert!(stderr.contains(" 0 B written"), "{stderr}");
}

/// An edit recompiles the edited function and reuses the rest, including
/// `std`, and the edited program's object is still the uncached one.
#[test]
fn an_edit_misses_only_what_changed() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let first = emit(dir.path(), PROGRAM, Some(&cache), &[]);
    let (first_hits, first_misses) = first.counts();
    let functions = first_hits + first_misses;
    let edited = PROGRAM.replace("sum = sum + item", "sum = sum + item * 2");
    let off = emit(dir.path(), &edited, None, &[]);
    let warm = emit(dir.path(), &edited, Some(&cache), &[]);
    let (hits, misses) = warm.counts();
    assert!(off.object == warm.object);
    // Only total's body changed. Unused std.json definitions are no longer
    // emitted, so there need not be a large majority of unrelated std hits.
    assert_eq!(misses, 1, "{}", warm.stderr());
    assert_eq!(hits + misses, functions);
}

/// A read of a constant is a literal in its caller (issue #363), so changing
/// the constant misses that caller, and the object is still the uncached one.
#[test]
fn changing_a_substituted_constant_misses_its_readers() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let source = |limit: &str| {
        format!(
            "const limit: i64 = {limit}\n\ndef over(n: i64) -> bool:\n    n > limit\n\ndef main() -> Result[(), IoError]:\n    print(over(5))?\n    Ok(())\n"
        )
    };
    let first = emit(dir.path(), &source("3"), Some(&cache), &[]);
    let (hits, misses) = first.counts();
    let edited = source("7");
    let off = emit(dir.path(), &edited, None, &[]);
    let warm = emit(dir.path(), &edited, Some(&cache), &[]);
    assert!(off.object == warm.object, "a warm cache changed the object");
    assert_eq!(warm.counts().0 + warm.counts().1, hits + misses);
    assert!(warm.counts().1 >= 1, "{}", warm.stderr());
}

/// A release build of `source` in `dir` with the cache in `cache`: its stdout
/// and the cache counts.
fn run_release(dir: &Path, source: &str, cache: &Path) -> (String, (u64, u64)) {
    let program = dir.join("release.plenty");
    let executable = dir.join("release");
    std::fs::write(&program, source).unwrap();
    let output = plenty()
        .args([
            "--cache-stats",
            "--no-program-cache",
            "--release",
            "--compile",
        ])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("PLENTY_CACHE_DIR", cache)
        .output()
        .unwrap();
    assert!(output.status.success());
    let run = Run {
        output,
        object: Vec::new(),
    };
    let ran = Command::new(&executable).output().unwrap();
    (String::from_utf8(ran.stdout).unwrap(), run.counts())
}

/// A release caller runs a leaf predicate's operations itself (issue #363):
/// editing the predicate must recompile the caller, not reuse its old code.
#[test]
fn changing_a_substituted_predicate_misses_its_callers() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let source = |bound: &str| {
        format!(
            "def small(n: i64) -> bool:\n    n < {bound}\n\ndef label(n: i64) -> i64:\n    if small(n):\n        return 1\n    2\n\ndef main() -> Result[(), IoError]:\n    print(label(5))?\n    Ok(())\n"
        )
    };
    let (first, _) = run_release(dir.path(), &source("9"), &cache);
    assert_eq!(first, "1\n");
    let (edited, (_, misses)) = run_release(dir.path(), &source("3"), &cache);
    assert_eq!(edited, "2\n");
    // `small` and `label`, which runs `small`'s comparison itself, changed.
    assert!(misses >= 2, "{misses} misses");
}

/// Optimized code is keyed apart from unoptimized code.
#[test]
fn optimization_level_is_part_of_the_key() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let debug = emit(dir.path(), PROGRAM, Some(&cache), &["--fast-compile"]);
    let (debug_hits, debug_misses) = debug.counts();
    let before = entries(&cache).len() as u64;
    let source = dir.path().join("release.plenty");
    std::fs::write(&source, PROGRAM).unwrap();
    let object = dir.path().join("release.o");
    // Optimized executable emission must not reuse the fast-compile objects.
    let output = plenty()
        .args(["--cache-stats", "--release", "--compile"])
        .arg(&source)
        .arg("-o")
        .arg(&object)
        .env("PLENTY_CACHE_DIR", &cache)
        .output()
        .unwrap();
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let release = Run {
        output,
        object: Vec::new(),
    };
    let (hits, misses) = release.counts();
    // An inlined function that nothing else refers to is never compiled on
    // its own in a release build (issue #722).
    assert!(hits + misses <= debug_hits + debug_misses, "{stderr}");
    // Every optimized function missed, apart from the intra-program sharing
    // a cold run has: the unoptimized entries were never candidates, so the
    // optimized ones were all added. Workers missing the same new key at
    // once write one entry between them, so the counts vary with timing.
    // Inlining leaves fewer optimized functions than unoptimized ones, so
    // the count added is not compared with `before` (issue #770).
    assert!(misses > hits, "{stderr}");
    let added = entries(&cache).len() as u64 - before;
    assert!(added > 0 && added <= misses, "{added} added, {stderr}");
}

#[test]
fn flags_and_environment_turn_the_cache_off() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let flag = emit(dir.path(), PROGRAM, Some(&cache), &["--no-cache"]);
    assert!(flag.stderr().contains("compile cache: off"));
    assert!(!cache.exists(), "--no-cache created the cache");
    let program = dir.path().join("env.plenty");
    std::fs::write(&program, PROGRAM).unwrap();
    let output = plenty()
        .args(["--cache-stats", "--emit-object"])
        .arg(&program)
        .arg("-o")
        .arg(dir.path().join("env.o"))
        .env("PLENTY_CACHE", "off")
        .env("PLENTY_CACHE_DIR", &cache)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("compile cache: off"));
    assert!(!cache.exists());
}

/// Library builds honor the cache flags too (issue #160).
#[test]
fn library_builds_honor_cache_flags() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let source = dir.path().join("lib.plenty");
    std::fs::write(
        &source,
        "export def value() -> i32 = \"calc_value\":\n    42\n",
    )
    .unwrap();
    let build = |args: &[&str]| {
        let output = plenty()
            .arg("--static-library")
            .arg(&source)
            .args(["--library-name", "calc", "-o"])
            .arg(dir.path().join("libcalc.a"))
            .args(args)
            .env("PLENTY_CACHE_DIR", &cache)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{stderr}");
        stderr
    };
    let off = build(&["--no-cache", "--cache-stats"]);
    assert!(off.contains("compile cache: off"), "{off}");
    assert!(!cache.exists(), "--no-cache created the cache");
    let on = build(&["--cache-stats"]);
    assert!(on.contains(" misses, "), "{on}");
    assert!(cache.exists());
}

/// Many compilers writing the same entries at once, then reading them.
#[test]
fn concurrent_compilers_share_one_directory() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let reference = emit(dir.path(), PROGRAM, None, &[]);
    for round in 0..2 {
        let runs: Vec<Run> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| emit(dir.path(), PROGRAM, Some(&cache), &[])))
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for run in &runs {
            assert!(run.object == reference.object, "round {round}");
            assert!(!run.stderr().contains("warning"), "{}", run.stderr());
        }
        if round == 1 {
            for run in &runs {
                assert_eq!(run.counts().1, 0, "{}", run.stderr());
            }
        }
    }
    assert!(
        entries(&cache)
            .iter()
            .all(|path| path.extension().is_none())
    );
}

#[test]
fn damaged_entries_are_replaced_and_the_object_is_unaffected() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let reference = emit(dir.path(), PROGRAM, None, &[]);
    let cold = emit(dir.path(), PROGRAM, Some(&cache), &[]);
    let entries = entries(&cache);
    for (i, path) in entries.iter().enumerate() {
        match i % 3 {
            0 => std::fs::write(path, b"garbage").unwrap(),
            1 => {
                let bytes = std::fs::read(path).unwrap();
                std::fs::write(path, &bytes[..bytes.len() / 2]).unwrap();
            }
            _ => {
                let mut bytes = std::fs::read(path).unwrap();
                let last = bytes.len() - 1;
                bytes[last] ^= 0xff;
                std::fs::write(path, &bytes).unwrap();
            }
        }
    }
    let repaired = emit(dir.path(), PROGRAM, Some(&cache), &[]);
    assert!(repaired.object == reference.object);
    let (hits, misses) = repaired.counts();
    assert_eq!(hits + misses, cold.counts().0 + cold.counts().1);
    assert!(misses > hits, "{}", repaired.stderr());
    assert!(!repaired.stderr().contains("warning"));
    for path in &entries {
        assert_ne!(std::fs::read(path).unwrap(), b"garbage");
    }
    let warm = emit(dir.path(), PROGRAM, Some(&cache), &[]);
    assert_eq!(warm.counts().1, 0);
}

/// An unusable directory warns once and compiles without the cache.
#[test]
fn unusable_directory_warns_once() {
    let dir = tempfile::tempdir().unwrap();
    let reference = emit(dir.path(), PROGRAM, None, &[]);
    let file = dir.path().join("not-a-directory");
    std::fs::write(&file, b"").unwrap();
    let run = emit(dir.path(), PROGRAM, Some(&file), &[]);
    assert!(run.object == reference.object);
    let stderr = run.stderr();
    assert_eq!(
        stderr.matches("warning: compile cache disabled").count(),
        1,
        "{stderr}"
    );
    assert!(stderr.contains("compile cache: off"), "{stderr}");
}

#[cfg(unix)]
#[test]
fn read_only_directory_still_serves_hits() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let reference = emit(dir.path(), PROGRAM, None, &[]);
    let cold = emit(dir.path(), PROGRAM, Some(&cache), &[]);
    let read_only = std::fs::Permissions::from_mode(0o555);
    let mut locked = vec![cache.clone(), cache.join("fn")];
    locked.extend(
        entries(&cache)
            .iter()
            .map(|p| p.parent().unwrap().to_path_buf()),
    );
    locked.sort();
    locked.dedup();
    for path in &locked {
        std::fs::set_permissions(path, read_only.clone()).unwrap();
    }
    let edited = PROGRAM.replace("sum = sum + item", "sum = sum + item + 1");
    let warm = emit(dir.path(), PROGRAM, Some(&cache), &[]);
    let changed = emit(dir.path(), &edited, Some(&cache), &[]);
    let writable = std::fs::Permissions::from_mode(0o755);
    for path in &locked {
        std::fs::set_permissions(path, writable.clone()).unwrap();
    }
    assert!(warm.object == reference.object);
    let (cold_hits, cold_misses) = cold.counts();
    assert_eq!(
        warm.counts(),
        (cold_hits + cold_misses, 0),
        "{}",
        warm.stderr()
    );
    assert!(changed.object == emit(dir.path(), &edited, None, &[]).object);
    let stderr = changed.stderr();
    // Root may write anywhere; then nothing is disabled.
    if stderr.contains("warning") {
        assert_eq!(
            stderr.matches("warning: compile cache disabled").count(),
            1,
            "{stderr}"
        );
    }
}

/// Code generation never reaches an erroneous program, so the cache cannot
/// change diagnostics (issue #126); check it anyway, with and without entries.
#[test]
fn diagnostics_do_not_depend_on_the_cache() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    emit(dir.path(), PROGRAM, Some(&cache), &[]);
    let broken = PROGRAM.replace("sum = sum + item", "sum = sum + \"item\"");
    let program = dir.path().join("broken.plenty");
    std::fs::write(&program, &broken).unwrap();
    let compile = |env: (&str, &Path)| {
        plenty()
            .arg("--emit-object")
            .arg(&program)
            .arg("-o")
            .arg(dir.path().join("broken.o"))
            .env(env.0, env.1)
            .output()
            .unwrap()
    };
    let off = compile(("PLENTY_CACHE", Path::new("off")));
    let on = compile(("PLENTY_CACHE_DIR", &cache));
    assert!(!off.status.success());
    assert_eq!(off.status.code(), on.status.code());
    assert_eq!(off.stderr, on.stderr);
    assert!(String::from_utf8_lossy(&off.stderr).contains("error"));
}

#[test]
fn cache_commands_report_and_empty_the_directory() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    emit(dir.path(), PROGRAM, Some(&cache), &[]);
    // Compiled functions and the program's object.
    let functions = entries(&cache).len() + program_entries(&cache).len();
    let stats = plenty()
        .args(["cache", "stats"])
        .env("PLENTY_CACHE_DIR", &cache)
        .output()
        .unwrap();
    assert!(stats.status.success());
    let text = String::from_utf8_lossy(&stats.stdout);
    assert!(
        text.contains(&format!("directory: {}", cache.display())),
        "{text}"
    );
    assert!(text.contains(&format!("entries:   {functions}")), "{text}");
    assert!(text.contains("limit:     1.00 GiB"), "{text}");

    let clean = plenty()
        .args(["cache", "clean"])
        .env("PLENTY_CACHE_DIR", &cache)
        .output()
        .unwrap();
    assert!(clean.status.success());
    assert!(
        String::from_utf8_lossy(&clean.stderr).contains(&format!("Removed {functions} entries"))
    );
    assert!(entries(&cache).is_empty());
    assert!(program_entries(&cache).is_empty());

    let off = plenty()
        .args(["cache", "stats"])
        .env("PLENTY_CACHE", "off")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&off.stdout), "compile cache: off\n");
    let usage = plenty().args(["cache", "prune"]).output().unwrap();
    assert!(!usage.status.success());
    assert!(String::from_utf8_lossy(&usage.stderr).contains("usage: plenty cache"));
}

/// A compile that wrote entries trims the directory to `PLENTY_CACHE_LIMIT`
/// when no sweep ran recently.
#[test]
fn the_size_limit_trims_old_entries() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    emit(dir.path(), PROGRAM, Some(&cache), &[]);
    let functions = entries(&cache).len();
    let total: u64 = entries(&cache)
        .iter()
        .map(|p| std::fs::metadata(p).unwrap().len())
        .sum();
    assert!(cache.join("sweep").exists(), "the first run sweeps");

    // A second program adds entries; with the limit at the first program's
    // size, the sweep (due again once the marker is old) removes the oldest.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 60 * 60);
    std::fs::File::options()
        .write(true)
        .open(cache.join("sweep"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    let other = PROGRAM.replace("sum = sum + item", "sum = sum - item");
    let program = dir.path().join("other.plenty");
    std::fs::write(&program, &other).unwrap();
    let output = plenty()
        .args(["--cache-stats", "--emit-object"])
        .arg(&program)
        .arg("-o")
        .arg(dir.path().join("other.o"))
        .env("PLENTY_CACHE_DIR", &cache)
        .env("PLENTY_CACHE_LIMIT", total.to_string())
        .output()
        .unwrap();
    assert!(output.status.success());
    let remaining: u64 = entries(&cache)
        .iter()
        .map(|p| std::fs::metadata(p).unwrap().len())
        .sum();
    assert!(remaining <= total, "{remaining} > {total}");
    assert!(entries(&cache).len() <= functions);
    assert!(!entries(&cache).is_empty());
}

// ---- Linked executables for single-file runs ----

#[cfg(target_os = "linux")]
fn host_supports_executable_cache() -> bool {
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    let path = std::env::var_os("PATH").unwrap_or_default();
    let resolve = |name: &str| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|file| {
                file.metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
    };
    let Some(driver) = resolve("cc") else {
        return false;
    };
    let resolved = driver.canonicalize().unwrap();
    let name = resolved.file_name().unwrap().to_string_lossy();
    let mut magic = [0; 4];
    if !name.split('-').any(|part| part == "gcc")
        || std::fs::File::open(driver)
            .unwrap()
            .read_exact(&mut magic)
            .is_err()
        || magic != *b"\x7fELF"
    {
        return false;
    }
    ["ld.mold", "ld.lld", "ld"]
        .iter()
        .filter_map(|name| resolve(name))
        .any(|linker| {
            Command::new(linker)
                .arg("--help")
                .output()
                .is_ok_and(|output| {
                    output.status.success()
                        && String::from_utf8_lossy(&output.stdout).contains("--dependency-file")
                })
        })
}

#[cfg(target_os = "linux")]
fn run_script(root: &Path, cache: &Path, flags: &[&str]) -> Output {
    plenty()
        .env_remove("COMPILER_PATH") // Cargo's test-only mold override bypasses executable caching.
        .current_dir(root)
        .args(["--cache-stats", "--verbose"])
        .args(flags)
        .arg(root.join("hello.plenty"))
        .env("PLENTY_CACHE_DIR", cache)
        .output()
        .unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn single_file_runs_reuse_executables_and_invalidate_imports() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("script with spaces");
    std::fs::create_dir(&root).unwrap();
    let cache = dir.path().join("cache");
    std::fs::write(root.join("hello.plenty"), "#!/usr/bin/env plenty\nfrom helper import value\ndef main() -> Result[(), IoError]:\n    print(value())?\n    Ok(())\n").unwrap();
    let helper = root.join("helper.plenty");
    std::fs::write(&helper, "pub def value() -> i64:\n    7\n").unwrap();
    let cold = run_script(&root, &cache, &[]);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    assert_eq!(cold.stdout, b"7\n");
    if !host_supports_executable_cache() {
        eprintln!("executable reuse is not supported by this host's default toolchain");
        return;
    }
    let warm = run_script(&root, &cache, &["--timings"]);
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    let stderr = String::from_utf8_lossy(&warm.stderr);
    assert!(stderr.contains("executable cache: hit"), "{stderr}");
    assert!(
        stderr.contains("timing: linker skipped (executable cache hit)"),
        "{stderr}"
    );
    assert_eq!(
        stderr
            .lines()
            .filter(|line| line.starts_with("timing: linker "))
            .count(),
        1
    );
    assert!(!stderr.contains("link: "), "{stderr}");
    assert_eq!(warm.stdout, b"7\n");

    std::fs::write(&helper, "pub def value() -> i64:\n    9\n").unwrap();
    let edited = run_script(&root, &cache, &[]);
    assert!(edited.status.success());
    assert_eq!(edited.stdout, b"9\n");
    assert!(String::from_utf8_lossy(&edited.stderr).contains("executable cache: miss"));
    let warm = run_script(&root, &cache, &[]);
    assert!(String::from_utf8_lossy(&warm.stderr).contains("executable cache: hit"));

    for flag in [
        "--no-cache",
        "--no-program-cache",
        "--test-hooks",
        "--fast-compile",
    ] {
        let output = run_script(&root, &cache, &[flag]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"9\n");
        assert!(!String::from_utf8_lossy(&output.stderr).contains("executable cache: hit"));
        assert!(String::from_utf8_lossy(&output.stderr).contains("link: "));
    }
    let release = run_script(&root, &cache, &["--fast-compile"]);
    assert!(String::from_utf8_lossy(&release.stderr).contains("executable cache: hit"));
    let custom = run_script(&root, &cache, &["--linker", "cc"]);
    assert!(custom.status.success());
    assert!(!String::from_utf8_lossy(&custom.stderr).contains("executable cache: hit"));
    assert!(String::from_utf8_lossy(&custom.stderr).contains("link: "));
    // A cached success must not hide a later diagnostic.
    std::fs::write(&helper, "pub def value() -> i64:\n    unknown\n").unwrap();
    let error = run_script(&root, &cache, &[]);
    assert!(!error.status.success());
    assert!(error.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&error.stderr).contains("executable cache: hit"));
}

#[cfg(target_os = "linux")]
#[test]
fn executable_cache_damage_concurrency_cleanup_and_exit_status() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache = root.join("cache");
    std::fs::write(root.join("hello.plenty"), "def main() -> i32:\n    23i32\n").unwrap();
    let cold = run_script(root, &cache, &[]);
    assert_eq!(cold.status.code(), Some(23));
    if !host_supports_executable_cache() {
        eprintln!("executable reuse is not supported by this host's default toolchain");
        return;
    }
    let warm = run_script(root, &cache, &[]);
    assert_eq!(warm.status.code(), Some(23));
    assert!(String::from_utf8_lossy(&warm.stderr).contains("executable cache: hit"));
    let entries: Vec<_> = std::fs::read_dir(cache.join("executable"))
        .unwrap()
        .flatten()
        .flat_map(|dir| {
            std::fs::read_dir(dir.path())
                .unwrap()
                .flatten()
                .map(|file| file.path())
        })
        .collect();
    assert_eq!(entries.len(), 1);
    std::fs::write(&entries[0], b"damaged").unwrap();
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| run_script(root, &cache, &[])))
            .collect();
        for worker in workers {
            assert_eq!(worker.join().unwrap().status.code(), Some(23));
        }
    });
    let repaired = run_script(root, &cache, &[]);
    assert!(String::from_utf8_lossy(&repaired.stderr).contains("executable cache: hit"));
    let cleaned = plenty()
        .args(["cache", "clean"])
        .env("PLENTY_CACHE_DIR", &cache)
        .output()
        .unwrap();
    assert!(cleaned.status.success());
    assert!(entries.iter().all(|path| !path.exists()));
    let rebuilt = run_script(root, &cache, &[]);
    assert_eq!(rebuilt.status.code(), Some(23));
    assert!(String::from_utf8_lossy(&rebuilt.stderr).contains("executable cache: miss"));
}

#[cfg(target_os = "linux")]
#[test]
fn executable_shebang_uses_the_cache_and_runs_again_each_time() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache = root.join("cache");
    let script = root.join("hello.plenty");
    support::write_script(
        &script,
        "#!/usr/bin/env plenty\ndef main() -> Result[(), AllocError | IoError]:\n    print(read_text(\"state.txt\")?)?\n    Ok(())\n",
    );
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let compiler = Path::new(env!("CARGO_BIN_EXE_plenty")).parent().unwrap();
    let path = std::env::join_paths(
        std::iter::once(compiler.to_path_buf())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let run = || {
        let mut command = Command::new(&script);
        command
            .current_dir(root)
            .env("PATH", &path)
            .env_remove("PLENTY_CACHE")
            .env_remove("COMPILER_PATH")
            .env("PLENTY_CACHE_DIR", &cache)
            .env_remove("PLENTY_CACHE_LIMIT");
        command.output().unwrap()
    };
    std::fs::write(root.join("state.txt"), "first").unwrap();
    let first = run();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(first.stdout, b"first\n");
    if !host_supports_executable_cache() {
        eprintln!(
            "hashbang works; executable reuse is not supported by this host's default toolchain"
        );
        return;
    }
    let entry = std::fs::read_dir(cache.join("executable"))
        .unwrap()
        .flatten()
        .flat_map(|shard| {
            std::fs::read_dir(shard.path())
                .unwrap()
                .flatten()
                .map(|entry| entry.path())
        })
        .next()
        .unwrap();
    let modified = entry.metadata().unwrap().modified().unwrap();
    std::fs::write(root.join("state.txt"), "second").unwrap();
    let second = run();
    assert!(second.status.success());
    assert_eq!(second.stdout, b"second\n");
    assert_eq!(entry.metadata().unwrap().modified().unwrap(), modified);
    let off = plenty()
        .current_dir(root)
        .args(["--cache-stats", "--verbose"])
        .arg(&script)
        .env("PLENTY_CACHE", "off")
        .env("PLENTY_CACHE_DIR", &cache)
        .output()
        .unwrap();
    assert!(off.status.success());
    assert!(String::from_utf8_lossy(&off.stderr).contains("link: "));
    assert!(!String::from_utf8_lossy(&off.stderr).contains("executable cache: hit"));
}

// Issue #676: linker wrappers can consume inputs absent from native depfiles.
#[cfg(target_os = "linux")]
fn native_tool(name: &str) -> Option<PathBuf> {
    native_tool_in_path(name, &std::env::var_os("PATH")?)
}

#[cfg(target_os = "linux")]
fn native_tool_in_path(name: &str, paths: &std::ffi::OsStr) -> Option<PathBuf> {
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(paths)
        .map(|dir| dir.join(name))
        .find(|path| {
            // Cache masquerades are native executables too, but copying one does
            // not relocate GCC and wrapping one can recurse through PATH (#984).
            let Ok(real) = path.canonicalize() else {
                return false;
            };
            if matches!(
                real.file_name().and_then(|name| name.to_str()),
                Some("ccache" | "sccache")
            ) {
                return false;
            }
            let mut magic = [0; 4];
            path.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                && std::fs::File::open(path)
                    .and_then(|mut file| file.read_exact(&mut magic))
                    .is_ok()
                && magic == *b"\x7fELF"
        })
}

#[cfg(target_os = "linux")]
#[test]
fn native_tool_discovery_skips_cache_masquerades() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = tempfile::tempdir().unwrap();
    let mut directories = Vec::new();
    for name in ["ccache", "sccache", "gcc"] {
        let directory = root.path().join(name);
        std::fs::create_dir(&directory).unwrap();
        let executable = directory.join(name);
        // Discovery checks executable ELF identity without executing candidates.
        std::fs::write(&executable, b"\x7fELF").unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
        symlink(&executable, directory.join("cc")).unwrap();
        directories.push(directory);
    }
    let paths = std::env::join_paths(&directories[..2]).unwrap();
    assert_eq!(native_tool_in_path("cc", &paths), None);
    let paths = std::env::join_paths(&directories).unwrap();
    assert_eq!(
        native_tool_in_path("cc", &paths),
        Some(directories[2].join("cc"))
    );
}

#[cfg(target_os = "linux")]
fn linker_wrapper_changes_are_observed(root: &Path, tools: &Path, wrapper: &Path, real: &Path) {
    let state = root.join("state");
    let quote = |path: &Path| format!("'{}'", path.display().to_string().replace('\'', "'\\''"));
    std::fs::write(&state, "ok\n").unwrap();
    support::write_script(
        wrapper,
        &format!(
            r#"#!/bin/sh
case "$*" in *--help*|*--version*) exec {real} "$@" ;; esac
IFS= read -r mode < {state}
if [ "$mode" = reject ]; then
    echo intentional-link-failure >&2
    exit 1
fi
{real} "$@" || exit $?
if [ "$mode" = changed ]; then
    previous=
    out=
    for arg do
        if [ "$previous" = -o ]; then out=$arg; fi
        previous=$arg
    done
    printf '#!/bin/sh\nexit 41\n' > "$out"
fi
"#,
            real = quote(real),
            state = quote(&state)
        ),
    );
    let selected = Command::new(tools.join("cc"))
        .env("PATH", tools)
        .env_remove("COMPILER_PATH")
        .arg(format!(
            "-print-prog-name={}",
            wrapper.file_name().unwrap().to_str().unwrap()
        ))
        .output()
        .unwrap();
    assert!(selected.status.success());
    let name = String::from_utf8(selected.stdout).unwrap();
    let selected = Path::new(name.trim());
    let selected = if selected.is_absolute() {
        selected.to_path_buf()
    } else {
        tools.join(selected)
    };
    assert_eq!(
        selected.canonicalize().unwrap(),
        wrapper.canonicalize().unwrap(),
        "the fixture must select its wrapper, not a host-private linker"
    );
    let script = root.join("hello.plenty");
    std::fs::write(&script, "def main() -> i32:\n    23i32\n").unwrap();
    let cache = root.join("cache");
    let run = || {
        plenty()
            .current_dir(root)
            .env("PATH", tools)
            .env_remove("COMPILER_PATH")
            .env("PLENTY_CACHE_DIR", &cache)
            .args(["--cache-stats", "--verbose"])
            .arg(&script)
            .output()
            .unwrap()
    };
    for _ in 0..2 {
        let output = run();
        assert_eq!(
            output.status.code(),
            Some(23),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    // Overwrite an existing input: neither wrapper nor directory identity changes.
    std::fs::write(&state, "changed\n").unwrap();
    let changed = run();
    assert_eq!(
        changed.status.code(),
        Some(41),
        "{}",
        String::from_utf8_lossy(&changed.stderr)
    );
    assert!(!String::from_utf8_lossy(&changed.stderr).contains("executable cache: hit"));
    std::fs::write(&state, "reject\n").unwrap();
    let rejected = run();
    assert_eq!(rejected.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&rejected.stderr);
    assert!(stderr.contains("intentional-link-failure"), "{stderr}");
    assert!(!stderr.contains("executable cache: hit"));
    assert!(!cache.join("executable").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn selected_linker_wrappers_never_hide_configuration_changes_or_failures() {
    let Some(gcc) = native_tool("cc") else {
        return;
    };
    for name in ["ld.mold", "ld.lld", "ld"] {
        let Some(real) = native_tool(name) else {
            continue;
        };
        let dir = tempfile::tempdir().unwrap();
        let (tools, _) = isolated_gcc(dir.path(), &gcc, name);
        linker_wrapper_changes_are_observed(dir.path(), &tools, &tools.join(name), &real);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn gcc_private_linker_wrapper_overrides_a_native_path_candidate_without_reuse() {
    use std::os::unix::fs::symlink;
    if !host_supports_executable_cache() {
        return;
    }
    let gcc = native_tool("cc").unwrap();
    for name in ["ld.mold", "ld.lld", "ld"] {
        let Some(real) = native_tool(name) else {
            continue;
        };
        let dir = tempfile::tempdir().unwrap();
        let (tools, private) = isolated_gcc(dir.path(), &gcc, name);
        symlink(&real, tools.join(name)).unwrap();
        linker_wrapper_changes_are_observed(dir.path(), &tools, &private.join(name), &real);
    }
}

// A PATH override alone does not control GCC's private tool lookup (issue #679).
// Relocate the driver and support files without copying the linker under test.
#[cfg(target_os = "linux")]
fn isolated_gcc(root: &Path, gcc: &Path, linker: &str) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::symlink;
    let tools = root.join("bin");
    std::fs::create_dir(&tools).unwrap();
    let copied = tools.join("gcc");
    support::install_executable(gcc, &copied);
    symlink(&copied, tools.join("cc")).unwrap();
    let directories = |driver: &Path| {
        let output = Command::new(driver)
            .env_remove("COMPILER_PATH")
            .arg("-print-search-dirs")
            .output()
            .unwrap();
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        let install = text
            .lines()
            .find_map(|line| line.strip_prefix("install: "))
            .unwrap();
        let programs = text
            .lines()
            .find_map(|line| line.strip_prefix("programs: ="))
            .unwrap();
        (
            PathBuf::from(install),
            std::env::split_paths(programs).next().unwrap(),
        )
    };
    let original = directories(gcc);
    let relocated = directories(&copied);
    assert_ne!(
        original, relocated,
        "GCC must be relocated, not a system-directory mutation"
    );
    // Symlink individual support files so the override stays entirely task-local,
    // including on hosts where library and program directories are the same.
    for (source, destination) in [(&original.0, &relocated.0), (&original.1, &relocated.1)] {
        std::fs::create_dir_all(destination).unwrap();
        for entry in std::fs::read_dir(source).unwrap().flatten() {
            if entry.file_name() == linker {
                continue;
            }
            let target = destination.join(entry.file_name());
            if target.symlink_metadata().is_err() {
                symlink(entry.path(), target).unwrap();
            }
        }
    }
    (tools, relocated.1)
}

#[cfg(target_os = "linux")]
#[test]
fn native_mold_lld_and_gnu_linkers_still_reuse_executables() {
    use std::os::unix::fs::symlink;
    if !host_supports_executable_cache() {
        return;
    }
    let gcc = native_tool("cc").unwrap();
    for name in ["ld.mold", "ld.lld", "ld"] {
        let Some(real) = native_tool(name) else {
            continue;
        };
        let dir = tempfile::tempdir().unwrap();
        let tools = dir.path().join("tools");
        std::fs::create_dir(&tools).unwrap();
        symlink(&gcc, tools.join("cc")).unwrap();
        symlink(&real, tools.join(name)).unwrap();
        let script = dir.path().join("hello.plenty");
        std::fs::write(&script, "def main() -> i32:\n    23i32\n").unwrap();
        let run = || {
            plenty()
                .current_dir(dir.path())
                .env("PATH", &tools)
                .env_remove("COMPILER_PATH")
                .env("PLENTY_CACHE_DIR", dir.path().join("cache"))
                .args(["--cache-stats"])
                .arg(&script)
                .output()
                .unwrap()
        };
        assert_eq!(run().status.code(), Some(23));
        let warm = run();
        assert_eq!(warm.status.code(), Some(23));
        assert!(
            String::from_utf8_lossy(&warm.stderr).contains("executable cache: hit"),
            "{name}: {}",
            String::from_utf8_lossy(&warm.stderr)
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn compile_mode_reuses_executables_and_caches_extracted_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache = root.join("cache");
    let source = root.join("hello.plenty");
    let output = root.join("hello");
    std::fs::write(&source, "def main() -> i32:\n    19i32\n").unwrap();
    let compile = |extra: &[&str]| {
        plenty()
            .env_remove("COMPILER_PATH")
            .env("PLENTY_CACHE_DIR", &cache)
            .current_dir(root)
            .args(["--compile", "--cache-stats", "--verbose"])
            .args(extra)
            .arg(&source)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap()
    };
    let cold = compile(&[]);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    assert_eq!(Command::new(&output).status().unwrap().code(), Some(19));

    // Unbundled runtime archives live on disk in `lib/plenty/`, so linking
    // never extracts them into `CACHE_DIR/runtime/`.
    assert!(!cache.join("runtime").exists());

    if host_supports_executable_cache() {
        let cold_bytes = std::fs::read(&output).unwrap();
        let warm = compile(&["--timings"]);
        let stderr = String::from_utf8_lossy(&warm.stderr);
        assert!(warm.status.success(), "{stderr}");
        assert!(stderr.contains("executable cache: hit"), "{stderr}");
        assert!(
            stderr.contains("timing: linker skipped (executable cache hit)"),
            "{stderr}"
        );
        assert!(!stderr.contains("link: "), "{stderr}");
        assert_eq!(std::fs::read(&output).unwrap(), cold_bytes);
        assert_eq!(Command::new(&output).status().unwrap().code(), Some(19));

        // `--no-strip` uses a distinct key from the stripped build.
        let unstripped = compile(&["--no-strip"]);
        let stderr = String::from_utf8_lossy(&unstripped.stderr);
        assert!(unstripped.status.success(), "{stderr}");
        assert!(stderr.contains("executable cache: miss"), "{stderr}");
        let unstripped_warm = compile(&["--no-strip"]);
        assert!(String::from_utf8_lossy(&unstripped_warm.stderr).contains("executable cache: hit"));
    }

    // Editing the source misses the executable cache and relinks cleanly.
    std::fs::write(&source, "def main() -> i32:\n    29i32\n").unwrap();
    let edited = compile(&[]);
    assert!(
        edited.status.success(),
        "{}",
        String::from_utf8_lossy(&edited.stderr)
    );
    assert_eq!(Command::new(&output).status().unwrap().code(), Some(29));

    // `plenty cache clean` still cleans legacy extracted runtime archives and `.tmp` files.
    let legacy_dir = cache.join("runtime").join("legacy-sha");
    std::fs::create_dir_all(&legacy_dir).unwrap();
    let legacy_archive = legacy_dir.join("libplenty_runtime.a");
    let stale_tmp = legacy_dir.join(".stale.tmp");
    std::fs::write(&legacy_archive, b"legacy").unwrap();
    std::fs::write(&stale_tmp, b"partial").unwrap();
    let clean = plenty()
        .args(["cache", "clean"])
        .env("PLENTY_CACHE_DIR", &cache)
        .output()
        .unwrap();
    assert!(clean.status.success());
    assert!(!legacy_archive.exists());
    assert!(!stale_tmp.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn script_compile_reuses_executables_and_replaces_running_output() {
    use std::os::unix::fs::PermissionsExt;
    if !host_supports_executable_cache() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache = root.join("cache");
    let out_dir = root.join("out");
    std::fs::create_dir(&out_dir).unwrap();
    let script = root.join("tool.plenty");
    let output = out_dir.join("tool");
    std::fs::write(
        &script,
        "import std.time\ndef main() -> i32:\n    std.time.sleep(&std.time.milliseconds(50u32))\n    17i32\n",
    )
    .unwrap();
    let build = |extra: &[&str]| {
        plenty()
            .env_remove("COMPILER_PATH")
            .env("PLENTY_CACHE_DIR", &cache)
            .current_dir(root)
            .args(["script", "--compile", "--cache-stats"])
            .args(extra)
            .arg("-o")
            .arg(&output)
            .arg(&script)
            .output()
            .unwrap()
    };
    let cold = build(&[]);
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let cold_mode = output.metadata().unwrap().permissions().mode() & 0o777;
    // Start the compiled binary so its inode is actively executing (`ETXTBSY`
    // would fail an in-place overwrite), then rebuild via an executable cache hit.
    let mut running = Command::new(&output).spawn().unwrap();
    let warm = build(&[]);
    let stderr = String::from_utf8_lossy(&warm.stderr);
    assert!(warm.status.success(), "{stderr}");
    assert!(stderr.contains("executable cache: hit"), "{stderr}");
    assert_eq!(
        output.metadata().unwrap().permissions().mode() & 0o777,
        cold_mode,
        "cached --compile output should match normal umask-masked executable permissions"
    );
    assert_eq!(running.wait().unwrap().code(), Some(17));
}

#[cfg(target_os = "linux")]
#[test]
fn redirected_toolchain_env_never_poisons_linker_probe_cache() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache = root.join("cache");
    let fake_lib = root.join("tainted-lib");
    std::fs::create_dir(&fake_lib).unwrap();
    let source = root.join("hello.plenty");
    let output = root.join("hello");
    std::fs::write(&source, "def main() -> i32:\n    5i32\n").unwrap();

    // Cold build with LIBRARY_PATH must not write tainted search paths into linker-probe/.
    let tainted = plenty()
        .env_remove("COMPILER_PATH")
        .env("LIBRARY_PATH", &fake_lib)
        .env("PLENTY_CACHE_DIR", &cache)
        .args(["--compile"])
        .arg(&source)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        tainted.status.success(),
        "{}",
        String::from_utf8_lossy(&tainted.stderr)
    );
    assert!(
        !cache.join("linker-probe").exists(),
        "LIBRARY_PATH must not populate shared linker-probe cache"
    );

    // A subsequent clean build probes cleanly and never references fake_lib.
    let clean = plenty()
        .env_remove("COMPILER_PATH")
        .env_remove("LIBRARY_PATH")
        .env_remove("GCC_EXEC_PREFIX")
        .env("PLENTY_CACHE_DIR", &cache)
        .args(["--compile", "--verbose", "--no-program-cache"])
        .arg(&source)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&clean.stderr);
    assert!(clean.status.success(), "{stderr}");
    assert!(
        !stderr.contains(&fake_lib.display().to_string()),
        "clean build used tainted LIBRARY_PATH: {stderr}"
    );
    assert_eq!(Command::new(&output).status().unwrap().code(), Some(5));
}

// ---- The program cache (issue #317) ----

const MAIN: &str = "import util
import std.json

def main() -> Result[(), IoError | OverflowError[i64]]:
    print(util.double(21)?)?
    Ok(())
";

const UTIL: &str = "import helpers

pub def double(n: i64) -> Result[i64, OverflowError[i64]]:
    helpers.twice(n)
";

const HELPERS: &str = "pub def twice(n: i64) -> Result[i64, OverflowError[i64]]:
    Ok(n + n)
";

/// A three-module program in a directory of its own.
fn project(dir: &Path) -> PathBuf {
    let root = dir.join("project");
    std::fs::create_dir(&root).unwrap();
    for (name, text) in [
        ("main.plenty", MAIN),
        ("util.plenty", UTIL),
        ("helpers.plenty", HELPERS),
    ] {
        std::fs::write(root.join(name), text).unwrap();
    }
    root
}

/// Emit `root/main.plenty`'s object, always at the same paths: the program
/// cache names a build by its entry file.
fn emit_project(root: &Path, cache: Option<&Path>, args: &[&str]) -> Run {
    let object = root.join("main.o");
    let mut command = plenty();
    command
        .args(["--cache-stats", "--emit-object"])
        .arg(root.join("main.plenty"))
        .arg("-o")
        .arg(&object)
        .args(args);
    match cache {
        Some(cache) => command.env("PLENTY_CACHE_DIR", cache),
        None => command.env("PLENTY_CACHE", "off"),
    };
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let object = std::fs::read(&object).unwrap();
    Run { output, object }
}

/// `Some(true)` for a program hit, `Some(false)` for a miss.
fn program(run: &Run) -> Option<bool> {
    let stderr = run.stderr();
    if stderr.contains("compile cache: program hit, ") {
        Some(true)
    } else if stderr.contains("compile cache: program miss, ") {
        Some(false)
    } else {
        None
    }
}

fn program_entries(cache: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(shards) = std::fs::read_dir(cache.join("program")) else {
        return found;
    };
    for shard in shards.flatten() {
        for file in std::fs::read_dir(shard.path()).unwrap().flatten() {
            found.push(file.path());
        }
    }
    found.sort();
    found
}

#[test]
fn an_unchanged_program_reuses_its_object() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let root = project(dir.path());
    let reference = emit_project(&root, None, &[]);
    assert_eq!(program(&reference), None);
    let cold = emit_project(&root, Some(&cache), &[]);
    assert_eq!(program(&cold), Some(false), "{}", cold.stderr());
    assert_eq!(program_entries(&cache).len(), 1);
    // The first build stores only a marker; the second stores its object.
    let [marker] = program_entries(&cache).try_into().unwrap();
    assert!(std::fs::metadata(&marker).unwrap().len() < 100);
    let second = emit_project(&root, Some(&cache), &[]);
    assert_eq!(program(&second), Some(false), "{}", second.stderr());
    assert!(std::fs::metadata(&marker).unwrap().len() as usize > reference.object.len());
    let warm = emit_project(&root, Some(&cache), &[]);
    assert_eq!(program(&warm), Some(true), "{}", warm.stderr());
    // No function was compiled or looked up, and nothing was written.
    assert_eq!(warm.counts(), (0, 0), "{}", warm.stderr());
    assert!(warm.stderr().contains(" 0 B written"), "{}", warm.stderr());
    assert!(
        cold.object == reference.object,
        "a cold build changed the object"
    );
    assert!(
        warm.object == reference.object,
        "a program hit changed the object"
    );

    // An inspectable object cannot satisfy an executable build: only the
    // latter prunes unused factories before native stack budgeting.
    let executable = root.join("main");
    for status in ["program miss", "program miss", "program hit"] {
        let output = plenty()
            .args(["--cache-stats", "--compile"])
            .arg(root.join("main.plenty"))
            .arg("-o")
            .arg(&executable)
            .env("PLENTY_CACHE_DIR", &cache)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && stderr.contains(status),
            "{stderr}"
        );
    }
    let run = Command::new(&executable).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "42\n");
}

/// Every edit to any module the program reads, to its body or its interface,
/// misses, and the rebuilt object is the uncached one. Each rebuild replaces
/// the program's single entry.
#[test]
fn editing_any_module_rebuilds_the_program() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let root = project(dir.path());
    emit_project(&root, Some(&cache), &[]);
    let edits: [(&str, &str, &str); 4] = [
        // A body edit two imports away.
        ("helpers.plenty", "n + n", "n * 2"),
        // An interface edit, with the caller changed to match.
        (
            "util.plenty",
            "pub def double(n: i64) -> Result[i64, OverflowError[i64]]:\n    helpers.twice(n)",
            "pub def double(n: i64, m: i64) -> Result[i64, OverflowError[i64]]:\n    Ok(helpers.twice(n)? + m)",
        ),
        ("main.plenty", "util.double(21)", "util.double(21, 0)"),
        // An edit to the entry that adds an import.
        (
            "main.plenty",
            "import std.json\n",
            "import std.json\nimport std.math\n",
        ),
    ];
    for (file, from, to) in edits {
        let path = root.join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{file}: {from:?}");
        std::fs::write(&path, text.replace(from, to)).unwrap();
        if file == "util.plenty" {
            // The interface edit alone does not compile; finish it first.
            continue;
        }
        let reference = emit_project(&root, None, &[]);
        let rebuilt = emit_project(&root, Some(&cache), &[]);
        assert_eq!(
            program(&rebuilt),
            Some(false),
            "{file}: {}",
            rebuilt.stderr()
        );
        assert!(rebuilt.object == reference.object, "{file}");
        let warm = emit_project(&root, Some(&cache), &[]);
        assert_eq!(program(&warm), Some(true), "{file}: {}", warm.stderr());
        assert!(warm.object == reference.object, "{file}");
        assert_eq!(program_entries(&cache).len(), 1);
    }
}

/// A file a constant includes is a program input: editing it rebuilds the
/// program, and the rebuilt executable has the new contents.
#[test]
fn editing_an_included_file_rebuilds_the_program() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let root = dir.path().join("project");
    std::fs::create_dir_all(root.join("data")).unwrap();
    std::fs::write(root.join("data/message.txt"), "first").unwrap();
    std::fs::write(root.join("data/raw.bin"), [0u8, 1]).unwrap();
    std::fs::write(
        root.join("main.plenty"),
        "const MESSAGE: str = include_str(\"data/message.txt\")\nconst RAW: bytes = include_bytes(\"data/raw.bin\")\n\ndef main() -> Result[(), IoError]:\n    print(MESSAGE)?\n    print(RAW)?\n    Ok(())\n",
    )
    .unwrap();
    let run = |expected: &str| {
        let executable = root.join("main");
        let output = plenty()
            .args(["--compile"])
            .arg(root.join("main.plenty"))
            .arg("-o")
            .arg(&executable)
            .env("PLENTY_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = Command::new(&executable).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
    };
    emit_project(&root, Some(&cache), &[]);
    emit_project(&root, Some(&cache), &[]);
    let warm = emit_project(&root, Some(&cache), &[]);
    assert_eq!(program(&warm), Some(true), "{}", warm.stderr());
    run("first\nb\"\\x00\\x01\"\n");
    for (file, contents) in [
        ("data/message.txt", &b"second"[..]),
        ("data/raw.bin", &[2u8][..]),
    ] {
        std::fs::write(root.join(file), contents).unwrap();
        let reference = emit_project(&root, None, &[]);
        let rebuilt = emit_project(&root, Some(&cache), &[]);
        assert_eq!(
            program(&rebuilt),
            Some(false),
            "{file}: {}",
            rebuilt.stderr()
        );
        assert!(rebuilt.object == reference.object, "{file}");
    }
    run("second\nb\"\\x02\"\n");
}

/// A new file that changes how an import resolves is noticed, though the
/// program never read it: here it makes the import ambiguous.
#[test]
fn a_new_file_that_changes_resolution_is_noticed() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let root = project(dir.path());
    emit_project(&root, Some(&cache), &[]);
    emit_project(&root, Some(&cache), &[]);
    for extension in ["plentyi", "p", "pi"] {
        std::fs::write(root.join(format!("helpers.{extension}")), HELPERS).unwrap();
        let output = plenty()
            .args(["--emit-object"])
            .arg(root.join("main.plenty"))
            .arg("-o")
            .arg(root.join("main.o"))
            .env("PLENTY_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("ambiguous module `helpers`"), "{stderr}");

        // Removing it again restores the stored program.
        std::fs::remove_file(root.join(format!("helpers.{extension}"))).unwrap();
        let warm = emit_project(&root, Some(&cache), &[]);
        assert_eq!(program(&warm), Some(true), "{}", warm.stderr());
    }

    // A directory without Plenty files is not a namespace and changes
    // nothing; its first module makes the import ambiguous.
    std::fs::create_dir(root.join("helpers")).unwrap();
    std::fs::write(root.join("helpers/mod.rs"), "").unwrap();
    let warm = emit_project(&root, Some(&cache), &[]);
    assert_eq!(program(&warm), Some(true), "{}", warm.stderr());
    for extension in ["plenty", "p", "plentyi", "pi"] {
        std::fs::write(root.join(format!("helpers/extra.{extension}")), "").unwrap();
        let output = plenty()
            .args(["--emit-object"])
            .arg(root.join("main.plenty"))
            .arg("-o")
            .arg(root.join("main.o"))
            .env("PLENTY_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("ambiguous module `helpers`"), "{stderr}");
        std::fs::remove_file(root.join(format!("helpers/extra.{extension}"))).unwrap();
        let warm = emit_project(&root, Some(&cache), &[]);
        assert_eq!(program(&warm), Some(true), "{}", warm.stderr());
    }
}

/// Another compiler, or the same one rebuilt, never reuses a program.
#[test]
fn a_different_compiler_rebuilds_the_program() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let root = project(dir.path());
    let reference = emit_project(&root, Some(&cache), &[]);
    let copy = support::install_toolchain(
        Path::new(env!("CARGO_BIN_EXE_plenty")),
        &dir.path().join("copied-toolchain"),
    );
    let emit_with = |compiler: &Path| {
        // A child forked by a concurrent test can briefly inherit the copy's
        // write descriptor, and Linux refuses to execute a file open for
        // writing (ETXTBSY), so retry until that child has exec'd.
        let mut attempts = 0;
        let output = loop {
            match Command::new(compiler)
                .args(["--cache-stats", "--emit-object"])
                .arg(root.join("main.plenty"))
                .arg("-o")
                .arg(root.join("main.o"))
                .env_remove("PLENTY_CACHE")
                .env("PLENTY_CACHE_DIR", &cache)
                .output()
            {
                Err(error)
                    if error.kind() == std::io::ErrorKind::ExecutableFileBusy && attempts < 100 =>
                {
                    attempts += 1;
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                output => break output.unwrap(),
            }
        };
        assert!(output.status.success());
        Run {
            output,
            object: std::fs::read(root.join("main.o")).unwrap(),
        }
    };
    let first = emit_with(&copy);
    assert_eq!(program(&first), Some(false), "{}", first.stderr());
    assert_eq!(program(&emit_with(&copy)), Some(false));
    assert_eq!(program(&emit_with(&copy)), Some(true));
    // A rebuilt compiler has a new modification time.
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    // Read-only, so this opens no second write descriptor to the executable.
    std::fs::File::open(&copy)
        .unwrap()
        .set_modified(later)
        .unwrap();
    let rebuilt = emit_with(&copy);
    assert_eq!(program(&rebuilt), Some(false), "{}", rebuilt.stderr());
    assert!(rebuilt.object == reference.object);
}

/// Code generation settings name programs apart, and a build can opt out.
#[test]
fn settings_and_the_opt_out_are_respected() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let root = project(dir.path());
    emit_project(&root, Some(&cache), &[]);
    let fast = plenty()
        .args(["--cache-stats", "--fast-compile", "--compile"])
        .arg(root.join("main.plenty"))
        .arg("-o")
        .arg(root.join("main"))
        .env("PLENTY_CACHE_DIR", &cache)
        .output()
        .unwrap();
    assert!(fast.status.success());
    let stderr = String::from_utf8_lossy(&fast.stderr);
    assert!(stderr.contains("program miss"), "{stderr}");
    assert_eq!(program_entries(&cache).len(), 2);

    let opted_out = emit_project(&root, Some(&cache), &["--no-program-cache"]);
    assert_eq!(program(&opted_out), None, "{}", opted_out.stderr());
    let (hits, misses) = opted_out.counts();
    assert!(hits > 0 && misses == 0, "{}", opted_out.stderr());
    assert_eq!(program_entries(&cache).len(), 2);
}

#[test]
fn a_damaged_program_entry_is_rebuilt() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let root = project(dir.path());
    let reference = emit_project(&root, None, &[]);
    emit_project(&root, Some(&cache), &[]);
    emit_project(&root, Some(&cache), &[]);
    let [entry] = program_entries(&cache).try_into().unwrap();
    let mut bytes = std::fs::read(&entry).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(&entry, &bytes).unwrap();
    let repaired = emit_project(&root, Some(&cache), &[]);
    assert_eq!(program(&repaired), Some(false), "{}", repaired.stderr());
    assert!(repaired.object == reference.object);
    let warm = emit_project(&root, Some(&cache), &[]);
    assert_eq!(program(&warm), Some(true), "{}", warm.stderr());
    assert!(warm.object == reference.object);
}

#[test]
fn check_all_methods_neither_reads_nor_writes_the_caches() {
    // `--check-all-methods` is a check mode (issue #517): it is refused for
    // modes that compile, so a cached object can never stand in for its
    // extra checks, and checking writes no cache entry.
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let source = "class Cell[T]:
    value: T
    def get(self) -> T:
        self.value

def main() -> Result[(), AllocError]:
    a = Cell([1, 2]?)
    Ok(())
";
    let cold = emit(dir.path(), source, Some(&cache), &[]);
    let snapshot = |cache: &Path| {
        let mut files: Vec<_> = walk(cache);
        files.sort();
        files
    };
    let before = snapshot(&cache);
    assert!(!before.is_empty(), "{}", cold.stderr());
    let program = dir.path().join("cell.plenty");
    std::fs::write(&program, source).unwrap();
    let check = plenty()
        .env("PLENTY_CACHE_DIR", &cache)
        .args(["--check", "--check-all-methods"])
        .arg(&program)
        .output()
        .unwrap();
    assert!(!check.status.success());
    assert!(
        String::from_utf8_lossy(&check.stderr)
            .contains("`Cell[list[i64]].get` is checked because of --check-all-methods"),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    assert_eq!(snapshot(&cache), before);
    // The default build still reuses the entries the first build wrote.
    let warm = emit(dir.path(), source, Some(&cache), &[]);
    assert_eq!(warm.object, cold.object);
    for mode in [&["--compile"][..], &["--emit-object"], &[]] {
        let mut command = plenty();
        command.env("PLENTY_CACHE_DIR", &cache).args(mode);
        command.arg("--check-all-methods").arg(&program);
        if !mode.is_empty() {
            command.args(["-o", "unused"]);
        }
        let output = command.output().unwrap();
        assert!(!output.status.success(), "{mode:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("--check-all-methods requires --check or --check-module"),
            "{mode:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn editing_an_unbundled_stdlib_file_invalidates_the_program_cache() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let toolchain = dir.path().join("toolchain");
    let compiler = support::install_toolchain(Path::new(env!("CARGO_BIN_EXE_plenty")), &toolchain);
    let source = dir.path().join("main.plenty");
    std::fs::write(
        &source,
        "from std.math import gcd\ndef main() -> Result[(), IoError]:\n    print(gcd(12u64, 18u64))?\n    Ok(())\n",
    )
    .unwrap();
    let output = dir.path().join("app");
    let compile = || {
        Command::new(&compiler)
            .args(["--compile", "--cache-stats"])
            .arg(&source)
            .arg("-o")
            .arg(&output)
            .env_remove("PLENTY_CACHE")
            .env("PLENTY_CACHE_DIR", &cache)
            .output()
            .unwrap()
    };
    for _ in 0..2 {
        let out = compile();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let warm = compile();
    let warm_err = String::from_utf8_lossy(&warm.stderr);
    assert!(warm.status.success(), "{warm_err}");
    assert!(
        warm_err.contains("compile cache: program hit, "),
        "{warm_err}"
    );

    // Passing `PLENTY_STDLIB` as a relative path from another working directory
    // still canonicalizes to the same stdlib root and hits the program cache.
    let subdir = dir.path().join("subdir");
    std::fs::create_dir_all(&subdir).unwrap();
    let rel_warm = Command::new(&compiler)
        .current_dir(&subdir)
        .args(["--compile", "--cache-stats"])
        .arg(&source)
        .arg("-o")
        .arg(&output)
        .env_remove("PLENTY_CACHE")
        .env("PLENTY_CACHE_DIR", &cache)
        .env("PLENTY_STDLIB", "../toolchain/stdlib")
        .output()
        .unwrap();
    let rel_err = String::from_utf8_lossy(&rel_warm.stderr);
    assert!(rel_warm.status.success(), "{rel_err}");
    assert!(
        rel_err.contains("compile cache: program hit, "),
        "{rel_err}"
    );

    let math = toolchain.join("stdlib/std/math.plenty");
    let original = std::fs::read_to_string(&math).unwrap();
    let edited = original.replace(
        "pub def gcd(a: u64, b: u64) -> u64:",
        "pub def gcd(a: u64, b: u64) -> u64:\n    # edited stdlib",
    );
    assert_ne!(original, edited);
    std::fs::write(&math, edited).unwrap();

    let after = compile();
    let after_err = String::from_utf8_lossy(&after.stderr);
    assert!(after.status.success(), "{after_err}");
    assert!(
        after_err.contains("compile cache: program miss, "),
        "{after_err}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn retargeting_runtime_dir_symlink_invalidates_executable_cache() {
    use std::os::unix::fs::symlink;

    if !host_supports_executable_cache() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let toolchain = dir.path().join("toolchain");
    let compiler = support::install_toolchain(Path::new(env!("CARGO_BIN_EXE_plenty")), &toolchain);

    // Two staged runtime directories: `rt_good` intact, `rt_bad` with a
    // corrupted application archive. `PLENTY_RUNTIME_DIR` stays fixed on the
    // symlink `rt_link`.
    let rt_good = dir.path().join("rt_good");
    let rt_bad = dir.path().join("rt_bad");
    for dst in [&rt_good, &rt_bad] {
        let status = Command::new(&compiler)
            .args(["--stage-runtime"])
            .arg(dst)
            .status()
            .unwrap();
        assert!(status.success());
    }
    std::fs::write(rt_bad.join("libplenty_runtime.a"), b"corrupt").unwrap();

    let rt_link = dir.path().join("rt_link");
    symlink(&rt_good, &rt_link).unwrap();

    let source = dir.path().join("main.plenty");
    std::fs::write(&source, "def main() -> i32:\n    7i32\n").unwrap();
    let output = dir.path().join("app");
    let compile = || {
        Command::new(&compiler)
            .args(["--compile", "--cache-stats"])
            .arg(&source)
            .arg("-o")
            .arg(&output)
            .env_remove("COMPILER_PATH")
            .env_remove("PLENTY_CACHE")
            .env("PLENTY_CACHE_DIR", &cache)
            .env("PLENTY_RUNTIME_DIR", &rt_link)
            .output()
            .unwrap()
    };

    let cold = compile();
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let warm = compile();
    let warm_err = String::from_utf8_lossy(&warm.stderr);
    assert!(warm.status.success(), "{warm_err}");
    assert!(warm_err.contains("executable cache: hit"), "{warm_err}");

    // Retarget `rt_link` to `rt_bad` while leaving `rt_good` and the env var
    // string unchanged: lookup must miss and fail SHA-256 verification.
    std::fs::remove_file(&rt_link).unwrap();
    symlink(&rt_bad, &rt_link).unwrap();
    let swapped = compile();
    assert!(!swapped.status.success());
    let swapped_err = String::from_utf8_lossy(&swapped.stderr);
    assert!(
        swapped_err.contains("does not match this compiler build"),
        "{swapped_err}"
    );

    // Retargeting back to `rt_good` hits the executable cache again.
    std::fs::remove_file(&rt_link).unwrap();
    symlink(&rt_good, &rt_link).unwrap();
    let restored = compile();
    let restored_err = String::from_utf8_lossy(&restored.stderr);
    assert!(restored.status.success(), "{restored_err}");
    assert!(
        restored_err.contains("executable cache: hit"),
        "{restored_err}"
    );
}

#[test]
fn in_memory_source_with_standard_import_hits_program_cache_and_invalidates_on_edit() {
    const CHILD_ENV: &str = "PLENTY_TEST_IN_MEMORY_STDLIB_CACHE_CHILD";
    if std::env::var_os(CHILD_ENV).is_none() {
        let dir = tempfile::tempdir().unwrap();
        let toolchain = dir.path().join("toolchain");
        support::install_toolchain(Path::new(env!("CARGO_BIN_EXE_plenty")), &toolchain);
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "test_compile_cache::in_memory_source_with_standard_import_hits_program_cache_and_invalidates_on_edit",
                "--nocapture",
            ])
            .env(CHILD_ENV, dir.path())
            .env("PLENTY_STDLIB", toolchain.join("stdlib"))
            .env("PLENTY_RUNTIME_DIR", toolchain.join("lib/plenty"))
            .env_remove("PLENTY_CACHE")
            .env_remove("PLENTY_SYSROOT")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success(),
            "child failed:\nstdout: {}\nstderr: {stderr}",
            String::from_utf8_lossy(&child.stdout)
        );
        let stats: Vec<&str> = stderr
            .lines()
            .filter(|line| line.starts_with("compile cache: program "))
            .collect();
        assert_eq!(stats.len(), 4, "{stderr}");
        assert!(
            stats[0].starts_with("compile cache: program miss"),
            "{stats:?}"
        );
        assert!(
            stats[1].starts_with("compile cache: program miss"),
            "{stats:?}"
        );
        assert!(
            stats[2].starts_with("compile cache: program hit"),
            "{stats:?}"
        );
        assert!(
            stats[3].starts_with("compile cache: program miss"),
            "{stats:?}"
        );
        return;
    }

    let root = PathBuf::from(std::env::var_os(CHILD_ENV).unwrap());
    let cache = root.join("cache");
    let output = root.join("inmem");
    let source = "from std.math import gcd\ndef main() -> Result[(), IoError]:\n    print(gcd(12u64, 18u64))?\n    Ok(())\n";
    let options = plenty::CompileOptions {
        cache: plenty::cache::CacheMode::Directory(cache),
        cache_stats: true,
        ..Default::default()
    };
    // Calls 1 & 2 populate the program cache (first-seen gate); call 3 hits.
    for _ in 0..3 {
        plenty::compile_source_to_executable_with_options(source, &output, &options).unwrap();
    }
    let out = Command::new(&output).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "6\n");

    // Editing the imported standard library file must miss and rebuild.
    let math = root.join("toolchain/stdlib/std/math.plenty");
    let original = std::fs::read_to_string(&math).unwrap();
    let edited = original.replace(
        "        y = remainder\n    x\n",
        "        y = remainder\n    drop(x)\n    42u64\n",
    );
    assert_ne!(original, edited);
    std::fs::write(&math, edited).unwrap();

    plenty::compile_source_to_executable_with_options(source, &output, &options).unwrap();
    let out_after = Command::new(&output).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out_after.stdout), "42\n");
}

#[test]
fn standard_module_cannot_import_application_modules_cached_or_uncached() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let toolchain = dir.path().join("toolchain");
    let compiler = support::install_toolchain(Path::new(env!("CARGO_BIN_EXE_plenty")), &toolchain);

    // Edit `std/math.plenty` to try importing a local application module `util`.
    let math = toolchain.join("stdlib/std/math.plenty");
    let original = std::fs::read_to_string(&math).unwrap();
    let edited = format!(
        "import util\n{}",
        original.replace(
            "        y = remainder\n    x\n",
            "        y = remainder\n    drop(x)\n    util.value()\n",
        )
    );
    assert_ne!(original, edited);
    std::fs::write(&math, edited).unwrap();

    // Place a matching local module `util.plenty` beside the application entry.
    std::fs::write(
        dir.path().join("util.plenty"),
        "pub def value() -> u64:\n    123u64\n",
    )
    .unwrap();
    let main = dir.path().join("main.plenty");
    std::fs::write(
        &main,
        "from std.math import gcd\ndef main() -> Result[(), IoError]:\n    print(gcd(12u64, 18u64))?\n    Ok(())\n",
    )
    .unwrap();
    let output = dir.path().join("app");

    for extra in [&[][..], &["--no-cache"][..]] {
        let result = Command::new(&compiler)
            .arg("--compile")
            .args(extra)
            .arg(&main)
            .arg("-o")
            .arg(&output)
            .env_remove("PLENTY_CACHE")
            .env("PLENTY_CACHE_DIR", &cache)
            .output()
            .unwrap();
        assert!(
            !result.status.success(),
            "standard module must not import application module ({extra:?})"
        );
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains("standard library modules can only import `std.*` modules"),
            "{stderr}"
        );
    }
}

fn walk(directory: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(walk(&path));
        } else {
            found.push((path.clone(), std::fs::read(&path).unwrap()));
        }
    }
    found
}
