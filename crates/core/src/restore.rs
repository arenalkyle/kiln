//! Restore last Sessions (ADR-0017): the record of what was open (`restore.json`), the offer
//! made from a previous run's record and the plan that rebuilds it. See `docs/FORMATS.md`,
//! "Restore file". No terminal text, prompt or command is stored.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::{Entry, KilnEvent, parse_line};
use crate::idle::cache_minutes_left;
use crate::layout::{self, Axis};
use crate::session::{Binding, is_claude, split_command};
use crate::settings::write_atomic;
use crate::usage::parse_transcript_line;
use crate::workspace::WorkspaceLock;

/// Format version of `restore.json` and `restore-last.json`.
pub const RESTORE_VERSION: u64 = 1;

const TAIL_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabKind {
    /// A Session started as an agent.
    Claude,
    Shell,
}

/// One terminal tab. Document, diff and File tabs are in `ui.json`, not here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTab {
    pub kind: TabKind,
    pub cwd: PathBuf,
    /// The Kiln Session, when the terminal is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "write_binding",
        deserialize_with = "read_binding"
    )]
    pub binding: Option<Binding>,
    /// The number the Session bar showed for it; absent in files of older builds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

fn write_binding<S: Serializer>(b: &Option<Binding>, s: S) -> std::result::Result<S::Ok, S::Error> {
    b.as_ref().map(Binding::to_json).serialize(s)
}

fn read_binding<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<Binding>, D::Error> {
    let v = Option::<Value>::deserialize(d)?;
    Ok(v.as_ref().and_then(Binding::from_json))
}

/// A window's split tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Node {
    Split {
        axis: Axis,
        /// Share of the space given to `first`.
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
    Pane {
        tabs: Vec<SavedTab>,
        active: usize,
    },
}

impl Node {
    fn tabs<'a>(&'a self, out: &mut Vec<&'a SavedTab>) {
        match self {
            Self::Split { first, second, .. } => {
                first.tabs(out);
                second.tabs(out);
            }
            Self::Pane { tabs, .. } => out.extend(tabs),
        }
    }
}

