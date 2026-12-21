//! Git snapshots, diffs, worktrees and the shared-checkout warning against real temp
//! repositories. User git configuration is isolated (`GIT_CONFIG_GLOBAL`, `GIT_CONFIG_NOSYSTEM`).
#![allow(clippy::unwrap_used)]

mod common;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use common::Env;
use kiln_core::Settings;
use kiln_core::cards::CardStore;
use kiln_core::events::{KilnEvent, append_line, kiln_line};
use kiln_core::git::report::{SessionDiff, session_diff, ticket_diff};
use kiln_core::git::shared::{self, META_TYPE};
use kiln_core::git::{self, snapshot, worktree};
use kiln_core::index::Index;
use kiln_core::session::{Binding, StartOptions, prepare_session_opts, workspace_key_of};
use time::OffsetDateTime;

fn env_pairs() -> &'static Vec<(OsString, OsString)> {
    static CFG: OnceLock<Vec<(OsString, OsString)>> = OnceLock::new();
    CFG.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap().keep();
        let cfg = dir.join("gitconfig");
        fs::write(
            &cfg,
            "[user]\n\tname = Test\n\temail = test@example.test\n[init]\n\tdefaultBranch = main\n\
             [commit]\n\tgpgsign = false\n[core]\n\tautocrlf = false\n",
        )
        .unwrap();
        let env = vec![
            (OsString::from("GIT_CONFIG_GLOBAL"), cfg.into_os_string()),
            (OsString::from("GIT_CONFIG_NOSYSTEM"), "1".into()),
        ];
        git::set_extra_env(env.clone());
        env
    })
}

fn isolate() {
    env_pairs();
}

fn g(dir: &Path, args: &[&str]) -> String {
    isolate();
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .envs(env_pairs().iter().map(|(k, v)| (k, v)))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A repository with a few committed files, in its own temp dir.
fn repo(tmp: &Path, name: &str) -> PathBuf {
    isolate();
    let dir = tmp.join(name);
    fs::create_dir_all(&dir).unwrap();
    g(&dir, &["init", "-q"]);
    fs::write(dir.join(".gitignore"), "ignored/\n").unwrap();
    for (f, text) in [
        ("a.txt", "one\ntwo\nthree\n"),
        ("b.txt", "bee\n"),
        (
            "c.txt",
            "a long enough file\nso that rename detection\nsees the same content\nline four\n",
        ),
        ("e.txt", "eee\n"),
    ] {
        fs::write(dir.join(f), text).unwrap();
    }
    g(&dir, &["add", "-A"]);
    g(&dir, &["commit", "-q", "-m", "init"]);
    dir
}

fn canon(p: &Path) -> PathBuf {
    let c = fs::canonicalize(p).unwrap();
    let s = c.to_string_lossy();
    PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s))
}

/// Everything a snapshot must leave alone.
type Fingerprint = (String, String, String, Vec<u8>, Vec<(String, Vec<u8>)>);

fn fingerprint(dir: &Path) -> Fingerprint {
    let git_dir = dir.join(".git");
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name != ".git" && entry.path().is_file() {
            files.push((name, fs::read(entry.path()).unwrap()));
        }
    }
    files.sort();
    (
        g(dir, &["status", "--porcelain"]),
        g(dir, &["stash", "list"]),
        g(dir, &["rev-parse", "HEAD"]),
        fs::read(git_dir.join("index")).unwrap(),
        files,
    )
}

