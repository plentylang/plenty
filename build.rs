//! Package a target-specific native runtime once when building the compiler.
//! Invoke rustc directly on the runtime crate and its vendored dependencies:
//! invoking Cargo recursively from a build script would contend for Cargo's
//! package locks.
use std::path::{Path, PathBuf};

#[path = "plenty-runtime/native/bigint_vector_build.rs"]
mod bigint_vector_build;
#[path = "plenty-runtime/native/brotli_build.rs"]
mod brotli_build;
#[path = "plenty-runtime/native/cc_build.rs"]
mod native_tools;
#[path = "plenty-runtime/native/sqlite_build.rs"]
mod sqlite_build;
use std::process::Command;
#[path = "plenty-runtime/native/vendor_cache.rs"]
mod runtime_vendor_cache;

/// The runtime's only third-party code: RustCrypto digests, HMAC, BLAKE3 and
/// constant-time comparison for `std.crypto`, zlib-rs for `std.compress`, and
/// rustls with its ring provider for `std.tls`, SipHash for collections, and
/// memchr for the regex byte substring primitive,
/// copied unmodified from
/// crates.io into `plenty-runtime/vendor` (tests and benchmarks omitted).
/// Versions match `Cargo.lock`,
/// which the Cargo build of the same crate uses; `tests/test_std_crypto.rs`
/// checks they agree.
/// Each entry: directory, crate name, edition, features, extra cfgs, externs.
/// An extern written `alias=crate` is a dependency renamed in the manifest.
type Vendored = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
);
const VENDORED: &[Vendored] = &[
    (
        "memchr-2.8.4",
        "memchr",
        "2021",
        &["std", "alloc"],
        &[],
        &[],
    ),
    ("siphasher-1.0.4", "siphasher", "2018", &[], &[], &[]),
    ("cfg-if-1.0.5", "cfg_if", "2018", &[], &[], &[]),
    (
        "typenum-1.20.1",
        "typenum",
        "2018",
        &["const-generics"],
        &[],
        &[],
    ),
    ("cmov-0.5.4", "cmov", "2024", &[], &[], &[]),
    ("ctutils-0.4.9", "ctutils", "2024", &[], &[], &["cmov"]),
    (
        "hybrid-array-0.4.15",
        "hybrid_array",
        "2024",
        &[],
        &[],
        &["typenum"],
    ),
    (
        "crypto-common-0.2.2",
        "crypto_common",
        "2024",
        &[],
        &[],
        &["hybrid_array"],
    ),
    (
        "block-buffer-0.12.2",
        "block_buffer",
        "2024",
        &[],
        &[],
        &["hybrid_array"],
    ),
    ("subtle-2.6.1", "subtle", "2018", &[], &[], &[]),
    (
        "digest-0.11.3",
        "digest",
        "2024",
        &["block-api", "mac"],
        &[],
        &["common=crypto_common", "block_buffer", "ctutils"],
    ),
    ("libc-0.2.191", "libc", "2021", &["std"], &[], &[]),
    (
        "cpufeatures-0.3.1",
        "cpufeatures",
        "2024",
        &[],
        &[],
        &["libc"],
    ),
    (
        "sha2-0.11.3",
        "sha2",
        "2024",
        &[],
        &[],
        &["cfg_if", "digest", "cpufeatures"],
    ),
    (
        "sha1-0.11.0",
        "sha1",
        "2024",
        &[],
        &[],
        &["cfg_if", "digest", "cpufeatures"],
    ),
    ("hmac-0.13.0", "hmac", "2024", &[], &[], &["digest"]),
    ("arrayvec-0.7.9", "arrayvec", "2018", &[], &[], &[]),
    (
        "constant_time_eq-0.6.2",
        "constant_time_eq",
        "2021",
        &[],
        &["inline_asm_is_stable"],
        &[],
    ),
    (
        "blake3-1.8.9",
        "blake3",
        "2024",
        &["pure"],
        // Match upstream's pure build: portable fallback and runtime-selected
        // Rust SSE2/SSE4.1/AVX2 intrinsics, without assembly, AVX-512 or Rayon.
        &["blake3_sse2_rust", "blake3_sse41_rust", "blake3_avx2_rust"],
        &["arrayvec", "cfg_if", "constant_time_eq", "cpufeatures"],
    ),
    (
        "zlib-rs-0.6.10",
        "zlib_rs",
        "2021",
        // Cargo's `std` feature implies `rust-allocator`.
        &["std", "rust-allocator", "__internal-api"],
        &[],
        &[],
    ),
    (
        "getrandom-0.2.17",
        "getrandom",
        "2018",
        &[],
        &[],
        &["cfg_if", "libc"],
    ),
    ("untrusted-0.9.0", "untrusted", "2018", &[], &[], &[]),
    ("zeroize-1.9.2", "zeroize", "2024", &["alloc"], &[], &[]),
    (
        "once_cell-1.21.4",
        "once_cell",
        "2021",
        &["alloc", "race", "std"],
        &[],
        &[],
    ),
    (
        "ring-0.17.14",
        "ring",
        "2021",
        &["alloc", "default", "dev_urandom_fallback"],
        &[],
        &["cfg_if", "getrandom", "untrusted", "libc"],
    ),
    (
        "rustls-pki-types-1.16.0",
        "rustls_pki_types",
        "2021",
        &["alloc", "default", "std"],
        &[],
        &["zeroize"],
    ),
    (
        "rustls-webpki-0.103.17",
        "webpki",
        "2021",
        &["alloc", "ring", "std"],
        &[],
        &["pki_types=rustls_pki_types", "ring", "untrusted"],
    ),
    (
        "rustls-0.23.48",
        "rustls",
        "2021",
        &["ring", "std", "tls12"],
        &[],
        &[
            "once_cell",
            "pki_types=rustls_pki_types",
            "ring",
            "subtle",
            "webpki",
            "zeroize",
        ],
    ),
];
const RUNTIME_EXTERNS: &[&str] = &[
    "memchr",
    "zeroize",
    "blake3",
    "sha2",
    "sha1",
    "hmac",
    "subtle",
    "zlib_rs",
    "rustls",
    "ring",
    "siphasher",
    "libc",
];

