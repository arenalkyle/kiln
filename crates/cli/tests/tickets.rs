#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;

use serde_json::Value;
use tempfile::TempDir;

struct Env {
    tmp: TempDir,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let env = Self { tmp };
        let out = env.run_in(
            env.tmp.path(),
            &["workspace", "init", "ws", "--prefix", "kiln"],
            false,
        );
        assert!(out.status.success(), "{}", text(&out.stderr));
        env
    }

    fn ws(&self) -> PathBuf {
        self.tmp.path().join("ws")
    }

    fn cmd(&self, cwd: &Path, with_ws: bool) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_kiln"));
        c.current_dir(cwd)
            .env("KILN_CONFIG_DIR", self.tmp.path().join("config"))
            .env("KILN_DATA_DIR", self.tmp.path().join("data"))
            .env_remove("KILN_WORKSPACE");
        if with_ws {
            c.env("KILN_WORKSPACE", self.ws());
        }
        c
    }

    fn run_in(&self, cwd: &Path, args: &[&str], with_ws: bool) -> Output {
        self.cmd(cwd, with_ws).args(args).output().unwrap()
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_in(self.tmp.path(), args, true)
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(out.status.success(), "{args:?}: {}", text(&out.stderr));
        text(&out.stdout)
    }

    fn json(&self, args: &[&str]) -> Value {
        let mut a = args.to_vec();
        a.push("--json");
        serde_json::from_str(&self.ok(&a)).unwrap()
    }

    fn code(&self, args: &[&str]) -> i32 {
        self.run(args).status.code().unwrap()
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn ids(v: &Value) -> Vec<&str> {
    v["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect()
}

#[test]
fn create_prints_the_id_and_show_json_has_the_documented_shape() {
    let e = Env::new();
    assert_eq!(e.ok(&["create", "First"]).trim(), "kiln-1");
    let out = e.ok(&[
        "create",
        "Second",
        "--priority",
        "high",
        "--label",
        "core",
        "--label",
        "ui",
        "--blocks",
        "kiln-1",
        "--discovered-from",
        "kiln-1",
        "--body",
        "Some body",
    ]);
    assert_eq!(out.trim(), "kiln-2");
    let v = e.json(&["show", "kiln-2"]);
    assert_eq!(v["id"], "kiln-2");
    assert_eq!(v["title"], "Second");
    assert_eq!(v["state"], "Not Started");
    assert_eq!(v["priority"], "high");
    assert_eq!(v["labels"], serde_json::json!(["core", "ui"]));
    assert_eq!(v["parent"], Value::Null);
    assert_eq!(v["blocks"], serde_json::json!(["kiln-1"]));
    assert_eq!(v["discovered_from"], serde_json::json!(["kiln-1"]));
    assert_eq!(v["blocked_by"], serde_json::json!([]));
    assert_eq!(v["children"], serde_json::json!([]));
    assert_eq!(v["closed"], Value::Null);
    assert_eq!(v["close_reason"], Value::Null);
    assert_eq!(v["ready"], true);
    assert!(v["body"].as_str().unwrap().contains("Some body"));
    assert_eq!(v["comments"], serde_json::json!([]));
    assert!(v["created"].as_str().unwrap().ends_with('Z'));
    assert!(v["path"].as_str().unwrap().ends_with("kiln-2.md"));
    let one = e.json(&["show", "kiln-1"]);
    assert_eq!(one["blocked_by"], serde_json::json!(["kiln-2"]));
    assert_eq!(one["ready"], false);
}

#[test]
fn create_json_and_children() {
    let e = Env::new();
    e.ok(&["create", "Parent"]);
    let v = e.json(&["create", "Child", "--parent", "kiln-1"]);
    assert_eq!(v["id"], "kiln-1.1");
    assert_eq!(v["parent"], "kiln-1");
    let p = e.json(&["show", "kiln-1"]);
    assert_eq!(p["children"], serde_json::json!(["kiln-1.1"]));
}

/// At `let old = "---\nid: kiln-9\ntitle: Old\nstate: …`: An old Done Ticket is hidden by default,
/// shown with --all, never deleted.
#[test]
fn list_filters_and_done_retention() {
    let e = Env::new();
    e.ok(&["create", "A", "--label", "x"]);
    e.ok(&["create", "B"]);
    e.ok(&["update", "kiln-2", "--state", "in-progress"]);
    let all = e.json(&["list"]);
    assert_eq!(ids(&all), ["kiln-1", "kiln-2"]);
    assert_eq!(ids(&e.json(&["list", "--label", "X"])), ["kiln-1"]);
    assert_eq!(
        ids(&e.json(&["list", "--state", "in-progress"])),
        ["kiln-2"]
    );
    assert_eq!(
        ids(&e.json(&["list", "--state", "Not Started"])),
        ["kiln-1"]
    );
    assert_eq!(e.code(&["list", "--state", "bogus"]), 1);

    let old = "---\nid: kiln-9\ntitle: Old\nstate: Done\ncreated: 2020-01-01T00:00:00Z\nupdated: 2020-01-02T00:00:00Z\nclosed: 2020-01-02T00:00:00Z\n---\n";
    fs::write(e.ws().join("tickets").join("kiln-9.md"), old).unwrap();
    assert_eq!(ids(&e.json(&["list"])), ["kiln-1", "kiln-2"]);
    assert_eq!(
        ids(&e.json(&["list", "--all"])),
        ["kiln-1", "kiln-2", "kiln-9"]
    );
    assert_eq!(e.json(&["show", "kiln-9"])["state"], "Done");
    let plain = e.ok(&["list"]);
    assert!(plain.contains("kiln-1") && plain.contains("Not Started"));
}

#[test]
fn ready_excludes_blocked_and_started_tickets() {
    let e = Env::new();
    assert_eq!(e.code(&["create", "Blocker", "--blocks", "kiln-1"]), 2);
    e.ok(&["create", "Target"]);
    e.ok(&["create", "Blocker", "--blocks", "kiln-1"]);
    e.ok(&["create", "Other"]);
    e.ok(&["update", "kiln-3", "--state", "in-progress"]);
    assert_eq!(ids(&e.json(&["ready"])), ["kiln-2"]);
    e.ok(&["close", "kiln-2", "--reason", "done"]);
    assert_eq!(ids(&e.json(&["ready"])), ["kiln-1"]);
    assert!(e.ok(&["ready"]).contains("kiln-1"));
}

#[test]
fn update_changes_only_the_requested_fields() {
    let e = Env::new();
    e.ok(&["create", "Target"]);
    e.ok(&["create", "Other"]);
    let path = e.ws().join("tickets").join("kiln-1.md");
    let mut text = fs::read_to_string(&path).unwrap();
    text = text.replace("---\nid:", "---\nx-keep: {a: 1}\nid:");
    text.push_str("\nBody stays.\n");
    fs::write(&path, &text).unwrap();

    let v = e.json(&[
        "update",
        "kiln-1",
        "--title",
        "Renamed",
        "--state",
        "in-progress",
        "--priority",
        "Urgent",
        "--add-label",
        "a",
        "--add-label",
        "b",
        "--remove-label",
        "a",
        "--add-blocks",
        "kiln-2",
        "--parent",
        "kiln-2",
    ]);
    assert_eq!(v["title"], "Renamed");
    assert_eq!(v["state"], "In Progress");
    assert_eq!(v["priority"], "urgent");
    assert_eq!(v["labels"], serde_json::json!(["b"]));
    assert_eq!(v["blocks"], serde_json::json!(["kiln-2"]));
    assert_eq!(v["parent"], "kiln-2");
    let after = fs::read_to_string(&path).unwrap();
    assert!(after.contains("x-keep: {a: 1}\n"));
    assert!(after.ends_with("Body stays.\n"));

    let v = e.json(&[
        "update",
        "kiln-1",
        "--remove-blocks",
        "kiln-2",
        "--parent",
        "none",
    ]);
    assert_eq!(v["blocks"], serde_json::json!([]));
    assert_eq!(v["parent"], Value::Null);
    assert_eq!(e.code(&["update", "kiln-1", "--state", "nope"]), 1);
    assert_eq!(e.code(&["update", "kiln-77", "--title", "x"]), 2);
}

#[test]
fn comment_appends_with_author() {
    let e = Env::new();
    e.ok(&["create", "T"]);
    let v = e.json(&["comment", "kiln-1", "first note"]);
    assert_eq!(v["comments"][0]["author"], "user");
    assert_eq!(v["comments"][0]["text"], "first note");
    let v = e.json(&["comment", "kiln-1", "second", "--author", "agent"]);
    assert_eq!(v["comments"][1]["author"], "agent");
    assert_eq!(v["comments"].as_array().unwrap().len(), 2);
    assert_eq!(e.code(&["comment", "kiln-1", "two\nlines"]), 1);
    assert_eq!(e.code(&["comment", "kiln-9", "x"]), 2);
}

#[test]
fn close_sets_done_closed_and_reason() {
    let e = Env::new();
    e.ok(&["create", "T"]);
    let v = e.json(&["close", "kiln-1", "--reason", "shipped"]);
    assert_eq!(v["state"], "Done");
    assert_eq!(v["close_reason"], "shipped");
    assert!(v["closed"].as_str().unwrap().ends_with('Z'));
    assert_eq!(e.json(&["show", "kiln-1"])["state"], "Done");
    assert_eq!(e.code(&["close", "kiln-1"]), 1);
    assert_eq!(e.code(&["close", "kiln-5", "--reason", "x"]), 2);
    let v = e.json(&["update", "kiln-1", "--state", "not-started"]);
    assert_eq!(v["closed"], Value::Null);
    assert_eq!(v["close_reason"], Value::Null);
}

#[test]
fn show_resolves_prefixes_and_reports_exit_codes() {
    let e = Env::new();
    e.ok(&["create", "One"]);
    for _ in 0..9 {
        e.ok(&["create", "More"]);
    }
    assert_eq!(e.json(&["show", "KILN-10"])["id"], "kiln-10");
    assert_eq!(e.json(&["show", "kiln-1"])["id"], "kiln-1");
    assert_eq!(e.code(&["show", "kiln-"]), 1);
    assert_eq!(e.code(&["show", "kiln-99"]), 2);
    assert_eq!(e.code(&["show", "kiln-99", "--json"]), 2);
    assert_eq!(e.code(&["show"]), 1);
    let human = e.ok(&["show", "kiln-1"]);
    assert!(human.contains("kiln-1") && human.contains("Not Started"));
}

#[test]
fn workspace_resolution_order() {
    let e = Env::new();
    e.ok(&["create", "Via env"]);
    let out = e.run_in(
        e.tmp.path(),
        &["--workspace", e.ws().to_str().unwrap(), "show", "kiln-1"],
        false,
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    let sub = e.ws().join("scripts");
    let out = e.run_in(&sub, &["show", "kiln-1"], false);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let out = e.run_in(e.tmp.path(), &["show", "kiln-1"], false);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("no Workspace found"));
    let cfg = e.tmp.path().join("config");
    fs::create_dir_all(&cfg).unwrap();
    fs::write(
        cfg.join("settings.toml"),
        format!("workspace_path = {:?}\n", e.ws().to_string_lossy()),
    )
    .unwrap();
    let out = e.run_in(e.tmp.path(), &["show", "kiln-1"], false);
    assert!(out.status.success(), "{}", text(&out.stderr));
}

#[test]
fn edits_made_outside_the_cli_are_picked_up() {
    let e = Env::new();
    e.ok(&["create", "T"]);
    let path = e.ws().join("tickets").join("kiln-1.md");
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("title: T", "title: Edited by hand");
    fs::write(&path, text).unwrap();
    assert_eq!(e.json(&["show", "kiln-1"])["title"], "Edited by hand");
}

/// `cargo test -p kiln-cli --release -- --ignored bench` prints the timing.
///
/// At `std::thread::sleep(std::time::Duration::from_milli …`: leave the racy-timestamp window
#[test]
#[ignore = "benchmark: 2,000 tickets"]
fn bench_ready_json_on_2000_tickets() {
    let e = Env::new();
    let dir = e.ws().join("tickets");
    for i in 1..=2000 {
        let blocks = if i % 3 == 0 {
            format!("[kiln-{}]", i + 1)
        } else {
            "[]".into()
        };
        let state = ["Not Started", "In Progress", "Done"][i % 3];
        let text = format!(
            "---\nid: kiln-{i}\ntitle: Ticket {i}\nstate: {state}\nlabels: [a, b]\nblocks: {blocks}\nparent: null\ndiscovered_from: []\ncreated: 2026-12-01T09:00:00Z\nupdated: 2026-12-01T09:00:00Z\n---\nBody\n"
        );
        fs::write(dir.join(format!("kiln-{i}.md")), text).unwrap();
    }
    let cold = Instant::now();
    e.ok(&["ready", "--json"]);
    let cold = cold.elapsed();
    std::thread::sleep(std::time::Duration::from_millis(2200));
    e.ok(&["ready", "--json"]);
    let mut best = u128::MAX;
    for _ in 0..5 {
        let t = Instant::now();
        e.ok(&["ready", "--json"]);
        best = best.min(t.elapsed().as_millis());
    }
    println!("kiln ready --json, 2000 tickets: cold {cold:?}, warm best of 5 {best} ms");
    assert!(best < 300, "warm run took {best} ms");
}

#[test]
fn ac_ticks_and_unticks_one_criterion() {
    let e = Env::new();
    let body = "## Acceptance criteria\n\n- [ ] a\n- [ ] b\n- [ ] c\n";
    e.ok(&["create", "First", "--body", body]);
    let path = e.ws().join("tickets").join("kiln-1.md");
    let before = fs::read_to_string(&path).unwrap();
    let ticked = before.replace("[ ] b", "[x] b");

    assert_eq!(e.ok(&["ac", "kiln-1", "2"]).trim(), "kiln-1");
    assert_eq!(fs::read_to_string(&path).unwrap(), ticked);
    e.ok(&["ac", "kiln-1", "2"]);
    assert_eq!(e.code(&["ac", "kiln-1", "4"]), 1);
    assert_eq!(e.code(&["ac", "kiln-9", "1"]), 2);
    assert_eq!(fs::read_to_string(&path).unwrap(), ticked);
    e.ok(&["ac", "kiln-1", "2", "--undo"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), before);

    // `--json` prints the Ticket, in the shape of `show`.
    let v = e.json(&["ac", "kiln-1", "2"]);
    assert_eq!(v, e.json(&["show", "kiln-1"]));
    assert!(v["body"].as_str().unwrap().contains("[x] b"), "{v}");
    assert_eq!(fs::read_to_string(&path).unwrap(), ticked);
}
