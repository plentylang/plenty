//! Sysroot discovery for the unbundled standard library and prebuilt native
//! runtime archives.
//!
//! A release installation keeps `stdlib/` and `lib/plenty/` beside `bin/`:
//!
//! ```text
//! plenty-VERSION-TARGET/
//!   bin/plenty, bin/plentyc
//!   stdlib/std/...
//!   lib/plenty/
//!     libplenty_runtime.a
//!     libplenty_library_runtime.a
//!     libplenty_profile_runtime.a  (Linux)
//!     plenty_test_hooks.o          (Linux)
//!     plenty_fuzz_driver.o         (Linux)
//!     libplenty_sqlite.a           (or plenty_sqlite.lib on MSVC)
//!     libplenty_brotli.a           (or plenty_brotli.lib on MSVC)
//!     libring_core_0_17_14_.a      (or ring_core_0_17_14_.lib on MSVC)
//!     libplenty_bigint_dispatch.a  (Linux x86-64)
//!     libplenty_bigint_vector.a    (Linux x86-64)
//! ```
//!
//! Source-tree Cargo builds (under `PLENTY_BUILD_PROFILE_DIR`) fall back to the
//! checkout's `stdlib/` and the build script's staged `OUT_DIR/runtime/`.
//! Relocated binaries outside the build tree never fall back to checkout paths.
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::collections::HashSet;
use std::error::Error;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::sync::{Mutex, OnceLock};
#[cfg(unix)]
use std::time::SystemTime;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// Build-time expected SHA-256 digests and link arguments for the runtime
/// archives staged by `build.rs`.
pub(crate) const RUNTIME_ARCHIVE_NAME: &str = "libplenty_runtime.a";
pub(crate) const LIBRARY_RUNTIME_ARCHIVE_NAME: &str = "libplenty_library_runtime.a";
#[cfg(target_os = "linux")]
pub(crate) const PROFILE_RUNTIME_ARCHIVE_NAME: &str = "libplenty_profile_runtime.a";
#[cfg(target_os = "linux")]
pub(crate) const TEST_HOOKS_NAME: &str = "plenty_test_hooks.o";
#[cfg(target_os = "linux")]
pub(crate) const FUZZ_DRIVER_NAME: &str = "plenty_fuzz_driver.o";

pub(crate) const RUNTIME_ARCHIVE_SHA256: &str = env!("PLENTY_RUNTIME_ARCHIVE_SHA256");
pub(crate) const LIBRARY_RUNTIME_ARCHIVE_SHA256: &str =
    env!("PLENTY_LIBRARY_RUNTIME_ARCHIVE_SHA256");
#[cfg(target_os = "linux")]
pub(crate) const PROFILE_RUNTIME_ARCHIVE_SHA256: &str =
    env!("PLENTY_PROFILE_RUNTIME_ARCHIVE_SHA256");
#[cfg(target_os = "linux")]
pub(crate) const TEST_HOOKS_SHA256: &str = env!("PLENTY_TEST_HOOKS_SHA256");
#[cfg(target_os = "linux")]
pub(crate) const FUZZ_DRIVER_SHA256: &str = env!("PLENTY_FUZZ_DRIVER_SHA256");

/// Pure-C native static archives shared across application, library, and
/// profile runtimes, encoded by `build.rs` as `filename=sha256;...`.
const NATIVE_C_ARCHIVES_MANIFEST: &str = env!("PLENTY_NATIVE_C_ARCHIVES");

pub(crate) const RUNTIME_LINK_ARGS: &str =
    include_str!(concat!(env!("OUT_DIR"), "/runtime-link-args.txt"));
pub(crate) const LIBRARY_RUNTIME_LINK_ARGS: &str =
    include_str!(concat!(env!("OUT_DIR"), "/library-runtime-link-args.txt"));
#[cfg(target_os = "linux")]
pub(crate) const PROFILE_RUNTIME_LINK_ARGS: &str =
    include_str!(concat!(env!("OUT_DIR"), "/profile/runtime-link-args.txt"));