/// The part of a layout tree that is saved: the tabs `tab` answers for. Panes without one
/// vanish and their sibling takes the space. `None` when nothing is left.
pub fn saved_tree(
    node: &layout::Node,
    tab: &dyn Fn(&layout::Tab) -> Option<SavedTab>,
) -> Option<Node> {
    match node {
        layout::Node::Pane(pane) => {
            let mut tabs = Vec::new();
            let mut active = 0;
            for (i, t) in pane.tabs.iter().enumerate() {
                if let Some(saved) = tab(t) {
                    if i <= pane.active {
                        active = tabs.len();
                    }
                    tabs.push(saved);
                }
            }
            (!tabs.is_empty()).then_some(Node::Pane { tabs, active })
        }
        layout::Node::Split(s) => match (saved_tree(&s.first, tab), saved_tree(&s.second, tab)) {
            (Some(first), Some(second)) => Some(Node::Split {
                axis: s.axis,
                ratio: s.ratio,
                first: Box::new(first),
                second: Box::new(second),
            }),
            (a, b) => a.or(b),
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowKind {
    Main,
    Detached,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub kind: WindowKind,
    pub tree: Node,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestoreFile {
    pub version: u64,
    /// The Kiln process that wrote the file.
    pub pid: u32,
    /// RFC 3339.
    pub saved_at: String,
    /// The main window first. A window without terminals is left out.
    pub windows: Vec<SavedWindow>,
}

impl RestoreFile {
    /// Every tab, window by window in reading order. Items of an [`Offer`] have these indexes.
    pub fn tabs(&self) -> Vec<&SavedTab> {
        let mut out = Vec::new();
        for w in &self.windows {
            w.tree.tabs(&mut out);
        }
        out
    }
}

/// `None` for a missing or broken file and for another version.
fn read(path: &Path) -> Option<RestoreFile> {
    let text = fs::read_to_string(path).ok()?;
    let file: RestoreFile = serde_json::from_str(&text).ok()?;
    (file.version == RESTORE_VERSION).then_some(file)
}

/// The `pid` of a file of any version, so that a newer Kiln's file is not taken over while it
/// runs.
fn owner(path: &Path) -> Option<u32> {
    let text = fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    u32::try_from(v.get("pid")?.as_u64()?).ok()
}

/// True when `pid` is a running process of the same program as this one (a reused process ID
/// of another program does not count).
pub fn is_living_kiln(pid: u32) -> bool {
    let Ok(me) = std::env::current_exe() else {
        return crate::proc::is_alive(pid);
    };
    let mut system = System::new();
    let pid = Pid::from_u32(pid);
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        ProcessRefreshKind::new().with_exe(UpdateKind::Always),
    );
    let Some(process) = system.process(pid) else {
        return false;
    };
    let name = |p: &Path| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        name.trim_end_matches(" (deleted)").to_lowercase()
    };
    match process.exe() {
        Some(exe) => name(exe) == name(&me),
        None => false,
    }
}

pub fn restorable(dirs: &Dirs, now: OffsetDateTime) -> HashSet<String> {
    let mut out = HashSet::new();
    for path in [dirs.restore_file(), dirs.restore_last_file()] {
        let Some(file) = read(&path) else {
            continue;
        };
        let offer = Offer::build(dirs, file, &HashSet::new(), now);
        out.extend(
            offer
                .file
                .tabs()
                .into_iter()
                .zip(&offer.items)
                .filter(|(tab, item)| tab.kind == TabKind::Claude && item.blocked.is_none())
                .filter_map(|(tab, _)| tab.session.clone()),
        );
    }
    out
}

/// What [`RestoreStore::start`] found.
#[derive(Debug, Clone, PartialEq)]
pub enum Start {
    /// Another living Kiln owns the record: offer nothing.
    Held,
    /// This process owns the record now. The file is what may be offered.
    Owned(Option<RestoreFile>),
}

/// The restore files of one Kiln process.
#[derive(Debug, Clone)]
pub struct RestoreStore {
    current: PathBuf,
    last: PathBuf,
    lock: PathBuf,
    pid: u32,
    alive: fn(u32) -> bool,
}

impl RestoreStore {
    pub fn new(dirs: &Dirs) -> Self {
        Self::with_process(dirs, std::process::id(), is_living_kiln)
    }

    /// As the process `pid`, asking `alive` about others (tests).
    pub fn with_process(dirs: &Dirs, pid: u32, alive: fn(u32) -> bool) -> Self {
        Self {
            current: dirs.restore_file(),
            last: dirs.restore_last_file(),
            lock: dirs.data_dir().join("restore.lock"),
            pid,
            alive,
        }
    }

    /// Moves what a dead process left in `restore.json` to `restore-last.json` when it has a
    /// terminal in it. `false` when a living Kiln owns the file.
    fn take_over(&self) -> Result<bool> {
        match owner(&self.current) {
            Some(pid) if pid == self.pid => {}
            Some(pid) if (self.alive)(pid) => return Ok(false),
            _ => self.keep_as_last()?,
        }
        Ok(true)
    }

    /// Held from looking at the owner until this process's file is written, so that two
    /// processes starting together cannot both own it.
    fn lock(&self) -> Result<WorkspaceLock> {
        if let Some(dir) = self.lock.parent() {
            fs::create_dir_all(dir).map_err(|e| Error::io("create", dir, e))?;
        }
        WorkspaceLock::acquire(&self.lock, std::time::Duration::from_secs(2))
    }

    fn keep_as_last(&self) -> Result<()> {
        if read(&self.current).is_some_and(|f| !f.tabs().is_empty()) {
            fs::rename(&self.current, &self.last)
                .map_err(|e| Error::io("rename", &self.current, e))?;
        }
        Ok(())
    }

    /// Call once when the app starts, before the first [`Self::save`].
    ///
    /// At `_ => self.keep_as_last()?`: A file with this process's ID at start is a dead run's: the
    /// ID was reused.
    pub fn start(&self, now: OffsetDateTime) -> Result<Start> {
        let _lock = self.lock()?;
        match owner(&self.current) {
            Some(pid) if pid != self.pid && (self.alive)(pid) => return Ok(Start::Held),
            _ => self.keep_as_last()?,
        }
        self.write(Vec::new(), now)?;
        Ok(Start::Owned(read(&self.last)))
    }

    /// Records what is open. `false`, and nothing written, while another living Kiln owns the
    /// file.
    ///
    /// The caller runs its saves one after another, so that an older layout never lands after a
    /// newer one, and never saves the layout emptied by closing every terminal at quit, which
    /// would leave nothing to restore.
    pub fn save(&self, windows: Vec<SavedWindow>, now: OffsetDateTime) -> Result<bool> {
        let _lock = self.lock()?;
        if !self.take_over()? {
            return Ok(false);
        }
        self.write(windows, now)?;
        Ok(true)
    }

    fn write(&self, windows: Vec<SavedWindow>, now: OffsetDateTime) -> Result<()> {
        let file = RestoreFile {
            version: RESTORE_VERSION,
            pid: self.pid,
            saved_at: now
                .format(&Rfc3339)
                .map_err(|e| Error::Session(e.to_string()))?,
            windows,
        };
        let text = serde_json::to_vec(&file).map_err(|e| Error::Session(e.to_string()))?;
        write_atomic(&self.current, &text)
    }

    /// Makes `rest` the record on offer: what a restore could not bring back. Without a
    /// terminal in it the offer is dropped.
    pub fn keep(&self, rest: &RestoreFile) -> Result<()> {
        if rest.tabs().is_empty() {
            return self.dismiss();
        }
        let text = serde_json::to_vec(rest).map_err(|e| Error::Session(e.to_string()))?;
        write_atomic(&self.last, &text)
    }

    /// Drops the offer for good: it was used or closed.
    pub fn dismiss(&self) -> Result<()> {
        match fs::remove_file(&self.last) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(Error::io("remove", &self.last, e))
            }
            _ => Ok(()),
        }
    }
}

