//! Native toolchain configuration, independent of language lowering.
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

mod distribution;
mod engine_roots;
use engine_roots::EngineRoots;
#[cfg(any(windows, target_os = "macos", test))]
mod engine_install;
pub(crate) mod gui;
#[cfg(any(target_os = "macos", test))]
mod macho;
pub(crate) mod probe;

use crate::target::{native_target, target_description, validate_target};

/// libFuzzer's archive without its `main`, as `clang` reports it: the
/// default `--libfuzzer` of `--fuzz` builds.
pub fn find_libfuzzer() -> Result<PathBuf, Box<dyn std::error::Error>> {
    let target = target_description(native_target()).ok_or("unsupported native target")?;
    find_libfuzzer_with(Path::new("clang"), target.arch)
}

fn find_libfuzzer_with(clang: &Path, arch: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let names = [
        "libclang_rt.fuzzer_no_main.a".to_string(),
        format!("libclang_rt.fuzzer_no_main-{arch}.a"),
    ];
    let missing = || {
        format!(
            "libFuzzer not found: clang did not resolve an installed {} or {}; install clang's compiler-rt or pass --libfuzzer PATH",
            names[0], names[1],
        )
    };
    for archive in &names {
        let output = Command::new(clang)
            .arg(format!("-print-file-name={archive}"))
            .output()
            .map_err(|error| format!("{}: {error}", missing()))?;
        // Clang echoes a bare filename when it cannot find it. Debian uses
        // target suffixes, while other distributions expose the generic name.
        let path = PathBuf::from(String::from_utf8(output.stdout)?.trim());
        if output.status.success() && path.is_absolute() && path.is_file() {
            return Ok(path);
        }
    }
    Err(missing().into())
}

/// The exact runtime embedded in this compiler and its native dependencies.
#[derive(Debug)]
pub struct RuntimeArtifacts {
    pub archive: PathBuf,
    pub link_args: Vec<OsString>,
}

/// Cached extracted runtime archives live under `CACHE_DIR/runtime/`, keyed by
/// the build-time SHA-256 of the embedded archive. Keeping a bounded set avoids
/// rewriting 10 MB into a temporary directory on every link while preventing
/// unbounded growth across compiler rebuilds.
pub(crate) const RUNTIME_DIRECTORY: &str = "runtime";
const RUNTIME_RECORDS: usize = 8;

/// The bundled archive is needed only if linking runs. Its bytes are already
/// covered by the compiler identity used by the executable cache.
pub(crate) enum RuntimeInput<'a> {
    Existing(&'a Path),
    Bundled {
        fallback: &'a Path,
        cached: Option<PathBuf>,
        bytes: &'static [u8],
    },
}

impl<'a> RuntimeInput<'a> {
    pub(crate) fn bundled(
        fallback: &'a Path,
        filename: &str,
        bytes: &'static [u8],
        sha256: &'static str,
        cache_dir: Option<&Path>,
    ) -> Self {
        let cached = cache_dir.map(|dir| dir.join(RUNTIME_DIRECTORY).join(sha256).join(filename));
        Self::Bundled {
            fallback,
            cached,
            bytes,
        }
    }

    /// Materialize the archive if needed and return the path to pass to the
    /// linker. Reuses an intact cached copy without touching the embedded slice
    /// (avoiding both disk writes and paging the archive into compiler RSS).
    fn prepare(&self) -> std::io::Result<std::borrow::Cow<'_, Path>> {
        match self {
            Self::Existing(path) => Ok(std::borrow::Cow::Borrowed(path)),
            Self::Bundled {
                fallback,
                cached,
                bytes,
            } => {
                if let Some(path) = cached {
                    if valid_cached_runtime(path, bytes.len() as u64) {
                        return Ok(std::borrow::Cow::Borrowed(path));
                    }
                    if write_cached_runtime(path, bytes).is_ok() {
                        return Ok(std::borrow::Cow::Borrowed(path));
                    }
                }
                std::fs::write(fallback, bytes)?;
                Ok(std::borrow::Cow::Borrowed(fallback))
            }
        }
    }

    /// If linking failed against a cached runtime archive whose contents are
    /// corrupted on disk, evict it so the next link re-extracts cleanly.
    fn evict_if_corrupt(&self, used_path: &Path) {
        if let Self::Bundled {
            cached: Some(cached_path),
            bytes,
            ..
        } = self
            && used_path == cached_path
            && std::fs::read(cached_path).is_ok_and(|disk| disk.as_slice() != *bytes)
        {
            let _ = std::fs::remove_file(cached_path);
        }
    }
}

fn valid_cached_runtime(path: &Path, expected_len: u64) -> bool {
    use std::io::Read;
    // Reject symlinks and truncated or non-archive files without paging in the
    // embedded archive slice.
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_file() || meta.len() != expected_len {
        return false;
    }
    let mut magic = [0u8; 8];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .is_ok()
        && &magic == b"!<arch>\n"
}

fn write_cached_runtime(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    const STALE_TMP: Duration = Duration::from_secs(60 * 60);
    let entry_dir = path.parent().expect("cached runtime path has hash dir");
    let root_dir = entry_dir
        .parent()
        .expect("cached runtime hash dir has root");
    std::fs::create_dir_all(entry_dir)?;
    let name = path.file_name().unwrap().to_string_lossy();
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temporary = entry_dir.join(format!(".{name}.{}.{seq}.tmp", std::process::id()));
    let written = (|| {
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
        if valid_cached_runtime(path, bytes.len() as u64) {
            return Ok(());
        }
    }
    written?;
    if let Ok(entries) = std::fs::read_dir(entry_dir) {
        for entry in entries.flatten() {
            let entry_path = entry.path();
            if entry.file_type().is_ok_and(|ft| ft.is_file())
                && entry_path.extension().is_some_and(|ext| ext == "tmp")
                && entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age > STALE_TMP)
            {
                let _ = std::fs::remove_file(&entry_path);
            }
        }
    }
    let mut records: Vec<_> = std::fs::read_dir(root_dir)?
        .flatten()
        .filter_map(|entry| {
            let dir_path = entry.path();
            if !entry.file_type().ok()?.is_dir() {
                return None;
            }
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, dir_path))
        })
        .collect();
    if records.len() > RUNTIME_RECORDS {
        records.sort_by_key(|record| std::cmp::Reverse(record.0));
        for (_, old) in &records[RUNTIME_RECORDS..] {
            if old != entry_dir {
                let _ = std::fs::remove_dir_all(old);
            }
        }
    }
    Ok(())
}