const BUILD_STDLIB_DIR: &str = env!("PLENTY_BUILD_STDLIB_DIR");
const BUILD_PROFILE_DIR: &str = env!("PLENTY_BUILD_PROFILE_DIR");
const BUILD_RUNTIME_DIR: &str = env!("PLENTY_BUILD_RUNTIME_DIR");

/// One verified runtime artifact file.
#[derive(Clone, Debug)]
pub(crate) struct RuntimeArtifact {
    pub(crate) name: &'static str,
    pub(crate) sha256: &'static str,
}

/// The pure-C static archives shared by all runtime variants, in link order.
pub(crate) fn native_c_archives() -> Vec<RuntimeArtifact> {
    NATIVE_C_ARCHIVES_MANIFEST
        .split(';')
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let (name, sha256) = entry
                .split_once('=')
                .expect("valid PLENTY_NATIVE_C_ARCHIVES entry");
            RuntimeArtifact { name, sha256 }
        })
        .collect()
}

/// Every runtime artifact staged in `lib/plenty/` for this target.
pub(crate) fn all_runtime_artifacts() -> Vec<RuntimeArtifact> {
    let mut items = vec![
        RuntimeArtifact {
            name: RUNTIME_ARCHIVE_NAME,
            sha256: RUNTIME_ARCHIVE_SHA256,
        },
        RuntimeArtifact {
            name: LIBRARY_RUNTIME_ARCHIVE_NAME,
            sha256: LIBRARY_RUNTIME_ARCHIVE_SHA256,
        },
    ];
    #[cfg(target_os = "linux")]
    items.extend([
        RuntimeArtifact {
            name: PROFILE_RUNTIME_ARCHIVE_NAME,
            sha256: PROFILE_RUNTIME_ARCHIVE_SHA256,
        },
        RuntimeArtifact {
            name: TEST_HOOKS_NAME,
            sha256: TEST_HOOKS_SHA256,
        },
        RuntimeArtifact {
            name: FUZZ_DRIVER_NAME,
            sha256: FUZZ_DRIVER_SHA256,
        },
    ]);
    items.extend(native_c_archives());
    items
}

fn non_empty_env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Candidate executable paths (original and canonicalized) so symlinked
/// `bin/plenty` wrappers still locate their sibling `stdlib/` and `lib/plenty/`.
fn executable_paths() -> Vec<PathBuf> {
    let Ok(exe) = std::env::current_exe() else {
        return Vec::new();
    };
    let mut out = vec![exe.clone()];
    if let Ok(real) = exe.canonicalize()
        && real != exe
    {
        out.push(real);
    }
    out
}

fn in_build_profile_dir() -> bool {
    if BUILD_PROFILE_DIR.is_empty() {
        return false;
    }
    let profile = Path::new(BUILD_PROFILE_DIR);
    let canonical_profile = profile.canonicalize().ok();
    executable_paths().iter().any(|exe| {
        exe.starts_with(profile)
            || canonical_profile
                .as_ref()
                .is_some_and(|p| exe.starts_with(p))
    })
}

fn canonical_dir(path: PathBuf) -> PathBuf {
    path.canonicalize().unwrap_or(path)
}

