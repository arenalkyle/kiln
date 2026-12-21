//! Line-level model of a Ticket file. Every byte is kept, so untouched text round-trips exactly.

use std::path::Path;

use crate::error::{Error, Result};

pub(crate) const FENCE: &str = "---";

/// One top-level frontmatter entry: a key line plus its continuation lines, or a run of
/// blank/comment/stray lines (`key` is `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) key: Option<String>,
    /// Raw text including line terminators.
    pub(crate) raw: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Document {
    pub(crate) bom: String,
    pub(crate) open: String,
    pub(crate) entries: Vec<Entry>,
    pub(crate) close: String,
    pub(crate) body: String,
    pub(crate) eol: &'static str,
}

/// A line without its terminator.
pub(crate) fn content(line: &str) -> &str {
    line.trim_end_matches(['\r', '\n'])
}

/// The key of a top-level `key: value` line; `None` for indented, comment, blank or `- ` lines.
fn top_level_key(text: &str) -> Option<&str> {
    if text.is_empty() || text.starts_with([' ', '\t', '#', '-']) {
        return None;
    }
    let (key, _) = text.split_once(':')?;
    let key = key.trim().trim_matches(['"', '\'']);
    (!key.is_empty()).then_some(key)
}

fn push_line(entries: &mut Vec<Entry>, line: &str) {
    let text = content(line);
    if let Some(key) = top_level_key(text) {
        entries.push(Entry {
            key: Some(key.to_owned()),
            raw: line.to_owned(),
        });
        return;
    }
    let continues =
        matches!(text.chars().next(), Some(' ' | '\t')) || text == "-" || text.starts_with("- ");
    match entries.last_mut() {
        Some(last) if continues || last.key.is_none() => last.raw.push_str(line),
        _ => entries.push(Entry {
            key: None,
            raw: line.to_owned(),
        }),
    }
}

impl Document {
    /// A new file with empty frontmatter and body (LF line endings).
    pub(crate) fn empty() -> Self {
        Self {
            bom: String::new(),
            open: format!("{FENCE}\n"),
            entries: Vec::new(),
            close: format!("{FENCE}\n"),
            body: String::new(),
            eol: "\n",
        }
    }

    pub(crate) fn parse(text: &str, path: &Path) -> Result<Self> {
        let err = |message: &str| Error::Parse {
            path: path.to_path_buf(),
            message: message.to_owned(),
        };
        let (bom, text) = match text.strip_prefix('\u{feff}') {
            Some(rest) => ("\u{feff}".to_owned(), rest),
            None => (String::new(), text),
        };
        let mut lines = text.split_inclusive('\n');
        let open = lines
            .next()
            .filter(|l| content(l).trim_end() == FENCE)
            .ok_or_else(|| err("missing opening `---` line"))?;
        let eol = if open.ends_with("\r\n") { "\r\n" } else { "\n" };
        let mut entries: Vec<Entry> = Vec::new();
        let close = loop {
            let line = lines
                .next()
                .ok_or_else(|| err("missing closing `---` line"))?;
            if content(line).trim_end() == FENCE {
                break line;
            }
            let duplicate = top_level_key(content(line))
                .filter(|key| entries.iter().any(|e| e.key.as_deref() == Some(key)));
            if let Some(key) = duplicate {
                return Err(err(&format!("duplicate key `{key}`")));
            }
            push_line(&mut entries, line);
        };
        Ok(Self {
            bom,
            open: open.to_owned(),
            entries,
            close: close.to_owned(),
            body: lines.collect(),
            eol,
        })
    }

    pub(crate) fn frontmatter_text(&self) -> String {
        self.entries.iter().map(|e| e.raw.as_str()).collect()
    }

    pub(crate) fn to_text(&self) -> String {
        let mut out = String::with_capacity(
            self.bom.len() + self.open.len() + self.close.len() + self.body.len(),
        );
        out.push_str(&self.bom);
        out.push_str(&self.open);
        for entry in &self.entries {
            out.push_str(&entry.raw);
        }
        out.push_str(&self.close);
        out.push_str(&self.body);
        out
    }

    /// Replaces the entry for `key` (`Some` raw line, with terminator), removes it (`None`),
    /// or appends it when absent. Nothing else changes.
    pub(crate) fn set_field(&mut self, key: &str, line: Option<String>) {
        let index = self
            .entries
            .iter()
            .position(|e| e.key.as_deref() == Some(key));
        match (index, line) {
            (Some(i), Some(raw)) => self.entries[i].raw = raw,
            (Some(i), None) => {
                self.entries.remove(i);
            }
            (None, Some(raw)) => self.entries.push(Entry {
                key: Some(key.to_owned()),
                raw,
            }),
            (None, None) => {}
        }
    }

    /// Makes sure the closing fence ends with a line terminator before body text is appended.
    pub(crate) fn ensure_close_eol(&mut self) {
        if !self.close.ends_with('\n') {
            self.close.push_str(self.eol);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Document {
        Document::parse(text, Path::new("t.md")).unwrap()
    }

    #[test]
    fn splits_keys_and_keeps_continuations_and_stray_lines() {
        let doc = parse("---\nid: a\nlabels:\n  - x\n# note\n\ntitle: t\n---\nbody\n");
        let keys: Vec<Option<&str>> = doc.entries.iter().map(|e| e.key.as_deref()).collect();
        assert_eq!(keys, [Some("id"), Some("labels"), None, Some("title")]);
        assert_eq!(doc.entries[1].raw, "labels:\n  - x\n");
        assert_eq!(
            doc.to_text(),
            "---\nid: a\nlabels:\n  - x\n# note\n\ntitle: t\n---\nbody\n"
        );
    }

    #[test]
    fn duplicate_keys_are_rejected() {
        let err = Document::parse("---\nid: a\nid: b\n---\n", Path::new("t.md")).unwrap_err();
        assert!(err.to_string().contains("duplicate key `id`"));
    }

    #[test]
    fn missing_fences_are_rejected() {
        assert!(Document::parse("id: a\n", Path::new("t.md")).is_err());
        assert!(Document::parse("---\nid: a\n", Path::new("t.md")).is_err());
    }
}
