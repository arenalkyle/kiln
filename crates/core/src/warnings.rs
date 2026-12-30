//! Advisory warnings derived from event logs: commands that destroy work, and live Sessions that
//! touch the same files or checkout. Nothing is stored and nothing is ever blocked.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use time::OffsetDateTime;

use crate::activity::relative_to;
use crate::digest::{DigestTracker, resolve};
use crate::git::git;
use crate::shellcmd::{Op, Part, Shell, program};

/// How long git may take to say when a file was last committed.
const GIT_LIMIT: Duration = Duration::from_secs(2);
/// Longest command shown, in characters.
const COMMAND_MAX: usize = 200;
/// Folders whose contents are built or cached, so removing them loses nothing.
const BUILD_FOLDERS: [&str; 6] = [
    "target",
    "node_modules",
    "dist",
    "build",
    ".next",
    "__pycache__",
];

/// What a destructive command destroys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destructive {
    Git,
    Files,
    Database,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WarningKind {
    Destructive(Destructive),
    /// Both Sessions changed `path`, and no commit holds the earlier change.
    SameFile {
        other: String,
        path: String,
    },
    /// A destructive git command in a working tree another Session works in. `by_other` when
    /// that other Session ran it.
    SameCheckout {
        other: String,
        by_other: bool,
    },
}

impl WarningKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Destructive(Destructive::Git) => "git",
            Self::Destructive(Destructive::Files) => "files",
            Self::Destructive(Destructive::Database) => "database",
            Self::SameFile { .. } => "same_file",
            Self::SameCheckout { .. } => "same_checkout",
        }
    }

    /// The ID of the other Session of a collision.
    pub fn other(&self) -> Option<&str> {
        match self {
            Self::Destructive(_) => None,
            Self::SameFile { other, .. } | Self::SameCheckout { other, .. } => Some(other),
        }
    }

    pub fn path(&self) -> Option<&str> {
        match self {
            Self::SameFile { path, .. } => Some(path),
            _ => None,
        }
    }
}

/// How far the command got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarningState {
    /// No result yet.
    Asked,
    Ran,
    Failed,
    /// The turn ended without a result: it was refused.
    NotRun,
}

impl WarningState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asked => "asked",
            Self::Ran => "ran",
            Self::Failed => "failed",
            Self::NotRun => "not_run",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// Stable across reads of the same log.
    pub id: String,
    pub ts: OffsetDateTime,
    pub session: String,
    pub subagent: bool,
    pub kind: WarningKind,
    /// The destructive command; empty for [`WarningKind::SameFile`].
    pub command: String,
    /// The words of the part of the command that destroys, which patterns match
    /// ([`crate::patterns`]); empty for [`WarningKind::SameFile`].
    pub words: Vec<String>,
    pub state: WarningState,
}

impl Warning {
    /// The warning in words. `name` turns a Session ID into what follows "Session ".
    pub fn text(&self, name: impl FnOnce(&str) -> String) -> String {
        let command = &self.command;
        let ran = match self.state {
            WarningState::Asked => format!("asked to run `{command}`"),
            WarningState::Ran => format!("ran `{command}`"),
            WarningState::Failed => format!("ran `{command}`, which failed"),
            WarningState::NotRun => format!("did not run `{command}`"),
        };
        let mut own = ran.clone();
        if let Some(first) = own.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        match &self.kind {
            WarningKind::Destructive(_) => own,
            WarningKind::SameFile { other, path } => format!(
                "Session {} also changed {path} and has not committed it",
                name(other)
            ),
            WarningKind::SameCheckout {
                other,
                by_other: false,
            } => format!("{own} in a checkout Session {} works in", name(other)),
            WarningKind::SameCheckout {
                other,
                by_other: true,
            } => format!(
                "Session {} {ran} in a checkout this Session works in",
                name(other)
            ),
        }
    }
}

/// A file a Session edited, with the other live Sessions that edited it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Touched {
    /// Absolute, with forward slashes.
    pub path: String,
    pub others: Vec<String>,
}

/// The working tree a command changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Affected {
    /// The tree with this root.
    Tree(String),
    /// Everything below a removed worktree.
    Removed(String),
}

