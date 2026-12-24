#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;
use tempfile::TempDir;

use super::*;

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

/// Every file and folder below `root`, with the bytes of the files.
fn tree(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut all = BTreeMap::new();
    let mut next = vec![root.to_path_buf()];
    while let Some(dir) = next.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let bytes = path.is_file().then(|| fs::read(&path).unwrap());
            if path.is_dir() {
                next.push(path.clone());
            }
            all.insert(path, bytes);
        }
    }
    all
}

struct Home {
    _tmp: TempDir,
    first: First,
    other: PathBuf,
}

fn home() -> Home {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("first");
    put(&dir.join("skills/k/SKILL.md"), "skill");
    put(&dir.join("agents/a.md"), "agent");
    put(&dir.join("plugins/installed_plugins.json"), "{}");
    put(&dir.join("settings.json"), "{\"a\":1}");
    put(
        &dir.join("CLAUDE.md"),
        "See @inc.md, @docs/more.md and @rules/r.md.\n```\n@no.md\n```\n@.credentials.json @projects/p.jsonl `@code.md`\n",
    );
    put(&dir.join("inc.md"), "included @deep.md");
    put(&dir.join("deep.md"), "deep");
    put(&dir.join("docs/more.md"), "more");
    put(&dir.join("rules/r.md"), "rule");
    put(&dir.join("no.md"), "no");
    put(&dir.join("code.md"), "code");
    put(&dir.join(".credentials.json"), "secret");
    put(&dir.join("history.jsonl"), "h");
    put(&dir.join("projects/p.jsonl"), "talk");
    put(
        &dir.join(".claude.json"),
        r#"{"mcpServers":{"m":{"command":"x"}},"userID":"first"}"#,
    );
    let other = tmp.path().join("other");
    Home {
        first: First::named(dir),
        other,
        _tmp: tmp,
    }
}

impl Home {
    fn share(&self) -> Vec<String> {
        share(&self.first, &self.other).unwrap()
    }

    fn here(&self, rel: &str) -> PathBuf {
        self.other.join(rel)
    }

    fn there(&self, rel: &str) -> PathBuf {
        self.first.dir.join(rel)
    }
}

#[test]
fn shares_what_is_shared_and_leaves_the_first_account_as_it_was() {
    let h = home();
    let before = tree(&h.first.dir);
    put(
        &h.here(".claude.json"),
        r#"{"userID":"other","unknown":{"n":2}}"#,
    );
    assert_eq!(h.share(), Vec::<String>::new());
    assert_eq!(h.share(), Vec::<String>::new());
    for rel in [
        "skills/k/SKILL.md",
        "agents/a.md",
        "rules/r.md",
        "plugins/installed_plugins.json",
        "settings.json",
        "CLAUDE.md",
        "inc.md",
        "deep.md",
        "docs/more.md",
    ] {
        assert_eq!(text(&h.here(rel)), text(&h.there(rel)), "{rel}");
    }
    for rel in [
        "no.md",
        "code.md",
        ".credentials.json",
        "history.jsonl",
        "projects",
        "keybindings.json",
        "commands",
    ] {
        assert!(!h.here(rel).exists(), "{rel}");
    }
    assert!(!is_link(&h.here("plugins")));
    let json: Value = serde_json::from_str(&text(&h.here(".claude.json"))).unwrap();
    assert_eq!(
        json,
        json!({"userID":"other","unknown":{"n":2},"mcpServers":{"m":{"command":"x"}}})
    );
    assert_eq!(tree(&h.first.dir), before);
}

#[cfg(unix)]
#[test]
fn folders_are_links_and_plugins_are_not() {
    let h = home();
    h.share();
    for name in ["skills", "agents", "rules"] {
        assert!(is_link(&h.here(name)), "{name}");
    }
    assert!(!is_link(&h.here("plugins")));
    put(&h.there("skills/new/SKILL.md"), "new");
    assert_eq!(text(&h.here("skills/new/SKILL.md")), "new");
}

