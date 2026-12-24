//! The generated `kiln-scripts` skill: a list of the Workspace's Scripts (ADR-0009). Kiln only
//! rewrites the file while it is exactly as Kiln last wrote it; once anyone edits it, it is
//! theirs.

use std::fs;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::primer::{PrimerScript, read_scripts, script_line};
use crate::settings::write_atomic;
use crate::workspace::Workspace;

/// Scripts listed at most.
const MAX_LISTED: usize = 200;
const MARK: &str = "<!-- kiln:generated sha256=";

pub fn skill_path(ws: &Workspace) -> PathBuf {
    ws.root()
        .join(".claude")
        .join("skills")
        .join("kiln-scripts")
        .join("SKILL.md")
}

fn sha(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn render(scripts: &[PrimerScript]) -> String {
    let mut out = String::from(
        "---\nname: kiln-scripts\ndescription: Saved command paths and lookups of this Kiln \
         Workspace. Use before working out again how to do a repeated task or find something.\n\
         ---\n\n# Kiln Scripts\n\nEach Script is `scripts/<name>.md` in the Workspace \
         (`$KILN_WORKSPACE`). Read it and reuse its steps; check the machine it was recorded \
         on.\n\n",
    );
    if scripts.is_empty() {
        out.push_str("No Scripts yet.\n");
    }
    for s in scripts.iter().take(MAX_LISTED) {
        out.push_str(&script_line(s));
    }
    if scripts.len() > MAX_LISTED {
        out.push_str(&format!("- ... and {} more\n", scripts.len() - MAX_LISTED));
    }
    let hash = sha(&out);
    out.push_str(&format!("{MARK}{hash} -->\n"));
    out
}

/// Whether `text` is a file Kiln wrote and nobody has changed since (line ends aside).
fn untouched(text: &str) -> bool {
    let text = text.replace("\r\n", "\n");
    text.rfind(MARK).is_some_and(|at| {
        let (body, mark) = text.split_at(at);
        mark == format!("{MARK}{} -->\n", sha(body))
    })
}

/// Writes the skill when it is missing or Kiln's own and out of date. With no Scripts, no file
/// is created. Returns whether it was written.
pub fn refresh(ws: &Workspace) -> Result<bool> {
    let path = skill_path(ws);
    let scripts = read_scripts(ws);
    let old = match fs::read(&path) {
        Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(Error::io("read", &path, e)),
    };
    match &old {
        None if scripts.is_empty() => return Ok(false),
        Some(text) if !untouched(text) => return Ok(false),
        _ => {}
    }
    let text = render(&scripts);
    if old.is_some_and(|o| o.replace("\r\n", "\n") == text) {
        return Ok(false);
    }
    write_atomic(&path, text.as_bytes())?;
    Ok(true)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// At `fs::write(&path, text.replace('\n', …`: Kiln's own file is brought up to date, also
    /// after a CRLF checkout.
    ///
    /// At `for mine in`: Edited, or never Kiln's: left alone.
    #[test]
    fn the_skill_lists_scripts_and_never_clobbers_edits() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::init(dir.path(), "kiln").unwrap();
        let path = skill_path(&ws);
        assert!(!refresh(&ws).unwrap());
        assert!(!path.exists());

        fs::write(
            ws.root().join("scripts/one.md"),
            "---\ndescription: \"a `<b>` \u{202e}c\"\nmachine: box\n---\nsecret body\n",
        )
        .unwrap();
        assert!(refresh(&ws).unwrap());
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("- one: a b c (machine: box)\n"), "{text}");
        assert!(!text.contains("secret body"));
        assert!(!refresh(&ws).unwrap(), "nothing changed");

        fs::write(&path, text.replace('\n', "\r\n")).unwrap();
        fs::write(ws.root().join("scripts/two.md"), "x").unwrap();
        assert!(refresh(&ws).unwrap());
        assert!(fs::read_to_string(&path).unwrap().contains("- two\n"));

        for mine in [
            format!("{}my notes\n", fs::read_to_string(&path).unwrap()),
            fs::read_to_string(&path).unwrap().replace("two", "2"),
            "my own skill\n".to_owned(),
        ] {
            fs::write(&path, &mine).unwrap();
            assert!(!refresh(&ws).unwrap());
            assert_eq!(fs::read_to_string(&path).unwrap(), mine);
        }
    }
}
