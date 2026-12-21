//! Dependency-direction checks (CLAUDE.md): core has no gpui and depends on no other Kiln
//! crate; app/cli/hook depend on core only; hook stays tiny.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;
use std::sync::OnceLock;

use serde_json::Value;

struct Graph {
    /// package name -> direct dependency names (normal + build, not dev)
    deps: BTreeMap<String, BTreeSet<String>>,
}

impl Graph {
    /// Parsed once per test process: `cargo metadata` is slow, and every test needs the same graph.
    fn load() -> &'static Self {
        static GRAPH: OnceLock<Graph> = OnceLock::new();
        GRAPH.get_or_init(Self::read)
    }

    fn read() -> Self {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let out = Command::new(cargo)
            .args(["metadata", "--format-version", "1", "--locked"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let meta: Value = serde_json::from_slice(&out.stdout).unwrap();
        let names: BTreeMap<&str, &str> = meta["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["id"].as_str().unwrap(), p["name"].as_str().unwrap()))
            .collect();
        let mut deps = BTreeMap::new();
        for node in meta["resolve"]["nodes"].as_array().unwrap() {
            let name = names[node["id"].as_str().unwrap()].replace('_', "-");
            let set = node["deps"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|d| {
                    d["dep_kinds"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|k| k["kind"].as_str() != Some("dev"))
                })
                .map(|d| d["name"].as_str().unwrap().replace('_', "-"))
                .collect();
            deps.insert(name, set);
        }
        Self { deps }
    }

    fn direct(&self, pkg: &str) -> &BTreeSet<String> {
        &self.deps[pkg]
    }

    /// Transitive closure of dependency names. Resolve nodes carry the lib name; map by name.
    fn closure(&self, pkg: &str) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut stack = vec![pkg.to_string()];
        while let Some(p) = stack.pop() {
            let Some(direct) = self.deps.get(&p) else {
                continue;
            };
            for d in direct {
                if seen.insert(d.clone()) {
                    stack.push(d.clone());
                }
            }
        }
        seen
    }
}

fn is_gpui(name: &str) -> bool {
    name.starts_with("gpui")
}

#[test]
fn core_has_no_gpui_and_no_sibling_crates() {
    let g = Graph::load();
    let all = g.closure("kiln-core");
    let bad: Vec<_> = all
        .iter()
        .filter(|n| is_gpui(n) || ["kiln-app", "kiln-cli", "kiln-hook"].contains(&n.as_str()))
        .collect();
    assert!(bad.is_empty(), "kiln-core must not depend on {bad:?}");
}

#[test]
fn cli_and_hook_have_no_gpui() {
    let g = Graph::load();
    for pkg in ["kiln-cli", "kiln-hook"] {
        let bad: Vec<_> = g.closure(pkg).into_iter().filter(|n| is_gpui(n)).collect();
        assert!(bad.is_empty(), "{pkg} must not depend on {bad:?}");
    }
}

#[test]
fn binaries_depend_only_on_core_among_kiln_crates() {
    let g = Graph::load();
    for pkg in ["kiln-app", "kiln-cli", "kiln-hook"] {
        let kiln: BTreeSet<_> = g
            .direct(pkg)
            .iter()
            .filter(|n| n.starts_with("kiln-"))
            .cloned()
            .collect();
        assert!(
            kiln.iter().all(|n| n == "kiln-core"),
            "{pkg} depends on {kiln:?}"
        );
    }
}

#[test]
fn hook_stays_small() {
    let g = Graph::load();
    let heavy = [
        "clap",
        "tokio",
        "reqwest",
        "hyper",
        "wry",
        "tao",
        "rusqlite",
        "alacritty-terminal",
        "portable-pty",
        "anyhow",
        "serde-json",
    ];
    let all = g.closure("kiln-hook");
    let bad: Vec<_> = heavy.iter().filter(|h| all.contains(**h)).collect();
    assert!(bad.is_empty(), "kiln-hook pulls in heavy deps: {bad:?}");
}