#[test]
fn snapshot_captures_every_kind_of_change_and_touches_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "r");
    // A stash, a staged change, and then unstaged edits of every kind.
    fs::write(dir.join("b.txt"), "stashed\n").unwrap();
    g(&dir, &["stash", "-q"]);
    fs::write(dir.join("e.txt"), "staged\n").unwrap();
    g(&dir, &["add", "e.txt"]);
    fs::write(dir.join("a.txt"), "one\nTWO\nthree\nfour\n").unwrap();
    fs::remove_file(dir.join("b.txt")).unwrap();
    fs::rename(dir.join("c.txt"), dir.join("c2.txt")).unwrap();
    fs::write(dir.join("new.txt"), "brand new\nfile\n").unwrap();
    fs::create_dir_all(dir.join("ignored")).unwrap();
    fs::write(dir.join("ignored").join("x.txt"), "x\n").unwrap();

    let before = fingerprint(&dir);
    let snap = snapshot::take(&dir, "kiln snapshot test").unwrap().unwrap();
    assert_eq!(fingerprint(&dir), before, "the repository changed");
    let leftovers: Vec<_> = fs::read_dir(dir.join(".git"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("kiln-snapshot"))
        .collect();
    assert!(leftovers.is_empty(), "temporary index left behind");

    let head = g(&dir, &["rev-parse", "HEAD"]);
    assert_eq!(snap.head.as_deref(), Some(head.as_str()));
    assert_eq!(snap.repo, canon(&dir));
    assert_eq!(g(&dir, &["rev-parse", &format!("{}^", snap.commit)]), head);
    assert_eq!(
        g(&dir, &["rev-parse", &format!("{}^{{tree}}", snap.commit)]),
        snap.tree
    );
    assert_eq!(
        g(&dir, &["log", "-1", "--format=%an <%ae>", &snap.commit]),
        "Kiln <kiln@localhost>"
    );
    let files = git::diff::summary(&snap.common, &head, &snap.commit).unwrap();
    let got: Vec<(char, &str, Option<&str>)> = files
        .iter()
        .map(|f| (f.status, f.path.as_str(), f.old_path.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            ('M', "a.txt", None),
            ('D', "b.txt", None),
            ('R', "c2.txt", Some("c.txt")),
            ('M', "e.txt", None),
            ('A', "new.txt", None),
        ]
    );
    let a = &files[0];
    assert_eq!((a.added, a.removed), (Some(2), Some(1)));
    assert!(!g(&dir, &["ls-tree", "-r", "--name-only", &snap.commit]).contains("ignored"));
}

#[test]
fn snapshot_works_without_commits_and_outside_git() {
    let tmp = tempfile::tempdir().unwrap();
    isolate();
    let dir = tmp.path().join("empty");
    fs::create_dir_all(&dir).unwrap();
    g(&dir, &["init", "-q"]);
    fs::write(dir.join("x.txt"), "x\n").unwrap();
    let snap = snapshot::take(&dir, "empty").unwrap().unwrap();
    assert_eq!(snap.head, None);
    assert_eq!(
        g(&dir, &["rev-list", "--parents", "-n1", &snap.commit]),
        snap.commit
    );
    assert_eq!(g(&dir, &["ls-tree", "--name-only", &snap.commit]), "x.txt");
    assert!(g(&dir, &["status", "--porcelain"]).contains("?? x.txt"));

    let plain = tmp.path().join("plain");
    fs::create_dir_all(&plain).unwrap();
    if git::repo_info(&plain).unwrap().is_none() {
        assert_eq!(snapshot::take(&plain, "x").unwrap(), None);
    }
    assert_eq!(snapshot::take(&plain.join("missing"), "x").unwrap(), None);
}

struct World {
    env: Env,
    tmp: tempfile::TempDir,
    settings: Settings,
}

fn world() -> World {
    isolate();
    World {
        env: Env::new(),
        tmp: tempfile::tempdir().unwrap(),
        settings: Settings {
            agent_command: "agent-x".into(),
            ..Settings::default()
        },
    }
}

impl World {
    fn index(&self) -> Index {
        Index::open(&self.env.ws, &self.env.dirs).unwrap()
    }

    /// Starts a Session (snapshot included) and returns its ID.
    fn start(&self, binding: Binding, cwd: &Path) -> String {
        let p = prepare_session_opts(
            &self.env.ws,
            &self.env.dirs,
            &self.settings,
            Path::new("kiln-hook"),
            binding,
            cwd,
            &StartOptions::default(),
        )
        .unwrap();
        p.id.to_string()
    }

    /// Ends a Session as the terminal exiting would, then syncs (which takes the end snapshot).
    fn end(&self, index: &mut Index, id: &str) {
        let line = kiln_line(
            id,
            OffsetDateTime::now_utc(),
            &KilnEvent::TerminalExited { code: Some(0) },
        );
        append_line(
            &self.env.dirs.events_dir().join(format!("{id}.jsonl")),
            &line,
        )
        .unwrap();
        index.sync_sessions(&self.env.dirs, &[]).unwrap();
    }
}

