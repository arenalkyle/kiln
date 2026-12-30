//! The "No code comments" list in Settings, over real git folders.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use gpui::Entity;
use kiln_core::primer::{primer_path, write_primer_for};
use kiln_core::session::{Binding, SessionId};
use kiln_core::{Settings, Workspace};

use super::{Harness, ScreenKind};
use crate::settings_view::SettingsView;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn open_settings(h: &mut Harness) -> Entity<SettingsView> {
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    h.view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view")
}

fn add(h: &mut Harness, settings: &Entity<SettingsView>, folder: &Path) {
    let folder = folder.to_path_buf();
    h.cx.update(|cx| settings.update(cx, |s, cx| s.add_repo(folder, cx)));
    h.wait_for("git", |h| settings.read_with(&h.cx, |s, _| s.repos().2));
}

fn listed(h: &Harness, settings: &Entity<SettingsView>) -> (Vec<PathBuf>, Option<String>) {
    settings.read_with(&h.cx, |s, _| {
        let (repos, error, _) = s.repos();
        (repos.to_vec(), error.map(str::to_owned))
    })
}

fn save(h: &mut Harness, settings: &Entity<SettingsView>) -> Vec<PathBuf> {
    h.cx.update(|cx| settings.update(cx, |s, cx| s.save(cx)));
    h.close_settings();
    h.wait_for("the main screen", |h| h.screen() == ScreenKind::Main);
    Settings::load_from(&h.dirs)
        .expect("settings")
        .no_comment_repos
}

#[test]
fn no_comment_repositories_are_added_removed_and_saved() {
    let mut h = Harness::new("no-comments");
    let ws: Workspace = h.open_workspace();
    let folders = tempfile::tempdir().expect("temp folders");
    let repo = folders.path().join("repo");
    let inside = repo.join("src");
    let worktree = folders.path().join("linked");
    let outside = folders.path().join("plain");
    fs::create_dir_all(&inside).expect("repo");
    fs::create_dir_all(&outside).expect("plain folder");
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "start"]);
    git(&repo, &["worktree", "add", "-q", "../linked"]);

    let settings = open_settings(&mut h);
    add(&mut h, &settings, &worktree);
    let (repos, error) = listed(&h, &settings);
    assert_eq!(error, None);
    assert_eq!(repos.len(), 1);
    assert_eq!(
        fs::canonicalize(&repos[0]).expect("listed"),
        fs::canonicalize(&repo).expect("repo")
    );

    add(&mut h, &settings, &inside);
    let (again, error) = listed(&h, &settings);
    assert_eq!(again, repos);
    assert!(error.expect("duplicate").contains("already listed"));

    add(&mut h, &settings, &outside);
    let (again, error) = listed(&h, &settings);
    assert_eq!(again, repos);
    assert!(
        error
            .expect("outside git")
            .contains("not inside a git repository")
    );

    assert_eq!(save(&mut h, &settings), repos);
    let session = SessionId::generate();
    assert!(write_primer_for(
        &ws,
        &h.dirs,
        &session,
        &Binding::Scratch,
        false
    ));
    let primer = fs::read_to_string(primer_path(&h.dirs, &session)).expect("primer");
    assert!(primer.contains(&repos[0].display().to_string()), "{primer}");

    let settings = open_settings(&mut h);
    assert_eq!(listed(&h, &settings).0, repos);
    h.cx.update(|cx| settings.update(cx, |s, cx| s.remove_repo(0, cx)));
    assert_eq!(save(&mut h, &settings), Vec::<PathBuf>::new());
    h.finish();
}
