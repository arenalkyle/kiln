#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::process::{Command, Output};

use kiln_core::Workspace;
use serde_json::Value;

fn kiln(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kiln"))
        .args(args)
        .arg("--workspace")
        .arg(root.join("ws"))
        .env("KILN_CONFIG_DIR", root.join("config"))
        .env("KILN_DATA_DIR", root.join("data"))
        .output()
        .unwrap()
}

fn json(out: &Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn texts(list: &Value) -> Vec<String> {
    list["open"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            format!(
                "{} {}",
                i["priority"].as_str().unwrap(),
                i["text"].as_str().unwrap()
            )
        })
        .collect()
}

#[test]
fn add_list_move_and_done() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    Workspace::init(root.join("ws"), "kiln").unwrap();
    assert!(texts(&json(&kiln(root, &["todo", "--json"]))).is_empty());
    kiln(root, &["todo", "add", "one"]);
    kiln(root, &["todo", "add", "two", "--high"]);
    let list = json(&kiln(root, &["todo", "add", "three", "--low", "--json"]));
    assert_eq!(texts(&list), ["high two", "medium one", "low three"]);
    let list = json(&kiln(root, &["todo", "move", "3", "--to", "1", "--json"]));
    assert_eq!(texts(&list), ["high three", "high two", "medium one"]);
    let list = json(&kiln(root, &["todo", "move", "1", "--low", "--json"]));
    assert_eq!(texts(&list), ["high two", "medium one", "low three"]);
    let list = json(&kiln(root, &["todo", "done", "2", "--json"]));
    assert_eq!(texts(&list), ["high two", "low three"]);
    assert_eq!(list["done"][0]["text"], "one");
    let file = std::fs::read_to_string(root.join("ws").join("todo.md")).unwrap();
    assert!(file.contains("## Done\n\n- [x] one\n"), "{file}");
    assert!(!kiln(root, &["todo", "done", "9"]).status.success());
    assert!(!kiln(root, &["todo", "move", "1"]).status.success());
}

#[test]
fn medium_is_the_middle_priority_and_normal_still_moves() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    Workspace::init(root.join("ws"), "kiln").unwrap();
    kiln(root, &["todo", "add", "one"]);
    kiln(root, &["todo", "add", "two", "--low"]);
    let list = json(&kiln(root, &["todo", "move", "2", "--medium", "--json"]));
    assert_eq!(texts(&list), ["medium one", "medium two"]);
    let list = json(&kiln(root, &["todo", "move", "2", "--low", "--json"]));
    assert_eq!(texts(&list), ["medium one", "low two"]);
    let list = json(&kiln(root, &["todo", "move", "2", "--normal", "--json"]));
    assert_eq!(texts(&list), ["medium one", "medium two"]);
}