#[test]
fn session_start_and_end_snapshots_give_a_diff_and_refs_are_pruned() {
    let w = world();
    let dir = repo(w.tmp.path(), "proj");
    let mut index = w.index();
    let id = w.start(Binding::Scratch, &dir);
    // The start snapshot is logged and referenced before the agent exists.
    let common = canon(&dir).join(".git");
    let refs = snapshot::list_refs(&common).unwrap();
    assert_eq!(refs, [format!("refs/kiln/sessions/{id}/start")]);
    assert!(
        !g(&dir, &["branch", "-a"]).contains("kiln"),
        "refs/kiln must not show as a branch"
    );

    fs::write(dir.join("a.txt"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
    fs::write(dir.join("fresh.txt"), "fresh\n").unwrap();
    // While running, the diff is start -> a live snapshot (not kept by a ref).
    index.sync_sessions(&w.env.dirs, &[]).unwrap();
    let running = index.session(&id).unwrap();
    let SessionDiff::Diff(live) = session_diff(&index, &running).unwrap() else {
        panic!("no live diff");
    };
    assert!(live.live);
    assert_eq!(live.files.len(), 2);
    assert_eq!(snapshot::list_refs(&common).unwrap().len(), 1);

    w.end(&mut index, &id);
    let ended = index.session(&id).unwrap();
    let SessionDiff::Diff(d) = session_diff(&index, &ended).unwrap() else {
        panic!("no diff");
    };
    assert!(!d.live);
    let got: Vec<(char, &str, Option<u64>, Option<u64>)> = d
        .files
        .iter()
        .map(|f| (f.status, f.path.as_str(), f.added, f.removed))
        .collect();
    assert_eq!(
        got,
        [
            ('M', "a.txt", Some(2), Some(0)),
            ('A', "fresh.txt", Some(1), Some(0))
        ]
    );
    assert_eq!((d.added(), d.removed()), (3, 0));
    let patch = d.patch("a.txt").unwrap().unwrap();
    assert!(patch.contains("+five"), "{patch}");
    assert!(d.patch("nothing.txt").unwrap().is_none());
    assert_eq!(snapshot::list_refs(&common).unwrap().len(), 2);
    // Ending again changes nothing (one end snapshot per Session).
    index.sync_sessions(&w.env.dirs, &[]).unwrap();
    assert_eq!(snapshot::list_refs(&common).unwrap().len(), 2);

    // A rebuilt index finds the same snapshots in the log.
    let mut fresh = w.index();
    fresh.rebuild_sessions(&w.env.dirs, &[]).unwrap();
    assert_eq!(fresh.snapshots(&id).unwrap(), index.snapshots(&id).unwrap());

    // Prune: a recent Session stays, an old enough one loses refs and rows.
    let kept = index.prune_snapshots(Duration::from_secs(3600)).unwrap();
    assert_eq!((kept.sessions, kept.refs), (0, 0));
    let pruned = index.prune_snapshots(Duration::ZERO).unwrap();
    assert_eq!((pruned.sessions, pruned.refs), (1, 2));
    assert!(snapshot::list_refs(&common).unwrap().is_empty());
    assert!(index.snapshots(&id).unwrap().is_empty());
}

#[test]
fn an_unchanged_session_has_an_empty_diff_and_non_repos_say_so() {
    let w = world();
    let dir = repo(w.tmp.path(), "quiet");
    let mut index = w.index();
    let id = w.start(Binding::Ticket("kiln-1".into()), &dir);
    w.end(&mut index, &id);
    let s = index.session(&id).unwrap();
    let SessionDiff::Diff(d) = session_diff(&index, &s).unwrap() else {
        panic!("no diff");
    };
    assert!(d.files.is_empty());

    let plain = w.tmp.path().join("plain");
    fs::create_dir_all(&plain).unwrap();
    if git::repo_info(&plain).unwrap().is_none() {
        let id = w.start(Binding::Scratch, &plain);
        w.end(&mut index, &id);
        let s = index.session(&id).unwrap();
        assert_eq!(session_diff(&index, &s).unwrap(), SessionDiff::NotARepo);
        assert!(index.snapshots(&id).unwrap().is_empty());
    }
}

#[test]
fn a_ticket_diff_spans_its_sessions_per_repo() {
    let w = world();
    let one = repo(w.tmp.path(), "one");
    let two = repo(w.tmp.path(), "two");
    let mut index = w.index();
    let ticket = Binding::Ticket("kiln-7".into());

    let s1 = w.start(ticket.clone(), &one);
    fs::write(one.join("a.txt"), "changed\n").unwrap();
    w.end(&mut index, &s1);
    // Work between Sessions is outside both of them but inside the Ticket's span.
    let s2 = w.start(ticket.clone(), &one);
    fs::write(one.join("second.txt"), "second\n").unwrap();
    w.end(&mut index, &s2);
    let s3 = w.start(ticket.clone(), &two);
    fs::remove_file(two.join("b.txt")).unwrap();
    w.end(&mut index, &s3);
    // Another Ticket's Session is left out.
    let other = w.start(Binding::Ticket("kiln-8".into()), &one);
    w.end(&mut index, &other);

    let diffs = ticket_diff(&index, "KILN-7").unwrap();
    assert_eq!(diffs.len(), 2);
    let first = diffs.iter().find(|d| d.repo.ends_with("one")).unwrap();
    let paths: Vec<_> = first
        .files
        .iter()
        .map(|f| (f.status, f.path.as_str()))
        .collect();
    assert_eq!(paths, [('M', "a.txt"), ('A', "second.txt")]);
    assert_eq!(first.sessions.len(), 2);
    let second = diffs.iter().find(|d| d.repo.ends_with("two")).unwrap();
    assert_eq!(second.files.len(), 1);
    assert_eq!(second.files[0].status, 'D');
    assert!(ticket_diff(&index, "kiln-99").unwrap().is_empty());
}

#[test]
fn worktrees_are_added_reused_and_removed_safely() {
    isolate();
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "proj");
    let root = tmp.path().join("proj.worktrees");

    let made = worktree::ensure(&dir, "", "kiln-3").unwrap();
    assert!(made.created);
    assert_eq!(made.worktree.path, canon(&root.join("kiln-3")));
    assert_eq!(made.worktree.branch.as_deref(), Some("kiln/kiln-3"));
    assert_eq!(made.cwd, made.worktree.path);
    assert!(made.worktree.path.join("a.txt").is_file());
    let info = git::repo_info(&made.cwd).unwrap().unwrap();
    assert!(info.is_linked());

    let again = worktree::ensure(&dir, "", "kiln-3").unwrap();
    assert!(!again.created);
    assert_eq!(again.worktree.path, made.worktree.path);

    let listed = worktree::list(&dir).unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed[0].main);
    assert_eq!(listed[1].ticket(), Some("kiln-3"));

    // Uncommitted work (even an untracked file) blocks removal unless forced.
    fs::write(made.worktree.path.join("wip.txt"), "wip\n").unwrap();
    let err = worktree::remove(&dir, "kiln-3", false)
        .unwrap_err()
        .to_string();
    assert!(err.contains("uncommitted"), "{err}");
    assert!(made.worktree.path.is_dir());
    worktree::remove(&dir, "kiln-3", true).unwrap();
    assert!(!made.worktree.path.exists());
    assert_eq!(worktree::list(&dir).unwrap().len(), 1);

    // The branch survives, so the worktree comes back on it; clean ones go without --force.
    let back = worktree::ensure(&dir, "", "kiln-3").unwrap();
    assert!(back.created);
    worktree::remove(&dir, "kiln-3", false).unwrap();
    assert!(worktree::remove(&dir, "kiln-3", false).is_err());
    assert!(worktree::ensure(&dir, "", "../evil").is_err());

    // An explicit folder wins over the default.
    let custom = tmp.path().join("elsewhere");
    let c = worktree::ensure(&dir, custom.to_str().unwrap(), "kiln-4").unwrap();
    assert_eq!(c.worktree.path, canon(&custom.join("kiln-4")));
}

