use super::*;

pub(super) fn git_ok(dir: &Path, args: &[&str]) -> bool {
    std::process::Command::new("git")
        .args(["-c", "user.name=kiln", "-c", "user.email=kiln@example.test"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// A repository with three committed files, or `None` (with a message) without git.
pub(super) fn scratch_repo(env: &SmokeEnv) -> Option<PathBuf> {
    let repo = env.root.join("smoke-repo");
    fs::create_dir_all(&repo).unwrap_or_else(|e| fail(&e.to_string()));
    let ready = git_ok(&repo, &["init", "-q"])
        && fs::write(repo.join("tracked.txt"), "one\n").is_ok()
        && fs::write(repo.join("a.txt"), "read me\n").is_ok()
        && fs::write(repo.join("b.txt"), "edit me\n").is_ok()
        && git_ok(&repo, &["add", "-A"])
        && git_ok(&repo, &["commit", "-q", "-m", "init"]);
    if !ready {
        println!("smoke: git is not available, skipping the git step");
        return None;
    }
    Some(repo)
}

/// Step 10, git: a Ticket Session in a repository gets start and end snapshots and its diff shows
/// the agent's modified and new file; two held Sessions in one checkout raise one shared-checkout
/// card and warn on both chips; a Session started with "Use worktree" runs in its own worktree
/// and does not.
pub(super) async fn git_snapshots(
    cx: &mut AsyncWindowContext,
    area: &Entity<TerminalArea>,
    env: &SmokeEnv,
    ws_root: &Path,
) {
    use kiln_core::git::report::{SessionDiff, session_diff};
    use kiln_core::git::shared::{is_shared, sessions_of};

    let Some(repo) = scratch_repo(env) else {
        return;
    };
    let ws = Workspace::open(ws_root).unwrap_or_else(|e| fail(&e.to_string()));
    let key = workspace_key_of(&ws);
    let ticket =
        create_ticket(&ws, "Smoke git ticket", None).unwrap_or_else(|e| fail(&e.to_string()));
    let tid = ticket.id.to_string();
    let exe = std::env::current_exe().unwrap_or_else(|e| fail(&e.to_string()));
    let mut settings = Settings::load_from(&env.dirs).unwrap_or_else(|e| fail(&e.to_string()));
    settings.agent_command = format!("\"{}\" --smoke-agent --smoke-edit", exe.display());
    settings.worktrees_dir = env
        .root
        .join("smoke-worktrees")
        .to_string_lossy()
        .into_owned();
    area.update(cx, |a, _| a.set_cwd(repo.clone()));
    let mut index = Index::open(&ws, &env.dirs).unwrap_or_else(|e| fail(&e.to_string()));

    // 1. A Ticket Session whose agent edits one file and creates another.
    let id = area
        .update(cx, |a, acx| {
            a.start_session_with(MAIN_WINDOW, &settings, Binding::Ticket(tid.clone()), acx)
        })
        .unwrap_or_else(|e| fail(&format!("could not start the git Session: {e}")));
    let id = id.as_str().to_owned();
    wait_for(cx, "the end snapshot", |_| {
        let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
        index
            .snapshots(&id)
            .is_ok_and(|rows| rows.iter().filter(|r| r.is_ok()).count() == 2)
    })
    .await;
    let record = index.session(&id).unwrap_or_else(|e| fail(&e.to_string()));
    let SessionDiff::Diff(diff) =
        session_diff(&index, &record).unwrap_or_else(|e| fail(&e.to_string()))
    else {
        fail("the Session has no diff");
    };
    let got: Vec<(char, String, Option<u64>, Option<u64>)> = diff
        .files
        .iter()
        .map(|f| (f.status, f.path.clone(), f.added, f.removed))
        .collect();
    let want = [
        ('A', "created.txt".to_owned(), Some(1), Some(0)),
        ('M', "tracked.txt".to_owned(), Some(1), Some(0)),
    ];
    if got != want || diff.live {
        fail(&format!(
            "unexpected Session diff: {got:?} (live {})",
            diff.live
        ));
    }
    println!("smoke: Session diff shows 1 M and 1 A (+2 -0): {got:?}");
    area.update(cx, |a, acx| a.close_all(acx));

    // 2. Two held Sessions in one checkout: one card, a warning on both chips.
    settings.agent_command = format!("\"{}\" --smoke-agent --smoke-hold", exe.display());
    let mut held = Vec::new();
    for _ in 0..2 {
        let id = area
            .update(cx, |a, acx| {
                a.start_session_with(MAIN_WINDOW, &settings, Binding::Scratch, acx)
            })
            .unwrap_or_else(|e| fail(&format!("could not start a held Session: {e}")));
        let id = id.as_str().to_owned();
        wait_for(cx, "the held Session's start snapshot", |_| {
            let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
            index
                .snapshots(&id)
                .is_ok_and(|rows| rows.iter().any(|r| r.is_ok()))
        })
        .await;
        held.push(id);
    }
    let store = CardStore::new(env.dirs.cards_file());
    wait_for(cx, "the shared-checkout card", |_| {
        let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
        store.open_for(&key).is_ok_and(|c| c.iter().any(is_shared))
    })
    .await;
    let shared_cards: Vec<_> = store
        .open_for(&key)
        .unwrap_or_else(|e| fail(&e.to_string()))
        .into_iter()
        .filter(is_shared)
        .collect();
    let mut pair = held.clone();
    pair.sort();
    if shared_cards.len() != 1 || sessions_of(&shared_cards[0]) != pair {
        fail(&format!(
            "expected one shared-checkout card for {pair:?}, got {shared_cards:?}"
        ));
    }
    wait_for(cx, "warning glyphs on both chips", |cx| {
        area.read_with(cx, |a, _| {
            let chips = a.chips();
            held.iter()
                .all(|h| chips.iter().any(|c| c.session == *h && c.shared))
        })
    })
    .await;
    println!("smoke: shared-checkout card raised once; both chips carry the warning");

    // 3. A Ticket Session started with "Use worktree" runs in its own worktree: no new warning.
    let wt = area
        .update(cx, |a, acx| {
            a.start_session_opts(
                MAIN_WINDOW,
                &settings,
                Binding::Ticket(tid.clone()),
                true,
                acx,
            )
        })
        .unwrap_or_else(|e| fail(&format!("could not start the worktree Session: {e}")));
    let wt = wt.as_str().to_owned();
    wait_for(cx, "the worktree chip", |cx| {
        area.read_with(cx, |a, _| {
            a.chips().iter().any(|c| {
                c.session == wt && c.worktree.as_deref() == Some(tid.as_str()) && !c.shared
            })
        })
    })
    .await;
    let _ = index.sync_sessions(&env.dirs, &settings.external_prefixes);
    let n = store
        .open_for(&key)
        .unwrap_or_else(|e| fail(&e.to_string()))
        .into_iter()
        .filter(is_shared)
        .count();
    if n != 1 {
        fail(&format!(
            "the worktree Session changed the shared-checkout cards ({n})"
        ));
    }
    println!("smoke: worktree Session {wt} runs in its own worktree, no extra warning");
    area.update(cx, |a, acx| {
        a.close_all(acx);
        a.set_cwd(ws_root.to_path_buf());
    });
}
