//! fontdb reads fonts.conf, but Linux desktops can also export fonts from
//! XDG data roots (for example Flatpak). Complete the database before layout.
use iced::advanced::graphics::text::cosmic_text::fontdb::{Database, Source};
use std::path::PathBuf;

fn directories(home: Option<PathBuf>, roots: &std::ffi::OsStr) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for root in home.into_iter().chain(std::env::split_paths(roots)) {
        if root.is_absolute() {
            let dir = root.join("fonts");
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    dirs
}

fn supplement(db: &mut Database, dirs: &[PathBuf]) {
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        let loaded = db.faces().any(|face| match &face.source {
            Source::File(path) | Source::SharedFile(path, _) => path.starts_with(dir),
            Source::Binary(_) => false,
        });
        if !loaded {
            db.load_fonts_dir(dir);
        }
    }
}

#[cfg(not(test))]
pub(super) fn prepare() {
    // Respect applications supplying their own restricted Fontconfig file.
    if std::env::var_os("FONTCONFIG_FILE").is_some() {
        return;
    }
    let home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let roots = std::env::var_os("XDG_DATA_DIRS").unwrap_or_default();
    let dirs = directories(home, &roots);
    if dirs.is_empty() {
        return;
    }
    // The font system is initialized once, before the event loop or any
    // paragraphs exist. No file discovery or cache invalidation during view.
    if let Ok(worker) = std::thread::Builder::new()
        .name("iced-fonts".into())
        .spawn(move || {
            let mut system = iced::advanced::graphics::text::font_system()
                .write()
                .unwrap_or_else(|e| e.into_inner());
            supplement(system.raw().db_mut(), &dirs);
        })
    {
        let _ = worker.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn data_roots_are_absolute_and_unique() {
        let dirs = directories(
            Some("/home/user/data".into()),
            std::ffi::OsStr::new(":/home/user/data:relative:/export/share:/export/share"),
        );
        assert_eq!(
            dirs,
            [
                std::path::Path::new("/home/user/data/fonts"),
                std::path::Path::new("/export/share/fonts")
            ]
        );
    }

    #[test]
    fn exported_faces_are_loaded_once() {
        let mut system = Database::new();
        system.load_system_fonts();
        let Some(file) = system.faces().find_map(|face| match &face.source {
            Source::File(path) if path.extension().is_some_and(|ext| ext == "ttf") => {
                Some(path.clone())
            }
            _ => None,
        }) else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("plenty-fonts-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let copy = dir.join("Export.ttf");
        std::fs::copy(file, &copy).unwrap();
        let mut db = Database::new();
        supplement(&mut db, std::slice::from_ref(&dir));
        let count = db.len();
        supplement(&mut db, std::slice::from_ref(&dir));
        std::fs::remove_file(copy).unwrap();
        std::fs::remove_dir(dir).unwrap();
        assert!(count > 0);
        assert_eq!(db.len(), count);
    }
}