#[path = "src/backend_sources.rs"]
mod backend_sources;

fn main() {
    println!("cargo:rerun-if-changed=plenty-runtime/src");
    println!("cargo:rerun-if-changed=plenty-runtime/Cargo.toml");
    println!("cargo:rerun-if-env-changed=PLENTY_RUNTIME_RUSTFLAGS");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!(
        "cargo:rustc-env=PLENTY_RUNTIME_TARGET={}",
        std::env::var("TARGET").unwrap()
    );
    // Cargo TARGET is the machine running the resulting compiler, not HOST
    // (the machine running this build script). Cross-building the compiler
    // remains valid; its embedded runtime and emitted programs must match it.
    println!(
        "cargo:rustc-env=PLENTY_COMPILER_HOST={}",
        std::env::var("TARGET").unwrap()
    );
    println!("cargo:rerun-if-changed=Cargo.lock");
    println!("cargo:rerun-if-changed=src/backend_sources.rs");
    println!("cargo:rerun-if-changed=src/hash_hex.rs");
    println!(
        "cargo:rustc-env=PLENTY_BACKEND_SOURCES={}",
        backend_sources::backend_sources(
            &std::fs::read_to_string("Cargo.lock").unwrap_or_default()
        )
    );
    let sources = Path::new("plenty-runtime/native");
    // One directory each: cc-rs probes compiler flags with files of fixed names.
    let [sqlite, brotli, ring, bigint] = ["sqlite", "brotli", "ring", "bigint"].map(|name| {
        let dir = out.join("native").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    });
    let vendor = out.join("vendor");
    let profile = out.join("profile");
    // Every job that compiles the compiler waits for this script, so whatever
    // does not depend on something else runs at the same time.
    std::thread::scope(|scope| {
        scope.spawn(|| timed("SQLite", || sqlite_build::build(sources, &sqlite)));
        scope.spawn(|| timed("Brotli", || brotli_build::build(sources, &brotli)));
        scope.spawn(|| timed("ring", || build_ring(&ring)));
        scope.spawn(|| {
            timed("bigint vector kernel", || {
                bigint_vector_build::build(sources, &bigint)
            })
        });
        build_vendored(&out, &vendor);
        scope.spawn(|| build_cached_runtime(&out, &vendor, true, false));
        scope.spawn(|| build_cached_runtime(&out, &vendor, false, false));
        // `--profile` needs GNU ld's --wrap; see below.
        if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "linux" {
            // Keep allocator and text counters out of shipped applications.
            std::fs::create_dir_all(&profile).unwrap();
            scope.spawn(|| build_cached_runtime(&profile, &vendor, true, true));
        }
    });

    // Stage all unbundled runtime artifacts (Rust runtime staticlibs, native
    // hook objects, and shared pure-C static archives) into OUT_DIR/runtime/.
    let staged = out.join("runtime");
    std::fs::create_dir_all(&staged).unwrap();
    let app_archive = staged.join("libplenty_runtime.a");
    std::fs::copy(out.join("libplenty_runtime.a"), &app_archive).unwrap();
    let lib_archive = staged.join("libplenty_library_runtime.a");
    std::fs::copy(out.join("libplenty_library_runtime.a"), &lib_archive).unwrap();
    println!(
        "cargo:rustc-env=PLENTY_RUNTIME_ARCHIVE_SHA256={}",
        runtime_vendor_cache::sha256_file(&app_archive).expect("hash application runtime archive")
    );
    println!(
        "cargo:rustc-env=PLENTY_LIBRARY_RUNTIME_ARCHIVE_SHA256={}",
        runtime_vendor_cache::sha256_file(&lib_archive).expect("hash library runtime archive")
    );

    // Stage the pure-C static archives once so they are shared across
    // application, library, and profile runtimes without duplication.
    let mut c_archives = vec![
        (&sqlite, sqlite_build::ARCHIVE),
        (&brotli, brotli_build::ARCHIVE),
        (&ring, RING_ARCHIVE),
    ];
    if bigint_vector_build::supported() {
        c_archives.extend(bigint_vector_build::ARCHIVES.map(|name| (&bigint, name)));
    }
    let mut c_manifest = Vec::with_capacity(c_archives.len());
    for (native, name) in c_archives {
        let filename = c_archive_filename(name);
        let src = native.join(&filename);
        let dst = staged.join(&filename);
        std::fs::copy(&src, &dst).unwrap_or_else(|e| {
            panic!(
                "staging C archive {} -> {}: {e}",
                src.display(),
                dst.display()
            )
        });
        strip_runtime_archive(&dst);
        let digest = runtime_vendor_cache::sha256_file(&dst)
            .unwrap_or_else(|e| panic!("hash staged C archive {}: {e}", dst.display()));
        c_manifest.push(format!("{filename}={digest}"));
    }
    println!(
        "cargo:rustc-env=PLENTY_NATIVE_C_ARCHIVES={}",
        c_manifest.join(";")
    );

    // These objects implement GNU ld --wrap interposition; target admission
    // rejects their use on other hosts before linking.
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "linux" {
        let profile_archive = staged.join("libplenty_profile_runtime.a");
        std::fs::copy(profile.join("libplenty_runtime.a"), &profile_archive).unwrap();
        println!(
            "cargo:rustc-env=PLENTY_PROFILE_RUNTIME_ARCHIVE_SHA256={}",
            runtime_vendor_cache::sha256_file(&profile_archive)
                .expect("hash profile runtime archive")
        );
        build_native_object(&out, TEST_HOOKS, "plenty_test_hooks.o");
        build_native_object(&out, FUZZ_DRIVER, "plenty_fuzz_driver.o");
        let hooks = staged.join("plenty_test_hooks.o");
        let fuzz = staged.join("plenty_fuzz_driver.o");
        std::fs::copy(out.join("plenty_test_hooks.o"), &hooks).unwrap();
        std::fs::copy(out.join("plenty_fuzz_driver.o"), &fuzz).unwrap();
        println!(
            "cargo:rustc-env=PLENTY_TEST_HOOKS_SHA256={}",
            runtime_vendor_cache::sha256_file(&hooks).expect("hash test hooks object")
        );
        println!(
            "cargo:rustc-env=PLENTY_FUZZ_DRIVER_SHA256={}",
            runtime_vendor_cache::sha256_file(&fuzz).expect("hash fuzz driver object")
        );
    }
    println!("cargo:rerun-if-env-changed=PLENTY_RELEASE_BUILD");
    let release_build = std::env::var_os("PLENTY_RELEASE_BUILD").is_some_and(|v| v == "1");
    if release_build {
        // Release binaries ship beside `stdlib/` and `lib/plenty/` and must not
        // bake build-host checkout or target paths into `.rodata`.
        println!("cargo:rustc-env=PLENTY_BUILD_PROFILE_DIR=");
        println!("cargo:rustc-env=PLENTY_BUILD_RUNTIME_DIR=");
        println!("cargo:rustc-env=PLENTY_BUILD_STDLIB_DIR=");
    } else {
        // Cargo places binaries in `<profile>/` (and tests in `<profile>/deps/`)
        // while OUT_DIR lives under `<profile>/build/.../out`.
        let profile_dir = out
            .ancestors()
            .find(|dir| dir.file_name().is_some_and(|name| name == "build"))
            .and_then(Path::parent)
            .expect("Cargo OUT_DIR must live under <profile>/build/");
        let stdlib_dir =
            PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("stdlib");
        println!(
            "cargo:rustc-env=PLENTY_BUILD_PROFILE_DIR={}",
            profile_dir.display()
        );
        println!(
            "cargo:rustc-env=PLENTY_BUILD_RUNTIME_DIR={}",
            staged.display()
        );
        println!(
            "cargo:rustc-env=PLENTY_BUILD_STDLIB_DIR={}",
            stdlib_dir.display()
        );
    }
}