/// What a Session's event log says about its conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conversation {
    /// The last main-agent `session_id` (`/clear` changes it).
    pub id: Option<String>,
    pub transcript: Option<PathBuf>,
    /// The agent command line of `session_started`.
    pub agent: Option<String>,
    /// The folder the agent was started in.
    pub cwd: Option<PathBuf>,
    /// The time of the last main-agent hook event.
    pub last_event: Option<OffsetDateTime>,
}

/// Whether `id` may go onto a command line: ASCII letters, digits and `-`, not leading with
/// `-`.
pub fn is_conversation_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('-')
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The `transcript_path` any Session's log names for the conversation `id`, newest log first.
fn transcript_of(dirs: &Dirs, id: &str) -> Option<PathBuf> {
    let mut logs: Vec<PathBuf> = fs::read_dir(dirs.events_dir())
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    logs.sort_unstable_by(|a, b| b.cmp(a));
    logs.iter().find_map(|log| {
        let bytes = fs::read(log).ok()?;
        let text = String::from_utf8_lossy(&bytes);
        text.lines()
            .rev()
            .filter(|l| l.contains(id))
            .filter_map(|l| parse_line(l).ok())
            .find_map(|rec| match rec.entry {
                Entry::Hook(h)
                    if !h.subagent
                        && h.raw.get("session_id").and_then(Value::as_str) == Some(id) =>
                {
                    let path = h.raw.get("transcript_path")?.as_str()?;
                    (!path.is_empty()).then(|| path.into())
                }
                _ => None,
            })
    })
}