/// A destructive command.
#[derive(Debug, Clone)]
pub(crate) struct Found {
    pub(crate) kind: Destructive,
    pub(crate) command: String,
    pub(crate) words: Vec<String>,
    /// Its words alone may not tell what it acts on, so only the whole command hides it.
    pub(crate) whole: bool,
    pub(crate) affected: Option<Affected>,
}

impl Found {
    /// The words patterns match, `command` being the whole command this was found in.
    pub(crate) fn words_for(&self, command: &str) -> Vec<String> {
        if self.whole {
            crate::patterns::piped_words(command)
        } else {
            self.words.clone()
        }
    }
}

/// Whether `parts[at]`, run in `dir`, destroys work.
pub(crate) fn destructive(parts: &[Part], at: usize, dir: &str, shell: Shell) -> Option<Found> {
    let part = parts.get(at)?;
    let mut words = part.words.as_slice();
    let fed = program(words.first()?) == "xargs";
    if fed {
        words = after_xargs(&words[1..]);
    }
    let name = program(words.first()?);
    let args = &words[1..];
    if args.iter().any(|a| a == "--help" || a == "--version") {
        return None;
    }
    let mut command = part.words.join(" ");
    let mut affected = None;
    let kind = match name.as_str() {
        "git" => {
            affected = git_destroys(args, dir)?;
            Destructive::Git
        }
        "find" => {
            let targets = find_targets(args)?;
            lost(&targets, dir).then_some(Destructive::Files)?
        }
        "rm" | "rmdir" | "rd" | "del" | "erase" | "ri" | "remove-item" => {
            let mut targets = removed(&name, args, shell)?;
            if fed {
                targets.retain(|t| t != "{}");
            } else if targets.is_empty() {
                // A removal that names no target takes them from its input.
                targets = piped_from(parts, at).unwrap_or_default();
            }
            lost(&targets, dir).then_some(Destructive::Files)?
        }
        "psql" | "mysql" | "sqlite3" | "sqlcmd" => {
            if !args.iter().any(|a| drops(a)) {
                let line = part.heredoc.lines().find(|l| drops(l))?;
                command = format!("{command}: {}", line.trim());
            }
            Destructive::Database
        }
        _ => return None,
    };
    if command.chars().count() > COMMAND_MAX {
        command = command.chars().take(COMMAND_MAX - 1).collect();
        command.push('…');
    }
    // What a deletion of files acts on cannot always be told from its words: any pipe before
    // it counts, and so does text the words do not keep. Git names what it changes itself.
    let whole = fed
        || part.piped
        || (kind != Destructive::Git
            && (part.substituted_pipe || parts[..at].iter().any(|p| p.next == Some(Op::Pipe))))
        || (kind == Destructive::Files && !plain_deletion(words, part.unclear, false));
    Some(Found {
        kind,
        command,
        words: words.to_vec(),
        whole,
        affected,
    })
}

/// Whether the words of a file deletion tell what it deletes, wherever it is run: they are not
/// `unclear`, none is a `.` or `..` path or a bare drive, and a `find` names where to look, unless a typed
/// wildcard (`starred`) stands for it. What is offered and what a saved pattern may hide by its
/// words are both decided here.
pub(crate) fn plain_deletion(words: &[String], unclear: bool, starred: bool) -> bool {
    let Some((name, args)) = words.split_first() else {
        return false;
    };
    let dotted = |word: &String| {
        let value = word.strip_prefix('-').and_then(|flag| flag.split_once(':'));
        let path = value.map_or(word.as_str(), |v| v.1).replace('\\', "/");
        let dots = |path: &str| path.split('/').any(|s| s == "." || s == "..");
        match path.as_bytes() {
            // A drive with nothing after it is the current folder there.
            [drive, b':', ..] if drive.is_ascii_alphabetic() => {
                let below = &path[2..];
                below.is_empty() || !below.starts_with('/') && dots(below)
            }
            _ => !path.starts_with(['/', '~']) && dots(&path),
        }
    };
    let nowhere = !starred && program(name) == "find" && starting_points(args).is_empty();
    !unclear && !nowhere && !args.iter().any(dotted)
}

