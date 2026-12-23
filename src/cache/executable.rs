//! Linked outputs for unchanged builds and single-file runs. Linker depfiles
//! record the native inputs; file identities and search-directory identities
//! invalidate them. Only a default Linux GCC driver is supported: wrappers,
//! Clang's implicit configuration files and explicit arguments can read
//! untracked inputs. The selected linker must support depfiles.
use super::{Cache, EXECUTABLES, compiler_identity, read_entry, write_entry};
use crate::CompileOptions;
use crate::toolchain::probe::{
    LinkerProbe, find_on_path, gcc_driver, native_elf, probe_depfile_support,
    probe_gcc_search_dirs, resolve_in_dirs,
};
use rustc_hash::FxHashMap;
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

const MAGIC: &[u8; 4] = b"PLEX";
type Manifest = Vec<(String, String)>;
#[cfg(unix)]
type DirHashCache = FxHashMap<(u64, u64), String>;
#[cfg(not(unix))]
type DirHashCache = FxHashMap<PathBuf, String>;

pub(crate) struct Executable {
    cache: Arc<Cache>,
    path: PathBuf,
    dependencies: PathBuf,
    object: PathBuf,
    watched: Vec<PathBuf>,
    started: Instant,
    linker: PathBuf,
    supports_depfile: Option<bool>,
}