/// Reads the conversation of the Kiln Session `session` from its log. Empty without a log. A
/// resumed Session without a hook event yet has the conversation it resumed.
pub fn conversation(dirs: &Dirs, session: &str) -> Conversation {
    let mut out = Conversation::default();
    if !is_conversation_id(session) {
        return out;
    }
    let Ok(bytes) = fs::read(dirs.events_dir().join(format!("{session}.jsonl"))) else {
        return out;
    };
    for rec in String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|l| parse_line(l).ok())
    {
        match rec.entry {
            Entry::Kiln(KilnEvent::SessionStarted {
                agent,
                cwd,
                resumed_from,
                ..
            }) => {
                out.id = resumed_from.filter(|id| is_conversation_id(id));
                out.agent = Some(agent);
                out.cwd = Some(cwd.into());
            }
            Entry::Hook(h) if !h.subagent => {
                out.last_event = Some(rec.ts);
                let text = |k: &str| h.raw.get(k).and_then(Value::as_str);
                let Some(id) = text("session_id").filter(|id| is_conversation_id(id)) else {
                    continue;
                };
                if out.id.as_deref() != Some(id) {
                    out.id = Some(id.to_owned());
                    out.transcript = None;
                }
                if let Some(path) = text("transcript_path").filter(|p| !p.is_empty()) {
                    out.transcript = Some(path.into());
                }
            }
            _ => {}
        }
    }
    if out.transcript.is_none()
        && let Some(id) = &out.id
    {
        out.transcript = transcript_of(dirs, id);
    }
    out
}

/// Whether the conversation's prompt cache is still there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheState {
    Warm { minutes: u32 },
    Expired,
    Unknown,
}

/// Why an item cannot come back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    FolderGone,
    TranscriptGone,
    AlreadyOpen,
    NotClaude,
}

/// One terminal of the offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: TabKind,
    /// The folder it comes back in.
    pub cwd: PathBuf,
    pub binding: Option<Binding>,
    /// To pass as [`crate::session::StartOptions::resume`].
    pub conversation: Option<String>,
    pub age: Option<Duration>,
    /// What the next message re-reads, about.
    pub tokens: Option<u64>,
    /// Claude items only.
    pub cache: Option<CacheState>,
    pub blocked: Option<Blocked>,
    /// The number it had ([`SavedTab::number`]).
    pub number: Option<u32>,
}

/// The record of a previous run, looked at now.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub file: RestoreFile,
    /// In the order of [`RestoreFile::tabs`].
    pub items: Vec<Item>,
}

impl Offer {
    /// `open` holds the conversations that are open now (see [`conversation`]).
    pub fn build(
        dirs: &Dirs,
        file: RestoreFile,
        open: &HashSet<String>,
        now: OffsetDateTime,
    ) -> Self {
        let saved = OffsetDateTime::parse(&file.saved_at, &Rfc3339).ok();
        let mut taken = open.clone();
        let items = file
            .tabs()
            .into_iter()
            .map(|tab| match tab.kind {
                TabKind::Shell => Item {
                    kind: tab.kind,
                    cwd: tab.cwd.clone(),
                    binding: tab.binding.clone(),
                    conversation: None,
                    age: saved.map(|t| now - t),
                    tokens: None,
                    cache: None,
                    blocked: (!tab.cwd.is_dir()).then_some(Blocked::FolderGone),
                    number: tab.number,
                },
                TabKind::Claude => claude_item(dirs, tab, &mut taken, now),
            })
            .collect();
        Self { file, items }
    }

