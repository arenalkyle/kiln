//! The Primer gathered from a real Workspace, and written by `prepare_session`.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::Env;
use kiln_core::Settings;
use kiln_core::primer::{PRIMER_CAP, primer_for, primer_path};
use kiln_core::session::{Binding, prepare_session};
use kiln_core::ticket::{create_ticket, create_ticket_with, edit_ticket};

/// At `let dir = …`: A Working Doc file by default; the `working_doc:` key overrides it (ADR-0004).
#[test]
fn a_ticket_primer_has_blockers_parent_working_doc_and_scripts() {
    let env = Env::new();
    let parent = create_ticket(&env.ws, "The epic", None).unwrap();
    let blocker = create_ticket(&env.ws, "Do this first", None).unwrap();
    let t = create_ticket_with(&env.ws, "Build \"it\"", Some(&parent.id), |t| {
        t.labels = vec!["core".into()];
        t.set_body(
            "Write the code.\n\n## Comments\n\n- 2026-01-01T00:00:00Z user: secret comment\n",
        );
    })
    .unwrap();
    edit_ticket(&env.ws, &env.path(&format!("{}.md", blocker.id)), |b| {
        b.blocks.push(t.id.clone());
        Ok(())
    })
    .unwrap();
    fs::create_dir_all(env.ws.root().join("scripts")).unwrap();
    fs::write(
        env.ws.root().join("scripts").join("deploy.md"),
        "---\ndescription: Ship it\n---\nsteps\n",
    )
    .unwrap();
    let binding = Binding::Ticket(t.id.to_string());

    let text = primer_for(&env.ws, &env.dirs, &binding).unwrap();
    for want in [
        "Ticket **kiln-1.1**: Build \"it\"",
        "Labels: core",
        "Blocked by (unfinished): kiln-2: Do this first",
        "Parent: kiln-1: The epic",
        "Write the code.",
        "- deploy: Ship it",
    ] {
        assert!(text.contains(want), "{want:?} missing from:\n{text}");
    }
    assert!(!text.contains("secret comment"));
    assert!(!text.contains("Working Doc"));
    assert!(text.len() <= PRIMER_CAP);

    let dir = env.ws.root().join("tickets").join("kiln-1.1");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("doc.md"), "# doc").unwrap();
    let text = primer_for(&env.ws, &env.dirs, &binding).unwrap();
    assert!(text.contains("tickets/kiln-1.1/doc.md"), "{text}");
    let path = env.path("kiln-1.1.md");
    let raw = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        raw.replacen("---\n", "---\nworking_doc: https://docs.test/x\n", 1),
    )
    .unwrap();
    let text = primer_for(&env.ws, &env.dirs, &binding).unwrap();
    assert!(text.contains("https://docs.test/x"), "{text}");
    assert!(!text.contains("tickets/kiln-1.1/doc.md"), "{text}");
}

#[test]
fn external_and_scratch_primers_come_from_the_binding() {
    let env = Env::new();
    let ext = Binding::External {
        id: "UX-4".into(),
        url: "https://linear.test/UX-4".into(),
    };
    let text = primer_for(&env.ws, &env.dirs, &ext).unwrap();
    assert!(text.contains("UX-4") && text.contains("https://linear.test/UX-4"));
    let text = primer_for(&env.ws, &env.dirs, &Binding::Scratch).unwrap();
    assert!(text.contains("Scratch"));
    assert!(!text.contains("## Scripts"));
    assert!(primer_for(&env.ws, &env.dirs, &Binding::Ticket("kiln-77".into())).is_err());
}

#[test]
fn prepare_session_writes_the_primer_before_the_terminal_exists() {
    let env = Env::new();
    let t = create_ticket(&env.ws, "Primed", None).unwrap();
    let settings = Settings {
        agent_command: "my-agent".into(),
        ..Settings::default()
    };
    let prepared = prepare_session(
        &env.ws,
        &env.dirs,
        &settings,
        Path::new("/x/kiln-hook"),
        Binding::Ticket(t.id.to_string()),
        env.ws.root(),
    )
    .unwrap();
    let file = primer_path(&env.dirs, &prepared.id);
    let text = fs::read_to_string(file).unwrap();
    assert!(text.contains("Ticket **kiln-1**: Primed"));
    let log =
        fs::read_to_string(env.dirs.events_dir().join(format!("{}.jsonl", prepared.id))).unwrap();
    assert!(log.contains(&format!("\"pid\":{}", std::process::id())));
}