/// Locate the `stdlib/` root containing `std/`.
pub(crate) fn stdlib_dir() -> Result<PathBuf> {
    if let Some(explicit) = non_empty_env("PLENTY_STDLIB") {
        if explicit.join("std").is_dir() {
            return Ok(canonical_dir(explicit));
        }
        return Err(format!(
            "PLENTY_STDLIB={} does not contain a `std/` directory",
            explicit.display()
        )
        .into());
    }
    if let Some(sysroot) = non_empty_env("PLENTY_SYSROOT") {
        let candidate = sysroot.join("stdlib");
        if candidate.join("std").is_dir() {
            return Ok(canonical_dir(candidate));
        }
        return Err(format!(
            "PLENTY_SYSROOT={} does not contain `stdlib/std/`",
            sysroot.display()
        )
        .into());
    }
    let mut tried = Vec::new();
    for exe in executable_paths() {
        if let Some(bin_dir) = exe.parent() {
            if let Some(prefix) = bin_dir.parent() {
                let candidate = prefix.join("stdlib");
                if candidate.join("std").is_dir() {
                    return Ok(canonical_dir(candidate));
                }
                tried.push(candidate);
            }
            let flat = bin_dir.join("stdlib");
            if flat.join("std").is_dir() {
                return Ok(canonical_dir(flat));
            }
            tried.push(flat);
        }
    }
    if in_build_profile_dir() && !BUILD_STDLIB_DIR.is_empty() {
        let dev = PathBuf::from(BUILD_STDLIB_DIR);
        if dev.join("std").is_dir() {
            return Ok(canonical_dir(dev));
        }
        tried.push(dev);
    }
    let searched = tried
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "standard library directory `stdlib/std/` not found (searched: {searched}); \
         keep `stdlib/` beside `bin/` in your Plenty installation, or set PLENTY_STDLIB"
    )
    .into())
}

/// Locate the `lib/plenty/` directory containing the prebuilt runtime archives.
pub(crate) fn runtime_dir() -> Result<PathBuf> {
    if let Some(explicit) = non_empty_env("PLENTY_RUNTIME_DIR") {
        if explicit.join(RUNTIME_ARCHIVE_NAME).is_file() {
            return Ok(canonical_dir(explicit));
        }
        return Err(format!(
            "PLENTY_RUNTIME_DIR={} does not contain `{RUNTIME_ARCHIVE_NAME}`",
            explicit.display()
        )
        .into());
    }
    if let Some(sysroot) = non_empty_env("PLENTY_SYSROOT") {
        let candidate = sysroot.join("lib").join("plenty");
        if candidate.join(RUNTIME_ARCHIVE_NAME).is_file() {
            return Ok(canonical_dir(candidate));
        }
        return Err(format!(
            "PLENTY_SYSROOT={} does not contain `lib/plenty/{RUNTIME_ARCHIVE_NAME}`",
            sysroot.display()
        )
        .into());
    }
    let mut tried = Vec::new();
    // In a source-tree Cargo build, prefer this build's own `OUT_DIR/runtime/`
    // over a possibly stale `target/<profile>/lib/plenty/` staged by an earlier
    // run. When `OUT_DIR/runtime/` is absent (for example in a sharded
    // `cargo-nextest` archive extracted onto another runner), fall back to
    // `<profile>/lib/plenty/` so both `<profile>/plenty` and deeply nested
    // Cargo test binaries resolve the staged runtime. Release builds
    // (`PLENTY_RELEASE_BUILD=1`) leave `BUILD_PROFILE_DIR` / `BUILD_RUNTIME_DIR`
    // empty and always resolve beside the executable.
    if in_build_profile_dir() {
        if !BUILD_RUNTIME_DIR.is_empty() {
            let dev = PathBuf::from(BUILD_RUNTIME_DIR);
            if dev.join(RUNTIME_ARCHIVE_NAME).is_file() {
                return Ok(canonical_dir(dev));
            }
            tried.push(dev);
        }
        let staged = Path::new(BUILD_PROFILE_DIR).join("lib").join("plenty");
        if staged.join(RUNTIME_ARCHIVE_NAME).is_file() {
            return Ok(canonical_dir(staged));
        }
        tried.push(staged);
    }
    for exe in executable_paths() {
        if let Some(bin_dir) = exe.parent() {
            if let Some(prefix) = bin_dir.parent() {
                let candidate = prefix.join("lib").join("plenty");
                if candidate.join(RUNTIME_ARCHIVE_NAME).is_file() {
                    return Ok(canonical_dir(candidate));
                }
                tried.push(candidate);
            }
            let flat = bin_dir.join("lib").join("plenty");
            if flat.join(RUNTIME_ARCHIVE_NAME).is_file() {
                return Ok(canonical_dir(flat));
            }
            tried.push(flat);
        }
    }
    let searched = tried
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "native runtime directory `lib/plenty/` not found (searched: {searched}); \
         keep `lib/plenty/` beside `bin/` in your Plenty installation, or set PLENTY_RUNTIME_DIR"
    )
    .into())
}

