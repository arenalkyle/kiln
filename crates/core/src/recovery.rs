//! Recovery copies of unsaved edits, kept in local app data when the app is ended without
//! asking (OS quit, logout). The edited file is never written. See `docs/FORMATS.md`.

use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::Dirs;

/// Writes `text`, the unsaved edit of `source`, to a new file under the recovery folder, with
/// `<name>.source.txt` naming `source`. Returns the copy's path. Never replaces a file.
pub fn save(dirs: &Dirs, source: &Path, text: &str) -> io::Result<PathBuf> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    save_at(&dirs.recovery_dir(), millis, source, text)
}

fn save_at(dir: &Path, millis: u128, source: &Path, text: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let name = source
        .file_name()
        .map_or_else(|| "file".into(), |n| n.to_string_lossy());
    let mut n = 0u32;
    let (path, mut file) = loop {
        let path = dir.join(format!("{millis}-{n}-{name}"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => break (path, file),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    };
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    let mut note = path.clone().into_os_string();
    note.push(".source.txt");
    fs::write(note, source.display().to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_keeps_the_text_and_names_its_source_without_touching_it() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("notes.md");
        fs::write(&source, "on disk").unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));

        let copy = save(&dirs, &source, "unsaved").unwrap();

        assert!(copy.starts_with(dirs.recovery_dir()));
        assert_eq!(fs::read_to_string(&copy).unwrap(), "unsaved");
        let mut note = copy.into_os_string();
        note.push(".source.txt");
        assert_eq!(
            fs::read_to_string(note).unwrap(),
            source.display().to_string()
        );
        assert_eq!(fs::read_to_string(source).unwrap(), "on disk");
    }

    #[test]
    fn a_second_copy_at_the_same_instant_does_not_replace_the_first() {
        let tmp = tempfile::tempdir().unwrap();
        let source = Path::new("a/notes.md");

        let first = save_at(tmp.path(), 7, source, "one").unwrap();
        let second = save_at(tmp.path(), 7, source, "two").unwrap();

        assert_ne!(first, second);
        assert_eq!(fs::read_to_string(first).unwrap(), "one");
        assert_eq!(fs::read_to_string(second).unwrap(), "two");
    }
}
