//! Working Docs: where a Ticket's or External ticket's document lives (docs/FORMATS.md,
//! "Working Doc") and how to create or save one.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::md::Doc;
use crate::settings::write_atomic;
use crate::ticket::{Ticket, validate_external_id};
use crate::workspace::Workspace;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocKind {
    Markdown,
    Html,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkingDoc {
    /// A local file (it may not exist yet when it comes from a `working_doc` override).
    File { path: PathBuf, kind: DocKind },
    /// An external link, opened in the system browser.
    Url(String),
}

impl WorkingDoc {
    /// How a file shows in a Primer or a label: Workspace-relative with `/` when inside it.
    pub fn display(&self, ws: &Workspace) -> String {
        match self {
            Self::Url(u) => u.clone(),
            Self::File { path, .. } => path.strip_prefix(ws.root()).map_or_else(
                |_| path.display().to_string(),
                |rel| rel.to_string_lossy().replace('\\', "/"),
            ),
        }
    }
}

/// True for `scheme://...` values (`http`, `https`, anything with `://`).
pub fn is_url(value: &str) -> bool {
    let value = value.trim();
    value.split_once("://").is_some_and(|(scheme, rest)| {
        !rest.is_empty()
            && !scheme.is_empty()
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

fn kind_of(path: &Path) -> DocKind {
    match path.extension().and_then(|e| e.to_str()) {
        Some(e) if e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm") => DocKind::Html,
        _ => DocKind::Markdown,
    }
}

/// `doc.md`, else `doc.html`, inside `dir`.
fn default_in(dir: &Path) -> Option<WorkingDoc> {
    [("doc.md", DocKind::Markdown), ("doc.html", DocKind::Html)]
        .into_iter()
        .find_map(|(name, kind)| {
            let path = dir.join(name);
            path.is_file().then_some(WorkingDoc::File { path, kind })
        })
}

fn from_override(ws: &Workspace, value: &str) -> WorkingDoc {
    let value = value.trim();
    if is_url(value) {
        return WorkingDoc::Url(value.to_owned());
    }
    let p = PathBuf::from(value);
    let path = if p.is_absolute() {
        p
    } else {
        ws.root().join(p)
    };
    let kind = kind_of(&path);
    WorkingDoc::File { path, kind }
}

/// The Working Doc of a Ticket: its `working_doc` override when set, else
/// `tickets/<id>/doc.md`, else `doc.html`; `None` when it has none.
pub fn resolve_for_ticket(ws: &Workspace, ticket: &Ticket) -> Option<WorkingDoc> {
    if let Some(v) = ticket
        .working_doc
        .as_deref()
        .filter(|v| !v.trim().is_empty())
    {
        return Some(from_override(ws, v));
    }
    default_in(&ws.tickets_dir().join(ticket.id.to_string()))
}

/// The Working Doc of an External ticket: `external/<ID>/doc.md`, else `doc.html`.
pub fn resolve_for_external(ws: &Workspace, id: &str) -> Option<WorkingDoc> {
    validate_external_id(id).ok()?;
    default_in(&ws.external_dir().join(id))
}

fn create_file(path: &Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| Error::io("create", dir, e))?;
    }
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| Error::io("create", path, e))?;
    f.write_all(text.as_bytes())
        .and_then(|()| f.sync_all())
        .map_err(|e| Error::io("write", path, e))
}

/// Creates the Working Doc of a Ticket with `# <title>` and returns it. An existing file is
/// never overwritten (the existing doc is returned). A `working_doc` override that is a file
/// path is created where it points; a URL override cannot be created.
pub fn create_for_ticket(ws: &Workspace, ticket: &Ticket) -> Result<WorkingDoc> {
    if let Some(existing) = resolve_for_ticket(ws, ticket) {
        match &existing {
            WorkingDoc::Url(_) => {
                return Err(Error::Session(
                    "the Working Doc is a link; clear `working_doc` to create a local one".into(),
                ));
            }
            WorkingDoc::File { path, .. } if path.is_file() => return Ok(existing),
            WorkingDoc::File { path, .. } => {
                create_file(path, &format!("# {}\n", ticket.title))?;
                return Ok(existing);
            }
        }
    }
    let path = ws.tickets_dir().join(ticket.id.to_string()).join("doc.md");
    create_file(&path, &format!("# {}\n", ticket.title))?;
    Ok(WorkingDoc::File {
        path,
        kind: DocKind::Markdown,
    })
}

/// Creates `external/<ID>/doc.md` (heading: the ID, then the title when known).
pub fn create_for_external(ws: &Workspace, id: &str, title: Option<&str>) -> Result<WorkingDoc> {
    validate_external_id(id)?;
    if let Some(existing) = resolve_for_external(ws, id) {
        return Ok(existing);
    }
    let path = ws.external_dir().join(id).join("doc.md");
    let heading = match title.filter(|t| !t.trim().is_empty()) {
        Some(t) => format!("# {id}: {t}\n"),
        None => format!("# {id}\n"),
    };
    create_file(&path, &heading)?;
    Ok(WorkingDoc::File {
        path,
        kind: DocKind::Markdown,
    })
}

/// The `title` of an External ticket's stub, when the stub exists and has one.
pub fn stub_title(ws: &Workspace, id: &str) -> Option<String> {
    let path = crate::ticket::external_path(ws, id).ok()?;
    crate::ticket::ExternalTicket::read(&path).ok()?.title
}

/// Writes `new` over `path` only when the file still holds `expected` (what the editor loaded).
/// Returns `false`, writing nothing, when the file changed meanwhile.
pub fn save_if_unchanged(path: &Path, expected: &str, new: &str) -> Result<bool> {
    let current = fs::read_to_string(path).map_err(|e| Error::io("read", path, e))?;
    if current != expected {
        return Ok(false);
    }
    write_atomic(path, new.as_bytes())?;
    Ok(true)
}

/// A markdown Working Doc open for light edits: the text, its parsed blocks, and a stamp of the
/// file as loaded. Every edit replaces exactly one source range and refuses to write when the
/// file changed on disk since it was loaded.
#[derive(Debug, Clone)]
pub struct DocFile {
    path: PathBuf,
    doc: Doc,
    stamp: Option<Stamp>,
}

/// Modification time and size: enough to notice another program's write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    modified: Option<std::time::SystemTime>,
    len: u64,
}

