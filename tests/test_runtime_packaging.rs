//! An installed compiler must only link the already-built Rust runtime.
#![cfg(unix)]
use std::path::Path;
use std::process::Command;

mod support;

fn quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

#[test]
fn relocated_compiler_uses_only_objects_and_a_packaged_archive() {
    let temp = tempfile::tempdir().unwrap();
    let paths = std::env::var_os("PATH").unwrap();
    let cc = std::env::split_paths(&paths)
        .map(|p| p.join("cc"))
        // ccache's `cc` finds the real compiler by searching PATH, which would
        // find the wrapper below and exec it again forever (issue #345).
        .find(|p| {
            p.is_file()
                && p.canonicalize()
                    .map_or(true, |real| real.file_name() != Some("ccache".as_ref()))
        })
        .expect("system linker driver");
    let log = temp.path().join("link-args");
    support::write_script(
        &temp.path().join("cc"),
        &format!(
            r#"#!/bin/sh
archive=0
for arg in "$@"; do
    case "$arg" in
        *.c|*.rs) echo 'unexpected runtime compilation' >&2; exit 90 ;;
        *libplenty_runtime.a) archive=1 ;;
    esac
done
[ "$archive" = 1 ] || exit 91
printf '%s\n' "$@" >> {}
exec {} "$@"
"#,
            quote(&log),
            quote(&cc)
        ),
    );
    for tool in ["rustc", "cargo"] {
        support::write_script(
            &temp.path().join(tool),
            "#!/bin/sh\necho 'Rust toolchain must not be invoked' >&2\nexit 92\n",
        );
    }
    let installed = support::install_toolchain(
        Path::new(env!("CARGO_BIN_EXE_plenty")),
        &temp.path().join("toolchain"),
    );
    let paths = std::env::join_paths(
        std::iter::once(temp.path().to_path_buf()).chain(std::env::split_paths(&paths)),
    )
    .unwrap();
    let source = temp.path().join("program.plenty");
    std::fs::write(
        &source,
        r#"
import std.bytes
import std.compress
import std.crypto
import std.encoding
import std.text
import std.unicode
class Resource:
    name: str
    def __del__(self) -> ():
        print(self.name).unwrap()
def values() -> Generator[str]:
    yield "é\0🦀"

def main() -> ():
    print(list(values()).unwrap()).unwrap()
    drop(Resource("done"))
    mut text = std.text.builder(64).unwrap()
    text.append("éﬃ").unwrap()
    print(std.unicode.nfkc(&text.to_text().unwrap(), 64).unwrap()).unwrap()
    data = std.bytes.from_text("abc").unwrap()
    tag = std.crypto.hmac_sha256(&data, &data).unwrap()
    print(std.encoding.hex_text(&tag[:4]).unwrap()).unwrap()
    packed = std.compress.compress(std.compress.Format.Gzip, &data, 6).unwrap()
    print(std.compress.decompress(std.compress.Format.Gzip, &packed, 3).unwrap().to_text().unwrap()).unwrap()
"#,
    )
    .unwrap();
    let executable = temp.path().join("program");
    let result = Command::new(installed)
        .current_dir(temp.path())
        .env("PATH", paths)
        .arg("--compile")
        .arg(source)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let arguments = std::fs::read_to_string(log).unwrap();
    assert_eq!(
        arguments
            .lines()
            .filter(|s| s.ends_with("libplenty_runtime.a"))
            .count(),
        1
    );
    for c_archive in [
        "libplenty_sqlite.a",
        "libplenty_brotli.a",
        "libring_core_0_17_14_.a",
    ] {
        assert_eq!(
            arguments.lines().filter(|s| s.ends_with(c_archive)).count(),
            1,
            "expected {c_archive} in linker arguments:\n{arguments}"
        );
    }
    let result = Command::new(executable).env_clear().output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&result.stdout),
        "[\"é\\0🦀\"]\ndone\néffi\n2f02e24a\nabc\n"
    );
}