    /// The offer of the `keep` items alone, in the trees they were saved in.
    pub fn only(&self, keep: &BTreeSet<usize>) -> Self {
        fn prune(node: &Node, next: &mut usize, keep: &BTreeSet<usize>) -> Option<Node> {
            match node {
                Node::Split {
                    axis,
                    ratio,
                    first,
                    second,
                } => match (prune(first, next, keep), prune(second, next, keep)) {
                    (Some(a), Some(b)) => Some(Node::Split {
                        axis: *axis,
                        ratio: *ratio,
                        first: Box::new(a),
                        second: Box::new(b),
                    }),
                    (a, b) => a.or(b),
                },
                Node::Pane { tabs, active } => {
                    let (mut kept, mut shown) = (Vec::new(), 0);
                    for (i, tab) in tabs.iter().enumerate() {
                        if keep.contains(next) {
                            if i <= *active {
                                shown = kept.len();
                            }
                            kept.push(tab.clone());
                        }
                        *next += 1;
                    }
                    (!kept.is_empty()).then_some(Node::Pane {
                        tabs: kept,
                        active: shown,
                    })
                }
            }
        }
        let mut next = 0;
        let windows = self.file.windows.iter().filter_map(|w| {
            let tree = prune(&w.tree, &mut next, keep)?;
            Some(SavedWindow { kind: w.kind, tree })
        });
        let windows = windows.collect();
        Self {
            file: RestoreFile {
                windows,
                ..self.file.clone()
            },
            items: keep
                .iter()
                .filter_map(|i| self.items.get(*i).cloned())
                .collect(),
        }
    }
}

fn claude_item(
    dirs: &Dirs,
    tab: &SavedTab,
    taken: &mut HashSet<String>,
    now: OffsetDateTime,
) -> Item {
    let session = tab.session.as_deref().unwrap_or_default();
    let found = conversation(dirs, session);
    let cwd = found.cwd.unwrap_or_else(|| tab.cwd.clone());
    let not_claude = found.agent.as_deref().is_some_and(|line| {
        !split_command(line)
            .first()
            .is_some_and(|program| is_claude(program))
    });
    let transcript = found.transcript.filter(|p| p.is_file());
    let blocked = if not_claude {
        Some(Blocked::NotClaude)
    } else if !cwd.is_dir() {
        Some(Blocked::FolderGone)
    } else if found.id.is_none() || transcript.is_none() {
        Some(Blocked::TranscriptGone)
    } else if found
        .id
        .as_ref()
        .is_some_and(|id| !taken.insert(id.clone()))
    {
        Some(Blocked::AlreadyOpen)
    } else {
        None
    };
    let age = found.last_event.map(|t| now - t);
    let snapshot = is_conversation_id(session)
        .then(|| dirs.statusline_dir().join(format!("{session}.json")))
        .and_then(|p| fs::read_to_string(p).ok());
    Item {
        kind: tab.kind,
        cwd,
        binding: tab.binding.clone(),
        conversation: found.id,
        age,
        tokens: transcript.as_deref().and_then(last_tokens),
        cache: Some(cache_state(snapshot.as_deref(), age, now)),
        blocked,
        number: tab.number,
    }
}

fn cache_state(snapshot: Option<&str>, age: Option<Duration>, now: OffsetDateTime) -> CacheState {
    let says = |s: &str| {
        serde_json::from_str::<Value>(s.trim())
            .ok()
            .is_some_and(|v| v["payload"]["prompt_cache"].is_object())
    };
    match snapshot.filter(|s| says(s)) {
        Some(s) => cache_minutes_left(s, now)
            .map_or(CacheState::Expired, |minutes| CacheState::Warm { minutes }),
        None if age.is_some_and(|a| a >= Duration::HOUR) => CacheState::Expired,
        None => CacheState::Unknown,
    }
}

/// Input and output of the transcript's last usage line. Reads from the end, a larger piece
/// each time none is found.
fn last_tokens(transcript: &Path) -> Option<u64> {
    let mut file = fs::File::open(transcript).ok()?;
    let len = file.metadata().ok()?.len();
    let mut size = TAIL_BYTES;
    loop {
        let start = len.saturating_sub(size);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).ok()?;
        let text = String::from_utf8_lossy(&bytes);
        let found = text
            .lines()
            .skip(usize::from(start > 0))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .filter_map(parse_transcript_line)
            .map(|l| l.tokens.input_all() + l.tokens.output)
            .find(|n| *n > 0);
        if found.is_some() || start == 0 {
            return found;
        }
        size = size.saturating_mul(8);
    }
}

