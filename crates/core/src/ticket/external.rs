//! External ticket stubs: `external/<ID>.md`, a local file for a ticket that lives in another
//! tracker (docs/FORMATS.md, "External ticket stub"). Same round-trip rules as Tickets: unknown
//! keys and the body are kept byte for byte. Never synced with the tracker.

use std::fs;
use std::path::{Path, PathBuf};

use time::OffsetDateTime;

use super::file::Document;
use super::frontmatter::{Reader, render_scalar, render_time};
use super::{create_new, now_utc};
use crate::error::{Error, Result};
use crate::settings::write_atomic;
use crate::workspace::Workspace;

const FIELD_COUNT: usize = 4;

/// IDs are used as file names: ASCII letters, digits, `-` and `_`, starting with a letter or digit.
pub fn validate_external_id(id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    if ok {
        Ok(())
    } else {
        Err(Error::InvalidExternalId(id.to_owned()))
    }
}

/// `<workspace>/external/<ID>.md`.
pub fn external_path(ws: &Workspace, id: &str) -> Result<PathBuf> {
    validate_external_id(id)?;
    Ok(ws.external_dir().join(format!("{id}.md")))
}

/// IDs of the stub files in `external/` (file names without `.md`), sorted.
pub fn list_external_ids(ws: &Workspace) -> Vec<String> {
    let Ok(read) = fs::read_dir(ws.external_dir()) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = read
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".md")
                .filter(|s| !s.starts_with('.') && validate_external_id(s).is_ok())
                .map(str::to_owned)
        })
        .collect();
    ids.sort();
    ids
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExternalTicket {
    pub id: String,
    /// From the Settings URL template; empty when the prefix has none.
    pub url: String,
    pub title: Option<String>,
    pub created: OffsetDateTime,
    doc: Document,
    baseline: Vec<Option<String>>,
}

impl ExternalTicket {
    pub fn new(id: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            url: url.into(),
            title: None,
            created: now_utc(),
            doc: Document::empty(),
            baseline: Vec::new(),
        }
    }

    pub fn body(&self) -> &str {
        &self.doc.body
    }

    pub fn set_body(&mut self, text: &str) {
        self.doc.ensure_close_eol();
        let mut body = text.to_owned();
        if !body.is_empty() && !body.ends_with('\n') {
            body.push_str(self.doc.eol);
        }
        self.doc.body = body;
    }

    pub fn read(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).map_err(|e| Error::io("read", path, e))?;
        Self::parse(&text, path)
    }

    /// Parses stub text. `id` falls back to the file name; `url` and `created` are optional on
    /// read (a hand-made stub may omit them).
    pub fn parse(text: &str, path: &Path) -> Result<Self> {
        let doc = Document::parse(text, path)?;
        let r = Reader::load(&doc.frontmatter_text(), path)?;
        let id = match r.text("id")? {
            Some(id) => id,
            None => path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_owned)
                .ok_or_else(|| r.error("id", "is missing"))?,
        };
        let mut stub = Self {
            id,
            url: r.text("url")?.unwrap_or_default(),
            title: r.text("title")?,
            created: r.time("created")?.unwrap_or(OffsetDateTime::UNIX_EPOCH),
            doc,
            baseline: Vec::new(),
        };
        stub.baseline = stub.field_values()?.into_iter().map(|(_, v)| v).collect();
        Ok(stub)
    }

    pub fn render(&self) -> Result<String> {
        Ok(self.planned()?.0.to_text())
    }

    pub fn save(&mut self, path: &Path) -> Result<()> {
        let (doc, baseline) = self.planned()?;
        write_atomic(path, doc.to_text().as_bytes())?;
        self.doc = doc;
        self.baseline = baseline;
        Ok(())
    }

    fn field_values(&self) -> Result<Vec<(&'static str, Option<String>)>> {
        let values = vec![
            ("id", Some(render_scalar(&self.id)?)),
            (
                "url",
                (!self.url.is_empty())
                    .then(|| render_scalar(&self.url))
                    .transpose()?,
            ),
            (
                "title",
                self.title.as_deref().map(render_scalar).transpose()?,
            ),
            ("created", Some(render_time(self.created)?)),
        ];
        debug_assert_eq!(values.len(), FIELD_COUNT);
        Ok(values)
    }

    fn planned(&self) -> Result<(Document, Vec<Option<String>>)> {
        let fields = self.field_values()?;
        let mut doc = self.doc.clone();
        let eol = doc.eol;
        for (i, (key, value)) in fields.iter().enumerate() {
            let old = self.baseline.get(i).cloned().flatten();
            if old == *value {
                continue;
            }
            let line = value.as_ref().map(|v| format!("{key}: {v}{eol}"));
            doc.set_field(key, line);
        }
        let baseline = fields.into_iter().map(|(_, v)| v).collect();
        Ok((doc, baseline))
    }
}

