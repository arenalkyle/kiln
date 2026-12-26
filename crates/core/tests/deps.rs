//! Dependency-direction checks (CLAUDE.md): core has no gpui and depends on no other Kiln
//! crate; app/cli/hook depend on core only; hook stays tiny.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

use serde_json::Value;

struct Graph {
    /// package name -> direct dependency names (normal + build, not dev)
    deps: BTreeMap<String, BTreeSet<String>>,
}

impl Graph {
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

/// One test: nextest runs each test in its own process, and `cargo metadata` is slow.
#[test]
fn dependency_direction() {
    let g = Graph::read();
    core_has_no_gpui_and_no_sibling_crates(&g);
    cli_and_hook_have_no_gpui(&g);
    binaries_depend_only_on_core_among_kiln_crates(&g);
    hook_stays_small(&g);
    assert_eq!(app_model_problems(&g), Vec::<String>::new());
}

fn app_model_problems(graph: &Graph) -> Vec<String> {
    let model = "kiln-app-model";
    let mut problems = Vec::new();
    for dep in graph.deps.get(model).into_iter().flatten() {
        if dep.starts_with("kiln-") && dep != "kiln-core" {
            problems.push(format!("{model} depends on {dep}"));
        }
    }
    for dep in graph.closure(model) {
        if is_gpui(&dep) || dep == "wry" || dep == "tao" {
            problems.push(format!("{model} pulls in {dep}"));
        }
    }
    for (name, direct) in &graph.deps {
        if name.starts_with("kiln-") && name != "kiln-app" && direct.contains(model) {
            problems.push(format!("{name} depends on {model}"));
        }
    }
    problems
}

#[test]
fn app_model_rules_catch_each_broken_edge() {
    let graph = |edges: &[(&str, &str)]| {
        let mut deps: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (from, to) in edges {
            deps.entry((*from).to_string())
                .or_default()
                .insert((*to).to_string());
        }
        Graph { deps }
    };
    let broken: [&[(&str, &str)]; 6] = [
        &[("kiln-app-model", "kiln-cli")],
        &[("kiln-app-model", "gpui")],
        &[("kiln-app-model", "wry")],
        &[("kiln-app-model", "helper"), ("helper", "tao")],
        &[("kiln-cli", "kiln-app-model")],
        &[("kiln-core", "kiln-app-model")],
    ];
    for edges in broken {
        let problems = app_model_problems(&graph(edges));
        assert_eq!(problems.len(), 1, "{edges:?}: {problems:?}");
    }
    let allowed = graph(&[
        ("kiln-app", "kiln-app-model"),
        ("kiln-app", "kiln-core"),
        ("kiln-app-model", "kiln-core"),
    ]);
    assert_eq!(app_model_problems(&allowed), Vec::<String>::new());
}

fn core_has_no_gpui_and_no_sibling_crates(g: &Graph) {
    let all = g.closure("kiln-core");
    let bad: Vec<_> = all
        .iter()
        .filter(|n| is_gpui(n) || ["kiln-app", "kiln-cli", "kiln-hook"].contains(&n.as_str()))
        .collect();
    assert!(bad.is_empty(), "kiln-core must not depend on {bad:?}");
}

fn cli_and_hook_have_no_gpui(g: &Graph) {
    for pkg in ["kiln-cli", "kiln-hook"] {
        let bad: Vec<_> = g.closure(pkg).into_iter().filter(|n| is_gpui(n)).collect();
        assert!(bad.is_empty(), "{pkg} must not depend on {bad:?}");
    }
}

fn binaries_depend_only_on_core_among_kiln_crates(g: &Graph) {
    for pkg in ["kiln-app", "kiln-cli", "kiln-hook"] {
        let kiln: BTreeSet<_> = g
            .direct(pkg)
            .iter()
            .filter(|n| n.starts_with("kiln-"))
            .cloned()
            .collect();
        assert!(
            kiln.iter()
                .all(|n| n == "kiln-core" || (pkg == "kiln-app" && n == "kiln-app-model")),
            "{pkg} depends on {kiln:?}"
        );
    }
}

fn hook_stays_small(g: &Graph) {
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

/// Workspace member names from `cargo metadata`, so a crate added later is covered too.
fn workspace_crates() -> Vec<String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args(["metadata", "--no-deps", "--format-version", "1", "--locked"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let meta: Value = serde_json::from_slice(&out.stdout).unwrap();
    meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap().to_string())
        .collect()
}

/// R-E6: a crate checked alone builds serde_json with the same features as the workspace.
/// Host tools (build deps, proc macros) are left out on purpose: they are not shipped code.
#[test]
fn serde_json_has_the_same_features_in_every_crate() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut seen = 0;
    for krate in workspace_crates() {
        let out = Command::new(&cargo)
            .args([
                "tree",
                "--locked",
                "--color",
                "never",
                "-p",
                &krate,
                "-e",
                "normal,dev,no-proc-macro",
                "--prefix",
                "none",
                "-f",
                "{p} [{f}]",
            ])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "cargo tree failed for {krate}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines().filter(|l| l.starts_with("serde_json v")) {
            seen += 1;
            // cargo tree marks repeated nodes with a trailing " (*)".
            let features = line
                .trim_end_matches(" (*)")
                .rsplit_once('[')
                .and_then(|(_, f)| f.strip_suffix(']'))
                .unwrap_or("");
            let has = |want: &str| features.split(',').any(|f| f == want);
            assert!(
                has("preserve_order") && has("raw_value"),
                "{krate} has serde_json without preserve_order and raw_value: {line}"
            );
        }
    }
    assert!(seen > 0, "no serde_json line seen in any crate");
}