/// The command `xargs` runs.
fn after_xargs(args: &[String]) -> &[String] {
    let mut i = 0;
    while let Some(flag) = args.get(i).filter(|a| a.starts_with('-')) {
        let valued = ["-I", "-n", "-P", "-L", "-d", "-E", "-s", "-a"];
        i += if valued.contains(&flag.as_str()) {
            2
        } else {
            1
        };
    }
    &args[i.min(args.len())..]
}

/// The folders listed at the start of the pipeline that feeds `parts[at]`.
fn piped_from(parts: &[Part], at: usize) -> Option<Vec<String>> {
    let mut start = at;
    while start > 0 && parts[start - 1].next == Some(Op::Pipe) {
        start -= 1;
    }
    let (name, args) = parts
        .get(start)
        .filter(|_| start < at)?
        .words
        .split_first()?;
    if !matches!(
        program(name).as_str(),
        "get-childitem" | "gci" | "ls" | "dir"
    ) {
        return None;
    }
    let valued = [
        "-filter",
        "-include",
        "-exclude",
        "-depth",
        "-erroraction",
        "-ea",
    ];
    let mut targets = Vec::new();
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        if valued.iter().any(|f| arg.eq_ignore_ascii_case(f)) {
            words.next();
        } else if !arg.starts_with('-') {
            targets.extend(arg.split(',').map(str::to_owned));
        }
    }
    if targets.is_empty() {
        targets.push(".".to_owned());
    }
    Some(targets)
}

/// A short flag, alone or in a bundle such as `-fdx`.
fn short(args: &[String], flag: char) -> bool {
    args.iter()
        .take_while(|a| *a != "--")
        .any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains(flag))
}

fn long(args: &[String], flag: &str) -> bool {
    args.iter().take_while(|a| *a != "--").any(|a| a == flag)
}

/// git's options before the subcommand that take the next word.
pub(crate) const GIT_VALUED: [&str; 5] = ["-C", "-c", "--git-dir", "--work-tree", "--namespace"];

/// The programs whose warning is about deleted files.
pub(crate) const FILE_DELETERS: [&str; 8] = [
    "find",
    "rm",
    "rmdir",
    "rd",
    "del",
    "erase",
    "ri",
    "remove-item",
];

/// `None` when harmless; else the working tree it changes, if it changes one.
fn git_destroys(args: &[String], dir: &str) -> Option<Option<Affected>> {
    let mut dir = dir.to_owned();
    let mut rest = args.iter();
    let sub = loop {
        let arg = rest.next()?;
        match arg.as_str() {
            "-C" => dir = resolve(rest.next()?, &dir),
            a if GIT_VALUED.contains(&a) => {
                rest.next()?;
            }
            a if a.starts_with('-') => {}
            a => break a,
        }
    };
    let args = rest.as_slice();
    let force = || short(args, 'f') || long(args, "--force");
    let dry = || short(args, 'n') || long(args, "--dry-run");
    let tree = || Some(working_tree(&dir).map(Affected::Tree));
    match sub {
        "reset" if long(args, "--hard") => tree(),
        "checkout" if checkout_discards(args, &dir) => tree(),
        "switch" if force() || long(args, "--discard-changes") => tree(),
        "restore" => {
            let staged = long(args, "--staged") || short(args, 'S');
            let worktree = long(args, "--worktree") || short(args, 'W');
            (!staged || worktree).then(tree)?
        }
        "clean" if force() && !dry() => tree(),
        "stash" => match args.first().map(String::as_str) {
            Some("list" | "show") => None,
            Some("drop" | "clear" | "create" | "store" | "branch") => Some(None),
            _ => tree(),
        },
        "push" => {
            let forced = force()
                || short(args, 'd')
                || args.iter().any(|a| {
                    a.starts_with("--force")
                        || a == "--delete"
                        || a == "--mirror"
                        || (a.len() > 1 && a.starts_with(['+', ':']))
                });
            (forced && !dry()).then_some(None)
        }
        "branch" => {
            (short(args, 'd') || short(args, 'D') || long(args, "--delete")).then_some(None)
        }
        "worktree" if args.first().is_some_and(|a| a == "remove") && force() => {
            let path = args[1..].iter().find(|a| !a.starts_with('-'));
            Some(path.map(|p| Affected::Removed(resolve(p, &dir))))
        }
        _ => None,
    }
}

