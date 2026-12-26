#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn tracked() -> Vec<String> {
    tracked_in(&root())
}

fn tracked_in(folder: &Path) -> Vec<String> {
    let out = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .split_terminator('\0')
        .filter(|file| folder.join(file).exists())
        .map(str::to_owned)
        .collect()
}

fn text(file: &str) -> String {
    String::from_utf8_lossy(&std::fs::read(root().join(file)).unwrap()).into_owned()
}

const MOVED: &[&str] = &[
    "tickets_model",
    "status_bar_model",
    "warnings_model",
    "panel_sides",
    "chips",
    "diff_poll",
];

#[test]
fn app_holds_none_of_the_moved_modules() {
    let mut found = Vec::new();
    for name in MOVED {
        for path in [
            format!("crates/app/src/{name}.rs"),
            format!("crates/app/src/{name}"),
        ] {
            if root().join(&path).exists() {
                found.push(path);
            }
        }
    }
    for file in tracked() {
        if !file.starts_with("crates/app/src/") || !file.ends_with(".rs") {
            continue;
        }
        for line in text(&file).lines() {
            let line = line.trim();
            let item = line
                .strip_prefix("pub(crate) ")
                .or_else(|| line.strip_prefix("pub "))
                .unwrap_or(line);
            if let Some(name) = item
                .strip_prefix("mod ")
                .and_then(|rest| rest.strip_suffix(';'))
                && MOVED.contains(&name)
            {
                found.push(format!("{file}: {line}"));
            }
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

fn names_a_machine(line: &str) -> bool {
    let starts_word = |at: usize| {
        !line[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let host = ["HOST=", "KILN_BUILD_HOST="].iter().any(|key| {
        line.match_indices(key)
            .any(|(at, _)| starts_word(at) && is_name(&line[at + key.len()..]))
    });
    let ssh = line.match_indices("ssh ").any(|(at, command)| {
        starts_word(at)
            && arguments(&line[at + command.len()..])
                .first()
                .is_some_and(|word| is_name(word))
    });
    let scp = line.match_indices("scp ").any(|(at, command)| {
        starts_word(at)
            && arguments(&line[at + command.len()..]).iter().any(|word| {
                is_name(word)
                    && unquoted(word)
                        .split_once(':')
                        .is_some_and(|(name, _)| name.len() >= 2)
            })
    });
    host || ssh || scp
}

fn unquoted(word: &str) -> &str {
    word.strip_prefix(['"', '\'']).unwrap_or(word)
}

fn is_name(word: &str) -> bool {
    unquoted(word).starts_with(|c: char| c.is_ascii_alphabetic())
}

fn arguments(rest: &str) -> Vec<&str> {
    let mut words = rest.split_whitespace();
    let mut found = Vec::new();
    while let Some(word) = words.next() {
        if !word.starts_with('-') {
            found.push(word);
        } else if ["-o", "-i", "-p", "-l", "-F"].contains(&word) {
            words.next();
        }
    }
    found
}

fn documents_read(file: &str, source: &str) -> Vec<String> {
    let parts: Vec<&str> = file.split('/').collect();
    let folder = &parts[..parts.len() - 1];
    let krate = &parts[..parts.len().min(2)];
    let mut found = BTreeSet::new();
    for literal in literals(source) {
        if !literal.contains("../") {
            continue;
        }
        for base in [folder, krate] {
            if let Some(path) = resolve(base, &literal)
                && is_document(&path)
            {
                found.insert(path);
            }
        }
    }
    found.into_iter().collect()
}

fn resolve(base: &[&str], relative: &str) -> Option<String> {
    let mut path = base.to_vec();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                path.pop()?;
            }
            _ => path.push(part),
        }
    }
    Some(path.join("/"))
}

fn is_document(path: &str) -> bool {
    path.starts_with("docs/") || path == "LICENSE" || (!path.contains('/') && path.ends_with(".md"))
}

fn literals(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = source;
    while let Some(first) = rest.chars().next() {
        let hashes = rest
            .strip_prefix('r')
            .map(|raw| raw.len() - raw.trim_start_matches('#').len());
        let skipped = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            rest.find("*/").map_or(rest.len(), |end| end + 2)
        } else if let Some(count) = hashes.filter(|&n| rest[1 + n..].starts_with('"')) {
            let body = &rest[2 + count..];
            let close = format!("\"{}", "#".repeat(count));
            let end = body.find(&close).unwrap_or(body.len());
            found.push(body[..end].to_owned());
            (2 + count + end + close.len()).min(rest.len())
        } else if first == '"' {
            let body = &rest[1..];
            let end = closing(body, '"');
            found.push(body[..end].to_owned());
            (end + 2).min(rest.len())
        } else if first == '\'' {
            let mut next = rest[1..].chars();
            match (next.next(), next.next()) {
                (Some('\\'), _) => (closing(&rest[1..], '\'') + 2).min(rest.len()),
                (Some(one), Some('\'')) => one.len_utf8() + 2,
                _ => 1,
            }
        } else {
            first.len_utf8()
        };
        rest = &rest[skipped..];
    }
    found
}

fn closing(body: &str, quote: char) -> usize {
    let mut escaped = false;
    for (at, c) in body.char_indices() {
        if c == quote && !escaped {
            return at;
        }
        escaped = c == '\\' && !escaped;
    }
    body.len()
}

fn read_by_crates() -> Vec<(String, String)> {
    let script = text(".github/scripts/documents.sh");
    let (_, rest) = script.split_once("READ_BY_CRATES='").unwrap();
    let (list, _) = rest.split_once('\'').unwrap();
    list.lines()
        .filter_map(|line| line.trim().split_once(' '))
        .map(|(document, folder)| (document.to_owned(), folder.trim().to_owned()))
        .collect()
}

/// The folders of the `kiln-*` crates a manifest depends on, in any dependency table.
fn kiln_dependencies(manifest: &str) -> Vec<String> {
    fn collect(table: &toml::Table, found: &mut Vec<String>) {
        for (key, value) in table {
            let Some(inner) = value.as_table() else {
                continue;
            };
            if key.ends_with("dependencies") {
                found.extend(
                    inner
                        .keys()
                        .filter_map(|name| name.strip_prefix("kiln-"))
                        .map(str::to_owned),
                );
            } else {
                collect(inner, found);
            }
        }
    }
    let mut found = Vec::new();
    collect(&manifest.parse().unwrap(), &mut found);
    found
}

/// Whether the crate in folder `krate` is listed for `document`, or depends on a crate that is.
fn reads_listed(
    krate: &str,
    document: &str,
    listed: &[(String, String)],
    dependencies: &BTreeMap<String, Vec<String>>,
) -> bool {
    let mut next = vec![krate];
    let mut seen = BTreeSet::new();
    while let Some(folder) = next.pop() {
        if !seen.insert(folder) {
            continue;
        }
        if listed
            .iter()
            .any(|(path, reader)| path == document && reader == folder)
        {
            return true;
        }
        next.extend(
            dependencies
                .get(folder)
                .into_iter()
                .flatten()
                .map(String::as_str),
        );
    }
    false
}

#[test]
fn a_listed_document_is_read_only_by_its_crates() {
    let dependencies: BTreeMap<String, Vec<String>> = [
        ("core", vec![]),
        ("app-model", vec!["core"]),
        ("app", vec!["app-model"]),
        ("cli", vec!["core"]),
        ("hook", vec!["core"]),
    ]
    .into_iter()
    .map(|(folder, on)| {
        (
            folder.to_owned(),
            on.into_iter().map(str::to_owned).collect(),
        )
    })
    .collect();
    let listed = [("docs/x.md", "app-model"), ("docs/x.md", "cli")]
        .map(|(document, folder)| (document.to_owned(), folder.to_owned()));
    for (krate, document, want) in [
        ("app-model", "docs/x.md", true),
        ("cli", "docs/x.md", true),
        ("app", "docs/x.md", true),
        ("core", "docs/x.md", false),
        ("hook", "docs/x.md", false),
        ("cli", "docs/y.md", false),
    ] {
        assert_eq!(
            reads_listed(krate, document, &listed, &dependencies),
            want,
            "{krate} reads {document}"
        );
    }
}

#[test]
fn every_dependency_table_of_a_manifest_is_read() {
    let manifest = r#"
[package]
name = "kiln-app"

[dependencies]
kiln-core.workspace = true
serde = "1"

[dev-dependencies]
kiln-cli = { path = "../cli" }

[target.'cfg(unix)'.dependencies.kiln-app-model]
workspace = true
"#;
    let mut found = kiln_dependencies(manifest);
    found.sort();
    assert_eq!(found, ["app-model", "cli", "core"]);
}

#[test]
fn no_tracked_file_names_the_build_machine() {
    let skipped = [
        "crates/core/tests/shape.rs",
        "crates/core/src/retro/tests.rs",
    ];
    let mut found = Vec::new();
    for file in tracked() {
        if file.starts_with("docs/plans/")
            || file.starts_with("vendor/")
            || skipped.contains(&file.as_str())
        {
            continue;
        }
        for (number, line) in text(&file).lines().enumerate() {
            if names_a_machine(line) {
                found.push(format!("{file}:{}: {line}", number + 1));
            }
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn a_deleted_file_is_not_listed() {
    let repo = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .args(args)
            .current_dir(repo.path())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    for file in ["gone", "kept"] {
        std::fs::write(repo.path().join(file), "x").unwrap();
    }
    git(&["add", "-A"]);
    std::fs::remove_file(repo.path().join("gone")).unwrap();
    assert_eq!(tracked_in(repo.path()), ["kept"]);
}

#[test]
fn a_fixed_machine_name_is_found() {
    for line in [
        "ssh buildbox 'ls'",
        "scp -q a.sh buildbox:",
        "ssh -t buildbox \"x\"",
        "KILN_BUILD_HOST=buildbox",
        "HOST=buildbox",
    ] {
        assert!(names_a_machine(line), "not found: {line}");
    }
    for line in [
        "ssh -t $box \"x\"",
        "ssh \"$HOST\"",
        "scp a.sh \"${box}:\"",
        "KILN_BUILD_HOST=",
        "Network and SSH hardening",
        "ssh <host>",
    ] {
        assert!(!names_a_machine(line), "wrongly found: {line}");
    }
}

#[test]
fn documents_read_by_crates_are_listed() {
    let none: [&str; 0] = [];
    assert_eq!(
        documents_read(
            "crates/cli/src/main.rs",
            r#"include_str!("../../../docs/UI.md")"#
        ),
        ["docs/UI.md"]
    );
    assert_eq!(
        documents_read("crates/core/tests/a.rs", r#".join("../../GLOSSARY.md")"#),
        ["GLOSSARY.md"]
    );
    assert_eq!(
        documents_read(
            "crates/core/src/ghost/mod.rs",
            r#"include_str!("../../kit/skills/ghost/SKILL.md")"#
        ),
        none
    );
    assert_eq!(
        documents_read("crates/app/src/image_view.rs", r#""../../o.png""#),
        none
    );

    let listed = read_by_crates();
    let files = tracked();
    let dependencies: BTreeMap<String, Vec<String>> = files
        .iter()
        .filter_map(|file| {
            let folder = file.strip_prefix("crates/")?.strip_suffix("/Cargo.toml")?;
            Some((folder.to_owned(), kiln_dependencies(&text(file))))
        })
        .collect();
    let mut missing = Vec::new();
    for file in &files {
        let Some((krate, _)) = file
            .strip_prefix("crates/")
            .and_then(|path| path.split_once('/'))
        else {
            continue;
        };
        if !file.ends_with(".rs") || file == "crates/core/tests/shape.rs" {
            continue;
        }
        for document in documents_read(file, &text(file)) {
            if !reads_listed(krate, &document, &listed, &dependencies) {
                missing.push(format!("{file} reads {document}"));
            }
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}