#[test]
fn a_worktree_session_snapshots_its_own_tree_and_keeps_the_sub_folder() {
    let w = world();
    let dir = repo(w.tmp.path(), "proj");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("sub").join("f.txt"), "f\n").unwrap();
    g(&dir, &["add", "-A"]);
    g(&dir, &["commit", "-q", "-m", "sub"]);
    let made = worktree::ensure(&dir.join("sub"), "", "kiln-5").unwrap();
    assert_eq!(made.cwd, made.worktree.path.join("sub"));

    let mut index = w.index();
    let id = w.start(Binding::Ticket("kiln-5".into()), &made.cwd);
    fs::write(made.worktree.path.join("only-here.txt"), "x\n").unwrap();
    w.end(&mut index, &id);
    let s = index.session(&id).unwrap();
    let SessionDiff::Diff(d) = session_diff(&index, &s).unwrap() else {
        panic!("no diff");
    };
    assert_eq!(d.repo, made.worktree.path.to_string_lossy());
    assert_eq!(d.files.len(), 1);
    assert!(!dir.join("only-here.txt").exists());
}

fn shared_cards(w: &World) -> Vec<kiln_core::cards::Card> {
    CardStore::new(w.env.dirs.cards_file())
        .load()
        .unwrap()
        .cards
        .into_iter()
        .filter(shared::is_shared)
        .collect()
}