/// Extract the packaged runtime for external linking. The directory is created
/// if necessary; the archive and `link-args.txt` (one argument per line) are
/// replaced. Use the runtime from the same compiler build as the object.
pub fn emit_runtime(directory: &Path) -> Result<RuntimeArtifacts, Box<dyn std::error::Error>> {
    validate_target(None)?;
    std::fs::create_dir_all(directory)?;
    let archive = directory.join("libplenty_runtime.a");
    let args: Vec<_> = crate::codegen::RUNTIME_LINK_ARGS
        .split_whitespace()
        .collect();
    std::fs::write(&archive, crate::codegen::RUNTIME_ARCHIVE)?;
    std::fs::write(
        directory.join("target.txt"),
        format!("{}\n", native_target()),
    )?;
    std::fs::write(
        directory.join("link-args.txt"),
        format!("{}\n", args.join("\n")),
    )?;
    Ok(RuntimeArtifacts {
        archive,
        link_args: args.into_iter().map(Into::into).collect(),
    })
}

/// Options for native compilation. Unix hosts use a C compiler driver;
/// Windows MSVC hosts use the Microsoft linker interface (including `/OUT:`).
/// The linker must target the same platform as the packaged runtime.
#[derive(Clone, Debug)]
pub struct CompileOptions {
    /// Optional explicit target; it must match the supported packaged runtime.
    pub target: Option<String>,
    /// Executable name or path, passed directly to Command without a shell.
    pub linker: PathBuf,
    /// Prefer an installed mold or lld for the default `cc` driver. Any
    /// explicit link arguments or a different driver disable this selection.
    pub auto_linker: bool,
    /// Report the effective driver command before linking.
    pub verbose: bool,
    /// Print elapsed wall time for build phases to stderr.
    pub timings: bool,
    /// Additional driver arguments, each passed verbatim after the inputs.
    pub link_args: Vec<OsString>,
    /// Opt-in C callbacks in an application, with a generated NAME.h companion.
    pub executable_exports: Option<String>,
    /// Override the optional dataframe engine location. Consulted only when
    /// reachable native code uses std.dataframe; otherwise no engine is needed.
    pub dataframe_engine: Option<PathBuf>,
    /// Optional faer engine, consulted only for reachable std.linalg calls.
    pub linalg_engine: Option<PathBuf>,
    /// Optimize generated code for speed. Enabled by default; disabling it
    /// selects the fast-compile profile.
    pub optimize: bool,
    /// The CPU level of the generated code (`--cpu`). Above the baseline the
    /// executable checks the running CPU first. Part of every cache identity.
    pub cpu: crate::CpuLevel,
    /// Where compiled functions are cached between compilations.
    pub cache: crate::cache::CacheMode,
    /// Reuse a whole program's object from the cache when none of its
    /// sources changed. Off, a build reuses only compiled functions, so it
    /// still measures the frontend and code generation.
    pub program_cache: bool,
    /// Reuse the linked executable for unchanged compilations and single-file runs.
    /// The CLI enables this for `--compile`, `plenty FILE`, and `plenty script`.
    pub executable_cache: bool,
    /// Print the cache's hit and miss counts after compiling.
    pub cache_stats: bool,
    /// Link the std.test failure-injection hooks into an ordinary executable.
    /// Disabled by default; `plenty test` enables them independently.
    pub test_hooks: bool,
    /// Build a libFuzzer target linked with this libFuzzer archive (clang's
    /// `libclang_rt.fuzzer_no_main.a`): count every block's runs and enter
    /// through the fuzz driver. See book/src/design/toolchain/01-building/fuzzing.md.
    pub fuzz: Option<PathBuf>,
    /// Link executables and shared libraries with `-Wl,--strip-all`, dropping
    /// the symbol table and the debug sections the Rust runtime brings. No
    /// run-time path reads them; `.dynsym` and trap tables stay. `plenty test`
    /// and `--fuzz` / `--test-hooks` builds keep them regardless. See
    /// book/src/design/toolchain/01-building/linking.md.
    pub strip: bool,
    /// The output is deleted after one run (`plenty FILE`), so its engines may
    /// be hard links to the selected engines instead of copies.
    pub temporary_output: bool,
    /// Publish an executable and its reached engines as a new directory.
    /// `output` names the executable inside that directory; the directory must
    /// not exist. Requires packaged engine notices; excludes extra link args.
    pub distribution: bool,
}

impl Default for CompileOptions {
    fn default() -> Self {
        Self {
            target: None,
            linker: if cfg!(windows) { "link.exe" } else { "cc" }.into(),
            auto_linker: true,
            verbose: false,
            timings: false,
            link_args: Vec::new(),
            executable_exports: None,
            dataframe_engine: None,
            linalg_engine: None,
            optimize: true,
            cpu: crate::CpuLevel::Baseline,
            cache: crate::cache::CacheMode::Environment,
            program_cache: true,
            executable_cache: false,
            cache_stats: false,
            test_hooks: false,
            fuzz: None,
            strip: true,
            temporary_output: false,
            distribution: false,
        }
    }
}

/// Timing output is optional. A reader closing stderr must not interrupt a build
/// or trigger a second panic while a phase timer is being dropped.
pub(crate) fn report_timing(message: std::fmt::Arguments<'_>) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr().lock(), "timing: {message}");
}

/// Prints one elapsed wall time at scope exit, including on an error.
struct PhaseTimer {
    phase: &'static str,
    start: Option<std::time::Instant>,
}