fn checkout_discards(args: &[String], dir: &str) -> bool {
    if short(args, 'f') || long(args, "--force") {
        return true;
    }
    if args
        .iter()
        .any(|a| matches!(a.as_str(), "--" | "." | "./" | ":/") || a.starts_with("--pathspec"))
    {
        return true;
    }
    if short(args, 'b') || short(args, 'B') || long(args, "--orphan") {
        return false;
    }
    let words: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
    match words.as_slice() {
        [] => false,
        [word] => Path::new(&resolve(word, dir)).is_file(),
        _ => true,
    }
}

/// The starting points of a `find` that deletes.
fn find_targets(args: &[String]) -> Option<Vec<String>> {
    let runs_rm = args
        .windows(2)
        .any(|w| matches!(w[0].as_str(), "-exec" | "-execdir" | "-ok") && program(&w[1]) == "rm");
    if !runs_rm && !args.iter().any(|a| a == "-delete") {
        return None;
    }
    let targets = starting_points(args);
    Some(if targets.is_empty() {
        vec![".".to_owned()]
    } else {
        targets
    })
}

/// The folders a `find` names to look in.
fn starting_points(args: &[String]) -> Vec<String> {
    args.iter()
        .skip_while(|a| matches!(a.as_str(), "-H" | "-L" | "-P"))
        .take_while(|a| !a.starts_with(['-', '!', '(']))
        .cloned()
        .collect()
}

/// The targets of a recursive removal; `None` when it is not one.
fn removed(name: &str, args: &[String], shell: Shell) -> Option<Vec<String>> {
    let cmd_style = matches!(name, "rd" | "rmdir" | "del" | "erase");
    let cmd_flag = |a: &str| {
        cmd_style
            && a.starts_with('/')
            && a.split('/').filter(|f| !f.is_empty()).all(|f| f.len() == 1)
    };
    let recursive = |a: &str| {
        if cmd_flag(a) {
            return a.split('/').any(|f| f.eq_ignore_ascii_case("s"));
        }
        if a == "--recursive" {
            return true;
        }
        let Some(flag) = a.strip_prefix('-').filter(|f| !f.starts_with('-')) else {
            return false;
        };
        let (name, value) = flag.split_once(':').unwrap_or((flag, ""));
        let parameter = shell == Shell::PowerShell
            && !name.is_empty()
            && !value.eq_ignore_ascii_case("$false")
            && "recurse".starts_with(&name.to_ascii_lowercase());
        parameter || (flag.contains(['r', 'R']) && flag.chars().all(|c| "rRfviId".contains(c)))
    };
    let flags = args.iter().take_while(|a| *a != "--");
    if !flags.clone().any(|a| recursive(a))
        || args.iter().any(|a| a.eq_ignore_ascii_case("-whatif"))
    {
        return None;
    }
    let mut targets = Vec::new();
    let mut words = args.iter();
    let mut options = true;
    while let Some(arg) = words.next() {
        if options && arg == "--" {
            options = false;
        } else if options && (arg.starts_with('-') || cmd_flag(arg)) {
            let takes_value = ["-erroraction", "-ea", "-exclude", "-include", "-filter"];
            if takes_value.iter().any(|f| arg.eq_ignore_ascii_case(f)) {
                words.next();
            }
        } else if shell == Shell::PowerShell {
            targets.extend(arg.split(',').filter(|t| !t.is_empty()).map(str::to_owned));
        } else {
            targets.push(arg.clone());
        }
    }
    Some(targets)
}

/// Whether removing `targets` can lose work. Unknown targets can.
fn lost(targets: &[String], dir: &str) -> bool {
    targets.is_empty() || !targets.iter().all(|t| disposable(t, dir))
}