#[test]
fn two_running_sessions_in_one_checkout_raise_one_card_per_pair() {
    let w = world();
    let dir = repo(w.tmp.path(), "proj");
    let mut index = w.index();
    let a = w.start(Binding::Ticket("kiln-1".into()), &dir);
    index.sync_sessions(&w.env.dirs, &[]).unwrap();
    assert!(shared_cards(&w).is_empty(), "one Session shares nothing");

    let b = w.start(Binding::Scratch, &dir);
    index.sync_sessions(&w.env.dirs, &[]).unwrap();
    index.sync_sessions(&w.env.dirs, &[]).unwrap();
    let cards = shared_cards(&w);
    assert_eq!(cards.len(), 1, "once per pair, not once per sync");
    let c = &cards[0];
    assert_eq!(c.meta["type"], META_TYPE);
    assert_eq!(shared::sessions_of(c), [a.clone(), b.clone()]);
    assert!(c.title.contains("share the checkout"));
    assert_eq!(c.kind, kiln_core::cards::CardKind::Decision);
    assert!(c.has_option("worktree") && c.has_option("ignore"));
    assert_eq!(c.workspace, workspace_key_of(&w.env.ws));
    assert_eq!(shared::warned_sessions(&cards).len(), 2);

    // A third Session pairs with both; a Session in a linked worktree pairs with nobody.
    let third = w.start(Binding::Scratch, &dir);
    let wt = worktree::ensure(&dir, "", "kiln-2").unwrap();
    let linked = w.start(Binding::Ticket("kiln-2".into()), &wt.cwd);
    index.sync_sessions(&w.env.dirs, &[]).unwrap();
    assert_eq!(shared_cards(&w).len(), 3);
    assert!(
        shared_cards(&w)
            .iter()
            .all(|c| !shared::sessions_of(c).contains(&linked))
    );

    // Ended Sessions raise nothing; a resolved card is not raised again.
    for id in [&a, &b, &third] {
        w.end(&mut index, id);
    }
    let again = w.start(Binding::Scratch, &dir);
    index.sync_sessions(&w.env.dirs, &[]).unwrap();
    assert_eq!(shared_cards(&w).len(), 3, "{again} runs alone");
}

/// Manual timing: `KILN_SNAPSHOT_TIMING_REPO=<repo> cargo test -p kiln-core --test git -- --ignored --nocapture`.
#[test]
#[ignore = "manual: needs KILN_SNAPSHOT_TIMING_REPO"]
fn snapshot_time_of_a_real_repository() {
    let Some(repo) = std::env::var_os("KILN_SNAPSHOT_TIMING_REPO") else {
        eprintln!("skipped: KILN_SNAPSHOT_TIMING_REPO is not set");
        return;
    };
    for run in ["cold", "warm"] {
        let start = std::time::Instant::now();
        let snap = snapshot::take(Path::new(&repo), "timing").unwrap().unwrap();
        println!(
            "snapshot ({run}): {:?} for {} (tree {})",
            start.elapsed(),
            snap.repo.display(),
            snap.tree
        );
    }
}