impl Drop for PhaseTimer {
    fn drop(&mut self) {
        let Some(start) = self.start else { return };
        report_timing(format_args!(
            "{} {:.2} ms",
            self.phase,
            start.elapsed().as_secs_f64() * 1000.0
        ));
    }
}

impl CompileOptions {
    /// When timings are requested, report this phase as the guard leaves scope.
    #[must_use]
    pub fn time_phase(&self, phase: &'static str) -> impl Drop + use<> {
        PhaseTimer {
            phase,
            start: self.timings.then(std::time::Instant::now),
        }
    }

    pub(crate) fn linker_probe(&self) -> Option<&'static probe::LinkerProbe> {
        if !cfg!(target_os = "linux")
            || !self.auto_linker
            || self.linker != Path::new("cc")
            || !self.link_args.is_empty()
        {
            return None;
        }
        static PROBE: std::sync::OnceLock<probe::LinkerProbe> = std::sync::OnceLock::new();
        Some(PROBE.get_or_init(|| probe::detect_linker(self.cache.directory().as_deref())))
    }

    pub(crate) fn automatic_linker(&self) -> Option<&'static str> {
        self.linker_probe().and_then(|probe| probe.linker)
    }
}

/// Driver arguments limiting the automatic linker's threads, from
/// `PLENTY_LINKER_THREADS=N` (issue #415). Parallel test runs link many
/// programs at once, and each multithreaded link then competes with the
/// others for the cores; one thread per link is faster overall there. Unset
/// or empty keeps the linker's default.
fn thread_args(linker: &str, value: Option<&str>) -> Result<Option<String>, String> {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let count: std::num::NonZeroU32 = value
        .parse()
        .map_err(|_| format!("PLENTY_LINKER_THREADS must be a positive integer, not `{value}`"))?;
    Ok(match linker {
        "mold" => Some(format!("-Wl,--thread-count={count}")),
        "lld" => Some(format!("-Wl,--threads={count}")),
        _ => None,
    })
}

fn linker_command(options: &CompileOptions) -> Command {
    // Discover the Visual Studio tools and Windows SDK even outside a
    // developer shell, just as Cargo does when linking the compiler itself.
    #[cfg(windows)]
    if options.linker == Path::new("link.exe") {
        if let Some(tool) = cc::windows_registry::find_tool(native_target(), "link.exe") {
            return tool.to_command();
        }
    }
    Command::new(&options.linker)
}

#[cfg_attr(feature = "profile", hotpath::measure)]
pub(crate) fn link(
    object: &Path,
    runtime: RuntimeInput<'_>,
    native_args: &str,
    output: &Path,
    options: &CompileOptions,
    extra_args: &[OsString],
    trailing_args: &[OsString],
) -> Result<(), Box<dyn std::error::Error>> {
    let bundle = if options.distribution {
        if !options.link_args.is_empty() || options.fuzz.is_some() {
            return Err("distribution output excludes extra link arguments and fuzz builds".into());
        }
        Some(distribution::Bundle::new(output)?)
    } else {
        None
    };
    let staged_output = bundle.as_ref().map(|bundle| bundle.executable(output));
    let output = staged_output.as_deref().unwrap_or(output);
    let (engines, installs) =
        engine_link_args(object, options, bundle.as_ref().map(|b| b.path()), output)?;
    let msvc = native_target().ends_with("-windows-msvc");
    let probe = options.linker_probe();
    let auto_linker = probe.and_then(|p| p.linker);
    let thread_arg = if let Some(linker) = auto_linker {
        let threads = std::env::var("PLENTY_LINKER_THREADS").ok();
        thread_args(linker, threads.as_deref())?
    } else {
        None
    };
    // Canonical logical arguments independent of temporary paths, used as the
    // executable-cache key before materializing the runtime archive or choosing
    // between direct linker replay and `cc`.
    let mut key_args: Vec<OsString> = Vec::new();
    if let Some(linker) = auto_linker {
        key_args.push(format!("-fuse-ld={linker}").into());
        if let Some(arg) = &thread_arg {
            key_args.push(arg.into());
        }
    }
    key_args.extend(extra_args.iter().cloned());
    key_args.extend(options.link_args.iter().cloned());
    key_args.extend(trailing_args.iter().cloned());
    key_args.extend(engines.iter().cloned());
    key_args.extend(native_args.split_whitespace().map(OsString::from));
    if msvc {
        key_args.extend(["/NOLOGO", "/SUBSYSTEM:CONSOLE", "/OPT:REF"].map(OsString::from));
    } else {
        if cfg!(target_os = "macos") {
            key_args.push("-Wl,-dead_strip".into());
        }
        if options.strip {
            key_args.push(
                if cfg!(target_os = "macos") {
                    "-Wl,-S,-x"
                } else {
                    "-Wl,--strip-all"
                }
                .into(),
            );
        }
    }
    let mut executable_cache = if extra_args.is_empty() && trailing_args.is_empty() {
        crate::cache::Executable::new(options, probe, &key_args, object, &engines)
    } else {
        None
    };
    if let Some(cache) = &executable_cache {
        if cache.load(output, options.temporary_output) {
            if options.timings {
                report_timing(format_args!("linker skipped (executable cache hit)"));
            }
            if options.cache_stats {
                eprintln!("executable cache: hit");
            }
            install_engines(&installs, options)?;
            return Ok(());
        }
        if options.cache_stats {
            eprintln!("executable cache: miss");
        }
        if !cache.supported() {
            executable_cache = None;
        }
    }
    let runtime_path = runtime.prepare()?;
    let mut driver_args: Vec<OsString> = Vec::new();
    if let Some(arg) = &thread_arg {
        driver_args.push(arg.into());
    }
    driver_args.push(object.as_os_str().to_owned());
    driver_args.push(runtime_path.as_os_str().to_owned());
    driver_args.extend(extra_args.iter().cloned());
    driver_args.extend(options.link_args.iter().cloned());
    driver_args.extend(trailing_args.iter().cloned());
    driver_args.extend(engines.iter().cloned());
    driver_args.extend(native_args.split_whitespace().map(OsString::from));
    if !msvc {
        if cfg!(target_os = "macos") {
            driver_args.push("-Wl,-dead_strip".into());
        }
        if options.strip {
            driver_args.push(
                if cfg!(target_os = "macos") {
                    "-Wl,-S,-x"
                } else {
                    "-Wl,--strip-all"
                }
                .into(),
            );
        }
        if let Some(cache) = &executable_cache {
            driver_args.push("-Xlinker".into());
            driver_args.push("--dependency-file".into());
            driver_args.push("-Xlinker".into());
            driver_args.push(cache.dependencies().as_os_str().to_owned());
        }
    }
    // Prefer direct linker invocation from the cached `cc -###` template on
    // Linux when eligible; fall back to `cc` for custom drivers, wrappers,
    // explicit link arguments, fuzz targets, shared libraries or parse failures.
    let direct_command = if options.fuzz.is_none()
        && let Some(probe) = probe
        && let (Some(linker_name), Some(template)) = (probe.linker, &probe.direct)
    {
        template.build_command(
            linker_name,
            probe.gcc_search_dirs.as_ref(),
            output,
            &driver_args,
        )
    } else {
        None
    };
    let used_direct = direct_command.is_some();
    let mut command = match direct_command {
        Some(direct) => direct,
        None => {
            let mut command = linker_command(options);
            if let Some(linker) = auto_linker {
                command.arg(format!("-fuse-ld={linker}"));
            }
            command.args(&driver_args);
            if msvc {
                command.args(["/NOLOGO", "/SUBSYSTEM:CONSOLE", "/OPT:REF"]);
                let mut argument = OsString::from("/OUT:");
                argument.push(output);
                command.arg(argument);
            } else {
                command.arg("-o").arg(output);
            }
            command
        }
    };
    if options.verbose {
        eprintln!("link: {command:?}");
    }
    let tool_kind = if used_direct {
        "linker"
    } else {
        "linker driver"
    };
    let tool_name = Path::new(command.get_program()).display().to_string();
    let result = {
        let _timer = options.time_phase("linker");
        command.output()
    }
    .map_err(|error| {
        // Release users have no Rust toolchain, so name what to install.
        let hint = if error.kind() == std::io::ErrorKind::NotFound {
            "; Plenty links programs with a C compiler driver: install gcc or clang \
                 and the C library development files, or select a cc-compatible driver \
                 with --linker"
        } else {
            "; select a cc-compatible driver with --linker"
        };
        format!("failed to invoke {tool_kind} `{tool_name}`: {error}{hint}")
    })?;
    if !result.status.success() {
        runtime.evict_if_corrupt(&runtime_path);
        return Err(format!(
            "{tool_kind} `{tool_name}` failed ({}); command: {command:?}\n{}{}",
            result.status,
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        )
        .into());
    }
    // After linking, so a failed link leaves an existing application and its
    // engines consistent.
    install_engines(&installs, options)?;
    if let Some(cache) = executable_cache {
        cache.store(output, &runtime_path);
    }
    if let Some(bundle) = bundle {
        distribution::validate_executable(output)?;
        bundle.publish()?;
    }
    Ok(())
}