impl Executable {
    pub(crate) fn new(
        options: &CompileOptions,
        probe: Option<&LinkerProbe>,
        key_args: &[OsString],
        object: &Path,
        engines: &[OsString],
    ) -> Option<Self> {
        if !cfg!(target_os = "linux")
            || !options.executable_cache
            || !options.program_cache
            || options.distribution
            || options.fuzz.is_some()
            || options.test_hooks
            || !options.link_args.is_empty()
            || options.linker != Path::new("cc")
            || !options.auto_linker
        {
            return None;
        }
        // These can redirect the driver's tools or inject arbitrary behavior.
        if [
            "COMPILER_PATH",
            "GCC_EXEC_PREFIX",
            "LIBRARY_PATH",
            "LD_PRELOAD",
            "LD_AUDIT",
        ]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()))
        {
            return None;
        }
        let linker = probe.and_then(|p| p.linker);
        let cache = Cache::open(&options.cache)?;
        let path = std::env::var_os("PATH")?;
        let driver = find_on_path(&path, "cc")?;
        if !gcc_driver(&driver) {
            return None;
        }
        let search_dirs = match probe.and_then(|p| p.gcc_search_dirs.as_ref()) {
            Some(dirs) => std::borrow::Cow::Borrowed(dirs),
            None => std::borrow::Cow::Owned(probe_gcc_search_dirs(&driver)?),
        };
        // Resolve the linker through GCC's private program directories first,
        // matching `collect2` without spawning `gcc -print-prog-name` per hit.
        let tool = linker.map_or_else(|| "ld".to_owned(), |name| format!("ld.{name}"));
        let selected = resolve_in_dirs(&search_dirs.programs, &path, &tool)?;
        // Eligibility must precede load(), not only the depfile-capability
        // probe on a miss. Wrapper configuration is not a linker dependency.
        if !native_elf(&selected) {
            return None;
        }
        let mut hash = Sha256::new();
        let mut field = |bytes: &[u8]| {
            hash.update((bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        };
        field(b"plenty executable cache 2");
        field(compiler_identity().as_bytes()); // Includes the embedded runtime.
        field(&std::fs::read(object).ok()?);
        field(identity(&driver)?.as_bytes());
        field(identity(&selected)?.as_bytes());
        field(std::env::current_dir().ok()?.as_os_str().as_encoded_bytes());
        // Conservatively include the entire environment, not a guessed subset
        // of driver variables. Nothing here captures the program's output.
        let mut environment: Vec<_> = std::env::vars_os().collect();
        environment.sort();
        for (name, value) in environment {
            field(name.as_encoded_bytes());
            field(value.as_encoded_bytes());
        }
        for arg in key_args {
            field(arg.as_encoded_bytes());
        }
        // Track absent directories too: creating a previously absent search
        // directory or adding a higher-priority library must invalidate a hit.
        let mut watched = vec![driver, selected.clone(), std::env::current_dir().ok()?];
        for dir in search_dirs
            .programs
            .iter()
            .chain(search_dirs.libraries.iter())
        {
            // GCC can find a linker in its private program directories
            // before PATH; watching only PATH would miss those updates.
            let tools = private_tools(dir)?;
            watched.extend(tools);
            watched.push(dir.join("specs"));
            watched.push(dir.clone());
        }
        watched.extend(
            ["/lib", "/lib64", "/usr/lib", "/usr/lib64", "/usr/local/lib"].map(PathBuf::from),
        );
        watched.extend(engines.iter().filter_map(|arg| {
            let file = Path::new(arg);
            file.is_absolute().then(|| file.to_path_buf())
        }));
        watched.sort();
        watched.dedup();
        let supports_depfile = probe
            .and_then(|p| p.depfile.as_ref())
            .filter(|dp| dp.matches(&selected))
            .map(|dp| dp.supported);
        let key = crate::hash_hex::encode(&hash.finalize());
        Some(Self {
            path: cache.dir.join(EXECUTABLES).join(&key[..2]).join(key),
            cache,
            dependencies: object.with_extension("link.d"),
            object: object.to_path_buf(),
            watched,
            started: Instant::now(),
            linker: selected,
            supports_depfile,
        })
    }

    /// Probe only on a miss if the linker probe did not already record it.
    pub(crate) fn supported(&self) -> bool {
        self.supports_depfile
            .unwrap_or_else(|| probe_depfile_support(&self.linker))
    }

    pub(crate) fn dependencies(&self) -> &Path {
        &self.dependencies
    }

    pub(crate) fn load(&self, output: &Path, temporary_output: bool) -> bool {
        let Some((_, payload)) = read_entry(&self.path, MAGIC) else {
            return false;
        };
        let Some((manifest, executable)) = decode(&payload) else {
            return false;
        };
        let mut dir_hashes = DirHashCache::default();
        if executable.is_empty()
            || manifest.is_empty()
            || !manifest.iter().all(|(path, before)| {
                snapshot_with(Path::new(path), &mut dir_hashes).as_ref() == Some(before)
            })
        {
            return false;
        }
        write_executable(output, executable, temporary_output).is_ok()
    }

    pub(crate) fn store(&self, output: &Path, runtime: &Path) {
        let _ = self.try_store(output, runtime);
    }

    fn try_store(&self, output: &Path, runtime: &Path) -> Option<()> {
        let text = std::fs::read_to_string(&self.dependencies).ok()?;
        let mut files = dependencies(&text)?;
        let object_canonical = self.object.canonicalize().ok();
        let runtime_canonical = runtime.canonicalize().ok();
        files.retain(|file| {
            if file == &self.object || file == runtime {
                return false;
            }
            if let Ok(resolved) = file.canonicalize()
                && (object_canonical.as_ref() == Some(&resolved)
                    || runtime_canonical.as_ref() == Some(&resolved))
            {
                return false;
            }
            true
        });
        if files.is_empty() {
            return None;
        }
        // A missing recorded dependency is never a usable cache entry.
        for file in &files {
            identity(file)?;
        }
        let parents: Vec<_> = files
            .iter()
            .filter_map(|file| file.parent().map(Path::to_path_buf))
            .collect();
        files.extend(parents);
        files.extend(self.watched.iter().cloned());
        files.sort();
        files.dedup();
        let mut dir_hashes = DirHashCache::default();
        let manifest: Manifest = files
            .iter()
            .map(|file| {
                Some((
                    file.to_str()?.to_owned(),
                    snapshot_with(file, &mut dir_hashes)?,
                ))
            })
            .collect::<Option<_>>()?;
        let manifest = serde_json::to_vec(&manifest).ok()?;
        let code = std::fs::read(output).ok()?;
        let mut payload = Vec::with_capacity(8 + manifest.len() + code.len());
        payload.extend_from_slice(&(manifest.len() as u64).to_le_bytes());
        payload.extend_from_slice(&manifest);
        payload.extend_from_slice(&code);
        let number = self.cache.temporaries.fetch_add(1, Ordering::Relaxed);
        write_entry(&self.path, MAGIC, number, self.started.elapsed(), &payload).ok()?;
        self.cache.wrote.store(true, Ordering::Relaxed);
        self.cache.finish();
        Some(())
    }
}

/// Materialize an executable copy. Temporary runs get owner-only `0o700`
/// permissions; explicit `--compile` outputs are staged beside `output` with
/// umask-masked `0o777` permissions and atomically renamed into place so an
/// existing running binary cannot fail with `ETXTBSY`.
fn write_executable(output: &Path, bytes: &[u8], temporary_output: bool) -> std::io::Result<()> {
    use std::io::Write;
    if temporary_output {
        std::fs::write(output, bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(output, std::fs::Permissions::from_mode(0o700))?;
        }
        return Ok(());
    }
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    // Keep a fixed short staging name so long output basenames cannot exceed NAME_MAX.
    let staged = parent.join(format!(".plenty-exe.{}.{seq}.tmp", std::process::id()));
    let written = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o777);
        }
        let mut file = options.open(&staged)?;
        file.write_all(bytes)?;
        drop(file);
        std::fs::rename(&staged, output)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    written
}