fn c_archive_filename(name: &str) -> String {
    let is_msvc = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if is_msvc {
        format!("{name}.lib")
    } else {
        format!("lib{name}.a")
    }
}

fn timed(stage: &str, run: impl FnOnce()) {
    let started = std::time::Instant::now();
    run();
    eprintln!(
        "embedded runtime {stage}: {:.2}s",
        started.elapsed().as_secs_f64()
    );
}

/// The libFuzzer entry linked only into `plenty --fuzz` executables.
const FUZZ_DRIVER: &str = "plenty-runtime/native/fuzz_driver.c";

/// Failure injection linked only into `plenty test` executables, outside both
/// runtime archives so shipped programs are unchanged.
const TEST_HOOKS: &str = "plenty-runtime/native/test_hooks.c";

fn build_native_object(out: &Path, source: &str, object: &str) {
    println!("cargo:rerun-if-changed={source}");
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let cc = native_tools::build(out).get_compiler();
    let output = cc
        .to_command()
        .args(["-c", "-O2", "-fPIC", "-g0", "-Wall", "-Werror"])
        .args(["-ffunction-sections", "-fdata-sections"])
        .arg(format!("-ffile-prefix-map={}=/plenty", manifest.display()))
        .arg(source)
        .arg("-o")
        .arg(out.join(object))
        .output()
        .expect("invoke the C compiler for a native object");
    assert!(
        output.status.success(),
        "compiling {source} failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// ring's C and ABI-specific pregenerated assembly, as its upstream build
/// script selects them. The archive name is the `links` value ring's
/// symbol prefix expects.
const RING: &str = "plenty-runtime/vendor/ring-0.17.14";
const RING_ARCHIVE: &str = "ring_core_0_17_14_";
#[path = "plenty-runtime/native/ring_sources.rs"]
mod ring_sources;

fn build_ring(dir: &Path) {
    let mut build = native_tools::build(dir);
    build
        .include(format!("{RING}/include"))
        .include(format!("{RING}/pregenerated"))
        .define("NDEBUG", None)
        .flag_if_supported("-std=c1x");
    for source in ring_sources::ring_sources() {
        let source = Path::new(RING).join(source);
        if source.extension().is_some_and(|ext| ext == "o") {
            build.object(source);
        } else {
            build.file(source);
        }
    }
    build.compile(RING_ARCHIVE);
}

/// The rustc sysroot, queried once: `remap` runs for every vendored crate and
/// runtime build, and each query starts a rustc process.
fn sysroot() -> &'static str {
    static SYSROOT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SYSROOT.get_or_init(|| {
        let output = Command::new(std::env::var_os("RUSTC").unwrap())
            .args(["--print", "sysroot"])
            .output()
            .expect("query rustc sysroot");
        assert!(output.status.success(), "querying rustc sysroot failed");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    })
}

fn remap(rustc: &mut Command, out: &Path) {
    // Precompiled standard-library objects remain toolchain inputs.
    for (path, replacement) in [
        (
            PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()),
            "/plenty",
        ),
        (out.to_path_buf(), "/plenty-build"),
    ] {
        rustc.arg(format!(
            "--remap-path-prefix={}={replacement}",
            path.display()
        ));
    }
    rustc.arg(format!("--remap-path-prefix={}=/rust-toolchain", sysroot()));
    // Separate, explicit flags allow runtime sanitizer builds without silently
    // leaking compiler-only flags (coverage/link arguments/metadata) into an ABI library.
    if let Ok(flags) = std::env::var("PLENTY_RUNTIME_RUSTFLAGS") {
        rustc.args(flags.split_whitespace());
    }
}

