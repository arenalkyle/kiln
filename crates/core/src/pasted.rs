//! Pictures pasted into a terminal: files in local app data that a program reads by path. See
//! `docs/FORMATS.md`, "Pasted pictures".

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use time::OffsetDateTime;

/// A larger picture is refused.
pub const MAX_BYTES: usize = 32 * 1024 * 1024;
/// How long a saved picture is kept.
pub const KEEP: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Writes `bytes` to a new file `<date>-<time>-<n>.<extension>` in `dir`.
pub fn save(dir: &Path, bytes: &[u8], extension: &str, now: OffsetDateTime) -> io::Result<PathBuf> {
    if bytes.len() > MAX_BYTES {
        return Err(io::Error::other("the picture is larger than 32 MB"));
    }
    fs::create_dir_all(dir)?;
    let stamp = format!(
        "{:04}-{:02}-{:02}-{:02}{:02}{:02}",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    );
    let mut n = 1u32;
    loop {
        let path = dir.join(format!("{stamp}-{n}.{extension}"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Removes the files in `dir` last written more than [`KEEP`] before `now`. What cannot be
/// read or removed stays for the next start.
pub fn clean_up(dir: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry.metadata().is_ok_and(|m| {
            m.is_file()
                && m.modified()
                    .ok()
                    .and_then(|at| now.duration_since(at).ok())
                    .is_some_and(|age| age > KEEP)
        });
        if old {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn saves_under_the_date_without_replacing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("pasted");
        let at = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
        let first = save(&dir, b"a", "png", at).unwrap();
        let second = save(&dir, b"b", "png", at).unwrap();
        assert_eq!(first, dir.join("2023-11-14-221320-1.png"));
        assert_eq!(second, dir.join("2023-11-14-221320-2.png"));
        assert_eq!(fs::read(first).unwrap(), b"a");
    }

    #[test]
    fn refuses_more_than_the_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("pasted");
        let big = vec![0; MAX_BYTES + 1];
        let at = OffsetDateTime::UNIX_EPOCH;
        assert!(save(&dir, &big, "png", at).is_err());
        assert!(!dir.exists());
    }

    #[test]
    fn cleans_up_by_age() {
        let tmp = tempfile::tempdir().unwrap();
        let path = save(tmp.path(), b"a", "png", OffsetDateTime::UNIX_EPOCH).unwrap();
        let written = fs::metadata(&path).unwrap().modified().unwrap();
        clean_up(tmp.path(), written + KEEP - Duration::from_secs(60));
        assert!(path.exists());
        clean_up(tmp.path(), written + KEEP + Duration::from_secs(60));
        assert!(!path.exists());
        clean_up(&tmp.path().join("absent"), written);
    }
}