#[test]
fn a_file_changed_on_both_sides_is_kept_as_a_backup() {
    let h = home();
    h.share();
    put(&h.here("settings.json"), "{\"mine\":true}");
    assert_eq!(h.share(), Vec::<String>::new());
    assert_eq!(text(&h.here("settings.json")), "{\"mine\":true}");
    put(&h.there("settings.json"), "{\"a\":22}");
    let notices = h.share();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("settings.json.kiln-backup"));
    assert_eq!(text(&h.here("settings.json")), "{\"a\":22}");
    assert_eq!(
        text(&h.here("settings.json.kiln-backup")),
        "{\"mine\":true}"
    );
    put(&h.here("settings.json"), "{\"again\":1}");
    put(&h.there("settings.json"), "{\"a\":333}");
    h.share();
    assert_eq!(
        text(&h.here("settings.json.kiln-backup")),
        "{\"mine\":true}"
    );
    assert_eq!(
        text(&h.here("settings.json.kiln-backup-2")),
        "{\"again\":1}"
    );
}

#[test]
fn an_unchanged_copy_follows_the_first_account_and_its_removals() {
    let h = home();
    h.share();
    put(&h.there("plugins/cache/p/run.sh"), "one");
    h.share();
    put(&h.there("plugins/cache/p/run.sh"), "three");
    assert_eq!(h.share(), Vec::<String>::new());
    assert_eq!(text(&h.here("plugins/cache/p/run.sh")), "three");
    put(&h.here("plugins/own.json"), "own");
    fs::remove_dir_all(h.there("plugins/cache")).unwrap();
    fs::remove_file(h.there("settings.json")).unwrap();
    put(&h.there("CLAUDE.md"), "nothing included");
    fs::remove_file(h.there("inc.md")).unwrap();
    assert_eq!(h.share(), Vec::<String>::new());
    assert!(!h.here("plugins/cache").exists());
    assert!(!h.here("settings.json").exists());
    assert!(!h.here("inc.md").exists());
    assert_eq!(text(&h.here("plugins/own.json")), "own");
}

#[test]
fn a_broken_link_is_replaced_and_nothing_is_written_through_a_link() {
    let h = home();
    fs::create_dir_all(&h.other).unwrap();
    let gone = h.first.dir.with_file_name("gone");
    fs::create_dir_all(&gone).unwrap();
    assert!(make_link(&gone, &h.here("skills")));
    fs::remove_dir(&gone).unwrap();
    assert!(make_link(&h.there("plugins"), &h.here("plugins")));
    assert!(make_link(&h.there("skills"), &h.here("commands")));
    let before = tree(&h.first.dir);
    assert_eq!(h.share(), Vec::<String>::new());
    assert_eq!(text(&h.here("skills/k/SKILL.md")), "skill");
    assert!(!is_link(&h.here("plugins")));
    assert!(!h.here("commands").exists());
    assert_eq!(tree(&h.first.dir), before);
}

#[test]
fn removing_a_folder_never_removes_what_its_links_point_to() {
    let h = home();
    fs::create_dir_all(h.here("projects")).unwrap();
    assert!(make_link(&h.there("skills"), &h.here("skills")));
    assert!(make_link(&h.first.dir, &h.here("projects/all")));
    assert!(is_link(&h.here("skills")));
    let before = tree(&h.first.dir);
    remove_tree(&h.other).unwrap();
    assert!(!h.other.exists());
    assert_eq!(tree(&h.first.dir), before);
}

#[test]
fn mcp_servers_wait_while_a_claude_runs_there() {
    let h = home();
    let running = h.here(&format!("sessions/{}.json", std::process::id()));
    put(&running, "{}");
    h.share();
    assert!(!h.here(".claude.json").exists());
    fs::remove_file(running).unwrap();
    h.share();
    assert!(text(&h.here(".claude.json")).contains("\"m\""));
    put(&h.there(".claude.json"), "{}");
    h.share();
    assert!(!text(&h.here(".claude.json")).contains("mcpServers"));
}

#[test]
fn a_folder_inside_the_first_account_is_refused() {
    let h = home();
    assert!(share(&h.first, &h.there("skills/inside")).is_err());
    assert_eq!(share(&h.first, &h.first.dir).unwrap(), Vec::<String>::new());
}