/// The name a crate uses for an extern, and the extern crate's own name.
fn extern_crate(name: &str) -> (&str, &str) {
    name.split_once('=').unwrap_or((name, name))
}

fn extern_arg(dir: &Path, name: &str) -> String {
    let (alias, name) = extern_crate(name);
    format!(
        "--extern={alias}={}",
        dir.join(format!("lib{name}.rlib")).display()
    )
}

/// The `CARGO_PKG_*` values a crate may read with `env!`; ring derives its
/// native symbol prefix from them. Directories are named `<name>-<version>`.
fn package_env(rustc: &mut Command, path: &str) {
    let (name, version) = path.rsplit_once('-').unwrap();
    let (version, pre) = version.split_once('-').unwrap_or((version, ""));
    let mut parts = version.split('.');
    rustc
        .env("CARGO_PKG_NAME", name)
        .env("CARGO_PKG_VERSION", version)
        .env("CARGO_PKG_VERSION_MAJOR", parts.next().unwrap())
        .env("CARGO_PKG_VERSION_MINOR", parts.next().unwrap())
        .env("CARGO_PKG_VERSION_PATCH", parts.next().unwrap())
        .env("CARGO_PKG_VERSION_PRE", pre);
}

/// Compile the vendored crates once into rlibs shared by both runtime builds.
fn build_vendored(out: &Path, dir: &Path) {
    println!("cargo:rerun-if-changed=plenty-runtime/vendor");
    println!("cargo:rerun-if-env-changed=PLENTY_RUNTIME_VENDOR_CACHE");
    std::fs::create_dir_all(dir).unwrap();
    // Arbitrary rustc flags may name additional files (a sysroot, extern, or
    // linker script). Their inputs cannot be inferred here, so bypass reuse.
    if std::env::var_os("PLENTY_RUNTIME_RUSTFLAGS").is_some_and(|flags| !flags.is_empty())
        || std::env::var_os("PLENTY_RUNTIME_VENDOR_CACHE").is_some_and(|path| path == "off")
    {
        compile_vendored(out, dir);
        return;
    }
    let root = std::env::var_os("PLENTY_RUNTIME_VENDOR_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            // OUT_DIR is PROFILE/build/CRATE/out. Share fixed dependencies
            // across Cargo feature sets, while remaining inside this target.
            out.ancestors()
                .nth(3)
                .expect("Cargo OUT_DIR layout")
                .join("plenty-runtime-vendor-cache")
        });
    let files: Vec<String> = VENDORED
        .iter()
        .map(|(_, name, ..)| format!("lib{name}.rlib"))
        .collect();
    let started = std::time::Instant::now();
    let key = match vendor_key() {
        Ok(key) => key,
        Err(error) => {
            eprintln!("embedded runtime Rust dependency cache bypassed: {error}");
            compile_vendored(out, dir);
            return;
        }
    };
    let (entry, hit) = runtime_vendor_cache::get_or_build(&root, &key, &files, |staging| {
        compile_vendored(staging, staging)
    })
    .expect("cache embedded runtime Rust dependencies");
    // C archives are rebuilt beside these copies. Never mutate the shared
    // entry: concurrent Cargo feature/profile builds may read it.
    for file in files {
        std::fs::copy(entry.join(&file), dir.join(file)).unwrap();
    }
    eprintln!(
        "embedded runtime Rust dependencies: {} ({:.2}s)",
        if hit { "cache hit" } else { "built" },
        started.elapsed().as_secs_f64()
    );
}