#[test]
fn the_overview_lists_sessions_newest_first_and_loads_patches_with_full_context() {
    use kiln_core::git::overview::{PatchLoad, load_patch, session_overview, ticket_overview};
    use kiln_core::git::patch::{self, LineKind};
    use kiln_core::layout::DiffTarget;

    let w = world();
    let dir = repo(w.tmp.path(), "proj");
    let mut index = w.index();
    let first = w.start(Binding::Ticket("kiln-5".into()), &dir);
    fs::write(dir.join("a.txt"), "one\nTWO\nthree\n").unwrap();
    w.end(&mut index, &first);
    let second = w.start(Binding::Ticket("kiln-5".into()), &dir);
    w.end(&mut index, &second);
    let scratch = w.start(Binding::Scratch, &dir);
    index.sync_sessions(&w.env.dirs, &[]).unwrap();

    let o = ticket_overview(&index, "KILN-5", &Default::default()).unwrap();
    let ids: Vec<&str> = o.sessions.iter().map(|r| r.record.id.as_str()).collect();
    assert_eq!(ids, [second.as_str(), first.as_str()]);
    // The empty diff is normal: zero files, not "no diff".
    assert_eq!(o.sessions[0].file_count(), Some(0));
    assert_eq!(o.sessions[1].file_count(), Some(1));
    assert_eq!(o.whole.len(), 1);
    assert_eq!(o.whole[0].files.len(), 1);

    // Reused diffs of ended Sessions are not asked from git again.
    let reuse: kiln_core::git::overview::Reuse = o
        .sessions
        .iter()
        .map(|r| (r.record.id.clone(), r.diff.clone()))
        .collect();
    let again = ticket_overview(&index, "kiln-5", &reuse).unwrap();
    assert_eq!(again.sessions[1].diff, o.sessions[1].diff);

    let s = session_overview(
        &index,
        index.session(&scratch).unwrap(),
        &Default::default(),
    )
    .unwrap();
    assert_eq!((s.ticket, s.sessions.len(), s.whole.len()), (None, 1, 0));

    // A running Session's patch is "so far" and comes with the whole file as context.
    fs::write(
        dir.join("c.txt"),
        "a long enough file\nso that rename detection\nsees the same content\nline four\nfive\nsix\nseven\neight\nnine\nten\nLIVE\n",
    )
    .unwrap();
    let live = load_patch(&index, &DiffTarget::session(&scratch, "c.txt")).unwrap();
    let PatchLoad::Patch { patch: p, live, .. } = live else {
        panic!("{live:?}");
    };
    assert!(live);
    assert_eq!(p.hunks.len(), 1);
    assert!(
        p.hunks[0]
            .lines
            .iter()
            .any(|l| l.kind == LineKind::Added && l.text == "LIVE")
    );
    assert!(patch::rows(&p, &Default::default()).len() >= 3);

    let whole = load_patch(&index, &DiffTarget::ticket("KILN-5", None, "a.txt")).unwrap();
    let PatchLoad::Patch {
        patch: p,
        repo,
        file,
        ..
    } = whole
    else {
        panic!("{whole:?}");
    };
    assert_eq!(file, "a.txt");
    assert_eq!(p.counts(), (1, 1));
    assert_eq!(PathBuf::from(&repo), canon(&dir));

    let missing = load_patch(&index, &DiffTarget::session(&first, "nope.txt")).unwrap();
    assert!(matches!(missing, PatchLoad::Unavailable(_)));
}

