//! Text files shown in File tabs: load with a size and encoding check, and save without losing
//! line endings, the BOM or a change somebody else made on disk. No UI.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// Larger files are not opened in a tab.
pub const MAX_TEXT_BYTES: u64 = 2 * 1024 * 1024;

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// How the file breaks its lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    /// `\n` only, or no line break at all.
    Lf,
    /// Every break is `\r\n`; the text holds `\n` and saving restores `\r\n`.
    Crlf,
    /// Both: the text is kept exactly as it is.
    Mixed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextFile {
    /// Without the BOM; `\r\n` is `\n` when `ending` is [`LineEnding::Crlf`].
    pub text: String,
    pub bom: bool,
    pub ending: LineEnding,
    /// The bytes on disk when it was read, to notice later changes.
    pub disk: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Loaded {
    Text(TextFile),
    TooLarge(u64),
    /// Holds a NUL byte.
    Binary,
    NotUtf8,
}

/// Reads `path` as a text file.
pub fn load(path: &Path) -> Result<Loaded> {
    let read = |path: &Path| -> std::io::Result<Loaded> {
        let file = fs::File::open(path)?;
        let size = file.metadata()?.len();
        if size > MAX_TEXT_BYTES {
            return Ok(Loaded::TooLarge(size));
        }
        let mut bytes = Vec::new();
        file.take(MAX_TEXT_BYTES + 1).read_to_end(&mut bytes)?;
        Ok(decode(bytes))
    };
    read(path).map_err(|e| Error::io("read", path, e))
}

/// Classifies the bytes of a file.
pub fn decode(disk: Vec<u8>) -> Loaded {
    if disk.len() as u64 > MAX_TEXT_BYTES {
        return Loaded::TooLarge(disk.len() as u64);
    }
    if disk.contains(&0) {
        return Loaded::Binary;
    }
    let bom = disk.starts_with(BOM);
    let body = if bom { &disk[BOM.len()..] } else { &disk[..] };
    let Ok(body) = std::str::from_utf8(body) else {
        return Loaded::NotUtf8;
    };
    let breaks = body.matches('\n').count();
    let crlf = body.matches("\r\n").count();
    let ending = match crlf {
        0 => LineEnding::Lf,
        n if n == breaks => LineEnding::Crlf,
        _ => LineEnding::Mixed,
    };
    let text = match ending {
        LineEnding::Crlf => body.replace("\r\n", "\n"),
        _ => body.to_owned(),
    };
    Loaded::Text(TextFile {
        text,
        bom,
        ending,
        disk,
    })
}

/// The bytes to write for the editor's `text`. The trailing newline is whatever `text` has.
pub fn encode(text: &str, bom: bool, ending: LineEnding) -> Vec<u8> {
    let body = match ending {
        LineEnding::Lf => text.replace("\r\n", "\n"),
        LineEnding::Crlf => text.replace("\r\n", "\n").replace('\n', "\r\n"),
        LineEnding::Mixed => text.to_owned(),
    };
    let mut bytes = if bom { BOM.to_vec() } else { Vec::new() };
    bytes.extend_from_slice(body.as_bytes());
    bytes
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saved {
    Written,
    /// The file differs from what was read; nothing was written.
    Changed,
    /// The file no longer exists; nothing was written.
    Missing,
}

/// Atomically replaces `path` with `bytes`, keeping its permissions and following a symlink.
/// With `expected`, writes only while the file still holds those bytes; `None` overwrites.
pub fn save(path: &Path, bytes: &[u8], expected: Option<&[u8]>) -> Result<Saved> {
    if let Some(expected) = expected {
        match fs::read(path) {
            Ok(now) if now == expected => {}
            Ok(_) => return Ok(Saved::Changed),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Saved::Missing),
            Err(e) => return Err(Error::io("read", path, e)),
        }
    }
    write_in_place(path, bytes).map_err(|e| Error::io("write", path, e))?;
    Ok(Saved::Written)
}

fn write_in_place(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let is_link = fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let target: PathBuf = if is_link {
        fs::canonicalize(path)?
    } else {
        path.to_path_buf()
    };
    let permissions = fs::metadata(&target).ok().map(|m| m.permissions());
    if permissions.as_ref().is_some_and(fs::Permissions::readonly) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the file is read-only",
        ));
    }
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = target.with_file_name(format!(".{name}.{}.kiln-tmp", std::process::id()));
    let write = || -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        if let Some(p) = permissions {
            fs::set_permissions(&tmp, p)?;
        }
        fs::rename(&tmp, &target)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// The program and arguments of the user's external-editor command for `path`: `{path}` is