#[test]
fn pure_c_archives_are_not_duplicated_across_runtime_variants() {
    let temp = tempfile::tempdir().unwrap();
    let staged = temp.path().join("runtime");
    plenty::stage_runtime(&staged).unwrap();

    // Pure-C archives live once as sibling files.
    for archive in [
        "libplenty_sqlite.a",
        "libplenty_brotli.a",
        "libring_core_0_17_14_.a",
    ] {
        assert!(staged.join(archive).is_file(), "missing {archive}");
    }

    // None of the Rust runtime variants embed C archive members.
    for variant in [
        "libplenty_runtime.a",
        "libplenty_library_runtime.a",
        #[cfg(target_os = "linux")]
        "libplenty_profile_runtime.a",
    ] {
        let bytes = std::fs::read(staged.join(variant)).unwrap();
        let archive = object::read::archive::ArchiveFile::parse(&*bytes).unwrap();
        let names: Vec<String> = archive
            .members()
            .map(|m| String::from_utf8_lossy(m.unwrap().name()).into_owned())
            .collect();
        for forbidden in [
            "sqlite3.o",
            "static_dict_lut.o",
            "p256-nistz.o",
            "bigint_vector.o",
        ] {
            assert!(
                !names.iter().any(|n| n.ends_with(forbidden)),
                "{variant} must not bundle {forbidden}; found {names:?}"
            );
        }
    }
}

#[test]
fn standalone_executable_links_sqlite_brotli_and_crypto_without_plenty_shared_libs() {
    let temp = tempfile::tempdir().unwrap();
    let compiler = support::install_toolchain(
        Path::new(env!("CARGO_BIN_EXE_plenty")),
        &temp.path().join("toolchain"),
    );
    let source = temp.path().join("app.plenty");
    std::fs::write(
        &source,
        r#"
import std.bigint
import std.bytes
import std.compress
import std.crypto
import std.db.sqlite
import std.tls

def main() -> Result[(), Failure]:
    data = std.bytes.from_text("hello brotli and sqlite")?
    packed = std.compress.compress(std.compress.Format.Brotli, &data, 4)?
    unpacked = std.compress.decompress(std.compress.Format.Brotli, &packed, 64)?
    digest = std.crypto.sha256(&unpacked)?
    big = std.bigint.from_i64(1234567890123456789)
    sq = (&big * &big)?
    roots = std.tls.system_roots()?
    cfg = std.tls.client_config(&roots)?
    drop(cfg)
    drop(roots)
    mut db = std.db.sqlite.memory(65536)?
    db.execute("CREATE TABLE t(n INTEGER)")?
    db.execute("INSERT INTO t VALUES (7)")?
    mut q = db.prepare("SELECT n FROM t")?
    if q.step()?:
        print(q.integer(0)?, digest.len(), sq.to_string()?)?
    Ok(())
"#,
    )
    .unwrap();
    let exe = temp.path().join("app");
    let build = Command::new(&compiler)
        .args(["--compile"])
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    // Verify `--emit-runtime` produces one merged archive that links all C libs too.
    let emitted_runtime = temp.path().join("emitted-runtime");
    let obj = temp.path().join("app.o");
    let emit_obj = Command::new(&compiler)
        .args(["--emit-object"])
        .arg(&source)
        .arg("-o")
        .arg(&obj)
        .output()
        .unwrap();
    assert!(
        emit_obj.status.success(),
        "{}",
        String::from_utf8_lossy(&emit_obj.stderr)
    );
    let emit_rt = Command::new(&compiler)
        .env("PATH", "")
        .args(["--emit-runtime"])
        .arg(&emitted_runtime)
        .output()
        .unwrap();
    assert!(
        emit_rt.status.success(),
        "{}",
        String::from_utf8_lossy(&emit_rt.stderr)
    );
    let link_args = std::fs::read_to_string(emitted_runtime.join("link-args.txt")).unwrap();
    let linked_ext = temp.path().join("app-ext");
    let ext_link = Command::new("cc")
        .arg(&obj)
        .arg(emitted_runtime.join("libplenty_runtime.a"))
        .args(link_args.lines())
        .arg("-o")
        .arg(&linked_ext)
        .output()
        .unwrap();
    assert!(
        ext_link.status.success(),
        "{}",
        String::from_utf8_lossy(&ext_link.stderr)
    );
    // Remove the toolchain entirely to prove both executables are standalone.
    std::fs::remove_dir_all(temp.path().join("toolchain")).unwrap();
    for bin in [&exe, &linked_ext] {
        let run = Command::new(bin).env_clear().output().unwrap();
        assert!(
            run.status.success(),
            "{}: {}",
            bin.display(),
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&run.stdout),
            "7 32 1524157875323883675019051998750190521\n"
        );
    }
}