/// A large native library that ships outside the runtime archive, behind a
/// trusted `std` facade, and is linked only when reached. See
/// book/src/design/toolchain/01-building/engines.md for the contract.
pub(crate) struct Engine {
    /// The facade module, a trusted `.plentyi` interface in `stdlib/`.
    pub(crate) module: &'static str,
    /// Platform library filename; N is the C ABI generation.
    library: &'static str,
    notices: &'static str,
    /// Every facade symbol starts with this, and no other symbol does.
    symbol_prefix: &'static str,
    /// Compile-time override of the engine path.
    environment: &'static str,
    /// The `CompileOptions` override, which takes precedence.
    option: fn(&CompileOptions) -> Option<&PathBuf>,
    /// What the engine is, then how to get it, for the missing-engine error.
    description: &'static str,
    install: &'static str,
}

pub(crate) const ENGINES: &[Engine] = &[
    Engine {
        module: "std.dataframe",
        library: if cfg!(windows) {
            "plenty_dataframe_v1.dll"
        } else if cfg!(target_os = "macos") {
            "libplenty_dataframe_v1.dylib"
        } else {
            "libplenty_dataframe_v1.so"
        },
        notices: "dataframe-notices",
        symbol_prefix: "pldf_v1_",
        environment: "PLENTY_DATAFRAME_ENGINE",
        option: |options| options.dataframe_engine.as_ref(),
        description: "the optional Polars engine",
        install: "Linux, macOS and Windows release archives ship it in bin/ beside the compiler; from a source checkout, build it with python3 scripts/build_native_engine.py dataframe --out COMPILER_DIRECTORY",
    },
    Engine {
        module: "std.linalg",
        library: "libplenty_linalg_v1.so",
        notices: "linalg-notices",
        symbol_prefix: "plla_v1_",
        environment: "PLENTY_LINALG_ENGINE",
        option: |options| options.linalg_engine.as_ref(),
        description: "the optional faer linear algebra engine",
        install: "Linux release archives ship it in bin/ beside the compiler; from a source checkout, build it with python3 scripts/build_native_engine.py linalg --out COMPILER_DIRECTORY",
    },
];

impl Engine {
    #[cfg(any(target_os = "macos", test))]
    fn validate_macho(&self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        macho::validate(&std::fs::read(path)?, Some(self.library), &[]).map_err(|error| {
            format!(
                "invalid {} engine {}: {error}. {}",
                self.module,
                path.display(),
                self.install
            )
            .into()
        })
    }

    /// The explicit option, then the environment, then beside the compiler.
    pub(crate) fn selected(&self, options: &CompileOptions) -> std::io::Result<PathBuf> {
        if let Some(path) = (self.option)(options)
            .cloned()
            .or_else(|| std::env::var_os(self.environment).map(PathBuf::from))
        {
            return Ok(path);
        }
        Ok(std::env::current_exe()?.with_file_name(self.library))
    }
}

