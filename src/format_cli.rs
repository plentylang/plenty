//! File discovery, read-only modes and staged replacement for `plenty fmt`.
use crate::{format_source, source_path};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "Usage: plenty fmt [--check | --diff] [FILE | DIRECTORY ...]
       plenty fmt [--stdin-filename NAME] -

Format files in place (default: current directory). --check lists changed paths
and --diff prints unified diffs. Both return 1 for differences. Errors return 2.
Use - to format stdin to stdout.";

#[derive(PartialEq)]
enum Mode {
    Write,
    Check,
    Diff,
}

fn replace(path: &Path, original: &str, formatted: &str) -> io::Result<()> {
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    staged.write_all(formatted.as_bytes())?;
    staged.flush()?;
    let metadata = path.symlink_metadata()?;
    if !metadata.is_file() || fs::read(path)? != original.as_bytes() {
        return Err(io::Error::other("file changed while formatting"));
    }
    staged.as_file().set_permissions(metadata.permissions())?;
    staged.persist(path)?;
    Ok(())
}

#[derive(Default)]
struct Files {
    directories: BTreeSet<PathBuf>,
    paths: BTreeMap<PathBuf, PathBuf>,
    failed: bool,
}

impl Files {
    fn error(&mut self, path: &Path, e: impl std::fmt::Display) {
        eprintln!("{}: {e}", path.display());
        self.failed = true;
    }
    fn discover(&mut self, path: PathBuf, explicit: bool) -> io::Result<()> {
        // symlink_metadata("link/") follows a directory link on Unix.
        // Check each named component, including a final link before a slash.
        if explicit {
            let mut prefix = PathBuf::new();
            for component in path.components() {
                prefix.push(component);
                if matches!(component, std::path::Component::Normal(_))
                    && prefix.symlink_metadata()?.is_symlink()
                {
                    return Err(io::Error::other("refusing to follow a symlink"));
                }
            }
        }
        let meta = path.symlink_metadata()?;
        if meta.is_dir() {
            // Only explicitly named regular files bypass directory exclusions.
            if path
                .file_name()
                .is_some_and(|n| n == "target" || n.to_string_lossy().starts_with('.'))
            {
                return Ok(());
            }
            if !self.directories.insert(path.canonicalize()?) {
                return Ok(());
            }
            let mut entries = Vec::new();
            for entry in fs::read_dir(&path)? {
                match entry {
                    Ok(e) => entries.push(e.path()),
                    Err(e) => self.error(&path, e),
                }
            }
            entries.sort();
            for child in entries {
                if let Err(e) = self.discover(child.clone(), false) {
                    self.error(&child, e);
                }
            }
        } else if meta.is_file() && source_path::is_module(&path) {
            self.paths.entry(path.canonicalize()?).or_insert(path);
        } else if explicit {
            return Err(io::Error::other(
                "expected a regular Plenty file or directory, not a symlink or unsupported path",
            ));
        }
        Ok(())
    }
}

fn process(path: &Path, mode: &Mode) -> Result<bool, Box<dyn std::error::Error>> {
    let source = fs::read_to_string(path)?;
    // Match the editor's absolute filename even when invoked inside std.
    let output = format_source(&std::path::absolute(path)?, &source)?;
    if output == source {
        return Ok(false);
    }
    match mode {
        Mode::Write => replace(path, &source, &output)?,
        Mode::Check => writeln!(io::stdout().lock(), "{}", path.display())?,
        Mode::Diff => {
            let name = path.to_string_lossy();
            let diff = similar::TextDiff::configure()
                .timeout(std::time::Duration::from_secs(2))
                .diff_lines(&source, &output);
            diff.unified_diff()
                .header(&name, &name)
                .to_writer(io::stdout().lock())?;
        }
    }
    Ok(true)
}

fn execute(args: Vec<OsString>) -> Result<u8, Box<dyn std::error::Error>> {
    let mut args = args.into_iter();
    let mut paths = Vec::new();
    let mut filename = None;
    let mut mode = Mode::Write;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => {
                writeln!(io::stdout().lock(), "{HELP}")?;
                return Ok(0);
            }
            Some("--check") if mode == Mode::Write => mode = Mode::Check,
            Some("--diff") if mode == Mode::Write => mode = Mode::Diff,
            Some("--stdin-filename") if filename.is_none() => {
                filename = Some(PathBuf::from(args.next().ok_or(HELP)?))
            }
            Some("--") => {
                paths.extend(args.map(PathBuf::from));
                break;
            }
            Some(s) if s.starts_with('-') && s != "-" => return Err(HELP.into()),
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    if paths.iter().any(|p| p == Path::new("-")) {
        if paths.len() != 1 || mode != Mode::Write {
            return Err(HELP.into());
        }
        let mut source = String::new();
        io::stdin().read_to_string(&mut source)?;
        let resolved = filename.as_ref().map(std::path::absolute).transpose()?;
        let name = filename.as_deref().unwrap_or(Path::new("<stdin>"));
        let output = format_source(resolved.as_deref().unwrap_or(name), &source)
            .map_err(|e| format!("{}: {e}", name.display()))?;
        io::stdout().lock().write_all(output.as_bytes())?;
        return Ok(0);
    }
    if filename.is_some() {
        return Err(HELP.into());
    }
    if paths.is_empty() {
        paths.push(PathBuf::from("."));
    }
    let mut files = Files::default();
    for path in paths {
        if let Err(e) = files.discover(path.clone(), true) {
            files.error(&path, e);
        }
    }
    let mut changed = false;
    for path in std::mem::take(&mut files.paths).into_values() {
        match process(&path, &mode) {
            Ok(change) => changed |= change,
            Err(e) => files.error(&path, e),
        }
    }
    Ok(if files.failed {
        2
    } else {
        u8::from(changed && mode != Mode::Write)
    })
}

pub fn run(args: Vec<OsString>) -> ExitCode {
    match execute(args) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("plenty fmt: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_change_preserves_destination_and_cleans_up_staging() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.p");
        fs::write(&path, "# newer").unwrap();
        assert!(replace(&path, "# original", "# original\n").is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "# newer");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }
}