/// The current stamp of `path`; `None` when it cannot be read.
pub fn stamp_of(path: &Path) -> Option<Stamp> {
    let meta = fs::metadata(path).ok()?;
    Some(Stamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

impl DocFile {
    pub fn open(path: &Path) -> Result<Self> {
        let src = fs::read_to_string(path).map_err(|e| Error::io("read", path, e))?;
        Ok(Self {
            path: path.to_path_buf(),
            doc: Doc::parse(&src),
            stamp: stamp_of(path),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn doc(&self) -> &Doc {
        &self.doc
    }

    pub fn text(&self) -> &str {
        &self.doc.src
    }

    pub fn stamp(&self) -> Option<Stamp> {
        self.stamp
    }

    /// Whether the file's stamp differs from the one at load time.
    pub fn changed_on_disk(&self) -> bool {
        stamp_of(&self.path) != self.stamp
    }

    /// Re-reads the file.
    pub fn reload(&mut self) -> Result<()> {
        *self = Self::open(&self.path)?;
        Ok(())
    }

    fn apply(&mut self, new: Option<String>) -> Result<()> {
        let new =
            new.ok_or_else(|| Error::Session("that part of the document is not editable".into()))?;
        if save_if_unchanged(&self.path, &self.doc.src, &new)? {
            self.doc = Doc::parse(&new);
            self.stamp = stamp_of(&self.path);
            Ok(())
        } else {
            self.reload()?;
            Err(Error::Conflict(self.path.clone()))
        }
    }

    /// Replaces the source of top-level paragraph or heading `block`.
    pub fn replace_block(&mut self, block: usize, text: &str) -> Result<()> {
        let new = self.doc.replace_block(block, text);
        self.apply(new)
    }

    /// Replaces the text of item `item` of list `block`.
    pub fn replace_item(&mut self, block: usize, item: usize, text: &str) -> Result<()> {
        let new = self.doc.replace_item(block, item, text);
        self.apply(new)
    }

    /// Flips the checkbox of item `item` of list `block`.
    pub fn toggle_item(&mut self, block: usize, item: usize) -> Result<()> {
        let new = self.doc.toggle_item(block, item);
        self.apply(new)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::ticket::create_ticket;

    fn setup() -> (tempfile::TempDir, Workspace, Ticket) {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::init(dir.path(), "kiln").unwrap();
        let t = create_ticket(&ws, "Fix it", None).unwrap();
        (dir, ws, t)
    }

    #[test]
    fn urls_are_recognised() {
        assert!(is_url("https://x.test/a"));
        assert!(is_url("http://x"));
        assert!(!is_url("notes/doc.md"));
        assert!(!is_url("C:\\docs\\a.md"));
        assert!(!is_url("://x"));
    }

    #[test]
    fn default_locations_md_wins_over_html() {
        let (_d, ws, t) = setup();
        assert_eq!(resolve_for_ticket(&ws, &t), None);
        let dir = ws.tickets_dir().join(t.id.to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("doc.html"), "<p>x</p>").unwrap();
        assert_eq!(
            resolve_for_ticket(&ws, &t),
            Some(WorkingDoc::File {
                path: dir.join("doc.html"),
                kind: DocKind::Html
            })
        );
        fs::write(dir.join("doc.md"), "# x\n").unwrap();
        assert_eq!(
            resolve_for_ticket(&ws, &t),
            Some(WorkingDoc::File {
                path: dir.join("doc.md"),
                kind: DocKind::Markdown
            })
        );
    }

    #[test]
    fn override_url_and_relative_path_win() {
        let (_d, ws, mut t) = setup();
        let dir = ws.tickets_dir().join(t.id.to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("doc.md"), "# x\n").unwrap();
        t.working_doc = Some("https://docs.test/spec".into());
        assert_eq!(
            resolve_for_ticket(&ws, &t),
            Some(WorkingDoc::Url("https://docs.test/spec".into()))
        );
        t.working_doc = Some("notes/spec.html".into());
        assert_eq!(
            resolve_for_ticket(&ws, &t),
            Some(WorkingDoc::File {
                path: ws.root().join("notes/spec.html"),
                kind: DocKind::Html
            })
        );
        assert_eq!(
            resolve_for_ticket(&ws, &t).unwrap().display(&ws),
            "notes/spec.html"
        );
        t.working_doc = Some("  ".into());
        assert!(matches!(
            resolve_for_ticket(&ws, &t),
            Some(WorkingDoc::File {
                kind: DocKind::Markdown,
                ..
            })
        ));
    }

    #[test]
    fn create_makes_md_with_title_and_never_overwrites() {
        let (_d, ws, t) = setup();
        let doc = create_for_ticket(&ws, &t).unwrap();
        let WorkingDoc::File { path, kind } = &doc else {
            panic!()
        };
        assert_eq!(*kind, DocKind::Markdown);
        assert_eq!(fs::read_to_string(path).unwrap(), "# Fix it\n");
        fs::write(path, "# mine\n").unwrap();
        assert_eq!(create_for_ticket(&ws, &t).unwrap(), doc);
        assert_eq!(fs::read_to_string(path).unwrap(), "# mine\n");
    }

    #[test]
    fn create_follows_a_path_override_and_refuses_a_url() {
        let (_d, ws, mut t) = setup();
        t.working_doc = Some("docs/spec.md".into());
        create_for_ticket(&ws, &t).unwrap();
        assert!(ws.root().join("docs/spec.md").is_file());
        t.working_doc = Some("https://x.test".into());
        assert!(create_for_ticket(&ws, &t).is_err());
    }

    #[test]
    fn external_working_doc() {
        let (_d, ws, _t) = setup();
        assert_eq!(resolve_for_external(&ws, "UX-12"), None);
        let doc = create_for_external(&ws, "UX-12", Some("Login bug")).unwrap();
        assert_eq!(
            fs::read_to_string(ws.root().join("external/UX-12/doc.md")).unwrap(),
            "# UX-12: Login bug\n"
        );
        assert_eq!(resolve_for_external(&ws, "UX-12"), Some(doc));
        assert!(create_for_external(&ws, "../x", None).is_err());
    }

    /// At `fs::write(&p, "# Plan\n\nTheirs.\n").unwrap();`: Another program writes: the next edit
    /// is refused, nothing is overwritten, and the view holds the new text.
    ///
    /// At `assert!(f.toggle_item(0, 0).is_err());`: Non-editable targets are errors, not writes.
    #[test]
    fn doc_file_edits_one_range_and_refuses_a_stale_write() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("doc.md");
        let src = "# Plan\r\n\r\nFirst para.\r\n\r\n- [ ] one\r\n- [ ] two\r\n\r\nEnd.\r\n";
        fs::write(&p, src).unwrap();
        let mut f = DocFile::open(&p).unwrap();
        f.toggle_item(2, 1).unwrap();
        f.replace_block(1, "Second para.").unwrap();
        let after = fs::read_to_string(&p).unwrap();
        assert_eq!(
            after,
            "# Plan\r\n\r\nSecond para.\r\n\r\n- [ ] one\r\n- [x] two\r\n\r\nEnd.\r\n"
        );
        assert_eq!(f.text(), after);
        assert!(!f.changed_on_disk());
        fs::write(&p, "# Plan\n\nTheirs.\n").unwrap();
        assert!(f.changed_on_disk());
        let err = f.replace_block(1, "Mine").unwrap_err();
        assert!(matches!(err, Error::Conflict(_)));
        assert_eq!(fs::read_to_string(&p).unwrap(), "# Plan\n\nTheirs.\n");
        assert_eq!(f.text(), "# Plan\n\nTheirs.\n");
        assert!(f.toggle_item(0, 0).is_err());
    }

    #[test]
    fn save_refuses_when_the_file_changed() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("doc.md");
        fs::write(&p, "a\n").unwrap();
        assert!(save_if_unchanged(&p, "a\n", "b\n").unwrap());
        assert_eq!(fs::read_to_string(&p).unwrap(), "b\n");
        assert!(!save_if_unchanged(&p, "a\n", "c\n").unwrap());
        assert_eq!(fs::read_to_string(&p).unwrap(), "b\n");
    }
}