/// The engines reached from the object's roots. Follow section relocations,
/// as --gc-sections does: looking for undefined symbols alone would count
/// unused local helpers and destructors, requiring an engine even for a bare
/// unused import.
fn reached_engines<'a>(
    object: &object::File<'_>,
    engines: &'a [Engine],
    roots: &EngineRoots,
) -> Result<Vec<&'a Engine>, Box<dyn std::error::Error>> {
    use object::{Object, ObjectSection, ObjectSymbol, RelocationTarget, SectionFlags};
    let engine_of = |name: &str| {
        let name = if object.format() == object::BinaryFormat::MachO {
            name.strip_prefix('_').unwrap_or(name)
        } else {
            name
        };
        engines
            .iter()
            .position(|e| name.starts_with(e.symbol_prefix))
    };
    if roots.native_imports.is_empty()
        && !object.symbols().any(|symbol| {
            symbol.is_undefined() && symbol.name().is_ok_and(|name| engine_of(name).is_some())
        })
    {
        return Ok(Vec::new());
    }
    let atom = |symbol: object::Symbol<'_, '_>| {
        let index = symbol.section_index()?;
        let section = object.section_by_index(index).ok()?;
        if object.format() != object::BinaryFormat::MachO {
            return Some((index, 0, section.size()));
        }
        // Mach-O keeps functions and data in shared sections. Its linker
        // collects symbol-delimited atoms under MH_SUBSECTIONS_VIA_SYMBOLS,
        // so scanning a whole section would reach unused facade functions.
        let start = symbol.address().checked_sub(section.address())?;
        let end = object
            .symbols()
            .filter(|next| next.section_index() == Some(index) && next.address() > symbol.address())
            .map(|next| next.address() - section.address())
            .min()
            .unwrap_or(section.size());
        Some((index, start, end))
    };
    let mut pending: Vec<_> = object
        .symbols()
        .filter(|symbol| {
            (symbol.is_global() && !symbol.is_undefined() && roots.includes_global(symbol.name()))
                || matches!(symbol.flags(), object::SymbolFlags::MachO { n_desc, .. }
                    if n_desc.contains(object::macho::N_NO_DEAD_STRIP))
        })
        .filter_map(atom)
        .collect();
    // Exported ELF interfaces are retained even without a global symbol.
    pending.extend(
        object
            .sections()
            .filter(|section| {
                matches!(section.flags(), SectionFlags::Elf { sh_flags, .. }
            if sh_flags.0 & object::elf::SHF_GNU_RETAIN.0 != 0)
            })
            .map(|section| (section.index(), 0, section.size())),
    );
    let mut reached = vec![false; engines.len()];
    for name in &roots.native_imports {
        if let Some(engine) = engine_of(name) {
            reached[engine] = true;
        }
    }
    let mut seen = std::collections::HashSet::new();
    while let Some((index, start, end)) = pending.pop() {
        if !seen.insert((index, start, end)) {
            continue;
        }
        for (offset, relocation) in object.section_by_index(index)?.relocations() {
            if offset < start || offset >= end {
                continue;
            }
            match relocation.target() {
                RelocationTarget::Symbol(index) => {
                    let symbol = object.symbol_by_index(index)?;
                    if symbol.is_undefined() {
                        if let Some(engine) = engine_of(symbol.name()?) {
                            reached[engine] = true;
                        }
                    } else if let Some(range) = atom(symbol) {
                        pending.push(range);
                    }
                }
                RelocationTarget::Section(index) => {
                    let section = object.section_by_index(index)?;
                    pending.push((index, 0, section.size()));
                }
                _ => {}
            }
        }
    }
    Ok(engines
        .iter()
        .zip(reached)
        .filter(|(_, r)| *r)
        .map(|(e, _)| e)
        .collect())
}

/// Link only reached engines. Linux uses ELF RUNPATH; macOS and Windows
/// copy engines beside the application and use native local-library lookup.
fn engine_link_args(
    object: &Path,
    options: &CompileOptions,
    bundle: Option<&Path>,
    output: &Path,
) -> Result<(Vec<OsString>, Vec<EngineInstall>), Box<dyn std::error::Error>> {
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = output;
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_mut))]
    let mut installs = Vec::new();
    let bytes = std::fs::read(object)?;
    let file = object::File::parse(bytes.as_slice())?;
    let roots = EngineRoots::for_link(options, file.format());
    let reached = reached_engines(&file, ENGINES, &roots)?;
    if reached.is_empty() {
        return Ok((Vec::new(), installs));
    }
    if options.executable_exports.is_some()
        && matches!(
            file.format(),
            object::BinaryFormat::MachO | object::BinaryFormat::Coff
        )
    {
        // Paired publication moves just the executable and header, not any
        // engine installed beside the staged executable in its tempdir.
        return Err(format!("--compile --executable-exports with a {} engine sidecar is not supported on macOS or Windows; use --emit-object and manage the native link and sidecar together", reached[0].module).into());
    }
    let mut libraries = Vec::new();
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut directories: Vec<OsString> = vec!["$ORIGIN".into()];
    for engine in reached {
        let selected = engine.selected(options)?;
        let path = selected.canonicalize().map_err(|error| {
            format!(
                "{} requires {}; cannot open {}: {error}. {}, or set {} to {}",
                engine.module,
                engine.description,
                selected.display(),
                engine.install,
                engine.environment,
                engine.library
            )
        })?;
        if !path.is_file() {
            return Err(
                format!("{} engine is not a file: {}", engine.module, path.display()).into(),
            );
        }
        #[cfg(any(windows, target_os = "macos"))]
        {
            #[cfg(target_os = "macos")]
            engine.validate_macho(&path)?;
            // Ordinary output links the selected engine itself and installs it
            // beside the executable after linking: the linker reads only its
            // exports and install name, which a copy shares.
            let selected = if let Some(bundle) = bundle {
                distribution::copy_engine(engine, &path, bundle)?
            } else {
                let destination = output.with_file_name(engine.library);
                if destination.canonicalize().ok().as_ref() != Some(&path) {
                    installs.push(EngineInstall {
                        engine,
                        source: path.clone(),
                        destination,
                    });
                }
                path
            };
            #[cfg(windows)]
            libraries.push(windows_import_library(object, &selected, engine)?.into_os_string());
            #[cfg(target_os = "macos")]
            libraries.push(selected.into_os_string());
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        if let Some(bundle) = bundle {
            let copied = distribution::copy_engine(engine, &path, bundle)?;
            libraries.push(copied.into_os_string());
            continue;
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let directory = path.parent().unwrap().as_os_str().to_owned();
            // ELF RUNPATH is colon-separated even when passed as one driver argument.
            if directory.as_encoded_bytes().contains(&b':') {
                return Err(format!(
                    "{} engine directory must not contain ':' (ELF RUNPATH separator)",
                    engine.module
                )
                .into());
            }
            if !directories.contains(&directory) {
                directories.push(directory);
            }
            libraries.push(path.into_os_string());
        }
    }
    // Some distributions' default linkers (AlmaLinux 8) emit legacy DT_RPATH,
    // which distribution output rejects and LD_LIBRARY_PATH cannot override.
    #[cfg(not(any(windows, target_os = "macos")))]
    libraries.extend(["-Xlinker".into(), "--enable-new-dtags".into()]);
    #[cfg(not(any(windows, target_os = "macos")))]
    for directory in directories {
        libraries.extend([
            "-Xlinker".into(),
            "-rpath".into(),
            "-Xlinker".into(),
            directory,
        ]);
    }
    #[cfg(target_os = "macos")]
    libraries.extend([
        "-Xlinker".into(),
        "-rpath".into(),
        "-Xlinker".into(),
        "@loader_path".into(),
    ]);
    Ok((libraries, installs))
}

