//! Automatic linker discovery, `cc -###` direct-link replay, and cached GCC
//! search-directory metadata.
//!
//! Probing runs at most once per toolchain state and is recorded under
//! `CACHE_DIR/linker-probe/`. On Linux with a native `cc` driver and `ld.mold`
//! or `ld.lld`, Plenty parses `cc -###` once to capture the driver's startup
//! objects, library search paths and default flags, then invokes the linker
//! directly to skip `cc` -> `collect2` -> LTO plugin startup (~3.5 ms/link).
//! Wrappers, custom drivers, explicit `--link-arg`s, shared libraries and any
//! unrecognized flags fall back to `cc`.
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Automatic linker candidates, in order of preference.
pub(crate) const LINKERS: [&str; 2] = ["mold", "lld"];
/// The directory below the cache directory holding probe results (issue #410),
/// one file per toolchain state, named by its key.
pub(crate) const PROBE_DIRECTORY: &str = "linker-probe";
const PROBE_HEADER: &str = "plenty linker probe 2";
/// Records kept, newest first. Tests with fake toolchains add records to the
/// shared cache directory; an evicted record costs one probe.
const PROBE_RECORDS: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LinkerProbe {
    pub(crate) linker: Option<&'static str>,
    pub(crate) direct: Option<DirectLinkTemplate>,
    pub(crate) gcc_search_dirs: Option<GccSearchDirs>,
    /// Whether the selected native linker accepts `--dependency-file`.
    pub(crate) supports_depfile: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DirectLinkTemplate {
    pub(crate) linker: PathBuf,
    pub(crate) prefix: Vec<String>,
    pub(crate) suffix: Vec<String>,
    /// Driver configuration files (such as Clang's `.cfg` file) whose size and
    /// modification time must still match when reusing a cached template.
    pub(crate) configs: Vec<(PathBuf, u64, u128)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GccSearchDirs {
    pub(crate) programs: Vec<PathBuf>,
    pub(crate) libraries: Vec<PathBuf>,
}

impl DirectLinkTemplate {
    fn configs_current(&self) -> bool {
        self.configs.iter().all(|(path, len, mtime)| {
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
        if !cfg!(target_os = "linux") {
            return None;
        }
        // Environment variables that alter GCC's search directories or specs
        // bypass cached direct replay (COMPILER_PATH is in probe_key).
        if ["GCC_EXEC_PREFIX", "LIBRARY_PATH"]
            .iter()
            .any(|var| std::env::var_os(var).is_some_and(|v| !v.is_empty()))
        {
            return None;
        }
        let path_env = std::env::var_os("PATH").unwrap_or_default();
        let tool = format!("ld.{linker_name}");
        // Verify a higher-priority linker (such as a newly added private wrapper)
        // has not shadowed the probed linker since the probe was recorded.
        let resolved = if let Some(dirs) = gcc_search_dirs {
            let mut search = Vec::new();
            if let Some(cp) = std::env::var_os("COMPILER_PATH") {
                search.extend(std::env::split_paths(&cp));
            }
            search.extend(dirs.programs.iter().cloned());
            resolve_in_dirs(&search, &path_env, &tool)?
        } else {
            self.linker.clone()
        };
        if resolved != self.linker || !native_elf(&self.linker) {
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
    let cc = find_on_path(&path, "cc");
    let cc_is_native = cc.as_deref().is_some_and(native_elf);
    if installed.is_empty() && !cc_is_native {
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
    // A name on PATH alone is insufficient: the driver might not support
    // -fuse-ld, or its tool search may find a broken linker.
    let chosen = installed.iter().map(|(name, _)| *name).find(|name| {
        Command::new("cc")
            .arg(format!("-fuse-ld={name}"))
            .args(["-Wl,--version", "-o", "/dev/null"])
            .output()
            .is_ok_and(|output| output.status.success())
    });
    // Never probe -### or -print-search-dirs on wrapper scripts: wrappers can
    // log invocations or apply custom behavior that direct replay must not bypass.
    let gcc_search_dirs = cc
        .as_deref()
        .filter(|driver| gcc_driver(driver))
        .and_then(probe_gcc_search_dirs);
    let direct = if cc_is_native && let (Some(driver), Some(name)) = (cc.as_deref(), chosen) {
        probe_direct_link(driver, name, &path)
    } else {
        None
    };
    let supports_depfile = if cc_is_native && let Some(dirs) = &gcc_search_dirs {
        let tool = chosen.map_or_else(|| "ld".to_owned(), |name| format!("ld.{name}"));
        resolve_in_dirs(&dirs.programs, &path, &tool)
            .filter(|linker| native_elf(linker))
            .map(|linker| probe_depfile_support(&linker))
    } else {
        None
    };
    let probe = LinkerProbe {
        linker: chosen,
        direct,
        gcc_search_dirs,
        supports_depfile,
    };
    if let Some((directory, key)) = &record {
        // Failing to record the result only costs the next process a probe.
        let _ = write_probe(directory, key, &probe);
    }
    probe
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
    let mut configs = Vec::new();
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
            configs.push((path, len, mtime));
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
    let linker = if program_name == "collect2" {
        if !argv[1..].iter().any(|arg| arg == &expected_fuse) {
            return None;
        }
        let search_dirs = compiler_path.as_deref().unwrap_or(&[]);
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
    if !is_native_elf(&linker) {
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
    Some(DirectLinkTemplate {
        linker,
        prefix,
        suffix,
        configs,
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

fn file_stamp(path: &Path) -> Option<(u64, u128)> {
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
type ProbeRecord = (
    String,
    Option<String>,
    Option<SerializedTemplate>,
    Option<SerializedSearchDirs>,
    Option<bool>,
);

fn read_probe(directory: &Path, key: &str) -> Option<LinkerProbe> {
    let bytes = std::fs::read(directory.join(key)).ok()?;
    let (header, chosen, direct, search_dirs, supports_depfile): ProbeRecord =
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
        Some((linker_path, prefix, suffix, configs)) => {
            let template = DirectLinkTemplate {
                linker: PathBuf::from(linker_path),
                prefix,
                suffix,
                configs: configs
                    .into_iter()
                    .map(|(p, l, m)| (PathBuf::from(p), l, m))
                    .collect(),
            };
            if !template.configs_current() {
                return None;
            }
            Some(template)
        }
    };
    let gcc_search_dirs = search_dirs.map(|(programs, libraries)| GccSearchDirs {
        programs: programs.into_iter().map(PathBuf::from).collect(),
        libraries: libraries.into_iter().map(PathBuf::from).collect(),
    });
    Some(LinkerProbe {
        linker,
        direct,
        gcc_search_dirs,
        supports_depfile,
    })
}

fn write_probe(directory: &Path, key: &str, probe: &LinkerProbe) -> std::io::Result<()> {
    let direct = probe.direct.as_ref().and_then(|template| {
        let configs = template
            .configs
            .iter()
            .map(|(p, l, m)| Some((p.to_str()?.to_owned(), *l, *m)))
            .collect::<Option<Vec<_>>>()?;
        Some((
            template.linker.to_str()?.to_owned(),
            template.prefix.clone(),
            template.suffix.clone(),
            configs,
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
    let record: ProbeRecord = (
        PROBE_HEADER.to_owned(),
        probe.linker.map(str::to_owned),
        direct,
        search_dirs,
        probe.supports_depfile,
    );
    let encoded = serde_json::to_vec(&record).map_err(std::io::Error::other)?;
    std::fs::create_dir_all(directory)?;
    let temporary = directory.join(format!(".{key}.{}.tmp", std::process::id()));
    std::fs::write(&temporary, encoded)?;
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

pub(crate) fn gcc_driver(path: &Path) -> bool {
    let Some(name) = path.canonicalize().ok().and_then(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
    }) else {
        return false;
    };
    if !name.split('-').any(|part| part == "gcc") {
        return false;
    }
    native_elf(path)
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
    fn parses_gcc_and_clang_triple_hash_and_rejects_custom_specs() {
        let temp = tempfile::tempdir().unwrap();
        let bin = temp.path().join("bin");
        let priv_dir = temp.path().join("priv");
        std::fs::create_dir(&bin).unwrap();
        std::fs::create_dir(&priv_dir).unwrap();
        let mold = bin.join("ld.mold");
        write_fake_elf(&mold);
        let probe_root = temp.path().join("probe");
        let sentinel_in = probe_root.join("plenty_probe_input.o");
        let sentinel_out = probe_root.join("plenty_probe_output");

        let gcc_stderr = format!(
            "Using built-in specs.\n\
             COMPILER_PATH={priv}:{bin}\n \
             /usr/libexec/gcc/collect2 -plugin /usr/lib/liblto_plugin.so \
             \"-plugin-opt=-fresolution=/tmp/cc.res\" --build-id -m elf_x86_64 \
             \"-fuse-ld=mold\" -o {out} /lib/crt1.o -L/lib {inp} -lgcc -lc /lib/crtn.o\n",
            priv = priv_dir.display(),
            bin = bin.display(),
            out = sentinel_out.display(),
            inp = sentinel_in.display(),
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
            ["--build-id", "-m", "elf_x86_64", "/lib/crt1.o", "-L/lib"]
        );
        assert_eq!(template.suffix, ["-lgcc", "-lc", "/lib/crtn.o"]);
        assert!(template.configs.is_empty());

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

        // Clang reports the linker path directly plus any configuration file.
        let cfg = temp.path().join("clang.cfg");
        std::fs::write(&cfg, "--target=x86_64-unknown-linux-gnu\n").unwrap();
        let clang_stderr = format!(
            "clang version 23.1.8\n\
             Configuration file: {cfg}\n \
             \"{mold}\" \"--build-id\" \"-o\" \"{out}\" \"/lib/crt1.o\" \"{inp}\" \"-lc\" \"/lib/crtn.o\"\n",
            cfg = cfg.display(),
            mold = mold.display(),
            out = sentinel_out.display(),
            inp = sentinel_in.display(),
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
        assert_eq!(clang_template.prefix, ["--build-id", "/lib/crt1.o"]);
        assert_eq!(clang_template.suffix, ["-lc", "/lib/crtn.o"]);
        assert_eq!(clang_template.configs.len(), 1);
        assert!(clang_template.configs_current());
        std::fs::write(&cfg, "--target=x86_64-unknown-linux-gnu\n-pie\n").unwrap();
        assert!(!clang_template.configs_current());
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
                configs: vec![],
            }),
            gcc_search_dirs: Some(GccSearchDirs {
                programs: vec![PathBuf::from("/usr/libexec/gcc")],
                libraries: vec![PathBuf::from("/usr/lib64")],
            }),
            supports_depfile: Some(true),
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
