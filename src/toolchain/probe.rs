//! Automatic linker discovery, `cc -###` direct-link replay, and cached GCC
//! search-directory metadata.
//!
//! Probing runs at most once per toolchain state and is recorded under
//! `CACHE_DIR/linker-probe/`. On Linux with a native `gcc` or `clang` driver
//! and `ld.mold` or `ld.lld`, Plenty parses `cc -###` once to capture the
//! driver's startup objects, library search paths and default flags, then
//! invokes the linker directly to skip `cc` -> `collect2` -> LTO plugin startup
//! (~3.5 ms/link). Wrappers, custom drivers, explicit `--link-arg`s, shared
//! libraries, toolchain redirection environment variables, custom GCC specs, and
//! any unrecognized flags fall back to `cc`.
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

/// Automatic linker candidates, in order of preference.
pub(crate) const LINKERS: [&str; 2] = ["mold", "lld"];
/// The directory below the cache directory holding probe results (issue #410),
/// one file per toolchain state, named by its key.
pub(crate) const PROBE_DIRECTORY: &str = "linker-probe";
const PROBE_HEADER: &str = "plenty linker probe 3";
/// Records kept, newest first. Tests with fake toolchains add records to the
/// shared cache directory; an evicted record costs one probe.
const PROBE_RECORDS: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LinkerProbe {
    pub(crate) linker: Option<&'static str>,
    pub(crate) direct: Option<DirectLinkTemplate>,
    pub(crate) gcc_search_dirs: Option<GccSearchDirs>,
    /// Cached `--dependency-file` probe, bound to the exact canonical linker
    /// binary and metadata stamp that were probed.
    pub(crate) depfile: Option<DepfileProbe>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DepfileProbe {
    pub(crate) linker: PathBuf,
    pub(crate) len: u64,
    pub(crate) mtime: u128,
    pub(crate) supported: bool,
}

impl DepfileProbe {
    pub(crate) fn matches(&self, selected: &Path) -> bool {
        let Ok(resolved) = selected.canonicalize() else {
            return false;
        };
        resolved == self.linker
            && file_stamp(&resolved)
                .is_some_and(|(len, mtime)| len == self.len && mtime == self.mtime)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DirectLinkTemplate {
    pub(crate) linker: PathBuf,
    pub(crate) prefix: Vec<String>,
    pub(crate) suffix: Vec<String>,
    /// Tracked toolchain files (Clang `.cfg` files and absolute startup objects
    /// referenced by `prefix`/`suffix`) whose size and mtime must still match.
    pub(crate) stamps: Vec<(PathBuf, u64, u128)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GccSearchDirs {
    pub(crate) programs: Vec<PathBuf>,
    pub(crate) libraries: Vec<PathBuf>,
}

/// Environment variables that alter driver tool/library discovery or inject
/// arbitrary runtime behavior; when set, probe caching and direct replay are
/// bypassed so tainted driver output is neither reused nor published.
const REDIRECT_ENV_VARS: [&str; 5] = [
    "GCC_EXEC_PREFIX",
    "LIBRARY_PATH",
    "LD_PRELOAD",
    "LD_AUDIT",
    "CCC_OVERRIDE_OPTIONS",
];

fn env_redirects_driver() -> bool {
    if REDIRECT_ENV_VARS
        .iter()
        .any(|var| std::env::var_os(var).is_some_and(|v| !v.is_empty()))
    {
        return true;
    }
    // Relative COMPILER_PATH entries depend on cwd, which is outside probe_key.
    if let Some(cp) = std::env::var_os("COMPILER_PATH").filter(|v| !v.is_empty())
        && std::env::split_paths(&cp).any(|dir| !dir.is_absolute())
    {
        return true;
    }
    false
}

impl DirectLinkTemplate {
    fn stamps_current(&self) -> bool {
        self.stamps.iter().all(|(path, len, mtime)| {
            file_stamp(path)
                .is_some_and(|(cur_len, cur_mtime)| cur_len == *len && cur_mtime == *mtime)
        })
    }

    /// Build a direct linker command matching `cc`, or `None` to fall back to `cc`.
    pub(crate) fn build_command(
        &self,
        linker_name: &str,
        gcc_search_dirs: Option<&GccSearchDirs>,
        output: &Path,
        driver_args: &[OsString],
    ) -> Option<Command> {
        if !cfg!(target_os = "linux") || env_redirects_driver() {
            return None;
        }
        let path_env = std::env::var_os("PATH").unwrap_or_default();
        let tool = format!("ld.{linker_name}");
        // Verify private GCC tool directories still contain no wrappers, no
        // real-ld/collect-ld override, no custom specs file, and that the
        // selected linker still resolves to the probed native binary.
        let resolved = if let Some(dirs) = gcc_search_dirs {
            let mut search = Vec::new();
            if let Some(cp) = std::env::var_os("COMPILER_PATH").filter(|v| !v.is_empty()) {
                search.extend(std::env::split_paths(&cp));
            }
            search.extend(dirs.programs.iter().cloned());
            for dir in &search {
                if !private_tools_native(dir) || dir.join("specs").exists() {
                    return None;
                }
                if dir.join("real-ld").exists() || dir.join("collect-ld").exists() {
                    return None;
                }
            }
            for dir in &dirs.libraries {
                if dir.join("specs").exists() {
                    return None;
                }
            }
            resolve_in_dirs(&search, &path_env, &tool)?
        } else {
            self.linker.clone()
        };
        if resolved != self.linker || !self.linker.is_absolute() || !native_elf(&self.linker) {
            return None;
        }
        let translated = translate_driver_args(driver_args)?;
        let mut command = Command::new(&self.linker);
        command.args(&self.prefix);
        command.arg("-o").arg(output);
        command.args(&translated);
        command.args(&self.suffix);
        Some(command)
    }
}

/// Choose the automatic linker and probe direct-link replay / GCC search dirs,
/// reusing a probe recorded in `cache` by an earlier process for the same
/// toolchain. Without a usable cache directory every process probes once.
pub(crate) fn detect_linker(cache: Option<&Path>) -> LinkerProbe {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let installed: Vec<(&'static str, PathBuf)> = LINKERS
        .into_iter()
        .filter_map(|name| find_on_path(&path, &format!("ld.{name}")).map(|found| (name, found)))
        .collect();
    // Never read or write shared probe records when toolchain-redirection
    // variables are set: tainted `-###` / `-print-search-dirs` output would
    // poison clean builds sharing the same cache directory.
    if env_redirects_driver() {
        let chosen = probe_chosen_linker(&installed);
        return LinkerProbe {
            linker: chosen,
            direct: None,
            gcc_search_dirs: None,
            depfile: None,
        };
    }
    let cc = find_on_path(&path, "cc");
    let cc_is_gcc = cc.as_deref().is_some_and(gcc_driver);
    let cc_is_known_driver = cc_is_gcc || cc.as_deref().is_some_and(clang_driver);
    if installed.is_empty() && !cc_is_gcc {
        return LinkerProbe::default();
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
    let chosen = probe_chosen_linker(&installed);
    // Only probe `-###` / `-print-search-dirs` on recognized native GCC/Clang
    // drivers: shell wrappers and ELF masquerades (`ccache`, `sccache`, etc.)
    // must never be bypassed by direct replay.
    let gcc_search_dirs = cc
        .as_deref()
        .filter(|_| cc_is_gcc)
        .and_then(probe_gcc_search_dirs);
    let direct = if cc_is_known_driver && let (Some(driver), Some(name)) = (cc.as_deref(), chosen) {
        probe_direct_link(driver, name, &path)
    } else {
        None
    };
    let depfile = if cc_is_gcc && let Some(dirs) = &gcc_search_dirs {
        let tool = chosen.map_or_else(|| "ld".to_owned(), |name| format!("ld.{name}"));
        resolve_in_dirs(&dirs.programs, &path, &tool)
            .filter(|linker| native_elf(linker))
            .and_then(|linker| {
                let resolved = linker.canonicalize().ok()?;
                let (len, mtime) = file_stamp(&resolved)?;
                // Invoke the symlink path (e.g. `ld.lld`), not the canonical
                // target (`lld`): multi-flavor drivers dispatch on `argv[0]`.
                let supported = probe_depfile_support(&linker);
                Some(DepfileProbe {
                    linker: resolved,
                    len,
                    mtime,
                    supported,
                })
            })
    } else {
        None
    };
    let probe = LinkerProbe {
        linker: chosen,
        direct,
        gcc_search_dirs,
        depfile,
    };
    if let Some((directory, key)) = &record {
        // Failing to record the result only costs the next process a probe.
        let _ = write_probe(directory, key, &probe);
    }
    probe
}

fn probe_chosen_linker(installed: &[(&'static str, PathBuf)]) -> Option<&'static str> {
    // A name on PATH alone is insufficient: the driver might not support
    // -fuse-ld, or its tool search may find a broken linker.
    installed.iter().map(|(name, _)| *name).find(|name| {
        Command::new("cc")
            .arg(format!("-fuse-ld={name}"))
            .args(["-Wl,--version", "-o", "/dev/null"])
            .output()
            .is_ok_and(|output| output.status.success())
    })
}

pub(crate) fn probe_depfile_support(linker: &Path) -> bool {
    Command::new(linker)
        .arg("--help")
        .output()
        .is_ok_and(|output| {
            output.status.success()
                && String::from_utf8_lossy(&output.stdout).contains("--dependency-file")
        })
}

pub(crate) fn probe_gcc_search_dirs(driver: &Path) -> Option<GccSearchDirs> {
    let output = Command::new(driver)
        .arg("-print-search-dirs")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_gcc_search_dirs(std::str::from_utf8(&output.stdout).ok()?)
}

fn parse_gcc_search_dirs(text: &str) -> Option<GccSearchDirs> {
    let mut programs = Vec::new();
    let mut libraries = Vec::new();
    let mut saw_libraries = false;
    for line in text.lines() {
        if let Some((kind, dirs)) = line.split_once(": =") {
            match kind {
                "programs" => programs.extend(std::env::split_paths(dirs)),
                "libraries" => {
                    saw_libraries = true;
                    libraries.extend(std::env::split_paths(dirs));
                }
                _ => {}
            }
        }
    }
    saw_libraries.then_some(GccSearchDirs {
        programs,
        libraries,
    })
}

fn probe_direct_link(
    driver: &Path,
    linker_name: &str,
    path_env: &OsStr,
) -> Option<DirectLinkTemplate> {
    let temp = tempfile::tempdir().ok()?;
    let sentinel_in = temp.path().join("plenty_probe_input.o");
    let sentinel_out = temp.path().join("plenty_probe_output");
    // Clang's -### validates that input files exist before printing the link step.
    std::fs::write(&sentinel_in, []).ok()?;
    let output = Command::new(driver)
        .arg(format!("-fuse-ld={linker_name}"))
        .arg("-###")
        .arg(&sentinel_in)
        .arg("-o")
        .arg(&sentinel_out)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stderr = std::str::from_utf8(&output.stderr).ok()?;
    let root = temp.path().to_str()?;
    parse_cc_triple_hash(
        stderr,
        linker_name,
        sentinel_in.to_str()?,
        sentinel_out.to_str()?,
        root,
        path_env,
        native_elf,
    )
}

fn parse_cc_triple_hash(
    stderr: &str,
    expected_linker: &str,
    sentinel_in: &str,
    sentinel_out: &str,
    temp_root: &str,
    path_env: &OsStr,
    is_native_elf: impl Fn(&Path) -> bool,
) -> Option<DirectLinkTemplate> {
    let mut compiler_path: Option<Vec<PathBuf>> = None;
    let mut stamps = Vec::new();
    let mut link_argv: Option<Vec<String>> = None;
    for line in stderr.lines() {
        // Custom GCC specs files can alter link behavior outside built-in specs.
        if line.starts_with("Reading specs from ") {
            return None;
        }
        if let Some(dirs) = line.strip_prefix("COMPILER_PATH=") {
            compiler_path = Some(std::env::split_paths(dirs).collect());
            continue;
        }
        if let Some(cfg) = line.strip_prefix("Configuration file: ") {
            let path = PathBuf::from(cfg.trim());
            let (len, mtime) = file_stamp(&path)?;
            stamps.push((path, len, mtime));
            continue;
        }
        if !line.starts_with(' ') {
            continue;
        }
        let Some(tokens) = tokenize_driver_line(line) else {
            continue;
        };
        if tokens.iter().any(|t| t == sentinel_in)
            && tokens
                .windows(2)
                .any(|w| w[0] == "-o" && w[1] == sentinel_out)
        {
            if link_argv.is_some() {
                return None;
            }
            link_argv = Some(tokens);
        }
    }
    let argv = link_argv?;
    let program = Path::new(argv.first()?);
    let program_name = program.file_name()?.to_str()?;
    let expected_tool = format!("ld.{expected_linker}");
    let expected_fuse = format!("-fuse-ld={expected_linker}");
    let is_collect2 = program_name == "collect2";
    let linker = if is_collect2 {
        // Reject collect2 wrapper scripts and private real-ld/collect-ld overrides.
        if !program.is_absolute() || !is_native_elf(program) {
            return None;
        }
        if !argv[1..].iter().any(|arg| arg == &expected_fuse) {
            return None;
        }
        let search_dirs = compiler_path.as_deref().unwrap_or(&[]);
        if search_dirs.iter().any(|dir| {
            !dir.is_absolute() || dir.join("real-ld").exists() || dir.join("collect-ld").exists()
        }) {
            return None;
        }
        resolve_in_dirs(search_dirs, path_env, &expected_tool)?
    } else if program_name == expected_tool {
        if program.is_absolute() {
            program.to_path_buf()
        } else {
            find_on_path(path_env, program_name)?
        }
    } else {
        return None;
    };
    if !linker.is_absolute() || !is_native_elf(&linker) {
        return None;
    }
    let mut prefix = Vec::new();
    let mut suffix = Vec::new();
    let mut seen_input = false;
    let mut seen_output = false;
    let mut index = 1;
    while index < argv.len() {
        let arg = &argv[index];
        if arg == "-plugin" {
            // Skip GCC's LTO plugin and its path argument: Plenty objects and
            // stripped runtime archives carry no GCC LTO bytecode.
            if index + 1 >= argv.len() {
                return None;
            }
            index += 2;
            continue;
        }
        if arg.starts_with("-plugin-opt=") || arg.starts_with("-fuse-ld=") {
            index += 1;
            continue;
        }
        // Reject unrecognized collect2-only flags rather than passing them to ld.
        if is_collect2
            && (arg.starts_with("-plugin")
                || arg.starts_with("-f")
                || arg == "-debug"
                || arg == "-save-temps")
        {
            return None;
        }
        if arg == "-o" && argv.get(index + 1).map(String::as_str) == Some(sentinel_out) {
            if seen_output {
                return None;
            }
            seen_output = true;
            index += 2;
            continue;
        }
        if arg == sentinel_in {
            if seen_input {
                return None;
            }
            seen_input = true;
            index += 1;
            continue;
        }
        // Reject any driver-synthesized temporary path (such as response files).
        if arg.contains(temp_root) {
            return None;
        }
        if seen_input {
            suffix.push(arg.clone());
        } else {
            prefix.push(arg.clone());
        }
        index += 1;
    }
    if !seen_input || !seen_output {
        return None;
    }
    // Stamp startup objects and other absolute files referenced by the template
    // (such as GCC's versioned crtbegin.o/crtend.o used by Clang on Linux) so
    // an OS compiler upgrade automatically invalidates the cached template.
    for arg in prefix.iter().chain(suffix.iter()) {
        if arg.starts_with('/') {
            let path = PathBuf::from(arg);
            if path.is_file()
                && let Some((len, mtime)) = file_stamp(&path)
                && !stamps.iter().any(|(existing, _, _)| existing == &path)
            {
                stamps.push((path, len, mtime));
            }
        }
    }
    Some(DirectLinkTemplate {
        linker,
        prefix,
        suffix,
        stamps,
    })
}

/// Tokenize one `cc -###` invocation line (unquoted tokens and double-quoted
/// tokens with `\` escapes). Returns `None` on ambiguous or unclosed quoting.
fn tokenize_driver_line(line: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            '"' => {
                in_token = true;
                let mut closed = false;
                while let Some(inner) = chars.next() {
                    match inner {
                        '"' => {
                            closed = true;
                            break;
                        }
                        '\\' => current.push(chars.next()?),
                        other => current.push(other),
                    }
                }
                if !closed {
                    return None;
                }
            }
            '\'' | '`' => return None,
            '\\' => {
                in_token = true;
                current.push(chars.next()?);
            }
            other => {
                in_token = true;
                current.push(other);
            }
        }
    }
    if in_token {
        tokens.push(current);
    }
    (!tokens.is_empty()).then_some(tokens)
}

/// Translate Plenty's `cc` driver arguments into direct ELF linker arguments.
/// Returns `None` on any unrecognized or driver-only flag (such as `-shared`),
/// so the caller falls back to `cc`.
pub(crate) fn translate_driver_args(args: &[OsString]) -> Option<Vec<OsString>> {
    let mut out = Vec::with_capacity(args.len());
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "-Xlinker" {
            out.push(iter.next()?.clone());
            continue;
        }
        if let Some(text) = arg.to_str() {
            if let Some(rest) = text.strip_prefix("-Wl,") {
                if rest.is_empty() || rest.contains('\\') {
                    return None;
                }
                for piece in rest.split(',') {
                    if piece.is_empty() {
                        return None;
                    }
                    out.push(OsString::from(piece));
                }
                continue;
            }
            if text.starts_with("-l") && text.len() > 2 {
                out.push(arg.clone());
                continue;
            }
            if text.starts_with("-L") && text.len() > 2 {
                out.push(arg.clone());
                continue;
            }
            if text.starts_with('-') {
                return None;
            }
            out.push(arg.clone());
        } else if !arg.as_encoded_bytes().starts_with(b"-") {
            out.push(arg.clone());
        } else {
            return None;
        }
    }
    Some(out)
}

/// What the probe's outcome depends on: the search paths, and the identity
/// (resolved path, size, modification time) of `cc` and of each candidate
/// linker found on `PATH`. Installing, removing or upgrading any of them
/// changes the key. `None` when `cc` is not on `PATH`.
pub(crate) fn probe_key(
    path: &OsStr,
    compiler_path: Option<&OsStr>,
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
        let (len, modified) = file_stamp(&resolved)?;
        field(name.as_bytes());
        field(file.as_os_str().as_encoded_bytes());
        field(resolved.as_os_str().as_encoded_bytes());
        field(&len.to_le_bytes());
        field(&modified.to_le_bytes());
    }
    Some(crate::hash_hex::encode(&hash.finalize()))
}

pub(crate) fn file_stamp(path: &Path) -> Option<(u64, u128)> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata
        .modified()
        .ok()?
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .ok()?;
    Some((metadata.len(), modified.as_nanos()))
}

type SerializedTemplate = (String, Vec<String>, Vec<String>, Vec<(String, u64, u128)>);
type SerializedSearchDirs = (Vec<String>, Vec<String>);
type SerializedDepfile = (String, u64, u128, bool);
type ProbeRecord = (
    String,
    Option<String>,
    Option<SerializedTemplate>,
    Option<SerializedSearchDirs>,
    Option<SerializedDepfile>,
);

fn read_probe(directory: &Path, key: &str) -> Option<LinkerProbe> {
    let bytes = std::fs::read(directory.join(key)).ok()?;
    let (header, chosen, direct, search_dirs, depfile): ProbeRecord =
        serde_json::from_slice(&bytes).ok()?;
    if header != PROBE_HEADER {
        return None;
    }
    let linker = match chosen {
        None => None,
        Some(name) => Some(LINKERS.into_iter().find(|candidate| *candidate == name)?),
    };
    let direct = match direct {
        None => None,
        Some((linker_path, prefix, suffix, stamps)) => {
            let template = DirectLinkTemplate {
                linker: PathBuf::from(linker_path),
                prefix,
                suffix,
                stamps: stamps
                    .into_iter()
                    .map(|(p, l, m)| (PathBuf::from(p), l, m))
                    .collect(),
            };
            if !template.stamps_current() {
                return None;
            }
            Some(template)
        }
    };
    let gcc_search_dirs = search_dirs.map(|(programs, libraries)| GccSearchDirs {
        programs: programs.into_iter().map(PathBuf::from).collect(),
        libraries: libraries.into_iter().map(PathBuf::from).collect(),
    });
    let depfile = depfile.map(|(linker, len, mtime, supported)| DepfileProbe {
        linker: PathBuf::from(linker),
        len,
        mtime,
        supported,
    });
    Some(LinkerProbe {
        linker,
        direct,
        gcc_search_dirs,
        depfile,
    })
}

fn write_probe(directory: &Path, key: &str, probe: &LinkerProbe) -> std::io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let direct = probe.direct.as_ref().and_then(|template| {
        let stamps = template
            .stamps
            .iter()
            .map(|(p, l, m)| Some((p.to_str()?.to_owned(), *l, *m)))
            .collect::<Option<Vec<_>>>()?;
        Some((
            template.linker.to_str()?.to_owned(),
            template.prefix.clone(),
            template.suffix.clone(),
            stamps,
        ))
    });
    let search_dirs = probe.gcc_search_dirs.as_ref().and_then(|dirs| {
        let programs = dirs
            .programs
            .iter()
            .map(|p| p.to_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        let libraries = dirs
            .libraries
            .iter()
            .map(|p| p.to_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        Some((programs, libraries))
    });
    let depfile = probe
        .depfile
        .as_ref()
        .and_then(|d| Some((d.linker.to_str()?.to_owned(), d.len, d.mtime, d.supported)));
    let record: ProbeRecord = (
        PROBE_HEADER.to_owned(),
        probe.linker.map(str::to_owned),
        direct,
        search_dirs,
        depfile,
    );
    let encoded = serde_json::to_vec(&record).map_err(std::io::Error::other)?;
    std::fs::create_dir_all(directory)?;
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temporary = directory.join(format!(".{key}.{}.{seq}.tmp", std::process::id()));
    let destination = directory.join(key);
    std::fs::write(&temporary, encoded)?;
    std::fs::rename(&temporary, &destination).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })?;
    let mut records: Vec<_> = std::fs::read_dir(directory)?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            if name.as_encoded_bytes().starts_with(b".") {
                return None;
            }
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, entry.path()))
        })
        .collect();
    if records.len() > PROBE_RECORDS {
        records.sort_by_key(|record| std::cmp::Reverse(record.0));
        for (_, path) in &records[PROBE_RECORDS..] {
            if path != &destination {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    Ok(())
}

/// The first executable `name` on `path`, as command lookup finds it.
pub(crate) fn find_on_path(path: &OsStr, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|candidate| executable(candidate))
}

/// Search `dirs` first (such as GCC's `programs` directories), then `path`.
pub(crate) fn resolve_in_dirs(dirs: &[PathBuf], path: &OsStr, name: &str) -> Option<PathBuf> {
    dirs.iter()
        .map(|dir| dir.join(name))
        .find(|candidate| executable(candidate))
        .or_else(|| find_on_path(path, name))
}

pub(crate) fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    path.is_file()
}