#[test]
fn missing_or_corrupted_sysroot_reports_actionable_errors() {
    let temp = tempfile::tempdir().unwrap();
    let lone = temp.path().join("lone-bin").join("plenty");
    std::fs::create_dir_all(lone.parent().unwrap()).unwrap();
    support::install_executable(Path::new(env!("CARGO_BIN_EXE_plenty")), &lone);
    let source = temp.path().join("main.plenty");
    std::fs::write(&source, "import std.math\ndef main() -> ():\n    pass\n").unwrap();

    // Missing stdlib/
    let missing_std = Command::new(&lone)
        .args(["--check"])
        .arg(&source)
        .env_remove("PLENTY_STDLIB")
        .env_remove("PLENTY_SYSROOT")
        .output()
        .unwrap();
    assert!(!missing_std.status.success());
    let stderr = String::from_utf8_lossy(&missing_std.stderr);
    assert!(stderr.contains("PLENTY_STDLIB"), "{stderr}");

    // Present stdlib/, missing lib/plenty/
    let toolchain = temp.path().join("partial");
    let compiler = support::install_toolchain(Path::new(env!("CARGO_BIN_EXE_plenty")), &toolchain);
    std::fs::remove_dir_all(toolchain.join("lib")).unwrap();
    let missing_rt = Command::new(&compiler)
        .args(["--compile", "--no-cache"])
        .arg(&source)
        .arg("-o")
        .arg(temp.path().join("out"))
        .env_remove("PLENTY_RUNTIME_DIR")
        .env_remove("PLENTY_SYSROOT")
        .output()
        .unwrap();
    assert!(!missing_rt.status.success());
    let stderr = String::from_utf8_lossy(&missing_rt.stderr);
    assert!(stderr.contains("PLENTY_RUNTIME_DIR"), "{stderr}");

    // Corrupted runtime archive
    let corrupt_root = temp.path().join("corrupt");
    let corrupt_compiler =
        support::install_toolchain(Path::new(env!("CARGO_BIN_EXE_plenty")), &corrupt_root);
    std::fs::write(corrupt_root.join("lib/plenty/libplenty_sqlite.a"), b"bad").unwrap();
    let bad_rt = Command::new(&corrupt_compiler)
        .args(["--compile", "--no-cache"])
        .arg(&source)
        .arg("-o")
        .arg(temp.path().join("out2"))
        .env_remove("PLENTY_RUNTIME_DIR")
        .env_remove("PLENTY_SYSROOT")
        .output()
        .unwrap();
    assert!(!bad_rt.status.success());
    let stderr = String::from_utf8_lossy(&bad_rt.stderr);
    assert!(
        stderr.contains("does not match this compiler build"),
        "{stderr}"
    );
}

#[test]
fn project_build_fingerprint_invalidates_when_runtime_archive_changes() {
    let temp = tempfile::tempdir().unwrap();
    let toolchain = temp.path().join("toolchain");
    let compiler = support::install_toolchain(Path::new(env!("CARGO_BIN_EXE_plenty")), &toolchain);
    let project = temp.path().join("pkg");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(
        project.join("plenty.toml"),
        "manifest-version = 1\n\n[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[[bin]]\nname = \"demo\"\npath = \"src/main.plenty\"\n",
    )
    .unwrap();
    std::fs::write(
        project.join("src/main.plenty"),
        "def main() -> Result[(), IoError]:\n    print(\"ok\")?\n    Ok(())\n",
    )
    .unwrap();
    let cache = temp.path().join("cache");
    let build = || {
        Command::new(&compiler)
            .arg("build")
            .current_dir(&project)
            .env("PLENTY_CACHE_DIR", &cache)
            .env_remove("PLENTY_RUNTIME_DIR")
            .env_remove("PLENTY_SYSROOT")
            .output()
            .unwrap()
    };
    let first = build();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let second = build();
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert!(
        String::from_utf8_lossy(&second.stderr).contains("Fresh")
            || String::from_utf8_lossy(&second.stdout).contains("Fresh"),
        "expected fresh reuse on unchanged build:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&second.stdout),
        String::from_utf8_lossy(&second.stderr)
    );

    // Flipping a single byte in place without changing length and restoring
    // `mtime` must still invalidate the build fingerprint and trigger SHA-256
    // verification (Unix `ctime` / non-Unix content hash).
    let rt_path = toolchain.join("lib/plenty/libplenty_runtime.a");
    let orig_mtime = std::fs::metadata(&rt_path).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(&rt_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(&rt_path, &bytes).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&rt_path)
        .unwrap()
        .set_modified(orig_mtime)
        .unwrap();
    let after_in_place = build();
    assert!(
        !after_in_place.status.success(),
        "in-place same-length edit with restored mtime must not reuse build"
    );
    let stderr = String::from_utf8_lossy(&after_in_place.stderr);
    assert!(
        stderr.contains("does not match this compiler build"),
        "{stderr}"
    );
}