fn vendor_key() -> std::io::Result<String> {
    // All three caches use the same immutable recipe/toolchain inputs during
    // one build-script run. Avoid hashing the Rust sysroot three times.
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    if let Some(key) = KEY.get() {
        return Ok(key.clone());
    }
    let key = compute_vendor_key()?;
    Ok(KEY.get_or_init(|| key).clone())
}

fn compute_vendor_key() -> std::io::Result<String> {
    let mut key = runtime_vendor_cache::Fingerprint::new();
    key.field("plenty-runtime-vendor-v1");
    for input in [
        "build.rs",
        "plenty-runtime/native/vendor_cache.rs",
        "Cargo.lock",
        "plenty-runtime/vendor",
    ] {
        key.field(input);
        key.tree(Path::new(input))?;
    }
    // The vendored recipes only read these target properties. Runtime source,
    // Cargo profile and runtime-checks do not affect any vendored invocation.
    for name in ["TARGET", "CARGO_CFG_TARGET_ARCH"] {
        key.field(name);
        key.field(std::env::var(name).unwrap());
    }
    let rustc = std::env::var_os("RUSTC").unwrap();
    // Cargo normally supplies an absolute executable. Include its bytes so
    // a rebuilt/custom compiler reporting the same version cannot hit stale
    // entries. PATH lookup also covers an explicitly configured bare name.
    let rustc_path = if Path::new(&rustc).is_file() {
        PathBuf::from(&rustc)
    } else {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|dir| dir.join(&rustc))
            .find(|path| path.is_file())
            .expect("locate rustc executable")
    };
    key.tree(&rustc_path.canonicalize()?)?;
    let version = Command::new(&rustc)
        .arg("-vV")
        .output()
        .expect("query rustc version");
    assert!(version.status.success(), "querying rustc version failed");
    key.field(version.stdout);
    key.field(sysroot());
    // rustc is often a small launcher backed by shared compiler/LLVM objects.
    // A custom toolchain can replace those without changing rustc or -vV.
    key.tree(&Path::new(sysroot()).join("bin"))?;
    let mut libraries =
        std::fs::read_dir(Path::new(sysroot()).join("lib"))?.collect::<Result<Vec<_>, _>>()?;
    libraries.sort_by_key(|entry| entry.file_name());
    for library in libraries {
        if library.file_name() != "rustlib" {
            key.field(library.file_name().as_encoded_bytes());
            key.tree(&library.path())?;
        }
    }
    // Include target std objects too, including custom/rebuilt toolchains
    // whose version text is unchanged. This also validates target availability.
    let libdir = Command::new(&rustc)
        .args([
            "--print",
            "target-libdir",
            "--target",
            &std::env::var("TARGET").unwrap(),
        ])
        .output()
        .expect("query target standard library");
    assert!(
        libdir.status.success(),
        "querying target standard library failed"
    );
    let libdir = PathBuf::from(String::from_utf8(libdir.stdout).unwrap().trim());
    key.tree(&libdir)?;
    Ok(key.finish())
}

