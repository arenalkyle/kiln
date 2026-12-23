#![allow(clippy::unwrap_used)]

use std::process::{Command, Output};

fn kiln(cfg: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kiln"))
        .args(args)
        .env("KILN_CONFIG_DIR", cfg.join("config"))
        .env("KILN_DATA_DIR", cfg.join("data"))
        .env_remove("KILN_WORKSPACE")
        .env_remove("KILN_SESSION")
        .output()
        .unwrap()
}

#[test]
fn version_and_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let v = kiln(tmp.path(), &["--version"]);
    assert!(v.status.success());
    assert!(String::from_utf8_lossy(&v.stdout).starts_with("kiln "));

    let p = kiln(tmp.path(), &["settings", "path"]);
    assert!(
        String::from_utf8_lossy(&p.stdout)
            .trim()
            .ends_with("settings.toml")
    );

    let s = kiln(tmp.path(), &["settings", "show", "--json"]);
    assert!(s.status.success());
    let j: serde_json::Value = serde_json::from_slice(&s.stdout).unwrap();
    assert_eq!(j["agent_command"], "claude");
}

#[test]
fn workspace_init_then_info() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    let ws_s = ws.to_str().unwrap();
    let init = kiln(tmp.path(), &["workspace", "init", ws_s, "--prefix", "TIX"]);
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let info = kiln(tmp.path(), &["workspace", "info", "--path", ws_s, "--json"]);
    assert!(info.status.success());
    let j: serde_json::Value = serde_json::from_slice(&info.stdout).unwrap();
    assert_eq!(j["prefix"], "TIX");
    assert_eq!(j["layout_ok"], true);
}

#[test]
fn errors_exit_one_with_stderr() {
    let tmp = tempfile::tempdir().unwrap();
    let bad = kiln(tmp.path(), &["workspace", "init", "x", "--prefix", "1bad"]);
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("invalid ID prefix"));
    assert!(bad.stdout.is_empty());

    let open = kiln(
        tmp.path(),
        &["workspace", "info", "--path", tmp.path().to_str().unwrap()],
    );
    assert_eq!(open.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&open.stderr).contains(".kiln"));
}
