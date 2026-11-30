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

/// The bundled archive is needed only if linking runs. Its bytes are already
/// covered by the compiler identity used by the executable cache.
pub(crate) enum RuntimeInput<'a> {
    Existing(&'a Path),
    Bundled(&'a Path),
}

impl RuntimeInput<'_> {
    fn path(&self) -> &Path {
        match self {
            Self::Existing(path) | Self::Bundled(path) => path,
        }
    }

    fn prepare(&self) -> std::io::Result<()> {
        if let Self::Bundled(path) = self {
            std::fs::write(path, crate::codegen::RUNTIME_ARCHIVE)?;
        }
        Ok(())
    }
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
    /// Reuse the linked executable for a single-file compile-and-run request.
    /// The CLI enables this; explicit build outputs still link normally.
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

    pub(crate) fn automatic_linker(&self) -> Option<&'static str> {
        if !cfg!(target_os = "linux")
            || !self.auto_linker
            || self.linker != Path::new("cc")
            || !self.link_args.is_empty()
        {
            return None;
        }
        static LINKER: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
        *LINKER.get_or_init(|| detect_linker(self.cache.directory().as_deref()))
    }
}

/// Automatic linker candidates, in order of preference.
const LINKERS: [&str; 2] = ["mold", "lld"];
/// The directory below the cache directory holding probe results (issue
/// #410), one file per toolchain state, named by its key.
const PROBE_DIRECTORY: &str = "linker-probe";
const PROBE_HEADER: &str = "plenty linker probe 1";
/// Records kept, newest first. Tests with fake toolchains add records to the
/// shared cache directory; an evicted record costs one probe.
const PROBE_RECORDS: usize = 64;

/// Choose the automatic linker, reusing a probe recorded in the cache
/// directory `cache` by an earlier process for the same toolchain. Without a
/// usable cache directory every process probes once.
fn detect_linker(cache: Option<&Path>) -> Option<&'static str> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let installed: Vec<(&'static str, PathBuf)> = LINKERS
        .into_iter()
        .filter_map(|name| find_on_path(&path, &format!("ld.{name}")).map(|found| (name, found)))
        .collect();
    if installed.is_empty() {
        return None;
    }
    let record = cache.and_then(|dir| {
        let key = probe_key(
            &path,
            std::env::var_os("COMPILER_PATH").as_deref(),
            &installed,
        )?;
        Some((dir.join(PROBE_DIRECTORY), key))
    });
    if let Some((directory, key)) = &record
        && let Some(found) = read_probe(directory, key)
    {
        return found;
    }
    // A name on PATH alone is insufficient: the driver might not support
    // -fuse-ld, or its tool search may find a broken linker.
    let found = installed.iter().map(|(name, _)| *name).find(|name| {
        Command::new("cc")
            .arg(format!("-fuse-ld={name}"))
            .args(["-Wl,--version", "-o", "/dev/null"])
            .output()
            .is_ok_and(|output| output.status.success())
    });
    if let Some((directory, key)) = &record {
        // Failing to record the result only costs the next process a probe.
        let _ = write_probe(directory, key, found);
    }
    found
}

/// What the probe's outcome depends on: the search paths, and the identity
/// (resolved path, size, modification time) of `cc` and of each candidate
/// linker found on `PATH`. Installing, removing or upgrading any of them
/// changes the key. `None` when `cc` is not on `PATH`.
fn probe_key(
    path: &std::ffi::OsStr,
    compiler_path: Option<&std::ffi::OsStr>,
    installed: &[(&str, PathBuf)],
) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let mut field = |bytes: &[u8]| {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    };
    field(PROBE_HEADER.as_bytes());
    field(path.as_encoded_bytes());
    field(compiler_path.unwrap_or_default().as_encoded_bytes());
    let cc = find_on_path(path, "cc")?;
    for (name, file) in std::iter::once(("cc", &cc)).chain(installed.iter().map(|(n, f)| (*n, f))) {
        let resolved = std::fs::canonicalize(file).ok()?;
        let metadata = std::fs::metadata(&resolved).ok()?;
        let modified = metadata
            .modified()
            .ok()?
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .ok()?;
        field(name.as_bytes());
        field(file.as_os_str().as_encoded_bytes());
        field(resolved.as_os_str().as_encoded_bytes());
        field(&metadata.len().to_le_bytes());
        field(&modified.as_nanos().to_le_bytes());
    }
    Some(crate::hash_hex::encode(&hash.finalize()))
}

/// The choice recorded for `key`: `Some(None)` records that no candidate
/// works. `None` when nothing is recorded.
fn read_probe(directory: &Path, key: &str) -> Option<Option<&'static str>> {
    let text = std::fs::read_to_string(directory.join(key)).ok()?;
    let mut lines = text.lines();
    if lines.next()? != PROBE_HEADER {
        return None;
    }
    match lines.next()? {
        "none" => Some(None),
        chosen => LINKERS.into_iter().find(|name| *name == chosen).map(Some),
    }
}