/// Private linker overrides and collect2 can themselves be wrappers. Check
/// every candidate before cache lookup; retain absent paths to notice additions.
fn private_tools(directory: &Path) -> Option<Vec<PathBuf>> {
    let mut tools = Vec::new();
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
            Ok(true) if !native_elf(&file) => return None,
            Err(_) => return None,
            _ => tools.push(file),
        }
    }
    Some(tools)
}

fn decode(payload: &[u8]) -> Option<(Manifest, &[u8])> {
    let length = usize::try_from(u64::from_le_bytes(payload.get(..8)?.try_into().ok()?)).ok()?;
    let end = 8usize.checked_add(length)?;
    Some((
        serde_json::from_slice(payload.get(8..end)?).ok()?,
        payload.get(end..)?,
    ))
}

#[cfg(unix)]
fn identity(path: &Path) -> Option<String> {
    identity_with_metadata(path, &path.metadata().ok()?)
}

#[cfg(unix)]
fn identity_with_metadata(path: &Path, m: &std::fs::Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    Some(format!(
        "{:?} {} {} {} {} {} {} {} {}",
        path.canonicalize().ok()?,
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
        m.mode()
    ))
}

#[cfg(not(unix))]
fn identity(path: &Path) -> Option<String> {
    identity_with_metadata(path, &path.metadata().ok()?)
}

#[cfg(not(unix))]
fn identity_with_metadata(path: &Path, metadata: &std::fs::Metadata) -> Option<String> {
    Some(format!(
        "{:?} {} {:?}",
        path.canonicalize().ok()?,
        metadata.len(),
        metadata.modified().ok()?
    ))
}

#[cfg(test)]
fn snapshot(path: &Path) -> Option<String> {
    snapshot_with(path, &mut DirHashCache::default())
}

fn snapshot_with(path: &Path, dir_hashes: &mut DirHashCache) -> Option<String> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some("absent".into()),
        Err(_) => return None,
    };
    let mut snapshot = identity_with_metadata(path, &metadata)?;
    if metadata.is_dir() {
        // Adding a search candidate can leave directory timestamps unchanged
        // when both operations land in one filesystem clock tick. Memoize the
        // name hash by directory identity so aliased search paths such as
        // `/lib64` and `/usr/lib64` are scanned once per lookup while every
        // path's own symlink/metadata identity is still checked.
        let hash = {
            #[cfg(unix)]
            let key = {
                use std::os::unix::fs::MetadataExt;
                (metadata.dev(), metadata.ino())
            };
            #[cfg(not(unix))]
            let key = path.canonicalize().ok()?;
            if let Some(cached) = dir_hashes.get(&key) {
                cached.clone()
            } else {
                let computed = directory_names_hash(path)?;
                dir_hashes.insert(key, computed.clone());
                computed
            }
        };
        snapshot.push(' ');
        snapshot.push_str(&hash);
    }
    Some(snapshot)
}

fn directory_names_hash(path: &Path) -> Option<String> {
    let mut names = std::fs::read_dir(path)
        .ok()?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    names.sort_unstable();
    let mut hash = Sha256::new();
    for name in names {
        hash.update(name.as_encoded_bytes());
        // A filename cannot contain a NUL byte, so adjacent names are distinct.
        hash.update([0]);
    }
    Some(crate::hash_hex::encode(&hash.finalize()))
}

