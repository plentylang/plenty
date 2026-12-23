//! Single-file backend acceptance tests. Clang and GCC are optional.
use std::process::Command;

fn compiler() -> Command {
    Command::new(env!("CARGO_BIN_EXE_plenty"))
}

#[test]
fn rejects_other_modes() {
    let output = compiler()
        .args(["--llvm", "--check", "missing.p"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--llvm requires FILE"));
}

#[test]
fn rejects_unknown_conflicting_and_mismatched_selectors() {
    for args in [
        &["--backend"][..],
        &["--backend", "other", "missing.p"],
        &["--backend", "llvm", "--backend", "gcc", "missing.p"],
        &["--llvm", "--backend", "gcc", "missing.p"],
        &["--backend", "llvm", "--emit-c", "missing.p", "-o", "-"],
        &["--backend", "gcc", "--check", "missing.p"],
    ] {
        let output = compiler().args(args).output().unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("backend"),
            "{output:?}"
        );
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod native {
    use super::*;

    const FIB: &str = "def fib(n: i32) -> i32:
    if n < 2:
        return n
    unchecked:
        fib(n - 1) + fib(n - 2)

def main() -> i32:
    fib(8)
";

    #[test]
    fn selector_names_are_valid_output_operands() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("fib.p"), FIB).unwrap();
        for dest in ["--backend", "--llvm"] {
            let output = compiler()
                .current_dir(dir.path())
                .args(["--emit-c", "fib.p", "-o", dest, "--backend", "gcc"])
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(
                std::fs::read_to_string(dir.path().join(dest))
                    .unwrap()
                    .contains("plenty_main")
            );
        }
    }

    #[test]
    fn external_outputs_cannot_overwrite_the_entry_or_imports() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("entry.plenty");
        let module = dir.path().join("helper.plenty");
        let alias = dir.path().join("alias");
        let source = "from helper import number\ndef main() -> i32:\n    number()\n";
        let helper = "pub def number() -> i32:\n    42\n";
        std::fs::write(&entry, source).unwrap();
        std::fs::write(&module, helper).unwrap();
        std::fs::hard_link(&module, &alias).unwrap();
        for args in [
            &["--emit-c"][..],
            &["--emit-llvm"],
            &["--backend", "llvm", "--compile"],
            &["--backend", "gcc", "--emit-object"],
        ] {
            for path in [&entry, &module, &alias] {
                let output = compiler()
                    .args(args)
                    .arg(&entry)
                    .arg("-o")
                    .arg(path)
                    .output()
                    .unwrap();
                assert!(!output.status.success());
                assert!(
                    String::from_utf8_lossy(&output.stderr).contains("overwrite an input"),
                    "{output:?}"
                );
                assert_eq!(std::fs::read_to_string(&entry).unwrap(), source);
                assert_eq!(std::fs::read_to_string(&module).unwrap(), helper);
            }
        }
    }

    #[test]
    fn missing_driver_is_reported_without_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("fib.p");
        std::fs::write(&file, FIB).unwrap();
        for (backend, driver) in [("gcc", "gcc"), ("llvm", "clang")] {
            let output = compiler()
                .env("PATH", dir.path())
                .args(["--backend", backend])
                .arg(&file)
                .output()
                .unwrap();
            assert!(!output.status.success());
            assert!(
                String::from_utf8_lossy(&output.stderr)
                    .contains(&format!("requires {driver} on PATH")),
                "{output:?}"
            );
        }
    }

    #[test]
    fn emit_c_needs_no_driver() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("fib.p");
        std::fs::write(&file, FIB).unwrap();
        let output = compiler()
            .env("PATH", dir.path())
            .arg("--emit-c")
            .arg(&file)
            .args(["-o", "-"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let c = String::from_utf8(output.stdout).unwrap();
        assert!(
            c.contains("plenty_main") && c.contains("__plenty_fn_fib") && c.contains("goto block")
        );
        let dest = dir.path().join("fib.c");
        let output = compiler()
            .env("PATH", dir.path())
            .args(["--backend", "gcc", "--emit-c"])
            .arg(file)
            .arg("-o")
            .arg(&dest)
            .arg("--timings")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(std::fs::read_to_string(dest).unwrap(), c);
    }

    const ATOMICS: &str = "from std.atomic import Atomic, Ordering, fence

def work(total: &Atomic[i64]) -> ():
    for _ in range(10000):
        total.fetch_add(3, Ordering.Relaxed)
        total.fetch_wrapping_sub(1, Ordering.Relaxed)

def main() -> Result[(), IoError | SpawnError[()]]:
    total = Atomic[i64](0)
    with spawn(work, &total)?, spawn(work, &total)?:
        pass
    fence(Ordering.SeqCst)
    print(total.load(Ordering.Acquire))?
    x = Atomic[i8](-1)
    print(x.fetch_max(1, Ordering.Relaxed))?
    print(x.fetch_min(-100, Ordering.Relaxed))?
    print(x.load(Ordering.Relaxed))?
    x.store(0, Ordering.Release)
    print(x.swap(1, Ordering.Relaxed))?
    Ok(())
";

    fn available() -> impl Iterator<Item = &'static str> {
        [("llvm", "clang"), ("gcc", "gcc")]
            .into_iter()
            .filter_map(|(backend, driver)| {
                Command::new(driver)
                    .arg("--version")
                    .output()
                    .is_ok_and(|o| o.status.success())
                    .then_some(backend)
            })
    }

    fn assert_execution(file: &std::path::Path, expected: &str) {
        for backend in available() {
            for flags in [&[][..], &["--fast-compile"][..]] {
                let result = compiler()
                    .args(["--backend", backend])
                    .args(flags)
                    .arg(file)
                    .output()
                    .unwrap();
                assert!(result.status.success(), "{result:?}");
                assert_eq!(String::from_utf8_lossy(&result.stdout), expected);
            }
        }
    }

    #[test]
    fn checked_serialization_measures_frames_and_rejects_unbounded_callbacks() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("codec.p");
        let source = include_str!("fixtures/serial_list_growth.plenty");
        std::fs::write(&file, source).unwrap();
        assert_execution(&file, "1\n2\n3\n2\n-1\n-1\n-1\n");

        // Growing the list inside the codec would enter a recursive allocator.
        // Its stack use cannot be bounded even with every native frame known.
        std::fs::write(
            &file,
            source.replace("self.rows.reverse()", "self.rows.reserve(1).unwrap()"),
        )
        .unwrap();
        assert_execution(&file, "1\n2\n3\nstd.serial.Fault.StackLimit\n-1\n-1\n-1\n");
    }

    #[test]
    fn rotations_and_widening_column_counts() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("counts.p");
        std::fs::write(
            &file,
            "class Sample:
    score: u8

def main() -> Result[(), AppendError[Sample] | IoError]:
    rot = 129u8
    print(rot.rotate_left(1), rot.rotate_right(1), rot.rotate_left(8))?
    mut samples = clist[Sample]()
    for score in range(201):
        samples.append(Sample(u8(score)))?
    matches = samples.column(Sample.score).filter(def(x: &u8) -> bool: *x > 99u8).count()
    print(matches)?
    Ok(())
",
        )
        .unwrap();
        assert_execution(&file, "3 192 129\n101\n");
    }

    #[test]
    fn atomic_widths_and_checked_updates_under_contention() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("atomic.p");
        std::fs::write(&file, ATOMICS).unwrap();
        // Inspect the exact module sent to LLVM even on hosts without Clang.
        let output = compiler()
            .env("PATH", dir.path())
            .arg("--emit-llvm")
            .arg(&file)
            .args(["-o", "-"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let ir = String::from_utf8(output.stdout).unwrap();
        for token in [
            "cmpxchg ptr",
            "seq_cst seq_cst, align 8",
            "atomicrmw sub",
            "atomicrmw max",
            "store atomic i8",
            "fence seq_cst",
        ] {
            assert!(ir.contains(token), "missing {token}");
        }
        assert_execution(&file, "40000\n-1\n1\n-100\n0\n");
    }

    #[test]
    fn dense_switch_preserves_default_and_first_and_last_edges() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("dense.p");
        let mut source = String::from("def lookup(n: i32) -> i32:\n    match n:\n");
        for i in 0..256 {
            source.push_str(&format!(
                "        case {i}:\n            {}\n",
                i * 37 % 109
            ));
        }
        source.push_str(
            "        case _:
            -1

def main() -> Result[(), IoError]:
    print(lookup(0), lookup(42), lookup(255), lookup(-1), lookup(256))?
    Ok(())
",
        );
        std::fs::write(&file, source).unwrap();
        let ir = dir.path().join("dense.ll");
        let output = compiler()
            .arg("--emit-llvm")
            .arg(&file)
            .arg("-o")
            .arg(&ir)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(std::fs::read_to_string(&ir).unwrap().contains("switch i32"));
        assert_execution(&file, "0 28 61 -1 -1\n");
    }

    #[test]
    fn float_masks_vector_constants_and_rounding() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("math.p");
        std::fs::write(
            &file,
            "import std.math as math
def main() -> Result[(), IoError | math.MathError]:
    print(math.sqrt(9.0)?)?
    print(math.round(2.5)?)?
    print(math.round(-3.5)?)?
    print((2.5f32).round())?
    print((-3.5f32).round())?
    print((0.0).copysign((-0.1).round()))?
    print(math.floor(-1.25)?)?
    Ok(())
",
        )
        .unwrap();
        assert_execution(&file, "3.0\n2\n-4\n2.0\n-4.0\n-0.0\n-2\n");
    }

    #[test]
    fn integer_and_float_masks_and_half_width_conversions() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("vector.p");
        std::fs::write(
            &file,
            "import std.simd as s

def main() -> ():
    a = s.i32x4.Lanes(1i32, -2i32, 3i32, -4i32)
    b = s.splat_i32x4(0)
    print(a.simd_lt(b).select(a, b).to_tuple()).unwrap()
    x = s.f32x4.Lanes(1.0f32, 20.0f32, 3.0f32, 40.0f32)
    y = s.f32x4.Lanes(10.0f32, 2.0f32, 30.0f32, 4.0f32)
    z = x.simd_lt(y).select(x, y)
    print(z.to_f64x4().to_f32x4().to_tuple()).unwrap()
    print(z.to_f64x2().to_f32x4().to_tuple()).unwrap()
",
        )
        .unwrap();
        assert_execution(
            &file,
            "(0, -2, 0, -4)\n(1.0, 2.0, 3.0, 4.0)\n(1.0, 2.0, 0.0, 0.0)\n",
        );
    }

    #[test]
    fn object_links_separately_with_runtime_and_data() {
        for backend in available() {
            let dir = tempfile::tempdir().unwrap();
            let object = dir.path().join("classes.o");
            let exe = dir.path().join("classes");
            let build = compiler()
                .args([
                    "--backend",
                    backend,
                    "--timings",
                    "--emit-object",
                    "examples/classes.plenty",
                    "-o",
                ])
                .arg(&object)
                .output()
                .unwrap();
            assert!(build.status.success(), "{build:?}");
            let runtime = plenty::emit_runtime(&dir.path().join("runtime")).unwrap();
            let link = Command::new("cc")
                .arg(object)
                .arg(runtime.archive)
                .args(runtime.link_args)
                .arg("-o")
                .arg(&exe)
                .output()
                .unwrap();
            assert!(link.status.success(), "{link:?}");
            let result = Command::new(exe).output().unwrap();
            assert!(result.status.success(), "{result:?}");
            assert_eq!(
                result.stdout,
                b"25\nPoint(x=4, y=5)\nResource(name=\"example\")\nrelease example\n"
            );
        }
    }

    #[test]
    fn recursive_exit_status_and_runtime_examples() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("fib.p");
        std::fs::write(&file, FIB).unwrap();
        for backend in available() {
            for flags in [&[][..], &["--fast-compile"][..]] {
                let result = compiler()
                    .args(["--backend", backend])
                    .args(flags)
                    .arg(&file)
                    .output()
                    .unwrap();
                assert_eq!(result.status.code(), Some(21), "{result:?}");
            }
            let checked = dir.path().join("checked.p");
            std::fs::write(
                &checked,
                "def add(n: i64) -> Result[i64, OverflowError[i64]]:
    Ok(n + 1)

def main() -> i32:
    match add(9223372036854775807):
        case Err(_):
            42
        case Ok(_):
            1
",
            )
            .unwrap();
            let result = compiler()
                .args(["--backend", backend])
                .arg(checked)
                .output()
                .unwrap();
            assert_eq!(result.status.code(), Some(42), "{result:?}");
        }
        for example in ["classes", "collections", "callback_registry", "countbytes"] {
            let path = format!("examples/{example}.plenty");
            let exe = dir.path().join(example);
            let mut reference = None;
            for backend in std::iter::once("cranelift").chain(available()) {
                let build = compiler()
                    .args(["--backend", backend])
                    .args(["--compile", &path, "-o"])
                    .arg(&exe)
                    .output()
                    .unwrap();
                assert!(build.status.success(), "{example}: {build:?}");
                let mut run = Command::new(&exe);
                if example == "countbytes" {
                    run.arg(&file);
                }
                let result = run.output().unwrap();
                assert!(result.status.success(), "{example}: {result:?}");
                if let Some(expected) = reference {
                    assert_eq!(result, expected, "{example}");
                }
                reference = Some(result);
            }
        }
    }
}
