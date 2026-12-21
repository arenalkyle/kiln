//! `catchup.json`: when each Workspace's catch-up brief was last viewed, in local app data
//! (docs/FORMATS.md, "Catch-up file"). Losing it only makes the next brief start over.

use std::fs;

use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::index::workspace_hash;
use crate::settings::write_atomic;
use crate::workspace::Workspace;

/// Current file format version.
pub const VIEWED_VERSION: u64 = 1;

/// The parsed file, or `None` when it is missing or not JSON with a version.
fn read(dirs: &Dirs) -> Option<(u64, Value)> {
    let text = fs::read_to_string(dirs.catchup_file()).ok()?;
    let doc: Value = serde_json::from_str(&text).ok()?;
    let version = doc.get("v").and_then(Value::as_u64)?;
    Some((version, doc))
}

fn viewed_in(doc: &Value, ws: &Workspace) -> Option<OffsetDateTime> {
    let text = doc
        .get("workspaces")?
        .get(workspace_hash(ws))?
        .get("last_viewed")?
        .as_str()?;
    OffsetDateTime::parse(text, &Rfc3339).ok()
}

/// When the brief of `ws` was last marked viewed.
pub fn last_viewed(dirs: &Dirs, ws: &Workspace) -> Option<OffsetDateTime> {
    read(dirs)
        .filter(|(v, _)| *v == VIEWED_VERSION)
        .and_then(|(_, doc)| viewed_in(&doc, ws))
}

/// Records that everything up to `at` was seen. `at` is cut to whole seconds (Ticket timestamps
/// have no finer part, so this repeats a fact rather than losing one), and the mark never moves
/// back. Unknown keys and other Workspaces are kept; a file of a newer version is left alone.
pub fn mark_viewed(dirs: &Dirs, ws: &Workspace, at: OffsetDateTime) -> Result<OffsetDateTime> {
    let fail = |message: String| Error::Serialize {
        what: "catch-up file",
        message,
    };
    let at = at
        .to_offset(time::UtcOffset::UTC)
        .replace_nanosecond(0)
        .map_err(|e| fail(e.to_string()))?;
    let mut doc = match read(dirs) {
        Some((v, _)) if v > VIEWED_VERSION => {
            return Err(fail(format!(
                "{} has version {v}, written by a newer Kiln",
                dirs.catchup_file().display()
            )));
        }
        Some((VIEWED_VERSION, doc)) => doc,
        _ => json!({"v": VIEWED_VERSION}),
    };
    let at = viewed_in(&doc, ws).map_or(at, |old| old.max(at));
    if !doc.get("workspaces").is_some_and(Value::is_object) {
        doc["workspaces"] = json!({});
    }
    let entry = &mut doc["workspaces"][workspace_hash(ws)];
    if !entry.is_object() {
        *entry = json!({});
    }
    entry["last_viewed"] = json!(at.format(&Rfc3339).map_err(|e| fail(e.to_string()))?);
    let text = serde_json::to_string_pretty(&doc).map_err(|e| fail(e.to_string()))?;
    write_atomic(&dirs.catchup_file(), text.as_bytes())?;
    Ok(at)
}