#[cfg(unix)]
type VerifiedKey = (PathBuf, u64, SystemTime, u64, u64, i64, i64, &'static str);

#[cfg(unix)]
fn verified_key(
    path: &Path,
    meta: &std::fs::Metadata,
    expected_sha256: &'static str,
) -> Option<VerifiedKey> {
    use std::os::unix::fs::MetadataExt;
    let mtime = meta.modified().ok()?;
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    Some((
        canonical,
        meta.len(),
        mtime,
        meta.dev(),
        meta.ino(),
        meta.ctime(),
        meta.ctime_nsec(),
        expected_sha256,
    ))
}

/// Content-based identity for platforms without reliable kernel-enforced change
/// metadata (`ctime`/`ino`). Always hashes current bytes without consulting
/// any in-memory verification cache.
#[cfg(any(not(unix), test))]
fn hash_artifact_identity(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let bytes = std::fs::read(path).ok()?;
    let digest = crate::hash_hex::encode(&Sha256::digest(&bytes));
    Some(format!("{:?} {} {digest}", canonical, meta.len()))
}

/// Stable file-identity fingerprint for one staged runtime artifact, used by
/// project build-reuse fingerprinting (`src/project/fingerprint.rs`).
/// On Unix this captures `(canonical_path, dev, ino, len, mtime, ctime, mode)`
/// so in-place edits with restored `mtime` or symlink retargets still
/// invalidate. On non-Unix hosts it always hashes the current file bytes.
pub(crate) fn artifact_identity(dir: &Path, artifact: &RuntimeArtifact) -> Option<String> {
    let path = dir.join(artifact.name);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(&path).ok()?;
        let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
        Some(format!(
            "{:?} {} {} {} {} {} {} {} {}",
            canonical,
            meta.dev(),
            meta.ino(),
            meta.len(),
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime(),
            meta.ctime_nsec(),
            meta.mode(),
        ))
    }
    #[cfg(not(unix))]
    {
        hash_artifact_identity(&path)
    }
}

/// Verified file cache keyed by Unix file identity (`dev`/`ino`/`ctime`) and
/// expected SHA-256. Avoids re-hashing ~10 MB on every link within one
/// compiler process while immediately re-verifying if a file on disk is
/// replaced or modified in place. Non-Unix platforms lack reliable change-time
/// metadata and always hash current bytes directly.
#[cfg(unix)]
fn verified_cache() -> &'static Mutex<HashSet<VerifiedKey>> {
    static VERIFIED: OnceLock<Mutex<HashSet<VerifiedKey>>> = OnceLock::new();
    VERIFIED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Resolve and SHA-256-verify a single runtime artifact in `runtime_dir()`.
pub(crate) fn verified_runtime_file(
    name: &'static str,
    expected_sha256: &'static str,
) -> Result<PathBuf> {
    let dir = runtime_dir()?;
    verified_file_in(&dir, name, expected_sha256)
}

fn verified_file_in(
    dir: &Path,
    name: &'static str,
    expected_sha256: &'static str,
) -> Result<PathBuf> {
    let path = dir.join(name);
    let meta = std::fs::metadata(&path).map_err(|e| {
        format!(
            "missing runtime artifact `{}`: {e}; keep `lib/plenty/` intact beside `bin/`",
            path.display()
        )
    })?;
    if !meta.is_file() {
        return Err(format!(
            "runtime artifact `{}` is not a regular file",
            path.display()
        )
        .into());
    }
    #[cfg(unix)]
    let key = verified_key(&path, &meta, expected_sha256);
    #[cfg(unix)]
    if let Some(ref key) = key
        && verified_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(key)
    {
        return Ok(path);
    }
    let bytes = std::fs::read(&path)
        .map_err(|e| format!("reading runtime artifact `{}`: {e}", path.display()))?;
    let actual = crate::hash_hex::encode(&Sha256::digest(&bytes));
    if actual != expected_sha256 {
        return Err(format!(
            "runtime artifact `{}` does not match this compiler build \
             (expected SHA-256 {expected_sha256}, found {actual}); \
             ensure `lib/plenty/` comes from the same Plenty installation as `bin/plenty`",
            path.display()
        )
        .into());
    }
    #[cfg(unix)]
    if let Some(key) = key {
        verified_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key);
    }
    Ok(path)
}