/// An engine to place beside an ordinary Windows or macOS executable.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub(crate) struct EngineInstall {
    engine: &'static Engine,
    source: PathBuf,
    destination: PathBuf,
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_variables))]
fn install_engines(
    installs: &[EngineInstall],
    options: &CompileOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(any(windows, target_os = "macos"))]
    for install in installs {
        engine_install::install(
            &install.source,
            &install.destination,
            options.temporary_output,
        )
        .map_err(|error| {
            // Windows refuses to replace a DLL that a running program has loaded.
            let hint = if cfg!(windows) {
                "; close running copies of the application and compile again"
            } else {
                ""
            };
            format!(
                "{} engine: cannot install {} as {}: {error}{hint}",
                install.engine.module,
                install.source.display(),
                install.destination.display()
            )
        })?;
    }
    Ok(())
}

/// MSVC links import libraries, not DLL files. Derive the small import library
/// from the selected DLL so overrides and distributions use exactly its exports.
#[cfg(windows)]
fn windows_import_library(
    object: &Path,
    dll: &Path,
    engine: &Engine,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    use object::Object;
    let bytes = std::fs::read(dll)?;
    let image = object::File::parse(bytes.as_slice())?;
    if image.format() != object::BinaryFormat::Pe
        || image.architecture() != object::Architecture::X86_64
        || image.kind() != object::ObjectKind::Dynamic
    {
        return Err("engine must be an x86-64 Windows DLL".into());
    }
    let exports = image.exports()?;
    let mut definition = format!("LIBRARY {}\nEXPORTS\n", engine.library);
    for export in exports {
        let export = export?;
        let object::read::NameOrOrdinal::Name(name) = export.name() else {
            continue;
        };
        let name = std::str::from_utf8(name)?;
        if name.starts_with(engine.symbol_prefix) {
            definition.push_str(name);
            definition.push('\n');
        }
    }
    let def = object.with_extension(format!("{}-import.def", engine.notices));
    let library = object.with_extension(format!("{}-import.lib", engine.notices));
    std::fs::write(&def, definition)?;
    let mut command = cc::windows_registry::find_tool(native_target(), "lib.exe")
        .ok_or("cannot find MSVC lib.exe; install Visual Studio Build Tools with the C++ workload")?
        .to_command();
    let argument = |prefix: &str, path: &Path| {
        let mut value = OsString::from(prefix);
        value.push(path);
        value
    };
    let result = command
        .args(["/NOLOGO", "/MACHINE:X64"])
        .arg(argument("/DEF:", &def))
        .arg(argument("/OUT:", &library))
        .output()?;
    if !result.status.success() {
        return Err(format!(
            "MSVC import library generation failed: {}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        )
        .into());
    }
    Ok(library)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::NATIVE_TARGETS;

    #[cfg(unix)]
    fn fake_clang(root: &Path, cases: &[(&str, &Path, i32)]) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let quote = |path: &Path| format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"));
        let mut script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$1\" >> {}\ncase \"$1\" in\n",
            quote(&root.join("queries"))
        );
        for (name, path, status) in cases {
            script.push_str(&format!(
                "-print-file-name={name}) printf '%s\\n' {}; exit {status} ;;\n",
                quote(path)
            ));
        }
        script.push_str("*) printf '%s\\n' \"${1#-print-file-name=}\" ;;\nesac\n");
        let clang = root.join("clang");
        let staged = root.join("clang.staged");
        std::fs::write(&staged, script).unwrap();
        // A fork in another test thread can inherit our writable descriptors
        // until exec. Only a child opens the executable for writing, so no
        // unrelated child can keep it busy (ETXTBSY, issues #125 and #646).
        let status = Command::new("cp")
            .arg(&staged)
            .arg(&clang)
            .status()
            .unwrap();
        assert!(status.success(), "install fake clang: {status}");
        std::fs::remove_file(staged).unwrap();
        std::fs::set_permissions(&clang, std::fs::Permissions::from_mode(0o755)).unwrap();
        clang
    }

    #[cfg(unix)]
    #[test]
    fn libfuzzer_discovery_uses_clang_native_suffix_after_generic_miss() {
        for target in NATIVE_TARGETS {
            let temp = tempfile::tempdir().unwrap();
            let runtime = temp.path().join("resource directory");
            std::fs::create_dir(&runtime).unwrap();
            let name = format!("libclang_rt.fuzzer_no_main-{}.a", target.arch);
            let archive = runtime.join(&name);
            std::fs::write(&archive, "fixture").unwrap();
            let clang = fake_clang(temp.path(), &[(&name, &archive, 0)]);
            assert_eq!(find_libfuzzer_with(&clang, target.arch).unwrap(), archive);
            assert_eq!(
                std::fs::read_to_string(temp.path().join("queries")).unwrap(),
                format!("-print-file-name=libclang_rt.fuzzer_no_main.a\n-print-file-name={name}\n")
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn libfuzzer_discovery_prefers_generic_and_rejects_failed_or_missing_paths() {
        let temp = tempfile::Builder::new()
            .prefix("clang 'fixture ")
            .tempdir()
            .unwrap();
        let archive = temp.path().join("generic.a");
        std::fs::write(&archive, "fixture").unwrap();
        let clang = fake_clang(
            temp.path(),
            &[("libclang_rt.fuzzer_no_main.a", &archive, 0)],
        );
        assert_eq!(find_libfuzzer_with(&clang, "aarch64").unwrap(), archive);
        assert_eq!(
            std::fs::read_to_string(temp.path().join("queries"))
                .unwrap()
                .lines()
                .count(),
            1
        );
        // A path printed with failure status is not a usable tool response.
        let clang = fake_clang(
            temp.path(),
            &[("libclang_rt.fuzzer_no_main.a", &archive, 1)],
        );
        assert!(
            find_libfuzzer_with(&clang, "aarch64")
                .unwrap_err()
                .to_string()
                .contains("libFuzzer not found")
        );
        // Missing files, bare names, and the opposite architecture's installed
        // archive cannot satisfy either native query.
        let absent = temp.path().join("absent.a");
        let other = temp.path().join("libclang_rt.fuzzer_no_main-x86_64.a");
        std::fs::write(&other, "fixture").unwrap();
        let clang = fake_clang(
            temp.path(),
            &[
                ("libclang_rt.fuzzer_no_main.a", &absent, 0),
                ("libclang_rt.fuzzer_no_main-x86_64.a", &other, 0),
            ],
        );
        assert!(find_libfuzzer_with(&clang, "aarch64").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn linker_candidates_must_be_executable_files() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        assert!(!probe::executable(temp.path()));
        let candidate = temp.path().join("ld.mold");
        assert!(!probe::executable(&candidate));
        std::fs::write(&candidate, "fixture").unwrap();
        std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!probe::executable(&candidate));
        std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(probe::executable(&candidate));
    }

    #[cfg(unix)]
    #[test]
    fn probe_key_changes_with_the_toolchain() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let tool = |name: &str| {
            let file = temp.path().join(name);
            std::fs::write(&file, name).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            file
        };
        let (cc, mold) = (tool("cc"), tool("ld.mold"));
        let path = temp.path().as_os_str();
        let installed = [("mold", mold.clone())];
        let key = probe::probe_key(path, None, &installed).unwrap();
        assert_eq!(
            probe::probe_key(path, None, &installed).as_ref(),
            Some(&key)
        );
        // The linker is no longer found.
        assert_ne!(probe::probe_key(path, None, &[]).as_ref(), Some(&key));
        assert_ne!(
            probe::probe_key(path, Some("/usr/libexec/mold".as_ref()), &installed).as_ref(),
            Some(&key)
        );
        // `cc` is replaced or touched.
        let touch = |file: &Path| {
            let when = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000);
            std::fs::File::options()
                .write(true)
                .open(file)
                .unwrap()
                .set_modified(when)
                .unwrap();
        };
        touch(&cc);
        let touched = probe::probe_key(path, None, &installed).unwrap();
        assert_ne!(touched, key);
        touch(&mold);
        assert_ne!(probe::probe_key(path, None, &installed).unwrap(), touched);
        std::fs::remove_file(&cc).unwrap();
        assert_eq!(probe::probe_key(path, None, &installed), None);
    }

    #[test]
    fn linker_threads_apply_to_mold_and_lld() {
        assert_eq!(thread_args("mold", None), Ok(None));
        assert_eq!(thread_args("mold", Some(" ")), Ok(None));
        assert_eq!(
            thread_args("mold", Some("1")),
            Ok(Some("-Wl,--thread-count=1".into()))
        );
        assert_eq!(
            thread_args("lld", Some("4")),
            Ok(Some("-Wl,--threads=4".into()))
        );
        assert!(thread_args("mold", Some("0")).is_err());
        assert!(thread_args("mold", Some("many")).is_err());
    }

    fn fake_engine(module: &'static str, symbol_prefix: &'static str) -> Engine {
        Engine {
            module,
            library: "libplenty_fake_v1.so",
            notices: "fake-notices",
            symbol_prefix,
            environment: "PLENTY_FAKE_ENGINE",
            option: |_| None,
            description: "a fake engine",
            install: "",
        }
    }

    /// A second engine needs only a table entry: reachability is per engine,
    /// and an unused facade function does not require its engine.
    #[test]
    fn only_reached_engines_are_linked() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("native.plentyi"),
            "extern def used() -> i64 = \"plfa_v1_used\"\n\
             extern def unused() -> i64 = \"plfb_v1_unused\"\n\
             pub def first() -> i64:\n    used()\n\
             pub def second() -> i64:\n    unused()\n",
        )
        .unwrap();
        let source = temp.path().join("main.plenty");
        std::fs::write(
            &source,
            "import native\ndef main() -> ():\n    x = native.first()\n",
        )
        .unwrap();
        let object = temp.path().join("main.o");
        crate::compile_file_to_object(&source, &object, None).unwrap();
        let engines = [
            fake_engine("std.a", "plfa_v1_"),
            fake_engine("std.b", "plfb_v1_"),
        ];
        let bytes = std::fs::read(&object).unwrap();
        let file = object::File::parse(bytes.as_slice()).unwrap();
        let reached: Vec<_> = reached_engines(&file, &engines, &EngineRoots::default())
            .unwrap()
            .into_iter()
            .map(|engine| engine.module)
            .collect();
        assert_eq!(reached, ["std.a"]);
        assert!(
            reached_engines(&file, ENGINES, &EngineRoots::default())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn unused_standard_engine_imports_emit_no_foreign_symbols() {
        use object::{Object, ObjectSymbol};
        let root = tempfile::tempdir().unwrap();
        for (module, prefix) in [("dataframe", "pldf_v1_"), ("linalg", "plla_v1_")] {
            let source = root.path().join("main.plenty");
            std::fs::write(
                &source,
                format!("import std.{module}\ndef main() -> ():\n    pass\n"),
            )
            .unwrap();
            for optimize in [false, true] {
                let path = root.path().join("program.o");
                crate::compile_file_to_object_with_options(
                    &source,
                    &path,
                    None,
                    &CompileOptions {
                        optimize,
                        ..Default::default()
                    },
                )
                .unwrap();
                let bytes = std::fs::read(path).unwrap();
                let object = object::File::parse(bytes.as_slice()).unwrap();
                let imports: Vec<_> = object
                    .symbols()
                    .filter(|symbol| symbol.is_undefined())
                    .filter_map(|symbol| symbol.name().ok())
                    .filter(|name| name.trim_start_matches('_').starts_with(prefix))
                    .collect();
                // COFF resolves even unused undefined symbols. Linker garbage
                // collection alone cannot satisfy the optional-engine contract.
                assert!(
                    imports.is_empty(),
                    "{module}, optimize={optimize}: {imports:?}"
                );
            }
        }
    }

    #[test]
    fn engine_reachability_follows_native_linker_atoms() {
        use cranelift_codegen::ir::{AbiParam, InstBuilder, types};
        use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
        use cranelift_module::{Linkage, Module};
        for target in crate::target::NATIVE_TARGETS {
            let isa =
                crate::codegen::baseline_isa(target.triple, "backtracking", "none", false).unwrap();
            let mut builder = cranelift_object::ObjectBuilder::new(
                isa,
                "engine-atoms",
                cranelift_module::default_libcall_names(),
            )
            .unwrap();
            builder.per_function_section(true);
            let mut module = cranelift_object::ObjectModule::new(builder);
            let mut signature = module.make_signature();
            signature.returns.push(AbiParam::new(types::I64));
            let used = module
                .declare_function("pldf_v1_used", Linkage::Import, &signature)
                .unwrap();
            let unused = module
                .declare_function("plla_v1_unused", Linkage::Import, &signature)
                .unwrap();
            let first = module
                .declare_function("first", Linkage::Local, &signature)
                .unwrap();
            let second = module
                .declare_function("second", Linkage::Local, &signature)
                .unwrap();
            let main = module
                .declare_function("plenty_main", Linkage::Export, &signature)
                .unwrap();
            for (caller, callee) in [(first, used), (second, unused), (main, first)] {
                let mut context = module.make_context();
                context.func.signature = signature.clone();
                let reference = module.declare_func_in_func(callee, &mut context.func);
                let mut scratch = FunctionBuilderContext::new();
                let mut body = FunctionBuilder::new(&mut context.func, &mut scratch);
                let block = body.create_block();
                body.switch_to_block(block);
                body.seal_block(block);
                let call = body.ins().call(reference, &[]);
                let result = body.inst_results(call)[0];
                body.ins().return_(&[result]);
                body.finalize(crate::codegen::FRONTEND);
                module.define_function(caller, &mut context).unwrap();
            }
            let bytes = module.finish().emit().unwrap();
            let engines = [
                fake_engine("std.a", "pldf_v1_"),
                fake_engine("std.b", "plla_v1_"),
            ];
            let file = object::File::parse(bytes.as_slice()).unwrap();
            let reached: Vec<_> = reached_engines(&file, &engines, &EngineRoots::default())
                .unwrap()
                .into_iter()
                .map(|engine| engine.module)
                .collect();
            assert_eq!(reached, ["std.a"], "{}", target.triple);

            // Exercise the production pre-link boundary with emitted objects,
            // without executing foreign tools or installing a fake engine.
            let temp = tempfile::tempdir().unwrap();
            let input = temp.path().join("app.o");
            let output = temp.path().join("app");
            std::fs::write(&input, &bytes).unwrap();
            let options = CompileOptions {
                executable_exports: Some("app".into()),
                dataframe_engine: Some(temp.path().join("missing")),
                ..Default::default()
            };
            let error = engine_link_args(&input, &options, None, &output)
                .err()
                .unwrap()
                .to_string();
            if target.triple.ends_with("-windows-msvc") || target.triple.ends_with("-apple-darwin")
            {
                assert!(error.contains("std.dataframe engine sidecar"), "{error}");
            } else {
                assert!(error.contains("std.dataframe requires"), "{error}");
            }
            assert!(!output.exists());
        }
    }

    #[test]
    fn engine_prefixes_and_libraries_are_distinct() {
        for (i, a) in ENGINES.iter().enumerate() {
            assert!(
                a.library.starts_with("libplenty_") && a.library.ends_with(".so")
                    || a.library == "plenty_dataframe_v1.dll"
                    || a.library == "libplenty_dataframe_v1.dylib"
            );
            for b in &ENGINES[i + 1..] {
                assert!(!a.symbol_prefix.starts_with(b.symbol_prefix));
                assert!(!b.symbol_prefix.starts_with(a.symbol_prefix));
                assert_ne!(a.library, b.library);
                assert_ne!(a.environment, b.environment);
            }
        }
    }

    #[test]
    fn invalid_macos_engine_explains_how_to_rebuild_it() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("custom-engine.dylib");
        std::fs::write(&path, b"invalid Mach-O").unwrap();
        let error = ENGINES[0].validate_macho(&path).unwrap_err().to_string();
        assert!(error.contains("invalid std.dataframe engine"), "{error}");
        assert!(error.contains("custom-engine.dylib"), "{error}");
        assert!(
            error.contains(
                "python3 scripts/build_native_engine.py dataframe --out COMPILER_DIRECTORY",
            ),
            "{error}"
        );
    }
}