#[test]
fn every_primer_says_when_to_raise_a_card_within_eight_lines() {
    let env = Env::new();
    let t =
        create_ticket_with(&env.ws, "Big", None, |t| t.set_body(&"word ".repeat(2000))).unwrap();
    for binding in [Binding::Scratch, Binding::Ticket(t.id.to_string())] {
        let text = primer_for(&env.ws, &env.dirs, &binding).unwrap();
        assert!(text.len() <= PRIMER_CAP);
        let section = &text[text.find("## Asking the user").unwrap()..];
        assert!(section.lines().count() <= 8, "{section}");
        assert!(section.contains("todo list is only for things"));
    }
}

fn set_no_comment_repos(env: &Env, repos: Vec<PathBuf>) {
    let settings = Settings {
        no_comment_repos: repos,
        ..Settings::load_from(&env.dirs).unwrap()
    };
    settings.save_to(&env.dirs).unwrap();
}

fn repo_dir(env: &Env, name: &str) -> PathBuf {
    let p = env.path(name);
    fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn no_entry_gives_no_code_comments_section() {
    let env = Env::new();
    let text = primer_for(&env.ws, &env.dirs, &Binding::Scratch).unwrap();
    assert!(!text.contains("## Code comments"), "{text}");
}

#[test]
fn one_entry_names_its_folder() {
    let env = Env::new();
    let repo = repo_dir(&env, "repo-a");
    set_no_comment_repos(&env, vec![repo.clone()]);
    let text = primer_for(&env.ws, &env.dirs, &Binding::Scratch).unwrap();
    assert_eq!(text.matches("## Code comments").count(), 1, "{text}");
    assert!(text.contains(&repo.display().to_string()), "{text}");
    assert!(text.contains("write no code comments"));
}

#[test]
fn ten_entries_are_named_or_counted() {
    let env = Env::new();
    let repos: Vec<PathBuf> = (0..10).map(|i| repo_dir(&env, &format!("r{i}"))).collect();
    set_no_comment_repos(&env, repos.clone());
    let text = primer_for(&env.ws, &env.dirs, &Binding::Scratch).unwrap();
    let named = repos
        .iter()
        .filter(|r| text.contains(&r.display().to_string()))
        .count();
    assert!(named > 0, "{text}");
    if named < repos.len() {
        let more = format!(", and {} more", repos.len() - named);
        assert!(text.contains(&more), "{text}");
    }
}

#[test]
fn a_missing_folder_is_left_out() {
    let env = Env::new();
    let repo = repo_dir(&env, "present");
    let gone = env.path("gone");
    set_no_comment_repos(&env, vec![gone.clone(), repo.clone()]);
    let text = primer_for(&env.ws, &env.dirs, &Binding::Scratch).unwrap();
    assert!(text.contains(&repo.display().to_string()), "{text}");
    assert!(!text.contains(&gone.display().to_string()), "{text}");

    set_no_comment_repos(&env, vec![gone]);
    let text = primer_for(&env.ws, &env.dirs, &Binding::Scratch).unwrap();
    assert!(!text.contains("## Code comments"), "{text}");
}

#[test]
fn the_section_counts_towards_the_cap() {
    let env = Env::new();
    let long = "x".repeat(60);
    let repos: Vec<PathBuf> = (0..10).map(|_| repo_dir(&env, &long)).collect();
    set_no_comment_repos(&env, repos);
    let t = create_ticket_with(&env.ws, "Long one", None, |t| {
        t.set_body(&"body text. ".repeat(400));
    })
    .unwrap();
    let text = primer_for(&env.ws, &env.dirs, &Binding::Ticket(t.id.to_string())).unwrap();
    assert!(text.len() <= PRIMER_CAP, "{}", text.len());
    assert!(text.contains("## Code comments"), "{text}");
    assert!(text.contains("## Asking the user"), "{text}");
}

#[test]
fn no_comment_repos_round_trip_through_settings_file() {
    let env = Env::new();
    let repos = vec![env.path("a"), env.path("b")];
    set_no_comment_repos(&env, repos.clone());
    let loaded = Settings::load_from(&env.dirs).unwrap();
    assert_eq!(loaded.no_comment_repos, repos);
    assert!(
        loaded
            .to_toml_string()
            .unwrap()
            .contains("no_comment_repos")
    );
}

#[test]
fn an_unreadable_settings_file_still_gives_a_primer() {
    let env = Env::new();
    fs::create_dir_all(env.dirs.settings_file().parent().unwrap()).unwrap();
    fs::write(env.dirs.settings_file(), "this = = not toml").unwrap();
    let text = primer_for(&env.ws, &env.dirs, &Binding::Scratch).unwrap();
    assert!(text.contains("## Asking the user"), "{text}");
    assert!(!text.contains("## Code comments"));
}