#[test]
fn a_result_card_says_how_many_files_the_session_changed() {
    let w = world();
    let dir = repo(w.tmp.path(), "proj");
    let mut index = w.index();
    kiln_core::ticket::create_ticket(&w.env.ws, "T", None).unwrap();
    index.sync().unwrap();
    kiln_core::ticket_prefs::set_result_cards(&w.env.dirs, &w.env.ws, "kiln-1", true).unwrap();
    let id = w.start(Binding::Ticket("kiln-1".into()), &dir);
    let log = w.env.dirs.events_dir().join(format!("{id}.jsonl"));
    let hook = |payload: &str| {
        let line = format!(
            "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{id}\",\"payload\":{payload}}}\n",
            kiln_core::events::format_ts(OffsetDateTime::now_utc())
        );
        append_line(&log, &line).unwrap();
    };
    hook(r#"{"hook_event_name":"UserPromptSubmit","prompt":"go"}"#);
    fs::write(dir.join("a.txt"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
    fs::write(dir.join("fresh.txt"), "fresh\n").unwrap();
    hook(r#"{"hook_event_name":"Stop","last_assistant_message":"Edited two files."}"#);
    w.end(&mut index, &id);
    let log = CardStore::new(w.env.dirs.cards_file()).load().unwrap();
    let card = log
        .cards
        .iter()
        .find(|c| kiln_core::result::is_result(c))
        .expect("a result card");
    let facts = card.meta["facts"].as_str().unwrap();
    assert!(facts.contains("2 files changed (+3 -0)"), "{facts}");
    assert!(facts.ends_with("exit 0"), "{facts}");
    assert_eq!(card.body_md, "Edited two files.");

    // A Session that changed nothing says so.
    let quiet = w.start(Binding::Ticket("kiln-1".into()), &dir);
    let qlog = w.env.dirs.events_dir().join(format!("{quiet}.jsonl"));
    append_line(
        &qlog,
        &format!(
            "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{quiet}\",\"payload\":{{\"hook_event_name\":\"Stop\",\"last_assistant_message\":\"Nothing to do.\"}}}}\n",
            kiln_core::events::format_ts(OffsetDateTime::now_utc())
        ),
    )
    .unwrap();
    w.end(&mut index, &quiet);
    let log = CardStore::new(w.env.dirs.cards_file()).load().unwrap();
    let card = log
        .cards
        .iter()
        .find(|c| {
            kiln_core::result::is_result(c)
                && c.session.as_ref().is_some_and(|s| s.as_str() == quiet)
        })
        .expect("a second result card");
    assert!(
        card.meta["facts"]
            .as_str()
            .unwrap()
            .contains("no code changes")
    );
}

fn set_mtime(path: &Path, t: std::time::SystemTime) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

fn mtime(path: &Path) -> std::time::SystemTime {
    fs::metadata(path).unwrap().modified().unwrap()
}

/// Git calls an entry racily clean when its mtime is not older than the index file's, and then
/// compares content. A temporary index copy with a fresher mtime hides that: a same-size edit in
/// the same timestamp tick as the index would be missed (seen on Linux, where `fs::copy` stamps
/// the copy with the current time).
#[test]
fn the_seeded_index_copy_keeps_the_real_indexes_mtime() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "proj");
    let real = dir.join(".git").join("index");
    let past = std::time::SystemTime::now() - Duration::from_secs(3600);
    set_mtime(&real, past);
    let copy = dir.join(".git").join("kiln-test.index");
    assert!(snapshot::seed_index(&real, &copy));
    assert_eq!(mtime(&copy), mtime(&real), "the copy must not look newer");
    assert!(!snapshot::seed_index(
        &dir.join("missing"),
        &dir.join(".git").join("x.index")
    ));
}

#[test]
fn a_same_size_edit_in_the_index_timestamp_tick_is_in_the_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = repo(tmp.path(), "proj");
    // Make git trust only mtime and size, like a filesystem whose ctime tick is coarse.
    g(&dir, &["config", "core.checkStat", "minimal"]);
    g(&dir, &["config", "core.trustctime", "false"]);
    let past = std::time::SystemTime::now() - Duration::from_secs(3600);
    let a = dir.join("a.txt");
    set_mtime(&a, past);
    g(&dir, &["update-index", "--refresh"]);
    // Same-size edit with the same mtime, and an index file as old as the entry.
    fs::write(&a, "one\nTWO\nthree\n").unwrap();
    set_mtime(&a, past);
    set_mtime(&dir.join(".git").join("index"), past);
    let snap = snapshot::take(&dir, "tick").unwrap().unwrap();
    let out = Command::new("git")
        .arg("-C")
        .arg(&dir)
        .args(["show", &format!("{}:a.txt", snap.tree)])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "one\nTWO\nthree\n");
}