/// Inside a build or cache folder, or the system's temporary folder.
///
/// At `if slashed.starts_with(['~', '$', '%'])`: Home and unknown variables: only what is written
/// after them says anything.
///
/// At `let below = |base: &str|`: Folders above the repository say nothing about what is in it. The
/// repository is looked for only when `dir` itself does not settle it.
fn disposable(target: &str, dir: &str) -> bool {
    let slashed = target.replace('\\', "/");
    let lower = slashed.to_ascii_lowercase();
    let in_temp_variable = [
        "$tmpdir/",
        "${tmpdir}/",
        "$temp/",
        "$tmp/",
        "$env:temp/",
        "$env:tmp/",
        "${env:temp}/",
        "${env:tmp}/",
        "%temp%/",
        "%tmp%/",
    ]
    .iter()
    .any(|v| {
        lower
            .strip_prefix(v)
            .is_some_and(|rest| !rest.is_empty() && !rest.split('/').any(|c| c == ".."))
    });
    if in_temp_variable {
        return true;
    }
    let built = |path: &str| path.split('/').any(|c| BUILD_FOLDERS.contains(&c));
    if slashed.starts_with(['~', '$', '%']) {
        return !slashed.split('/').any(|c| c == "..") && built(&slashed);
    }
    let path = resolve(&slashed, dir);
    let below = |base: &str| {
        let shared = path
            .split('/')
            .zip(base.split('/'))
            .take_while(|(a, b)| file_key(a) == file_key(b))
            .count();
        built(&path.split('/').skip(shared).collect::<Vec<_>>().join("/"))
    };
    if built(&path) && (below(&resolve(dir, "")) || working_tree(dir).is_some_and(|t| below(&t))) {
        return true;
    }
    let system = resolve(&std::env::temp_dir().to_string_lossy(), "");
    [system.as_str(), "/tmp", "/var/tmp"]
        .iter()
        .any(|temp| relative_to(&path, temp).is_some_and(|below| below != "."))
}

/// Whether the SQL in `text` drops a table, database or schema, or truncates.
fn drops(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.lines()
        .filter(|l| !l.trim_start().starts_with("--"))
        .any(|line| {
            let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let mut words = line
                .split(|c| !word(c))
                .filter(|w| !w.is_empty())
                .peekable();
            while let Some(w) = words.next() {
                let dropped = w == "drop"
                    && words
                        .peek()
                        .is_some_and(|n| matches!(*n, "table" | "database" | "schema"));
                if dropped {
                    return true;
                }
            }
            line.match_indices("truncate").any(|(at, found)| {
                let before = line[..at].chars().next_back();
                let after = &line[at + found.len()..];
                !before.is_some_and(word)
                    && !after.starts_with(word)
                    && !after.trim_start().starts_with('(')
            })
        })
}

/// The root of the working tree `dir` is in. A linked worktree is its own.
fn working_tree(dir: &str) -> Option<String> {
    Path::new(dir)
        .ancestors()
        .find(|p| !p.as_os_str().is_empty() && p.join(".git").exists())
        .map(|p| resolve(&p.to_string_lossy(), ""))
}

/// Paths compare without case on Windows drives.
pub(crate) fn file_key(path: &str) -> String {
    if path.as_bytes().get(1) == Some(&b':') {
        path.to_ascii_lowercase()
    } else {
        path.to_owned()
    }
}

/// What has been learned about folders and commits, kept between looks.
#[derive(Debug, Default)]
pub(crate) struct Asked {
    trees: HashMap<String, Option<String>>,
    committed: HashSet<(String, i64)>,
    /// Files found uncommitted, with the state of the repository then.
    uncommitted: HashMap<(String, i64), Stamp>,
}

/// Sizes and times of the files of a git folder that a commit changes.
type Stamp = [Option<(u64, SystemTime)>; 3];

fn stamp(tree: &str) -> Stamp {
    let dot = Path::new(tree).join(".git");
    let folder = fs::read_to_string(&dot)
        .ok()
        .and_then(|s| Some(Path::new(tree).join(s.trim().strip_prefix("gitdir: ")?)))
        .unwrap_or(dot);
    ["index", "HEAD", "logs/HEAD"].map(|name| {
        let meta = fs::metadata(folder.join(name)).ok()?;
        Some((meta.len(), meta.modified().ok()?))
    })
}