/// Where a restored terminal goes. `item` names an item placed by an earlier step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// The first terminal of its window.
    First,
    /// A new pane split off the pane of `item`, first (left or above) when `before`. `ratio`
    /// is the share of the split's first side.
    SplitOf {
        item: usize,
        axis: Axis,
        ratio: f32,
        before: bool,
    },
    /// A tab after the others in the pane of `item`.
    TabOf { item: usize },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    /// Index into [`Offer::items`].
    pub item: usize,
    /// `0` is the main window, each further number a detached one.
    pub window: usize,
    pub place: Place,
    /// The tab its pane shows.
    pub active: bool,
}

/// The chosen items of a tree, with their indexes.
enum Kept {
    Split {
        axis: Axis,
        ratio: f32,
        first: Box<Kept>,
        second: Box<Kept>,
    },
    Pane {
        items: Vec<usize>,
        active: usize,
    },
}

impl Kept {
    fn of(node: &Node, next: &mut usize, keep: &dyn Fn(usize) -> bool) -> Option<Self> {
        match node {
            Node::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let first = Self::of(first, next, keep);
                let second = Self::of(second, next, keep);
                match (first, second) {
                    (Some(a), Some(b)) => Some(Self::Split {
                        axis: *axis,
                        ratio: *ratio,
                        first: Box::new(a),
                        second: Box::new(b),
                    }),
                    (a, b) => a.or(b),
                }
            }
            Node::Pane { tabs, active } => {
                let start = *next;
                *next += tabs.len();
                let items: Vec<usize> = (start..*next).filter(|i| keep(*i)).collect();
                let shown = items
                    .iter()
                    .copied()
                    .rfind(|i| *i <= start + active)
                    .or_else(|| items.first().copied())?;
                Some(Self::Pane {
                    items,
                    active: shown,
                })
            }
        }
    }

    fn head(&self) -> usize {
        match self {
            Self::Split { first, .. } => first.head(),
            Self::Pane { items, .. } => items[0],
        }
    }

    /// Steps for everything under this node, whose head is already placed.
    fn fill(&self, window: usize, out: &mut Vec<Step>) {
        match self {
            Self::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let item = second.head();
                out.push(Step {
                    item,
                    window,
                    place: Place::SplitOf {
                        item: first.head(),
                        axis: *axis,
                        ratio: *ratio,
                        before: false,
                    },
                    active: second.shows(item),
                });
                first.fill(window, out);
                second.fill(window, out);
            }
            Self::Pane { items, active } => {
                let head = items[0];
                out.extend(items[1..].iter().map(|&item| Step {
                    item,
                    window,
                    place: Place::TabOf { item: head },
                    active: item == *active,
                }));
            }
        }
    }

    fn shows(&self, item: usize) -> bool {
        match self {
            Self::Split { first, .. } => first.shows(item),
            Self::Pane { active, .. } => *active == item,
        }
    }
}

/// The steps that rebuild the saved windows from the `chosen` items, in order. Items that
/// cannot come back are left out; panes and windows with nothing chosen vanish.
pub fn plan(offer: &Offer, chosen: &BTreeSet<usize>) -> Vec<Step> {
    let keep = |i: usize| {
        chosen.contains(&i)
            && offer
                .items
                .get(i)
                .is_some_and(|item| item.blocked.is_none())
    };
    let mut next = 0;
    let mut steps = Vec::new();
    let trees = offer
        .file
        .windows
        .iter()
        .filter_map(|w| Kept::of(&w.tree, &mut next, &keep));
    for (window, tree) in trees.enumerate() {
        let item = tree.head();
        steps.push(Step {
            item,
            window,
            place: Place::First,
            active: tree.shows(item),
        });
        tree.fill(window, &mut steps);
    }
    steps
}

#[cfg(test)]
mod tests;
