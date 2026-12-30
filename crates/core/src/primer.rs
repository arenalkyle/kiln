//! The Primer: the short context a Session's agent receives at start (its Ticket, Working Doc
//! and Scripts). Core writes it to `<data>/primers/<session id>.md` before the terminal is
//! spawned; `kiln-hook` prints it at `SessionStart` (format: `docs/FORMATS.md`, "Primer file").
//! Building the text is a pure function; [`primer_for`] gathers the inputs from the Workspace.

use std::fs;
use std::path::{Path, PathBuf};

use crate::dirs::Dirs;
use crate::error::Result;
use crate::index::Index;
use crate::session::{Binding, SessionId};
use crate::settings::{Settings, write_atomic};
use crate::ticket::{State, Ticket};
use crate::validate::MAX_NO_COMMENT_REPOS;
use crate::workspace::Workspace;

/// Upper bound on the Primer, in bytes.
pub const PRIMER_CAP: usize = 3 * 1024;
/// How much of a Ticket's body goes in.
pub const BODY_CHARS: usize = 1024;
/// Scripts listed at most.
pub const MAX_SCRIPTS: usize = 20;

/// A Ticket as the Primer shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrimerTicket {
    pub id: String,
    pub title: String,
    pub state: String,
    pub priority: Option<String>,
    pub labels: Vec<String>,
    /// The body without its `## Comments` section.
    pub body: String,
    /// Unfinished blockers as `<id>: <title>`.
    pub blockers: Vec<String>,
    /// The parent as `<id>: <title>`.
    pub parent: Option<String>,
    /// Workspace-relative path of the Working Doc, or the URL from `working_doc:`.
    pub working_doc: Option<String>,
    /// Its plan has acceptance criteria (`crate::plan`).
    pub criteria: bool,
}

/// A Script as the Primer lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrimerScript {
    pub name: String,
    pub description: Option<String>,
    /// The machine it was recorded on.
    pub machine: Option<String>,
}

fn cut(text: &str, max: usize) -> (String, bool) {
    let text = text.trim();
    if text.chars().count() <= max {
        return (text.to_owned(), false);
    }
    let mut out: String = text.chars().take(max).collect();
    out.truncate(out.trim_end().len());
    (out, true)
}