/// replaced, else the path is appended. `None` when the setting is blank.
pub fn editor_command(setting: &str, path: &Path) -> Option<(String, Vec<String>)> {
    let mut words = crate::session::split_command(setting).into_iter();
    let program = words.next()?;
    let path = path.display().to_string();
    let mut used = false;
    let mut args: Vec<String> = words
        .map(|w| {
            used |= w.contains("{path}");
            w.replace("{path}", &path)
        })
        .collect();
    if !used {
        args.push(path);
    }
    Some((program, args))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn text(bytes: &[u8]) -> TextFile {
        match decode(bytes.to_vec()) {
            Loaded::Text(t) => t,
            other => panic!("not text: {other:?}"),
        }
    }

    #[test]
    fn untouched_text_encodes_to_the_same_bytes() {
        for bytes in [
            &b""[..],
            b"a",
            b"a\n",
            b"a\r\nb\r\n",
            b"a\r\nb",
            b"a\r\nb\nc\r\n",
            b"a\rb\n",
            b"\xEF\xBB\xBFx\r\n",
            b"\xEF\xBB\xBF",
        ] {
            let t = text(bytes);
            assert_eq!(encode(&t.text, t.bom, t.ending), bytes, "{bytes:?}");
        }
    }

    #[test]
    fn edits_keep_the_file_line_endings_and_bom() {
        let t = text(b"\xEF\xBB\xBFa\r\nb\r\n");
        assert_eq!((t.text.as_str(), t.ending), ("a\nb\n", LineEnding::Crlf));
        assert_eq!(
            encode("a\nnew\r\nb\n", t.bom, t.ending),
            b"\xEF\xBB\xBFa\r\nnew\r\nb\r\n"
        );
        assert_eq!(encode("a\r\nb", false, LineEnding::Lf), b"a\nb");
        assert_eq!(text(b"a\r\nb\n").ending, LineEnding::Mixed);
    }

    #[test]
    fn binary_non_utf8_and_large_files_are_not_text() {
        assert_eq!(decode(b"a\0b".to_vec()), Loaded::Binary);
        assert_eq!(decode(b"caf\xE9".to_vec()), Loaded::NotUtf8);
        let big = vec![b'a'; MAX_TEXT_BYTES as usize + 1];
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("big.txt");
        fs::write(&p, &big).unwrap();
        assert_eq!(load(&p).unwrap(), Loaded::TooLarge(MAX_TEXT_BYTES + 1));
        assert!(load(&dir.path().join("none")).is_err());
    }

    #[test]
    fn save_refuses_a_file_changed_or_removed_since_it_was_read() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f.txt");
        fs::write(&p, "one").unwrap();
        assert_eq!(save(&p, b"two", Some(b"one")).unwrap(), Saved::Written);
        assert_eq!(save(&p, b"mine", Some(b"one")).unwrap(), Saved::Changed);
        assert_eq!(fs::read(&p).unwrap(), b"two");
        assert_eq!(save(&p, b"mine", None).unwrap(), Saved::Written);
        assert_eq!(fs::read(&p).unwrap(), b"mine");
        fs::remove_file(&p).unwrap();
        assert_eq!(save(&p, b"x", Some(b"mine")).unwrap(), Saved::Missing);
        assert!(!p.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_read_only_file_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f.txt");
        fs::write(&p, "one").unwrap();
        let mut perms = fs::metadata(&p).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&p, perms.clone()).unwrap();
        assert!(save(&p, b"two", None).is_err());
        assert_eq!(fs::read(&p).unwrap(), b"one");
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(&p, perms).unwrap();
    }

    #[test]
    fn editor_command_places_the_path() {
        let p = Path::new("dir/a b.txt");
        assert_eq!(editor_command("  ", p), None);
        assert_eq!(
            editor_command("code -w", p),
            Some(("code".into(), vec!["-w".into(), "dir/a b.txt".into()]))
        );
        assert_eq!(
            editor_command("\"my ed\" --file={path} -n", p),
            Some((
                "my ed".into(),
                vec!["--file=dir/a b.txt".into(), "-n".into()]
            ))
        );
    }
}