/// Resolved application runtime archive plus its shared pure-C archives.
pub(crate) fn application_runtime_files() -> Result<(PathBuf, Vec<PathBuf>)> {
    let dir = runtime_dir()?;
    let primary = verified_file_in(&dir, RUNTIME_ARCHIVE_NAME, RUNTIME_ARCHIVE_SHA256)?;
    let mut c_archives = Vec::new();
    for artifact in native_c_archives() {
        c_archives.push(verified_file_in(&dir, artifact.name, artifact.sha256)?);
    }
    Ok((primary, c_archives))
}

/// Resolved library runtime archive plus its shared pure-C archives.
pub(crate) fn library_runtime_files() -> Result<(PathBuf, Vec<PathBuf>)> {
    let dir = runtime_dir()?;
    let primary = verified_file_in(
        &dir,
        LIBRARY_RUNTIME_ARCHIVE_NAME,
        LIBRARY_RUNTIME_ARCHIVE_SHA256,
    )?;
    let mut c_archives = Vec::new();
    for artifact in native_c_archives() {
        c_archives.push(verified_file_in(&dir, artifact.name, artifact.sha256)?);
    }
    Ok((primary, c_archives))
}

#[cfg(target_os = "linux")]
pub(crate) fn profile_runtime_files() -> Result<(PathBuf, Vec<PathBuf>)> {
    let dir = runtime_dir()?;
    let primary = verified_file_in(
        &dir,
        PROFILE_RUNTIME_ARCHIVE_NAME,
        PROFILE_RUNTIME_ARCHIVE_SHA256,
    )?;
    let mut c_archives = Vec::new();
    for artifact in native_c_archives() {
        c_archives.push(verified_file_in(&dir, artifact.name, artifact.sha256)?);
    }
    Ok((primary, c_archives))
}

fn all_artifacts_verified(dir: &Path) -> bool {
    all_runtime_artifacts()
        .iter()
        .all(|artifact| verified_file_in(dir, artifact.name, artifact.sha256).is_ok())
}

fn find_build_stage_runtime_in(profile_dir: &Path) -> Option<PathBuf> {
    let build_dir = profile_dir.join("build");
    let mut entries: Vec<_> = std::fs::read_dir(&build_dir).ok()?.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        // Support both `<profile>/build/plenty-<hash>/out/runtime` and
        // `<profile>/build/plenty/<hash>/out/runtime`.
        if name.starts_with("plenty-") {
            let candidate = path.join("out").join("runtime");
            if all_artifacts_verified(&candidate) {
                return Some(canonical_dir(candidate));
            }
        } else if name == "plenty"
            && let Ok(hashes) = std::fs::read_dir(&path)
        {
            let mut hashes: Vec<_> = hashes.flatten().collect();
            hashes.sort_by_key(|h| h.file_name());
            for hash in hashes {
                let candidate = hash.path().join("out").join("runtime");
                if all_artifacts_verified(&candidate) {
                    return Some(canonical_dir(candidate));
                }
            }
        }
    }
    None
}

/// Locate the build script's staged `OUT_DIR/runtime/` directory beside a
/// freshly built release executable (`PLENTY_RELEASE_BUILD=1`, which omits
/// baked host paths). Verifies the full artifact manifest so candidates with a
/// matching application archive but a stale C archive are skipped.
fn find_build_stage_runtime() -> Option<PathBuf> {
    for exe in executable_paths() {
        let Some(profile_dir) = exe.parent() else {
            continue;
        };
        if let Some(found) = find_build_stage_runtime_in(profile_dir) {
            return Some(found);
        }
    }
    None
}