/// Each crate as soon as its externs are ready, several at a time.
fn compile_vendored(out: &Path, dir: &Path) {
    #[derive(Default)]
    struct Progress {
        started: Vec<&'static str>,
        finished: Vec<&'static str>,
        failure: Option<String>,
    }
    let jobs = std::env::var("NUM_JOBS")
        .ok()
        .and_then(|jobs| jobs.parse().ok())
        .unwrap_or(1)
        .clamp(1, 8);
    let progress = std::sync::Mutex::new(Progress::default());
    let changed = std::sync::Condvar::new();
    let work = || {
        let mut state = progress.lock().unwrap();
        while state.failure.is_none() && state.started.len() < VENDORED.len() {
            let ready = VENDORED.iter().find(|(_, name, .., externs)| {
                !state.started.contains(name)
                    && externs
                        .iter()
                        .all(|name| state.finished.contains(&extern_crate(name).1))
            });
            let Some(vendored) = ready else {
                assert!(
                    state.started.len() > state.finished.len(),
                    "a vendored crate has an extern that VENDORED does not list"
                );
                state = changed.wait(state).unwrap();
                continue;
            };
            state.started.push(vendored.1);
            drop(state);
            let result = compile_vendored_crate(out, dir, vendored);
            state = progress.lock().unwrap();
            match result {
                Ok(()) => state.finished.push(vendored.1),
                Err(error) => state.failure = Some(error),
            }
            changed.notify_all();
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(work);
        }
    });
    if let Some(failure) = progress.into_inner().unwrap().failure {
        panic!("{failure}");
    }
}