pub(crate) fn native_elf(path: &Path) -> bool {
    use std::io::Read;
    let mut magic = [0; 4];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .is_ok()
        && magic == *b"\x7fELF"
}

fn driver_has_token(path: &Path, expected: &str) -> bool {
    let Some(name) = path.canonicalize().ok().and_then(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
    }) else {
        return false;
    };
    name.split('-').any(|part| part == expected) && native_elf(path)
}

pub(crate) fn gcc_driver(path: &Path) -> bool {
    driver_has_token(path, "gcc")
}

pub(crate) fn clang_driver(path: &Path) -> bool {
    driver_has_token(path, "clang")
}

/// Verify no private linker helper in `directory` is a non-native wrapper.
fn private_tools_native(directory: &Path) -> bool {
    for name in [
        "collect2",
        "ld",
        "ld.mold",
        "ld.lld",
        "ld.bfd",
        "ld.gold",
        "real-ld",
        "collect-ld",
    ] {
        let file = directory.join(name);
        match file.try_exists() {
            Ok(true) if !native_elf(&file) => return false,
            Err(_) => return false,
            _ => {}
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn write_fake_elf(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, b"\x7fELF").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn tokenizer_handles_quotes_escapes_and_rejects_ambiguous_syntax() {
        assert_eq!(
            tokenize_driver_line(r#" "/usr/bin/ld.mold" "--hash-style=gnu" -o "/a b/out" "#),
            Some(vec![
                "/usr/bin/ld.mold".into(),
                "--hash-style=gnu".into(),
                "-o".into(),
                "/a b/out".into()
            ])
        );
        assert_eq!(tokenize_driver_line(" /bin/ld 'single'"), None);
        assert_eq!(tokenize_driver_line(" /bin/ld \"unclosed"), None);
        assert_eq!(tokenize_driver_line("   "), None);
    }

    #[test]
    fn driver_arg_translation_handles_linker_flags_and_rejects_driver_flags() {
        let args: Vec<OsString> = [
            "-Wl,--thread-count=1",
            "/tmp/a.o",
            "/tmp/rt.a",
            "-Wl,--gc-sections,--defsym=a=b",
            "-Xlinker",
            "--dependency-file",
            "-Xlinker",
            "/tmp/a.d",
            "-lgcc_s",
            "-L/opt/lib",
            "-Wl,--strip-all",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        assert_eq!(
            translate_driver_args(&args),
            Some(
                [
                    "--thread-count=1",
                    "/tmp/a.o",
                    "/tmp/rt.a",
                    "--gc-sections",
                    "--defsym=a=b",
                    "--dependency-file",
                    "/tmp/a.d",
                    "-lgcc_s",
                    "-L/opt/lib",
                    "--strip-all",
                ]
                .into_iter()
                .map(OsString::from)
                .collect()
            )
        );
        for unsupported in [
            vec![OsString::from("-shared")],
            vec![OsString::from("-static")],
            vec![OsString::from("-pthread")],
            vec![OsString::from("-Wl,")],
            vec![OsString::from("-Wl,--a,,--b")],
            vec![OsString::from("-Xlinker")],
        ] {
            assert_eq!(translate_driver_args(&unsupported), None, "{unsupported:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn parses_gcc_and_clang_triple_hash_and_rejects_wrappers_specs_and_unknown_flags() {
        let temp = tempfile::tempdir().unwrap();
        let bin = temp.path().join("bin");
        let priv_dir = temp.path().join("priv");
        let lib = temp.path().join("lib");
        std::fs::create_dir(&bin).unwrap();
        std::fs::create_dir(&priv_dir).unwrap();
        std::fs::create_dir(&lib).unwrap();
        let mold = bin.join("ld.mold");
        let collect2 = priv_dir.join("collect2");
        let crt1 = lib.join("crt1.o");
        let crtn = lib.join("crtn.o");
        write_fake_elf(&mold);
        write_fake_elf(&collect2);
        std::fs::write(&crt1, b"crt1").unwrap();
        std::fs::write(&crtn, b"crtn").unwrap();
        let probe_root = temp.path().join("probe");
        let sentinel_in = probe_root.join("plenty_probe_input.o");
        let sentinel_out = probe_root.join("plenty_probe_output");

        let gcc_stderr = format!(
            "Using built-in specs.\n\
             COMPILER_PATH={priv}:{bin}\n \
             {collect2} -plugin /usr/lib/liblto_plugin.so \
             \"-plugin-opt=-fresolution=/tmp/cc.res\" --build-id -m elf_x86_64 \
             \"-fuse-ld=mold\" -o {out} {crt1} -L{lib} {inp} -lgcc -lc {crtn}\n",
            priv = priv_dir.display(),
            bin = bin.display(),
            collect2 = collect2.display(),
            out = sentinel_out.display(),
            crt1 = crt1.display(),
            lib = lib.display(),
            inp = sentinel_in.display(),
            crtn = crtn.display(),
        );
        let template = parse_cc_triple_hash(
            &gcc_stderr,
            "mold",
            sentinel_in.to_str().unwrap(),
            sentinel_out.to_str().unwrap(),
            probe_root.to_str().unwrap(),
            bin.as_os_str(),
            native_elf,
        )
        .unwrap();
        assert_eq!(template.linker, mold);
        assert_eq!(
            template.prefix,
            [
                "--build-id",
                "-m",
                "elf_x86_64",
                crt1.to_str().unwrap(),
                &format!("-L{}", lib.display())
            ]
        );
        assert_eq!(template.suffix, ["-lgcc", "-lc", crtn.to_str().unwrap()]);
        assert_eq!(template.stamps.len(), 2);
        assert!(template.stamps_current());
        // Removing or replacing a CRT file invalidates the template.
        std::fs::write(&crt1, b"crt1-upgraded").unwrap();
        assert!(!template.stamps_current());

        // Custom specs disable direct replay.
        let custom_specs =
            gcc_stderr.replace("Using built-in specs.", "Reading specs from /etc/specs");
        assert!(
            parse_cc_triple_hash(
                &custom_specs,
                "mold",
                sentinel_in.to_str().unwrap(),
                sentinel_out.to_str().unwrap(),
                probe_root.to_str().unwrap(),
                bin.as_os_str(),
                native_elf,
            )
            .is_none()
        );

        // Unrecognized collect2-only flags disable direct replay.
        let unknown_flag = gcc_stderr.replace("--build-id", "--build-id -flto=auto");
        assert!(
            parse_cc_triple_hash(
                &unknown_flag,
                "mold",
                sentinel_in.to_str().unwrap(),
                sentinel_out.to_str().unwrap(),
                probe_root.to_str().unwrap(),
                bin.as_os_str(),
                native_elf,
            )
            .is_none()
        );

        // Non-native collect2 wrapper disables direct replay.
        std::fs::write(&collect2, b"#!/bin/sh\nexec /bin/collect2 \"$@\"\n").unwrap();
        assert!(
            parse_cc_triple_hash(
                &gcc_stderr,
                "mold",
                sentinel_in.to_str().unwrap(),
                sentinel_out.to_str().unwrap(),
                probe_root.to_str().unwrap(),
                bin.as_os_str(),
                native_elf,
            )
            .is_none()
        );
        write_fake_elf(&collect2);

        // Presence of real-ld in COMPILER_PATH disables direct replay.
        write_fake_elf(&priv_dir.join("real-ld"));
        assert!(
            parse_cc_triple_hash(
                &gcc_stderr,
                "mold",
                sentinel_in.to_str().unwrap(),
                sentinel_out.to_str().unwrap(),
                probe_root.to_str().unwrap(),
                bin.as_os_str(),
                native_elf,
            )
            .is_none()
        );
        std::fs::remove_file(priv_dir.join("real-ld")).unwrap();

        // Clang reports the linker path directly plus any configuration file.
        let cfg = temp.path().join("clang.cfg");
        std::fs::write(&cfg, "--target=x86_64-unknown-linux-gnu\n").unwrap();
        let clang_stderr = format!(
            "clang version 23.1.8\n\
             Configuration file: {cfg}\n \
             \"{mold}\" \"--build-id\" \"-o\" \"{out}\" \"{crt1}\" \"{inp}\" \"-lc\" \"{crtn}\"\n",
            cfg = cfg.display(),
            mold = mold.display(),
            out = sentinel_out.display(),
            crt1 = crt1.display(),
            inp = sentinel_in.display(),
            crtn = crtn.display(),
        );
        let clang_template = parse_cc_triple_hash(
            &clang_stderr,
            "mold",
            sentinel_in.to_str().unwrap(),
            sentinel_out.to_str().unwrap(),
            probe_root.to_str().unwrap(),
            bin.as_os_str(),
            native_elf,
        )
        .unwrap();
        assert_eq!(clang_template.linker, mold);
        assert_eq!(
            clang_template.prefix,
            ["--build-id", crt1.to_str().unwrap()]
        );
        assert_eq!(clang_template.suffix, ["-lc", crtn.to_str().unwrap()]);
        assert_eq!(clang_template.stamps.len(), 3);
        assert!(clang_template.stamps_current());
        std::fs::write(&cfg, "--target=x86_64-unknown-linux-gnu\n-pie\n").unwrap();
        assert!(!clang_template.stamps_current());
    }

    #[cfg(unix)]
    #[test]
    fn native_masquerades_are_not_recognized_as_gcc_or_clang() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        for name in ["ccache", "sccache", "wrapper"] {
            let bin = temp.path().join(name);
            write_fake_elf(&bin);
            let cc = temp.path().join(format!("cc-{name}"));
            symlink(&bin, &cc).unwrap();
            assert!(!gcc_driver(&cc));
            assert!(!clang_driver(&cc));
        }
        let clang = temp.path().join("clang-23");
        write_fake_elf(&clang);
        assert!(clang_driver(&clang));
        assert!(!gcc_driver(&clang));
    }

    #[cfg(unix)]
    #[test]
    fn depfile_probe_preserves_symlink_argv0_and_checks_stamp() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let temp = tempfile::tempdir().unwrap();
        // Multi-flavor drivers such as `lld` only succeed when invoked via
        // their flavor symlink (`ld.lld`), not via their canonical target.
        let target = temp.path().join("lld");
        std::fs::write(
            &target,
            "#!/bin/sh\ncase \"$(basename \"$0\")\" in ld.lld) echo --dependency-file; exit 0;; esac\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = temp.path().join("ld.lld");
        symlink(&target, &link).unwrap();
        assert!(probe_depfile_support(&link));
        assert!(!probe_depfile_support(&target));

        let ld = temp.path().join("ld");
        write_fake_elf(&ld);
        let resolved = ld.canonicalize().unwrap();
        let (len, mtime) = file_stamp(&resolved).unwrap();
        let probe = DepfileProbe {
            linker: resolved,
            len,
            mtime,
            supported: true,
        };
        assert!(probe.matches(&ld));
        std::fs::write(&ld, b"\x7fELF-changed").unwrap();
        assert!(!probe.matches(&ld));
    }

    #[cfg(unix)]
    #[test]
    fn probe_records_round_trip_and_respect_bounds() {
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().join(PROBE_DIRECTORY);
        assert_eq!(read_probe(&directory, "a"), None);
        let probe = LinkerProbe {
            linker: Some("mold"),
            direct: Some(DirectLinkTemplate {
                linker: PathBuf::from("/usr/bin/ld.mold"),
                prefix: vec!["--build-id".into()],
                suffix: vec!["-lc".into()],
                stamps: vec![],
            }),
            gcc_search_dirs: Some(GccSearchDirs {
                programs: vec![PathBuf::from("/usr/libexec/gcc")],
                libraries: vec![PathBuf::from("/usr/lib64")],
            }),
            depfile: Some(DepfileProbe {
                linker: PathBuf::from("/usr/bin/ld.mold"),
                len: 1234,
                mtime: 5678,
                supported: true,
            }),
        };
        write_probe(&directory, "a", &probe).unwrap();
        assert_eq!(read_probe(&directory, "a"), Some(probe.clone()));
        assert_eq!(read_probe(&directory, "b"), None);
        let empty = LinkerProbe::default();
        write_probe(&directory, "b", &empty).unwrap();
        assert_eq!(read_probe(&directory, "b"), Some(empty));
        std::fs::write(directory.join("b"), "not json").unwrap();
        assert_eq!(read_probe(&directory, "b"), None);

        let bounded = temp.path().join("bounded");
        for i in 0..PROBE_RECORDS + 5 {
            let key = format!("key{i}");
            write_probe(&bounded, &key, &probe).unwrap();
            let when = std::time::SystemTime::UNIX_EPOCH
                + std::time::Duration::from_secs(1_000_000 + i as u64);
            std::fs::File::options()
                .write(true)
                .open(bounded.join(&key))
                .unwrap()
                .set_modified(when)
                .unwrap();
        }
        assert_eq!(std::fs::read_dir(&bounded).unwrap().count(), PROBE_RECORDS);
        assert_eq!(read_probe(&bounded, "key4"), None);
        assert_eq!(read_probe(&bounded, "key5"), Some(probe));
    }
}