/// Read just the first make rule; subsequent rules are empty phony targets.
/// Refuse ambiguous/non-UTF-8 syntax rather than store incomplete inputs.
fn dependencies(text: &str) -> Option<Vec<PathBuf>> {
    let text = text.replace("\\\n", "");
    let rule = text.lines().next()?;
    let (_, words) = rule.split_once(": ")?;
    let mut paths = Vec::new();
    let mut word = String::new();
    let mut chars = words.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => word.push(chars.next()?),
            '$' => {
                if chars.next()? != '$' {
                    return None;
                }
                word.push('$');
            }
            '#' => return None,
            c if c.is_whitespace() => {
                if !word.is_empty() {
                    paths.push(PathBuf::from(std::mem::take(&mut word)));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        paths.push(PathBuf::from(word));
    }
    (!paths.is_empty()).then_some(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn make_dependencies_preserve_escaped_paths() {
        assert_eq!(
            dependencies("out: /a\\ b/lib.a \\\n /lib/libc.so /a$$b/lib.a\n/lib/libc.so:\n"),
            Some(vec![
                "/a b/lib.a".into(),
                "/lib/libc.so".into(),
                "/a$b/lib.a".into()
            ])
        );
        assert!(dependencies("out: /unescaped#comment").is_none());
        assert!(dependencies("out: /trailing\\").is_none());
        assert!(decode(&[0; 7]).is_none());
        assert!(decode(&u64::MAX.to_le_bytes()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn executable_entries_validate_native_files_search_directories_and_permissions() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(&super::super::CacheMode::Directory(
            dir.path().join("cache"),
        ))
        .unwrap();
        let object = dir.path().join("program.o");
        let runtime = dir.path().join("runtime.a");
        let native = dir.path().join("libnative.a");
        let alias = dir.path().join("alias.a");
        let other = dir.path().join("other.a");
        let output = dir.path().join("program");
        let restored = dir.path().join("restored");
        let search = dir.path().join("search");
        std::fs::create_dir(&search).unwrap();
        std::fs::write(&native, b"native code").unwrap();
        std::fs::write(&other, b"other code").unwrap();
        symlink(&native, &alias).unwrap();
        std::fs::write(&output, b"executable bytes").unwrap();
        let exe = Executable {
            path: cache.dir.join(EXECUTABLES).join("00").join("entry"),
            cache,
            dependencies: dir.path().join("link.d"),
            object,
            watched: vec![search.clone()],
            started: Instant::now(),
            linker: PathBuf::new(),
            supports_depfile: Some(true),
        };
        std::fs::write(&exe.dependencies, format!("out: {}\n", alias.display())).unwrap();
        exe.store(&output, &runtime);
        assert!(exe.load(&restored, true));
        assert_eq!(std::fs::read(&restored).unwrap(), b"executable bytes");
        assert_eq!(
            restored.metadata().unwrap().permissions().mode() & 0o777,
            0o700
        );
        exe.store(&output, &runtime);
        std::fs::write(search.join("libnew.a"), b"new").unwrap();
        assert!(
            !exe.load(&restored, true),
            "new search candidate must invalidate"
        );
        exe.store(&output, &runtime);
        std::fs::write(&native, b"changed").unwrap();
        assert!(!exe.load(&restored, true));
        exe.store(&output, &runtime);
        std::fs::remove_file(&alias).unwrap();
        symlink(&other, &alias).unwrap();
        assert!(!exe.load(&restored, true));
        exe.store(&output, &runtime);
        std::fs::remove_file(&other).unwrap();
        assert!(!exe.load(&restored, true));
    }

    #[test]
    fn directory_name_hash_tracks_membership() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        for name in ["liba.a", "libb.a"] {
            std::fs::write(dir.path().join(name), []).unwrap();
        }
        for name in ["libb.a", "liba.a"] {
            std::fs::write(other.path().join(name), []).unwrap();
        }
        let before = directory_names_hash(dir.path()).unwrap();
        assert_eq!(before, directory_names_hash(other.path()).unwrap());

        std::fs::rename(dir.path().join("liba.a"), dir.path().join("libc.a")).unwrap();
        assert_ne!(before, directory_names_hash(dir.path()).unwrap());
    }

    #[test]
    fn untracked_driver_configurations_and_wrappers_bypass_reuse() {
        let dir = tempfile::tempdir().unwrap();
        let gcc = dir.path().join("gcc");
        let clang = dir.path().join("clang");
        std::fs::write(&gcc, b"#!/bin/sh\nexec /usr/bin/gcc \"$@\"\n").unwrap();
        assert!(!gcc_driver(&gcc));
        std::fs::write(&clang, b"\x7fELF").unwrap();
        assert!(!gcc_driver(&clang));
        std::fs::write(&gcc, b"\x7fELF").unwrap();
        assert!(gcc_driver(&gcc));
    }

    #[test]
    fn private_linker_and_collect2_wrappers_are_ineligible_before_lookup() {
        let dir = tempfile::tempdir().unwrap();
        assert!(private_tools(dir.path()).is_some());
        for name in [
            "ld",
            "ld.mold",
            "ld.lld",
            "real-ld",
            "collect-ld",
            "collect2",
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, b"#!/bin/sh\nexec /bin/ld \"$@\"\n").unwrap();
            assert!(!native_elf(&path));
            assert!(
                private_tools(dir.path()).is_none(),
                "accepted {name} wrapper"
            );
            std::fs::remove_file(&path).unwrap();
        }
        let path = dir.path().join("ld.mold");
        std::fs::write(&path, b"\x7fELF").unwrap();
        assert!(private_tools(dir.path()).is_some());
    }

    // Same-length rewrites can share a Windows mtime; the executable cache
    // runs only on Linux, which also compares inode and ctime.
    #[cfg(unix)]
    #[test]
    fn identities_notice_replacement_and_missing_paths() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("input");
        let absent = snapshot(&file).unwrap();
        std::fs::write(&file, "a").unwrap();
        let before = snapshot(&file).unwrap();
        assert_ne!(absent, before);
        std::fs::write(&file, "b").unwrap();
        assert_ne!(before, snapshot(&file).unwrap());
    }
}