/// Longest prefix of `text` that is at most `max` bytes and ends on a character boundary.
fn cut_bytes(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// At `} else if *binding != Binding::Scratch`: With Tickets off the agent is not nudged towards
/// them.
fn render(
    binding: &Binding,
    ticket: Option<&PrimerTicket>,
    scripts: &[PrimerScript],
    body_chars: usize,
    max_scripts: usize,
    tickets: bool,
) -> (String, bool) {
    let mut cut_any = false;
    let mut out = String::from("# Kiln Primer\n\n");
    match (binding, ticket) {
        (Binding::Ticket(id), Some(t)) => {
            out.push_str(&format!(
                "You are working in a Kiln Session on Ticket **{}**: {}\n\n",
                t.id, t.title
            ));
            let mut facts = vec![format!("State: {}", t.state)];
            if let Some(p) = &t.priority {
                facts.push(format!("Priority: {p}"));
            }
            if !t.labels.is_empty() {
                facts.push(format!("Labels: {}", t.labels.join(", ")));
            }
            out.push_str(&format!("- {}\n", facts.join("; ")));
            for b in &t.blockers {
                out.push_str(&format!("- Blocked by (unfinished): {b}\n"));
            }
            if let Some(p) = &t.parent {
                out.push_str(&format!("- Parent: {p}\n"));
            }
            let (body, was_cut) = cut(&t.body, body_chars);
            cut_any |= was_cut;
            if !body.is_empty() {
                out.push_str(&format!("\n## Ticket\n\n{body}\n"));
                if was_cut {
                    out.push_str(&format!("(body truncated; run `kiln show {id}`)\n"));
                }
            }
            if let Some(doc) = &t.working_doc {
                out.push_str(&format!(
                    "\n## Working Doc\n\n{doc} (in the Workspace, `$KILN_WORKSPACE`, unless a URL)\n"
                ));
            }
        }
        (Binding::Ticket(id), None) => {
            out.push_str(&format!(
                "You are working in a Kiln Session on Ticket **{id}**.\n"
            ));
            out.push_str(&format!("Run `kiln show {id}` for its details.\n"));
        }
        (Binding::External { id, url }, _) => {
            out.push_str(&format!(
                "You are working in a Kiln Session on External ticket **{id}**: {url}\n\
                 Kiln keeps no copy of it; read it in its own tracker.\n"
            ));
        }
        (Binding::Scratch, _) if !tickets => {}
        (Binding::Scratch, _) => {
            out.push_str(
                "This is a Scratch Session: it is not bound to a Ticket. Make a Ticket with \
                 `kiln create \"<title>\"` if the work needs one.\n",
            );
        }
    }
    if !scripts.is_empty() {
        out.push_str("\n## Scripts\n\n");
        for s in scripts.iter().take(max_scripts) {
            out.push_str(&script_line(s));
        }
        if scripts.len() > max_scripts {
            cut_any = true;
            out.push_str(&format!(
                "- ... and {} more in `scripts/`\n",
                scripts.len() - max_scripts
            ));
        }
        out.push_str(
            "\nRead `$KILN_WORKSPACE/scripts/<name>.md` and reuse it before searching again. \
             The `kiln-scripts` skill (`$KILN_WORKSPACE/.claude/skills/kiln-scripts/SKILL.md`) \
             lists them all.\n",
        );
    }
    if *binding == Binding::Scratch && !tickets {
    } else if *binding != Binding::Scratch {
        out.push_str("\n## How to use Kiln\n\n");
        out.push_str(
            "- `kiln show <id>` reads a Ticket; `kiln ready` lists Tickets that can start.\n\
             - `kiln update <id> --state in-progress` and `kiln comment <id> \"note\"` keep it current.\n\
             - `kiln close <id> --reason \"what was done\"` when finished.\n",
        );
        if ticket.is_some_and(|t| t.criteria) {
            out.push_str(
                "- `kiln ac <id> <n>` ticks acceptance criterion `n` (from 1) once you have \
                 checked that it is met; `--undo` unticks it.\n",
            );
        }
    } else {
        out.push_str("\n## How to use Kiln\n\n");
        out.push_str(
            "- `kiln show <id>` reads a Ticket; `kiln ready` lists Tickets that can start.\n\
             - `kiln update <id>` and `kiln comment <id> \"note\"` change one; `kiln close <id> --reason \"...\"` ends it.\n",
        );
    }
    (out, cut_any)
}

/// The Primer text: at most [`PRIMER_CAP`] bytes. Over the cap, the body shrinks first, then
/// the Scripts list; the last resort is cutting the text and saying so.
pub fn build_primer(
    binding: &Binding,
    ticket: Option<&PrimerTicket>,
    scripts: &[PrimerScript],
) -> String {
    build_with(binding, ticket, scripts, true, &[], &[])
}

/// The three lines about the Kit ([`crate::kit`]); empty without one. `agents` are the names of
/// the agents for search, commands, building and reviewing.
fn kit_section(agents: &[String]) -> String {
    let [search, run, build, review] = agents else {
        return String::new();
    };
    format!(
        "\n- For search use the agent `{search}`, for commands `{run}`, to build `{build}`, to review `{review}`; not a general one.\n\
         - Report work that keeps repeating with `kiln propose`.\n\
         - If something slowed or blocked you, a sub-agent reported one, or you rebuilt something another agent would need, raise `kiln propose script --file <draft> --why \"...\"`.\n\
         - Keep reports short.\n"
    )
}

/// Every Primer ends with this (ADR-0014); the rest is cut to leave room for it.
const ASKING: &str = r#"
## Asking the user
- Raise a card (`kiln decide`) only when the user's choice changes what you do next and you can go on or stop cleanly meanwhile. The answer arrives later as a message.
- If you cannot go on without it, use your own question prompt. Never ask one question both ways.
- Say what you decided yourself in your reply, not on a card.
- Decisions are answered on cards. The todo list is only for things the user has to do by hand.
- `kiln decide --question "Keep the old API?" --answer "Yes, until the next major version." --option "Keep it|a smaller codebase|no breakage|I keep both." --option "Drop it|old callers|less code|I delete it." --recommend 1`
"#;

const HAND_IN: &str = "\n- Hand in what you did before you end: `kiln result --file -` with JSON {\"headline\", \"added\", \"removed\", \"changed\", \"notes\"}; only \"headline\" is required (`kiln result --help`).\n";

/// Most bytes the Code comments section may take; folders past it are counted, not listed.
const COMMENTS_BUDGET: usize = 1024;

const COMMENTS_HEAD: &str = "\n## Code comments\nIn these repositories and their worktrees, write no code comments; say why in your reply, which Kiln shows on the Session's card: ";
const COMMENTS_TAIL: &str = ".\nStill allowed: doc comments, licence headers, `SAFETY:` notes, reasons on lint exceptions, and lines a tool reads. Leave existing comments alone unless asked.\n";
const COMMENTS_FIXED: usize = COMMENTS_HEAD.len() + COMMENTS_TAIL.len();

/// The no-code-comments section; empty when no repository is listed, so the Primer is unchanged.
fn comments_section(repos: &[PathBuf]) -> String {
    if repos.is_empty() {
        return String::new();
    }
    let (mut listed, omitted) = listed_repos(repos, COMMENTS_FIXED);
    if omitted > 0 {
        listed.push_str(&format!(", and {omitted} more"));
    }
    format!("{COMMENTS_HEAD}{listed}{COMMENTS_TAIL}")
}

/// How many of `repos` the Primer only counts, because their paths do not fit its section.
pub fn comment_repos_left_out(repos: &[PathBuf]) -> usize {
    listed_repos(repos, COMMENTS_FIXED).1
}

/// The folder list that fits beside `fixed` bytes of text, and how many folders did not.
///
/// At `const MORE_RESERVE: usize = 24;`: room for ", and NN more"
fn listed_repos(repos: &[PathBuf], fixed: usize) -> (String, usize) {
    const MORE_RESERVE: usize = 24;
    let mut listed = String::new();
    let mut omitted = 0usize;
    for p in repos {
        let path = p.display().to_string();
        let sep = if listed.is_empty() { "" } else { ", " };
        let fits = fixed + listed.len() + sep.len() + path.len() + MORE_RESERVE <= COMMENTS_BUDGET;
        if listed.is_empty() || fits {
            listed.push_str(sep);
            listed.push_str(&path);
        } else {
            omitted += 1;
        }
    }
    (listed, omitted)
}

fn build_with(
    binding: &Binding,
    ticket: Option<&PrimerTicket>,
    scripts: &[PrimerScript],
    tickets: bool,
    repos: &[PathBuf],
    agents: &[String],
) -> String {
    let steps = [(BODY_CHARS, MAX_SCRIPTS), (512, 10), (256, 5), (0, 0)];
    let mut last = String::new();
    let comments = HAND_IN.to_owned() + &kit_section(agents) + &comments_section(repos);
    let cap = PRIMER_CAP
        .saturating_sub(ASKING.len())
        .saturating_sub(comments.len());
    for (body, listed) in steps {
        let (text, _) = render(binding, ticket, scripts, body, listed, tickets);
        if text.len() <= cap {
            return text + &comments + ASKING;
        }
        last = text;
    }
    let target = binding.id().unwrap_or("<id>");
    let note = format!("\n\n(truncated; run `kiln show {target}` for the rest)\n");
    let keep = cut_bytes(&last, cap.saturating_sub(note.len()));
    format!("{}{note}{comments}{ASKING}", keep.trim_end())
}

/// One `- name: description (machine: x)` list line.
pub(crate) fn script_line(s: &PrimerScript) -> String {
    let mut line = format!("- {}", s.name);
    if let Some(d) = &s.description {
        line.push_str(&format!(": {d}"));
    }
    if let Some(m) = &s.machine {
        line.push_str(&format!(" (machine: {m})"));
    }
    line.push('\n');
    line
}

/// Value of `<key>:` in a script's frontmatter.
pub(crate) fn frontmatter_value(text: &str, key: &str) -> Option<String> {
    let mut lines = text.strip_prefix('\u{feff}').unwrap_or(text).lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    for line in lines {
        if line.trim_end() == "---" {
            break;
        }
        if let Some(rest) = line.strip_prefix(key).and_then(|r| r.strip_prefix(':')) {
            let value = rest.trim().trim_matches(['"', '\'']).trim();
            return (!value.is_empty()).then(|| value.to_owned());
        }
    }
    None
}

/// Script names and descriptions go into agents' context: one line of plain visible text.
fn one_line(text: &str, max: usize) -> String {
    text.chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| crate::scripts::card::visible(*c) && !matches!(c, '`' | '<' | '>'))
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Scripts in `<workspace>/scripts/*.md`, by name; an empty folder (or none) gives none.
pub fn read_scripts(ws: &Workspace) -> Vec<PrimerScript> {
    let Ok(read) = fs::read_dir(ws.root().join("scripts")) else {
        return Vec::new();
    };
    let mut out: Vec<PrimerScript> = read
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = path.file_name()?.to_str()?.to_owned();
            if name.starts_with('.') || path.extension()?.to_str()? != "md" || !path.is_file() {
                return None;
            }
            let text = fs::read_to_string(&path).unwrap_or_default();
            let value = |key, max| {
                frontmatter_value(&text, key)
                    .map(|v| one_line(&v, max))
                    .filter(|v| !v.is_empty())
            };
            Some(PrimerScript {
                name: one_line(path.file_stem()?.to_str()?, 80),
                description: value("description", 160),
                machine: value("machine", 63),
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn body_without_comments(ticket: &Ticket) -> String {
    let body = ticket.body();
    let mut keep = String::new();
    for line in body.split_inclusive('\n') {
        if line.trim_end().eq_ignore_ascii_case("## comments") {
            break;
        }
        keep.push_str(line);
    }
    keep
}

fn working_doc(ws: &Workspace, ticket: &Ticket) -> Option<String> {
    crate::workdoc::resolve_for_ticket(ws, ticket).map(|d| d.display(ws))
}

fn primer_ticket(ws: &Workspace, index: &Index, id: &str) -> Result<PrimerTicket> {
    let found = index.resolve(id)?;
    let ticket = Ticket::read(&found.path)?;
    let blockers = index
        .blockers(&found.id)?
        .into_iter()
        .filter(|b| b.state != State::Done)
        .map(|b| format!("{}: {}", b.id, b.title))
        .collect();
    let parent = match &ticket.parent {
        Some(p) => index
            .resolve(&p.to_string())
            .ok()
            .map(|t| format!("{}: {}", t.id, t.title))
            .or_else(|| Some(p.to_string())),
        None => None,
    };
    Ok(PrimerTicket {
        id: ticket.id.to_string(),
        title: ticket.title.clone(),
        state: ticket.state.as_str().to_owned(),
        priority: ticket.priority.map(|p| p.as_str().to_owned()),
        labels: ticket.labels.clone(),
        body: body_without_comments(&ticket),
        blockers,
        parent,
        working_doc: working_doc(ws, &ticket),
        // Best effort: a broken sub-Ticket must not cost the Session its Primer.
        criteria: crate::plan::plan_for(index, &Binding::Ticket(found.id.to_string()))
            .ok()
            .flatten()
            .is_some_and(|plan| plan.has_criteria()),
    })
}

/// The Primer for a Session bound to `binding`, read from the Workspace.
pub fn primer_for(ws: &Workspace, dirs: &Dirs, binding: &Binding) -> Result<String> {
    primer_with(ws, dirs, binding, true, &[])
}

/// At `let repos: Vec<PathBuf> = …`: Read per Session, whatever folder it starts in; gone folders
/// are left out. A settings file that does not parse must not cost the Session its Primer.
fn primer_with(
    ws: &Workspace,
    dirs: &Dirs,
    binding: &Binding,
    tickets: bool,
    agents: &[String],
) -> Result<String> {
    let ticket = match binding {
        Binding::Ticket(id) => {
            let mut index = Index::open(ws, dirs)?;
            index.sync()?;
            Some(primer_ticket(ws, &index, id)?)
        }
        _ => None,
    };
    let scripts = read_scripts(ws);
    let repos: Vec<PathBuf> = Settings::load_from(dirs)
        .unwrap_or_default()
        .no_comment_repos
        .into_iter()
        .filter(|p| p.is_dir())
        .take(MAX_NO_COMMENT_REPOS)
        .collect();
    Ok(build_with(
        binding,
        ticket.as_ref(),
        &scripts,
        tickets,
        &repos,
        agents,
    ))
}

/// Where the hook looks for a Session's Primer.
pub fn primer_path(dirs: &Dirs, session: &SessionId) -> std::path::PathBuf {
    dirs.primers_dir().join(format!("{session}.md"))
}

/// Writes the Primer file (atomically).
pub fn write_primer(dirs: &Dirs, session: &SessionId, text: &str) -> Result<()> {
    write_atomic(&primer_path(dirs, session), text.as_bytes())
}

/// Best effort: a Session still starts without a Primer.
///
/// At `let _ = crate::scripts::skill::refresh(ws);`: The Primer points at the skill, so it is
/// brought up to date first (best effort).
pub fn write_primer_for(
    ws: &Workspace,
    dirs: &Dirs,
    session: &SessionId,
    binding: &Binding,
    tickets: bool,
) -> bool {
    write_primer_with_agents(ws, dirs, session, binding, tickets, &[])
}

/// [`write_primer_for`] for a Session with the Kit, whose agents it names.
pub fn write_primer_with_agents(
    ws: &Workspace,
    dirs: &Dirs,
    session: &SessionId,
    binding: &Binding,
    tickets: bool,
    agents: &[String],
) -> bool {
    let _ = crate::scripts::skill::refresh(ws);
    primer_with(ws, dirs, binding, tickets, agents)
        .and_then(|text| write_primer(dirs, session, &text))
        .is_ok()
}

/// Removes Primer files older than `max_age` (they are only read at `SessionStart`).
pub fn sweep_primers(dirs: &Dirs, max_age: std::time::Duration) {
    let Ok(read) = fs::read_dir(dirs.primers_dir()) else {
        return;
    };
    for entry in read.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > max_age);
        if old {
            let _ = fs::remove_file(Path::new(&entry.path()));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn with_tickets_off_a_scratch_primer_does_not_mention_them() {
        let text = build_with(&Binding::Scratch, None, &[], false, &[], &[]);
        assert!(
            !text.contains("Ticket") && !text.contains("kiln create"),
            "{text}"
        );
        assert!(build_primer(&Binding::Scratch, None, &[]).contains("kiln create"));
    }

    fn ticket() -> PrimerTicket {
        PrimerTicket {
            id: "kiln-12".into(),
            title: "Add the thing".into(),
            state: "In Progress".into(),
            priority: Some("high".into()),
            labels: vec!["core".into(), "bug".into()],
            body: "Do it carefully.\n\nSecond paragraph.".into(),
            blockers: vec!["kiln-3: Prerequisite".into()],
            parent: Some("kiln-1: Epic".into()),
            working_doc: None,
            criteria: false,
        }
    }

    fn scripts() -> Vec<PrimerScript> {
        vec![
            PrimerScript {
                name: "deploy".into(),
                description: Some("Deploy to staging".into()),
                machine: None,
            },
            PrimerScript {
                name: "bare".into(),
                description: None,
                machine: None,
            },
        ]
    }

    #[test]
    fn ticket_primer_has_the_facts() {
        let b = Binding::Ticket("kiln-12".into());
        let p = build_primer(&b, Some(&ticket()), &[]);
        for want in [
            "Ticket **kiln-12**: Add the thing",
            "State: In Progress; Priority: high; Labels: core, bug",
            "Blocked by (unfinished): kiln-3: Prerequisite",
            "Parent: kiln-1: Epic",
            "Do it carefully.",
            "`kiln show <id>`",
            "`kiln ready`",
            "`kiln close <id> --reason",
        ] {
            assert!(p.contains(want), "{want:?} missing from:\n{p}");
        }
        assert!(!p.contains("Working Doc"));
        assert!(!p.contains("## Scripts"));
        assert!(p.len() <= PRIMER_CAP);
    }

    #[test]
    fn working_doc_and_scripts_are_listed_when_present() {
        let mut t = ticket();
        t.working_doc = Some("tickets/kiln-12/doc.md".into());
        let p = build_primer(&Binding::Ticket("kiln-12".into()), Some(&t), &scripts());
        assert!(p.contains("## Working Doc\n\ntickets/kiln-12/doc.md"));
        assert!(p.contains("- deploy: Deploy to staging\n- bare\n"));
        t.working_doc = Some("https://example.test/doc".into());
        let p = build_primer(&Binding::Ticket("kiln-12".into()), Some(&t), &[]);
        assert!(p.contains("https://example.test/doc"));
    }

    #[test]
    fn external_and_scratch_primers() {
        let ext = Binding::External {
            id: "UX-9".into(),
            url: "https://linear.test/UX-9".into(),
        };
        let p = build_primer(&ext, None, &scripts());
        assert!(p.contains("External ticket **UX-9**: https://linear.test/UX-9"));
        assert!(p.contains("deploy"));
        assert!(!p.contains("Ticket **"));

        let p = build_primer(&Binding::Scratch, None, &scripts());
        assert!(p.contains("Scratch Session"));
        assert!(p.contains("deploy"));
        assert!(!p.contains("## Ticket"));
        let p = build_primer(&Binding::Scratch, None, &[]);
        assert!(!p.contains("## Scripts"));
    }

    /// At `let many: Vec<PrimerScript> = (0..500)`: Many Scripts and a huge Ticket: still capped,
    /// and still says how to get the rest.
    #[test]
    fn long_bodies_are_cut_and_the_cap_holds() {
        let mut t = ticket();
        t.body = "word ".repeat(2000);
        let b = Binding::Ticket("kiln-12".into());
        let p = build_primer(&b, Some(&t), &scripts());
        assert!(p.len() <= PRIMER_CAP, "{}", p.len());
        assert!(p.contains("(body truncated; run `kiln show kiln-12`)"));
        let many: Vec<PrimerScript> = (0..500)
            .map(|i| PrimerScript {
                name: format!("script-{i}"),
                description: Some("x".repeat(300)),
                machine: None,
            })
            .collect();
        t.title = "é".repeat(2000);
        let p = build_primer(&b, Some(&t), &many);
        assert!(p.len() <= PRIMER_CAP, "{}", p.len());
        assert!(p.contains("truncated; run `kiln show kiln-12`"));
    }

    #[test]
    fn every_primer_says_to_hand_in_a_result() {
        let bound = Binding::Ticket("kiln-12".into());
        for p in [
            build_primer(&Binding::Scratch, None, &[]),
            build_primer(&bound, Some(&ticket()), &[]),
        ] {
            assert!(p.contains("`kiln result --file -`"), "{p}");
            assert!(p.len() <= 3072, "{}", p.len());
        }
    }

    #[test]
    fn script_descriptions_come_from_frontmatter() {
        assert_eq!(
            frontmatter_value(
                "---\nname: x\ndescription: \"Run the tests\"\n---\nbody",
                "description"
            )
            .as_deref(),
            Some("Run the tests")
        );
        assert_eq!(frontmatter_value("no frontmatter", "description"), None);
        assert_eq!(
            frontmatter_value("---\nname: x\n---\ndescription: late", "description"),
            None
        );
    }
}

#[cfg(test)]
mod comments_budget_tests {
    use super::*;

    #[test]
    fn long_folder_lists_stay_within_the_cap() {
        let long: Vec<PathBuf> = (0..10)
            .map(|i| PathBuf::from(format!("C:/{}{i}", "p".repeat(250))))
            .collect();
        let text = build_with(&Binding::Scratch, None, &[], false, &long, &[]);
        let agents = [
            "kiln:finder",
            "kiln:runner",
            "kiln:builder",
            "kiln:reviewer",
        ]
        .map(str::to_owned);
        let with_kit = build_with(&Binding::Scratch, None, &[], false, &long, &agents);
        assert!(with_kit.len() <= PRIMER_CAP);
        assert!(with_kit.contains("`kiln:reviewer`") && with_kit.contains("`kiln propose`"));
        assert!(
            with_kit.contains("`kiln propose script --file <draft>"),
            "{with_kit}"
        );
        assert!(text.len() <= PRIMER_CAP, "{}", text.len());
        assert!(text.contains("## Code comments"));
        assert!(text.contains("and "), "{text}");
        assert!(text.contains("## Asking the user"));
        let left_out = comment_repos_left_out(&long);
        assert!(text.contains(&format!("and {left_out} more")), "{text}");
        assert_eq!(comment_repos_left_out(&long[..1]), 0);
        assert_eq!(comment_repos_left_out(&[]), 0);
    }
}