impl Asked {
    fn tree(&mut self, dir: &str) -> Option<String> {
        self.trees
            .entry(dir.to_owned())
            .or_insert_with(|| working_tree(dir))
            .clone()
    }

    /// The file's path in its tree, when no commit since `since` holds it. `None` when one does
    /// or git gives no answer.
    fn uncommitted(&mut self, path: &str, since: OffsetDateTime) -> Option<String> {
        let parent = path.rsplit_once('/')?.0;
        let tree = self.tree(parent)?;
        let relative = relative_to(path, &tree)?;
        let since = since.unix_timestamp();
        let key = (file_key(path), since);
        if self.committed.contains(&key) {
            return None;
        }
        let now = stamp(&tree);
        if self.uncommitted.get(&key) == Some(&now) {
            return Some(relative);
        }
        let args = ["log", "-1", "--format=%ct", "--", relative.as_str()];
        let out = git(&PathBuf::from(&tree), args, &[], GIT_LIMIT).ok()?;
        let last: Option<i64> = String::from_utf8_lossy(&out).trim().parse().ok();
        if last.is_some_and(|at| at >= since) {
            self.committed.insert(key);
            return None;
        }
        self.uncommitted.insert(key, now);
        Some(relative)
    }

    /// Whether the Session of `tracker` was working in what `affected` changes by `ts`.
    fn works_in(
        &mut self,
        tracker: &DigestTracker,
        affected: &Affected,
        ts: OffsetDateTime,
    ) -> bool {
        tracker
            .folders
            .iter()
            .filter(|(_, first)| **first <= ts)
            .any(|(folder, _)| match affected {
                Affected::Tree(tree) => self
                    .tree(folder)
                    .is_some_and(|t| file_key(&t) == file_key(tree)),
                Affected::Removed(path) => relative_to(folder, path).is_some(),
            })
    }
}

/// The collisions of `session` with `others`, and for each of its files (by [`file_key`]) the
/// others that edited it too.
pub(crate) fn collisions<'a>(
    session: &str,
    tracker: &DigestTracker,
    others: impl Iterator<Item = (&'a String, &'a DigestTracker)>,
    asked: &mut Asked,
) -> (Vec<Warning>, HashMap<String, Vec<String>>) {
    let mut out = Vec::new();
    let mut shared: HashMap<String, Vec<String>> = HashMap::new();
    let mut others: Vec<_> = others.collect();
    others.sort_by_key(|(id, _)| *id);
    for (other, theirs) in others {
        for (key, mine) in &tracker.files {
            let Some(edit) = theirs.files.get(key) else {
                continue;
            };
            shared.entry(key.clone()).or_default().push(other.clone());
            let Some(path) = asked.uncommitted(&mine.path, mine.latest.min(edit.latest)) else {
                continue;
            };
            out.push(Warning {
                id: format!("{session}:{}:{other}", mine.at),
                ts: mine.latest.max(edit.latest),
                session: session.to_owned(),
                subagent: false,
                kind: WarningKind::SameFile {
                    other: other.clone(),
                    path,
                },
                command: String::new(),
                words: Vec::new(),
                state: WarningState::Ran,
            });
        }
        for (ran, there, by_other) in [(tracker, theirs, false), (theirs, tracker, true)] {
            for noted in &ran.warnings {
                let Some(affected) = &noted.affected else {
                    continue;
                };
                let w = &noted.warning;
                if w.state == WarningState::NotRun || !asked.works_in(there, affected, w.ts) {
                    continue;
                }
                let suffix = if by_other { session } else { other };
                out.push(Warning {
                    id: format!("{}:{suffix}", w.id),
                    session: session.to_owned(),
                    kind: WarningKind::SameCheckout {
                        other: other.clone(),
                        by_other,
                    },
                    ..w.clone()
                });
            }
        }
    }
    (out, shared)
}

#[cfg(test)]
mod tests;