#[test]
fn project_build_invalidates_when_switching_nested_stdlib_to_parent() {
    fn copy_tree(src: &Path, dst: &Path) {
        std::fs::create_dir_all(dst).unwrap();
        for entry in std::fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let target = dst.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let toolchain = temp.path().join("toolchain");
    let compiler = support::install_toolchain(Path::new(env!("CARGO_BIN_EXE_plenty")), &toolchain);

    // Two stdlib trees: `outer/` (modified `gcd` returning 999) and
    // `outer/nested/` (original `gcd` returning 6).
    let outer = temp.path().join("outer");
    let nested = outer.join("nested");
    let src_stdlib = toolchain.join("stdlib");
    copy_tree(&src_stdlib.join("std"), &outer.join("std"));
    copy_tree(&src_stdlib.join("internal"), &outer.join("internal"));
    copy_tree(&src_stdlib.join("std"), &nested.join("std"));
    copy_tree(&src_stdlib.join("internal"), &nested.join("internal"));

    let outer_math = outer.join("std/math.plenty");
    let orig_math = std::fs::read_to_string(&outer_math).unwrap();
    let patched_math = orig_math.replace(
        "        y = remainder\n    x\n",
        "        y = remainder\n    drop(x)\n    999u64\n",
    );
    assert_ne!(orig_math, patched_math);
    std::fs::write(&outer_math, patched_math).unwrap();

    let project = temp.path().join("pkg");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(
        project.join("plenty.toml"),
        "manifest-version = 1\n\n[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[[bin]]\nname = \"demo\"\npath = \"src/main.plenty\"\n",
    )
    .unwrap();
    std::fs::write(
        project.join("src/main.plenty"),
        "from std.math import gcd\ndef main() -> Result[(), IoError]:\n    print(gcd(12u64, 18u64))?\n    Ok(())\n",
    )
    .unwrap();

    let cache = temp.path().join("cache");
    let run_build = |stdlib: &Path| {
        Command::new(&compiler)
            .arg("build")
            .current_dir(&project)
            .env("PLENTY_CACHE_DIR", &cache)
            .env("PLENTY_STDLIB", stdlib)
            .env_remove("PLENTY_SYSROOT")
            .output()
            .unwrap()
    };
    let bin = project.join("target/optimized/demo");

    // 1. Build with nested stdlib -> prints 6.
    let first = run_build(&nested);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let out1 = Command::new(&bin).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out1.stdout), "6\n");

    // 2. Equivalent spelling of the same nested root reuses the build (`Fresh`).
    let equiv = nested.join("../nested");
    let second = run_build(&equiv);
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    let combined2 = format!(
        "{}{}",
        String::from_utf8_lossy(&second.stdout),
        String::from_utf8_lossy(&second.stderr)
    );
    assert!(combined2.contains("Fresh"), "{combined2}");

    // 3. Switching from `outer/nested` to its parent `outer` must rebuild and
    // run the outer stdlib's `gcd` (999), never reusing the nested executable.
    let third = run_build(&outer);
    assert!(
        third.status.success(),
        "{}",
        String::from_utf8_lossy(&third.stderr)
    );
    let combined3 = format!(
        "{}{}",
        String::from_utf8_lossy(&third.stdout),
        String::from_utf8_lossy(&third.stderr)
    );
    assert!(!combined3.contains("Fresh"), "{combined3}");
    let out3 = Command::new(&bin).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out3.stdout), "999\n");
}

#[test]
fn single_pass_gnu_ld_links_split_runtime_and_c_archives() {
    if !Command::new("ld.bfd")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let compiler = support::install_toolchain(
        Path::new(env!("CARGO_BIN_EXE_plenty")),
        &temp.path().join("toolchain"),
    );
    let source = temp.path().join("app.plenty");
    std::fs::write(
        &source,
        r#"
import std.bigint
import std.bytes
import std.compress
import std.crypto
import std.db.sqlite

def main() -> Result[(), Failure]:
    data = std.bytes.from_text("bfd")?
    packed = std.compress.compress(std.compress.Format.Brotli, &data, 4)?
    digest = std.crypto.sha256(&packed)?
    big = std.bigint.from_i64(987654321012345678)
    sq = (&big * &big)?
    mut db = std.db.sqlite.memory(65536)?
    db.execute("CREATE TABLE t(n INTEGER)")?
    print(digest.len(), sq.to_string()?)?
    Ok(())
"#,
    )
    .unwrap();
    let exe = temp.path().join("app-bfd");
    let built = Command::new(&compiler)
        .args([
            "--compile",
            "--no-cache",
            "--linker",
            "cc",
            "--link-arg",
            "-fuse-ld=bfd",
        ])
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let run = Command::new(&exe).env_clear().output().unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
}