/// Written to a temporary name and renamed, like cache entries, so a
/// concurrent reader sees a whole record or none. Then the oldest records
/// beyond [`PROBE_RECORDS`] are removed.
fn write_probe(directory: &Path, key: &str, found: Option<&str>) -> std::io::Result<()> {
    std::fs::create_dir_all(directory)?;
    let temporary = directory.join(format!(".{key}.{}.tmp", std::process::id()));
    std::fs::write(
        &temporary,
        format!("{PROBE_HEADER}\n{}\n", found.unwrap_or("none")),
    )?;
    std::fs::rename(&temporary, directory.join(key)).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })?;
    let mut records: Vec<_> = std::fs::read_dir(directory)?
        .flatten()
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, entry.path()))
        })
        .collect();
    if records.len() > PROBE_RECORDS {
        records.sort_by_key(|record| std::cmp::Reverse(record.0));
        for (_, path) in &records[PROBE_RECORDS..] {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(())
}

/// The first executable `name` on `path`, as command lookup finds it.
fn find_on_path(path: &std::ffi::OsStr, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|candidate| executable(candidate))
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

fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    path.is_file()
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
    let mut command = linker_command(options);
    let msvc = native_target().ends_with("-windows-msvc");
    if let Some(linker) = options.automatic_linker() {
        command.arg(format!("-fuse-ld={linker}"));
        let threads = std::env::var("PLENTY_LINKER_THREADS").ok();
        if let Some(arg) = thread_args(linker, threads.as_deref())? {
            command.arg(arg);
        }
    }
    command
        .arg(object)
        .arg(runtime.path())
        .args(extra_args)
        .args(&options.link_args)
        .args(trailing_args)
        .args(&engines)
        .args(native_args.split_whitespace());
    // Last before `-o`, so wrapper drivers still see the inputs first.
    if msvc {
        command.args(["/NOLOGO", "/SUBSYSTEM:CONSOLE", "/OPT:REF"]);
        let mut argument = OsString::from("/OUT:");
        argument.push(output);
        command.arg(argument);
    } else {
        if cfg!(target_os = "macos") {
            command.arg("-Wl,-dead_strip");
        }
        if options.strip {
            command.arg(if cfg!(target_os = "macos") {
                "-Wl,-S,-x"
            } else {
                "-Wl,--strip-all"
            });
        }
        command.arg("-o").arg(output);
    }
    let mut executable_cache =
        crate::cache::Executable::new(options, &command, object, runtime.path(), &engines);
    if let Some(cache) = &executable_cache {
        if cache.load(output) {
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
        if cache.supported() {
            command
                .arg("-Xlinker")
                .arg("--dependency-file")
                .arg("-Xlinker")
                .arg(cache.dependencies());
        } else {
            executable_cache = None;
        }
    }
    if options.verbose {
        eprintln!("link: {command:?}");
    }
    runtime.prepare()?;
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
        format!(
            "failed to invoke linker driver `{}`: {error}{hint}",
            options.linker.display()
        )
    })?;
    if !result.status.success() {
        return Err(format!(
            "linker driver `{}` failed ({}); command: {command:?}\n{}{}",
            options.linker.display(),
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
        cache.store(output);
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
        install: "Linux, macOS and Windows release archives ship it in bin/ beside the compiler; from a source checkout, build it with python3 scripts/build_dataframe_engine.py --out COMPILER_DIRECTORY",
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
        assert!(!executable(temp.path()));
        let candidate = temp.path().join("ld.mold");
        assert!(!executable(&candidate));
        std::fs::write(&candidate, "fixture").unwrap();
        std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!executable(&candidate));
        std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(executable(&candidate));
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
        let key = probe_key(path, None, &installed).unwrap();
        assert_eq!(probe_key(path, None, &installed).as_ref(), Some(&key));
        // The linker is no longer found.
        assert_ne!(probe_key(path, None, &[]).as_ref(), Some(&key));
        assert_ne!(
            probe_key(path, Some("/usr/libexec/mold".as_ref()), &installed).as_ref(),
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
        let touched = probe_key(path, None, &installed).unwrap();
        assert_ne!(touched, key);
        touch(&mold);
        assert_ne!(probe_key(path, None, &installed).unwrap(), touched);
        std::fs::remove_file(&cc).unwrap();
        assert_eq!(probe_key(path, None, &installed), None);
    }

    #[test]
    fn probe_records_are_reused_only_for_their_key() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join("cache").join(PROBE_DIRECTORY);
        assert_eq!(read_probe(&directory, "a"), None);
        write_probe(&directory, "a", Some("mold")).unwrap();
        assert_eq!(read_probe(&directory, "a"), Some(Some("mold")));
        // A stale key misses, so the caller probes again.
        assert_eq!(read_probe(&directory, "b"), None);
        write_probe(&directory, "b", None).unwrap();
        assert_eq!(read_probe(&directory, "b"), Some(None));
        assert_eq!(read_probe(&directory, "a"), Some(Some("mold")));
        std::fs::write(directory.join("b"), format!("{PROBE_HEADER}\nbfd\n")).unwrap();
        assert_eq!(read_probe(&directory, "b"), None);
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
    }

    #[test]
    fn probe_records_are_bounded() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join(PROBE_DIRECTORY);
        for i in 0..PROBE_RECORDS + 5 {
            let key = format!("key{i}");
            write_probe(&directory, &key, Some("lld")).unwrap();
            // Distinct ages, in write order, whatever the clock's resolution.
            let when = std::time::SystemTime::UNIX_EPOCH
                + std::time::Duration::from_secs(1_000_000 + i as u64);
            std::fs::File::options()
                .write(true)
                .open(directory.join(&key))
                .unwrap()
                .set_modified(when)
                .unwrap();
        }
        assert_eq!(
            std::fs::read_dir(&directory).unwrap().count(),
            PROBE_RECORDS
        );
        assert_eq!(read_probe(&directory, "key4"), None);
        assert_eq!(read_probe(&directory, "key5"), Some(Some("lld")));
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
            error.contains("python3 scripts/build_dataframe_engine.py --out COMPILER_DIRECTORY"),
            "{error}"
        );
    }
}