/// Makes sure `external/<id>.md` exists: creates it (atomically, never overwriting) when
/// missing. Returns the stub and whether this call created it. Idempotent and safe to call from
/// several processes at once.
///
/// At `Err(_) if path.is_file() => …`: Lost a race with another process: use the file that won.
pub fn ensure_external_stub(ws: &Workspace, id: &str, url: &str) -> Result<(ExternalTicket, bool)> {
    let path = external_path(ws, id)?;
    if path.is_file() {
        return Ok((ExternalTicket::read(&path)?, false));
    }
    let stub = ExternalTicket::new(id, url);
    match create_new(&path, stub.render()?.as_bytes()) {
        Ok(()) => Ok((stub, true)),
        Err(_) if path.is_file() => Ok((ExternalTicket::read(&path)?, false)),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn ws() -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::init(dir.path(), "kiln").unwrap();
        (dir, ws)
    }

    #[test]
    fn ids_are_file_name_safe() {
        for ok in ["UX-692", "a", "ABC_1", "9x"] {
            assert!(validate_external_id(ok).is_ok(), "{ok}");
        }
        for bad in ["", "-x", "a/b", "a\\b", "a.b", "a b", "..", "é"] {
            assert!(validate_external_id(bad).is_err(), "{bad}");
        }
    }

    /// At `fs::write(&path, …`: A user edit is never overwritten by a second call.
    #[test]
    fn ensure_creates_once_and_is_idempotent() {
        let (_d, ws) = ws();
        let (stub, created) =
            ensure_external_stub(&ws, "UX-12", "https://linear.app/x/issue/UX-12").unwrap();
        assert!(created);
        assert_eq!(stub.id, "UX-12");
        let path = ws.root().join("external/UX-12.md");
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with("---\nid: UX-12\nurl: 'https://linear.app/x/issue/UX-12'\ncreated: ")
        );
        fs::write(&path, format!("{text}notes\n")).unwrap();
        let (again, created) = ensure_external_stub(&ws, "UX-12", "other").unwrap();
        assert!(!created);
        assert_eq!(again.url, "https://linear.app/x/issue/UX-12");
        assert_eq!(again.body(), "notes\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), format!("{text}notes\n"));
        assert_eq!(list_external_ids(&ws), ["UX-12"]);
    }

    #[test]
    fn round_trips_unknown_keys_and_body() {
        let text = "---\r\nid: UX-1\r\nurl: https://x.test/UX-1\r\nowner: kyle # who\r\ncreated: 2026-12-21T10:00:00Z\r\n---\r\nFree notes.\r\n\r\n- a\r\n";
        let stub = ExternalTicket::parse(text, Path::new("UX-1.md")).unwrap();
        assert_eq!(stub.render().unwrap(), text);
        let mut stub = stub;
        stub.title = Some("Fix the thing".into());
        let out = stub.render().unwrap();
        assert_eq!(
            out,
            "---\r\nid: UX-1\r\nurl: https://x.test/UX-1\r\nowner: kyle # who\r\ncreated: 2026-12-21T10:00:00Z\r\ntitle: Fix the thing\r\n---\r\nFree notes.\r\n\r\n- a\r\n"
        );
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("UX-1.md");
        stub.save(&p).unwrap();
        let back = ExternalTicket::read(&p).unwrap();
        assert_eq!(back.title.as_deref(), Some("Fix the thing"));
        assert_eq!(back.render().unwrap(), out);
    }

    #[test]
    fn hand_made_stub_without_keys_still_reads() {
        let stub = ExternalTicket::parse("---\n---\nhi\n", Path::new("UX-7.md")).unwrap();
        assert_eq!(stub.id, "UX-7");
        assert_eq!(stub.url, "");
        assert_eq!(stub.render().unwrap(), "---\n---\nhi\n");
    }

    #[test]
    fn bad_ids_are_refused() {
        let (_d, ws) = ws();
        assert!(ensure_external_stub(&ws, "../x", "").is_err());
        assert!(!ws.root().join("x.md").exists());
    }
}