fn compile_vendored_crate(
    out: &Path,
    dir: &Path,
    (path, name, edition, features, cfgs, externs): &Vendored,
) -> Result<(), String> {
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let mut rustc = Command::new(std::env::var_os("RUSTC").unwrap());
    rustc
        .arg(format!("plenty-runtime/vendor/{path}/src/lib.rs"))
        .args(["--crate-name", name, "--crate-type", "rlib"])
        .arg(format!("--edition={edition}"))
        .args(["--target", &std::env::var("TARGET").unwrap()])
        .args(["-Copt-level=2", "-Cpanic=abort", "-Ccodegen-units=1"])
        .arg("-Cembed-bitcode=yes")
        .arg(format!("-Cmetadata=plenty-runtime-{path}"))
        .args(["--cap-lints", "allow"])
        .arg(format!("-Ldependency={}", dir.display()))
        .arg("--out-dir")
        .arg(dir);
    for feature in *features {
        rustc.args(["--cfg", &format!("feature=\"{feature}\"")]);
    }
    let cfgs = match *name {
        "blake3" if target_arch != "x86_64" => &[],
        // Match upstream's inline assembly configuration on Plenty's supported architectures.
        "constant_time_eq" if !matches!(target_arch.as_str(), "x86_64" | "aarch64") => &[],
        _ => *cfgs,
    };
    for cfg in cfgs {
        rustc.args(["--cfg", cfg]);
    }
    for name in *externs {
        rustc.arg(extern_arg(dir, name));
    }
    package_env(&mut rustc, path);
    remap(&mut rustc, out);
    let output = rustc
        .output()
        .map_err(|error| format!("invoking rustc for vendored {path} failed: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "building vendored {path} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

/// The one global symbol in `archive`'s symbol table named `name`, either
/// unmangled or as a v0-mangled item of the compiler's `__rustc` crate. The
/// mangled name changes with the Rust toolchain, so it is read, not written.
fn rust_symbol(archive: &Path, name: &str) -> String {
    let bytes = std::fs::read(archive).unwrap();
    assert!(
        bytes.starts_with(b"!<arch>\n") && bytes.len() >= 68,
        "runtime archive must be in GNU ar format"
    );
    let header = &bytes[8..68];
    let word = match &header[..16] {
        b"/               " => 4,
        b"/SYM64/         " => 8,
        _ => panic!("runtime archive must start with a symbol table"),
    };
    let size: usize = std::str::from_utf8(&header[48..58])
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let table = &bytes[68..68 + size];
    let count = table[..word]
        .iter()
        .fold(0usize, |n, &b| n << 8 | usize::from(b));
    let mut found: Vec<&str> = table[word * (count + 1)..]
        .split(|&b| b == 0)
        .filter_map(|symbol| std::str::from_utf8(symbol).ok())
        .filter(|symbol| {
            *symbol == name
                || (symbol.starts_with("_R")
                    && symbol.contains("7___rustc")
                    && symbol.ends_with(name))
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    assert!(
        found.len() == 1,
        "runtime archive must define one `{name}`, found {found:?}"
    );
    found[0].to_string()
}

fn build_cached_runtime(out: &Path, vendor: &Path, application: bool, profile: bool) {
    println!("cargo:rerun-if-env-changed=PLENTY_RUNTIME_ARCHIVE_CACHE");
    if std::env::var_os("PLENTY_RUNTIME_RUSTFLAGS").is_some_and(|flags| !flags.is_empty())
        || std::env::var_os("PLENTY_RUNTIME_ARCHIVE_CACHE").is_some_and(|path| path == "off")
    {
        build_runtime(out, vendor, application, profile);
        return;
    }
    let root = std::env::var_os("PLENTY_RUNTIME_ARCHIVE_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            out.ancestors()
                .nth(3)
                .expect("Cargo OUT_DIR layout")
                .join("plenty-runtime-archive-cache")
        });
    let files: Vec<String> = if application {
        ["libplenty_runtime.a", "runtime-link-args.txt"]
    } else {
        [
            "libplenty_library_runtime.a",
            "library-runtime-link-args.txt",
        ]
    }
    .into_iter()
    .map(String::from)
    .collect();
    let started = std::time::Instant::now();
    let recipe = match vendor_key() {
        Ok(recipe) => recipe,
        Err(error) => {
            eprintln!("embedded runtime archive cache bypassed: {error}");
            build_runtime(out, vendor, application, profile);
            return;
        }
    };
    let stripper = runtime_stripper();
    let key = match (runtime_vendor_cache::ArchiveInputs {
        recipe: &format!("{recipe} profile={profile}"),
        source: Path::new("plenty-runtime/src"),
        manifest: Path::new("plenty-runtime/Cargo.toml"),
        vendor,
        target_os: &std::env::var("CARGO_CFG_TARGET_OS").unwrap(),
        stripper: &stripper.identity,
        application,
        checked: std::env::var_os("CARGO_FEATURE_RUNTIME_CHECKS").is_some(),
    })
    .key()
    {
        Ok(key) => key,
        Err(error) => {
            eprintln!("embedded runtime archive cache bypassed: {error}");
            build_runtime(out, vendor, application, profile);
            return;
        }
    };
    let (entry, hit) = runtime_vendor_cache::get_or_build(&root, &key, &files, |staging| {
        build_runtime(staging, vendor, application, profile)
    })
    .expect("cache embedded runtime archive");
    for file in files {
        std::fs::copy(entry.join(&file), out.join(file)).unwrap();
    }
    eprintln!(
        "embedded runtime {} archive: {} ({:.2}s)",
        if application {
            "application"
        } else {
            "library"
        },
        if hit { "cache hit" } else { "built" },
        started.elapsed().as_secs_f64()
    );
}

fn build_runtime(out: &Path, vendor: &Path, application: bool, profile: bool) {
    let archive = out.join(if application {
        "libplenty_runtime.a"
    } else {
        "libplenty_library_runtime.a"
    });
    let mut rustc = Command::new(std::env::var_os("RUSTC").unwrap());
    rustc.args([
        "plenty-runtime/src/lib.rs",
        "--crate-name",
        "plenty_runtime",
        "--crate-type",
        "staticlib",
        "--edition=2024",
        "--target",
        &std::env::var("TARGET").unwrap(),
        "-Copt-level=2",
        "-Cpanic=abort",
        "-Clto=thin",
        "-Ccodegen-units=1",
        "--check-cfg",
        "cfg(plenty_runtime_embedded)",
        "--check-cfg",
        "cfg(plenty_profile)",
        "--check-cfg",
        "cfg(feature, values(\"allocation-checks\", \"executable\"))",
        "--check-cfg",
        "cfg(plenty_runtime_sqlite)",
        "--cfg",
        "plenty_runtime_sqlite",
        "--print",
        "native-static-libs",
        "-o",
    ]);
    rustc.arg(&archive);
    rustc.arg(format!("-Ldependency={}", vendor.display()));
    for name in RUNTIME_EXTERNS {
        rustc.arg(extern_arg(vendor, name));
    }
    remap(&mut rustc, out);
    if application {
        rustc.args(["--cfg", "plenty_runtime_embedded"]);
    }
    if profile {
        rustc.args(["--cfg", "plenty_profile"]);
    } else if std::env::var_os("CARGO_FEATURE_RUNTIME_CHECKS").is_some() {
        rustc.args(["--cfg", "feature=\"allocation-checks\""]);
    }
    let output = rustc
        .output()
        .expect("invoke rustc to build plenty-runtime");
    let diagnostics = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "building plenty-runtime failed:\n{diagnostics}"
    );
    strip_runtime_archive(&archive);
    let libs = diagnostics
        .lines()
        .find_map(|line| line.strip_prefix("note: native-static-libs: "))
        .expect("rustc must report the runtime's native link dependencies");
    // Unreferenced runtime sections, such as `std.crypto`'s hashing code
    // behind its own `plenty_op_<N>` entries, stay out of programs.
    let libs = if application && std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "linux" {
        let panic = rust_symbol(&archive, "rust_begin_unwind");
        let oom = rust_symbol(&archive, "__rust_alloc_error_handler");
        // Executables take the runtime's panic handlers instead of std's, which
        // would link the backtrace symbolizer (see plenty-runtime/src/panics.rs).
        format!(
            "-Wl,--gc-sections -Wl,--defsym={panic}=plenty_rust_panic \
             -Wl,--defsym={oom}=plenty_rust_alloc_error {libs}"
        )
    } else {
        libs.to_string()
    };
    std::fs::write(
        out.join(if application {
            "runtime-link-args.txt"
        } else {
            "library-runtime-link-args.txt"
        }),
        libs,
    )
    .unwrap();
}

struct RuntimeStripper {
    tool: Option<PathBuf>,
    identity: String,
}

/// Find a target-compatible ELF `objcopy` to drop debug sections and embedded
/// LLVM bitcode from the packaged Linux runtime archives. Neither is used by
/// linking or execution; stripping shrinks the compiler binary by ~15 MB.
fn runtime_stripper() -> &'static RuntimeStripper {
    static STRIPPER: std::sync::OnceLock<RuntimeStripper> = std::sync::OnceLock::new();
    STRIPPER.get_or_init(|| {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
            return RuntimeStripper {
                tool: None,
                identity: "none".to_owned(),
            };
        }
        let target = std::env::var("TARGET").unwrap();
        let host = std::env::var("HOST").unwrap();
        let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        let env_keys = [
            format!("OBJCOPY_{}", target.replace('-', "_")),
            format!("OBJCOPY_{target}"),
            "OBJCOPY".to_owned(),
        ];
        for key in &env_keys {
            println!("cargo:rerun-if-env-changed={key}");
        }
        let explicit: Vec<(String, PathBuf)> = env_keys
            .iter()
            .filter_map(|key| {
                let value = std::env::var_os(key)?;
                (!value.is_empty()).then(|| (key.clone(), PathBuf::from(value)))
            })
            .collect();
        if let Some((key, tool)) = explicit.into_iter().next() {
            let output = Command::new(&tool)
                .arg("--version")
                .output()
                .unwrap_or_else(|error| {
                    panic!("{key}={} could not be executed: {error}", tool.display())
                });
            assert!(
                output.status.success(),
                "{key}={} --version failed ({}):\n{}",
                tool.display(),
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
            let identity = stripper_identity(&tool, &output.stdout);
            return RuntimeStripper {
                tool: Some(tool),
                identity,
            };
        }
        let mut candidates = Vec::new();
        if target != host {
            candidates.push(PathBuf::from(format!("{target}-objcopy")));
            let abi = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
            if !abi.is_empty() {
                candidates.push(PathBuf::from(format!("{arch}-linux-{abi}-objcopy")));
            }
            candidates.push(PathBuf::from("llvm-objcopy"));
        } else {
            candidates.push(PathBuf::from("llvm-objcopy"));
            candidates.push(PathBuf::from("objcopy"));
        }
        for candidate in candidates {
            let Ok(output) = Command::new(&candidate).arg("--version").output() else {
                continue;
            };
            if !output.status.success() {
                continue;
            }
            let identity = stripper_identity(&candidate, &output.stdout);
            return RuntimeStripper {
                tool: Some(candidate),
                identity,
            };
        }
        RuntimeStripper {
            tool: None,
            identity: "none".to_owned(),
        }
    })
}

fn stripper_identity(tool: &Path, version_stdout: &[u8]) -> String {
    let resolved = if tool.is_file() {
        tool.canonicalize().ok()
    } else {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|dir| dir.join(tool))
            .find(|path| path.is_file())
            .and_then(|path| path.canonicalize().ok())
    };
    let stamp = resolved.as_deref().and_then(|path| {
        let meta = std::fs::metadata(path).ok()?;
        let modified = meta
            .modified()
            .ok()?
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .ok()?;
        Some(format!(
            "{}:{}:{}",
            path.display(),
            meta.len(),
            modified.as_nanos()
        ))
    });
    format!(
        "{}\n{}",
        stamp.unwrap_or_else(|| tool.display().to_string()),
        String::from_utf8_lossy(version_stdout).trim()
    )
}

fn strip_runtime_archive(archive: &Path) {
    use std::io::Read;
    let Some(tool) = &runtime_stripper().tool else {
        return;
    };
    let stripped = archive.with_extension("a.stripped");
    let output = Command::new(tool)
        .args([
            "-D",
            "--strip-debug",
            "--remove-section=.llvmbc",
            "--remove-section=.llvmcmd",
        ])
        .arg(archive)
        .arg(&stripped)
        .output()
        .expect("invoke objcopy on embedded runtime archive");
    assert!(
        output.status.success(),
        "stripping embedded runtime archive with {} failed:\n{}",
        tool.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let mut header = [0u8; 8];
    std::fs::File::open(&stripped)
        .and_then(|mut file| file.read_exact(&mut header))
        .expect("read stripped runtime archive header");
    assert_eq!(
        &header, b"!<arch>\n",
        "stripped runtime archive must remain a GNU ar archive"
    );
    std::fs::rename(&stripped, archive).expect("replace runtime archive with stripped version");
}