/// Copy all verified runtime artifacts for this compiler build into `directory`.
/// Used by release packaging and relocated-toolchain tests.
pub fn stage_runtime(directory: &Path) -> Result<()> {
    crate::validate_target(None)?;
    let source_dir = runtime_dir().or_else(|err| find_build_stage_runtime().ok_or(err))?;
    std::fs::create_dir_all(directory)?;
    for artifact in all_runtime_artifacts() {
        let src = verified_file_in(&source_dir, artifact.name, artifact.sha256)?;
        let dst = directory.join(artifact.name);
        if src.canonicalize().ok() == dst.canonicalize().ok() {
            continue;
        }
        std::fs::copy(&src, &dst).map_err(|e| {
            format!(
                "staging runtime artifact {} -> {}: {e}",
                src.display(),
                dst.display()
            )
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_build_stage_runtime_skips_stale_c_archives_across_both_layouts() {
        // Test both `<profile>/build/plenty-<hash>/out/runtime` and
        // `<profile>/build/plenty/<hash>/out/runtime`, placing a candidate with
        // the right `libplenty_runtime.a` but a corrupt C archive lexically
        // ahead of a complete valid candidate.
        let valid_src = runtime_dir().unwrap();
        let copy_all = |dst: &Path| {
            std::fs::create_dir_all(dst).unwrap();
            for artifact in all_runtime_artifacts() {
                std::fs::copy(valid_src.join(artifact.name), dst.join(artifact.name)).unwrap();
            }
        };
        let first_c = native_c_archives()[0].name;

        for (bad_rel, good_rel) in [
            (
                "build/plenty-0000/out/runtime",
                "build/plenty-1111/out/runtime",
            ),
            (
                "build/plenty/0000/out/runtime",
                "build/plenty/1111/out/runtime",
            ),
        ] {
            let profile = tempfile::tempdir().unwrap();
            let bad = profile.path().join(bad_rel);
            let good = profile.path().join(good_rel);
            copy_all(&bad);
            copy_all(&good);
            // Corrupt only a pure-C archive in the earlier directory while
            // keeping `libplenty_runtime.a` intact.
            std::fs::write(bad.join(first_c), b"stale c archive").unwrap();
            let found = find_build_stage_runtime_in(profile.path()).expect("valid candidate");
            assert_eq!(found, canonical_dir(good));
        }
    }

    #[test]
    fn same_process_identity_and_verification_detect_restored_mtime_edit() {
        let valid_src = runtime_dir().unwrap();
        let artifact = RuntimeArtifact {
            name: RUNTIME_ARCHIVE_NAME,
            sha256: RUNTIME_ARCHIVE_SHA256,
        };
        let staged = tempfile::tempdir().unwrap();
        let path = staged.path().join(artifact.name);
        std::fs::copy(valid_src.join(artifact.name), &path).unwrap();

        // Warm verification and record both platform and content-hash identities.
        verified_file_in(staged.path(), artifact.name, artifact.sha256).unwrap();
        let before_id = artifact_identity(staged.path(), &artifact).unwrap();
        let before_hash = hash_artifact_identity(&path).unwrap();

        // Flip one byte in place, preserving length and restoring `mtime`.
        // Wait past one coarse kernel timestamp tick (4 ms on Linux < 6.13) so
        // Unix `ctime` strictly advances even on fast tmpfs + SHA-NI hosts.
        std::thread::sleep(std::time::Duration::from_millis(15));
        let orig_mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        std::fs::write(&path, &bytes).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(orig_mtime)
            .unwrap();

        assert_ne!(
            artifact_identity(staged.path(), &artifact).unwrap(),
            before_id
        );
        assert_ne!(hash_artifact_identity(&path).unwrap(), before_hash);
        let err = verified_file_in(staged.path(), artifact.name, artifact.sha256)
            .unwrap_err()
            .to_string();
        assert!(err.contains("does not match this compiler build"), "{err}");
    }
}
