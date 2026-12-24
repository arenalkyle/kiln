//! The facts of one Session, read from its transcripts and event log without a model.
//!
//! [`Reader`] takes the bytes as they come. Each transcript is judged on its own, so the order in
//! which the main one and the sub-agents' are fed does not change the result.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::normal::{self, Segment, normal_form};
use crate::events::{Entry, HookKind, Record};

/// Longest and shortest sequence of commands looked for.
const SEQUENCE: std::ops::RangeInclusive<usize> = 3..=6;
/// Most sequences kept.
const MAX_SEQUENCES: usize = 20;
/// How many commands later a repair of a failed one is still looked for.
const REPAIR_WITHIN: usize = 3;
const FIVE_MINUTES_MS: i64 = 5 * 60 * 1000;
const HOUR_MS: i64 = 60 * 60 * 1000;

/// The date of [`PRICES`].
pub const PRICES_DATE: &str = "2026-12-24";

/// List prices in billionths of a dollar per token (a thousandth of $/MTok): input, 5-minute
/// cache write, 1-hour cache write, cache read, output.
const PRICES: [(&str, [u64; 5]); 17] = [
    ("claude-fable-5-2", [8000, 10_000, 16_000, 200, 40_000]),
    ("claude-fable-5-1", [10_000, 12_500, 20_000, 250, 50_000]),
    ("claude-fable-5", [10_000, 12_500, 20_000, 1000, 50_000]),
    ("claude-opus-5-6", [4000, 5000, 8000, 200, 20_000]),
    ("claude-opus-5-5", [4000, 5000, 8000, 200, 20_000]),
    ("claude-opus-5", [5000, 6250, 10_000, 500, 25_000]),
    ("claude-opus-4-8", [5000, 6250, 10_000, 500, 25_000]),
    ("claude-opus-4-7", [5000, 6250, 10_000, 500, 25_000]),
    ("claude-opus-4-6", [5000, 6250, 10_000, 500, 25_000]),
    ("claude-opus-4-5", [5000, 6250, 10_000, 500, 25_000]),
    ("claude-sonnet-5-6", [2000, 2500, 4000, 100, 10_000]),
    ("claude-sonnet-5-5", [2000, 2500, 4000, 100, 10_000]),
    ("claude-sonnet-5", [2000, 2500, 4000, 200, 10_000]),
    ("claude-sonnet-4-6", [3000, 3750, 6000, 300, 15_000]),
    ("claude-sonnet-4-5", [3000, 3750, 6000, 300, 15_000]),
    ("claude-haiku-5-5", [100, 125, 200, 10, 500]),
    ("claude-haiku-4-5", [1000, 1250, 2000, 100, 5000]),
];
/// Haiku 5.5 costs five times as much for a prompt over this many tokens.
const HAIKU_LONG: u64 = 100_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenCounts {
    pub input: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub output: u64,
}

impl TokenCounts {
    fn input_all(&self) -> u64 {
        self.input
            .saturating_add(self.cache_write)
            .saturating_add(self.cache_read)
    }
}

/// Who spent the tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Main,
    Sub,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRow {
    pub model: String,
    pub agent: Role,
    /// The stage last named with `kiln stage`, if any.
    pub stage: Option<String>,
    pub tokens: TokenCounts,
    /// At list prices, in millionths of a dollar; `None` for a model without a price.
    pub cost_micros: Option<u64>,
}

/// About how the output tokens divide.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputSplit {
    pub thinking: u64,
    pub text: u64,
    pub tool_input: u64,
}

/// The main conversation's context, in tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    pub start: u64,
    pub highest: u64,
}

/// Caches stored again after they had expired.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expired {
    pub count: u64,
    pub tokens: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandFacts {
    /// The normal form.
    pub form: String,
    pub runs: u64,
    pub failed: u64,
    pub output_chars: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counted {
    pub form: String,
    pub count: u64,
}

/// A mistake and its repair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repair {
    pub failed: String,
    pub fixed: String,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileCount {
    /// Relative to the Session's folder, or `<outside>`.
    pub file: String,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rewrite {
    pub file: String,
    /// Written whole over what was there.
    pub whole: u64,
    /// Changed by a shell command.
    pub script: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sequence {
    pub commands: Vec<String>,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubAgent {
    /// The agent type, when the transcript names it.
    pub kind: Option<String>,
    pub model: Option<String>,
    pub start_context: u64,
    /// Characters of what it handed back.
    pub returned_chars: u64,
}

/// What a Session did. Holds counts and normal forms, never prompts or output.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Facts {
    /// Transcript lines that could not be read.
    pub skipped_lines: u64,
    pub usage: Vec<UsageRow>,
    pub output: OutputSplit,
    pub context: Context,
    pub expired_caches: Expired,
    /// The most output first.
    pub commands: Vec<CommandFacts>,
    /// The same command again with nothing changed in between.
    pub repeats: Vec<Counted>,
    pub repairs: Vec<Repair>,
    /// Files read more than once.
    pub reads: Vec<FileCount>,
    pub rewrites: Vec<Rewrite>,
    pub sequences: Vec<Sequence>,
    pub subagents: Vec<SubAgent>,
    /// Permission questions by tool.
    pub asked: BTreeMap<String, u64>,
    /// Refused calls by tool.
    pub refused: BTreeMap<String, u64>,
    /// Prompts right after an interrupt.
    pub corrections: u64,
}

/// Model, who, and stage.
type RowKey = (String, Role, Option<String>);
/// Tokens and billionths of a dollar.
type RowSum = (TokenCounts, Option<u64>);

#[derive(Debug, Clone, Default)]
struct Request {
    ts_ms: i64,
    model: Option<String>,
    tokens: TokenCounts,
    write_1h: u64,
    thinking_tokens: Option<u64>,
    has_thinking: bool,
    text_chars: u64,
    tool_chars: u64,
}

/// Billionths of a dollar at the base prices; `None` for a model without a price.
fn base_nanos(model: &str, t: &TokenCounts, write_1h: u64) -> Option<u64> {
    let [input, write, long_write, read, output] = PRICES.iter().find(|p| p.0 == model)?.1;
    let long = write_1h.min(t.cache_write);
    let nanos = [
        (t.input, input),
        (t.cache_write - long, write),
        (long, long_write),
        (t.cache_read, read),
        (t.output, output),
    ]
    .into_iter()
    .fold(0u64, |sum, (n, price)| {
        sum.saturating_add(n.saturating_mul(price))
    });
    Some(nanos)
}

/// Millionths of a dollar for tokens added up over many requests: cache writes at the 5-minute
/// price, and no prompt counted as long.
pub(crate) fn list_cost_micros(model: &str, tokens: &TokenCounts) -> Option<u64> {
    base_nanos(model, tokens, 0).map(|n| n.saturating_add(500) / 1000)
}

impl Request {
    fn cost_nanos(&self) -> Option<u64> {
        let model = self.model.as_deref()?;
        let t = &self.tokens;
        let nanos = base_nanos(model, t, self.write_1h)?;
        let times = if model == "claude-haiku-5-5" && t.input_all() > HAIKU_LONG {
            5
        } else {
            1
        };
        Some(nanos.saturating_mul(times))
    }

    /// Thinking, text and tool input. Without a count of thinking tokens it is what the visible
    /// characters (4 to a token) do not explain.
    fn split(&self) -> OutputSplit {
        let out = self.tokens.output;
        let chars = self.text_chars.saturating_add(self.tool_chars);
        let thinking = match self.thinking_tokens {
            Some(n) => n.min(out),
            None if self.has_thinking => out - (chars / 4).min(out),
            None => 0,
        };
        let rest = out - thinking;
        let text = rest
            .saturating_mul(self.text_chars)
            .checked_div(chars)
            .map_or(rest, |t| t.min(rest));
        OutputSplit {
            thinking,
            text,
            tool_input: rest - text,
        }
    }
}

#[derive(Debug, Clone)]
struct Cmd {
    text: String,
    form: String,
    /// The program and subcommand.
    head: String,
    /// Changes and prompts before it; equal for two runs with nothing changed in between.
    epoch: u64,
    ts_ms: i64,
    /// Prompts before it; a sequence does not cross one.
    turn: u64,
    failed: bool,
    refused: bool,
    chars: u64,
}

#[derive(Debug, Clone)]
enum Call {
    Command { index: usize, scripted: Vec<String> },
    Write { file: String, known: bool },
    Other,
}

#[derive(Debug, Clone, Default)]
struct Stream {
    /// An unfinished last line.
    pending: Vec<u8>,
    seen: HashSet<String>,
    requests: Vec<Request>,
    by_key: HashMap<String, usize>,
    calls: HashMap<String, (String, Call)>,
    commands: Vec<Cmd>,
    epoch: u64,
    /// When it edited or ran a writing command; other agents' repeats end there too.
    writes: Vec<i64>,
    turn: u64,
    interrupted: bool,
    /// Full paths.
    reads: BTreeMap<String, u64>,
    whole: BTreeMap<String, u64>,
    scripted: BTreeMap<String, u64>,
    touched: HashSet<String>,
    kind: Option<String>,
    last_text: u64,
    handback: Option<u64>,
}

impl Stream {
    fn changed(&mut self, ts_ms: i64) {
        self.epoch += 1;
        self.writes.push(ts_ms);
    }
}

/// Reads a Session piece by piece.
#[derive(Debug, Clone, Default)]
pub struct Reader {
    /// The main transcript under `""`, a sub-agent's under its name.
    streams: BTreeMap<String, Stream>,
    /// Where the Session works: the first `cwd` of the main transcript.
    root: Option<String>,
    /// Stages by the time they were named.
    stages: Vec<(i64, String)>,
    skipped: u64,
    asked: BTreeMap<String, u64>,
    refused: BTreeMap<String, u64>,
    corrections: u64,
}

fn str_at<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn chars(text: &str) -> u64 {
    text.chars().count() as u64
}

/// The text of a `content`: a string, or blocks with `text`.
fn content_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(|b| str_at(b, "text")).collect(),
        _ => String::new(),
    }
}

fn model_id(raw: &str) -> Option<String> {
    let id = raw.split('[').next()?.trim();
    let id = match id.rsplit_once('-') {
        Some((base, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => id,
    };
    (!id.is_empty() && id != "<synthetic>").then(|| id.to_owned())
}

fn absolute(root: Option<&str>, path: &str) -> String {
    let path = path.replace('\\', "/");
    let is_absolute = path.starts_with('/') || path.get(1..3) == Some(":/");
    match root {
        Some(root) if !is_absolute => {
            format!("{root}/{}", path.strip_prefix("./").unwrap_or(&path))
        }
        _ => path,
    }
}

/// The files a command changes in place or writes over. `known` are those read or written before.
fn scripted_files(steps: &[Segment], root: Option<&str>, known: &HashSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    for s in steps {
        let words: Vec<&str> = s.words.iter().map(|w| w.raw.as_str()).collect();
        let program = words.first().copied().unwrap_or("");
        let in_place = edits_in_place(program, &words[1..]);
        if in_place
            && let Some(file) = words.last().filter(|w| !w.starts_with('-'))
            && words.len() > 3
        {
            out.push(absolute(root, file));
        }
        if matches!(program, "Set-Content" | "Out-File") {
            let file = words[1..].iter().find(|w| !w.starts_with('-'));
            out.extend(file.map(|f| absolute(root, f)));
        }
        for (i, w) in words.iter().enumerate() {
            let target = match w.strip_prefix('>') {
                Some(rest) if rest.trim_start_matches('>').is_empty() => words.get(i + 1).copied(),
                Some(rest) => Some(rest.trim_start_matches('>')),
                None => (program == "tee" && i > 0 && !w.starts_with('-')).then_some(*w),
            };
            if let Some(file) = target.map(|t| absolute(root, t))
                && known.contains(&file)
            {
                out.push(file);
            }
        }
    }
    out
}

/// Whether `sed` or `perl` is told to edit its files, by a flag in any position.
fn edits_in_place(program: &str, args: &[&str]) -> bool {
    matches!(program, "sed" | "perl")
        && args.iter().any(|w| {
            w.starts_with("--in-place")
                || w.strip_prefix('-').is_some_and(|f| {
                    f.trim_start_matches(['E', 'r', 'n', 's', 'z', 'p'])
                        .starts_with('i')
                })
        })
}

/// Whether a command may change files or the repository.
fn changes(steps: &[Segment]) -> bool {
    const CMDLETS: [&str; 7] = [
        "Set-Content",
        "Add-Content",
        "Out-File",
        "Remove-Item",
        "Move-Item",
        "Copy-Item",
        "New-Item",
    ];
    steps.iter().any(|s| {
        let words: Vec<&str> = s.words.iter().map(|w| w.raw.as_str()).collect();
        let program = words.first().copied().unwrap_or("");
        let sub = normal::subcommand(&words).map_or("", |i| words[i]);
        let install = match program {
            "npm" | "pnpm" | "yarn" | "bun" => matches!(
                sub,
                "install" | "i" | "ci" | "add" | "remove" | "uninstall" | "update"
            ),
            "apt" | "apt-get" | "brew" | "winget" | "choco" | "scoop" | "dnf" | "pipx" => {
                matches!(sub, "install" | "uninstall" | "upgrade" | "remove")
            }
            _ => words
                .windows(2)
                .any(|w| matches!(w[0], "pip" | "pip3") && matches!(w[1], "install" | "uninstall")),
        };
        let redirect = s.words.iter().any(|w| {
            let w = w.shown.trim_start_matches(['1', '2']);
            w.starts_with('>') && !w.starts_with(">&") && !w.ends_with("null")
        });
        redirect
            || install
            || matches!(
                program,
                "mv" | "cp" | "rm" | "mkdir" | "touch" | "tee" | "patch"
            )
            || CMDLETS.iter().any(|c| c.eq_ignore_ascii_case(program))
            || edits_in_place(program, words.get(1..).unwrap_or_default())
            || (program == "git"
                && matches!(
                    sub,
                    "add"
                        | "commit"
                        | "push"
                        | "fetch"
                        | "mv"
                        | "rm"
                        | "clean"
                        | "worktree"
                        | "checkout"
                        | "switch"
                        | "pull"
                        | "merge"
                        | "rebase"
                        | "reset"
                        | "apply"
                        | "stash"
                        | "restore"
                        | "cherry-pick"
                        | "revert"
                ))
            || (program == "cargo"
                && matches!(
                    sub,
                    "fmt" | "add" | "update" | "clean" | "install" | "remove"
                ))
    })
}

/// The program and subcommand of the first command of a normal form.
fn head_of(form: &str) -> String {
    let mut words = Vec::new();
    for word in form.split(' ') {
        if matches!(word, "|" | "||" | "&" | "&&") {
            break;
        }
        words.push(word.trim_end_matches(';'));
        if word.ends_with(';') {
            break;
        }
    }
    let program = words.first().copied().unwrap_or("");
    match normal::subcommand(&words).map(|i| words[i]) {
        Some(sub) if !sub.starts_with(['-', '<']) => format!("{program} {sub}"),
        _ => program.to_owned(),
    }
}

fn stage_of(steps: &[Segment]) -> Option<String> {
    steps.iter().find_map(|s| match &s.words[..] {
        [kiln, stage, name, ..] if kiln.raw == "kiln" && stage.raw == "stage" => {
            let name = name.raw.to_ascii_lowercase();
            (name.len() <= 24 && name.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
                .then_some(name)
        }
        _ => None,
    })
}

impl Reader {
    /// Takes the next bytes of a transcript: `agent` is `None` for the main one, else the name of
    /// the sub-agent's. A line is read once its newline has arrived.
    pub fn transcript(&mut self, agent: Option<&str>, bytes: &[u8]) {
        let name = agent.unwrap_or("");
        let mut stream = self.streams.remove(name).unwrap_or_default();
        let mut rest = bytes;
        while let Some(end) = rest.iter().position(|b| *b == b'\n') {
            let (line, after) = rest.split_at(end);
            rest = &after[1..];
            if stream.pending.is_empty() {
                self.line(&mut stream, name.is_empty(), line);
            } else {
                let mut whole = std::mem::take(&mut stream.pending);
                whole.extend_from_slice(line);
                self.line(&mut stream, name.is_empty(), &whole);
            }
        }
        stream.pending.extend_from_slice(rest);
        self.streams.insert(name.to_owned(), stream);
    }

    /// Takes the next records of the Session's event log.
    pub fn events(&mut self, records: &[Record]) {
        for r in records {
            if let Entry::Hook(h) = &r.entry
                && let HookKind::PermissionAsk { tool, .. } = &h.kind
            {
                *self.asked.entry(tool.clone()).or_default() += 1;
            }
        }
    }

    fn line(&mut self, s: &mut Stream, main: bool, line: &[u8]) {
        if line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            self.skipped += 1;
            return;
        };
        let Some(message) = v.get("message") else {
            return;
        };
        let kind = str_at(&v, "type").unwrap_or("");
        if !matches!(kind, "user" | "assistant") {
            return;
        }
        if let Some(id) = str_at(&v, "uuid")
            && !s.seen.insert(id.to_owned())
        {
            return;
        }
        if main && self.root.is_none() {
            self.root =
                str_at(&v, "cwd").map(|c| c.replace('\\', "/").trim_end_matches('/').to_owned());
        }
        if s.kind.is_none() && !main {
            s.kind = str_at(&v, "attributionAgent").map(str::to_owned);
        }
        let ts_ms = str_at(&v, "timestamp")
            .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok())
            .map_or(0, |t| {
                i64::try_from(t.unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
            });
        if kind == "assistant" {
            self.assistant(s, main, &v, message, ts_ms);
        } else {
            self.user(s, main, &v, message);
        }
    }

    fn assistant(&mut self, s: &mut Stream, main: bool, v: &Value, message: &Value, ts_ms: i64) {
        let index = request(s, v, message, ts_ms);
        let blocks = message.get("content").and_then(Value::as_array);
        for block in blocks.into_iter().flatten() {
            match str_at(block, "type") {
                Some("thinking" | "redacted_thinking") => {
                    if let Some(i) = index {
                        s.requests[i].has_thinking = true;
                    }
                }
                Some("text") => {
                    let n = str_at(block, "text").map_or(0, chars);
                    s.last_text = n;
                    if let Some(i) = index {
                        s.requests[i].text_chars += n;
                    }
                }
                Some("tool_use") => {
                    let input = block.get("input").unwrap_or(&Value::Null);
                    if let Some(i) = index {
                        s.requests[i].tool_chars += chars(&input.to_string());
                    }
                    self.tool_use(s, main, block, input, ts_ms);
                }
                _ => {}
            }
        }
    }

    fn tool_use(&mut self, s: &mut Stream, main: bool, block: &Value, input: &Value, ts_ms: i64) {
        let (Some(id), Some(name)) = (str_at(block, "id"), str_at(block, "name")) else {
            return;
        };
        if s.calls.contains_key(id) {
            return;
        }
        let root = self.root.as_deref();
        let file = str_at(input, "file_path")
            .or_else(|| str_at(input, "notebook_path"))
            .map(|p| absolute(root, p));
        let call = match name {
            "Bash" | "PowerShell" => match str_at(input, "command") {
                Some(text) => {
                    let powershell = name == "PowerShell";
                    let steps = normal::steps(text, powershell);
                    if main && let Some(stage) = stage_of(&steps) {
                        self.stages.push((ts_ms, stage));
                    }
                    let form = normal_form(text, powershell);
                    let head = head_of(&form);
                    let index = s.commands.len();
                    s.commands.push(Cmd {
                        text: text.trim().to_owned(),
                        form,
                        head,
                        epoch: s.epoch,
                        ts_ms,
                        turn: s.turn,
                        failed: false,
                        refused: false,
                        chars: 0,
                    });
                    if changes(&steps) {
                        s.changed(ts_ms);
                    }
                    Call::Command {
                        index,
                        scripted: scripted_files(&steps, root, &s.touched),
                    }
                }
                None => Call::Other,
            },
            "Read" => {
                if let Some(f) = file {
                    *s.reads.entry(f.clone()).or_default() += 1;
                    s.touched.insert(f);
                }
                Call::Other
            }
            "Edit" | "MultiEdit" | "NotebookEdit" => {
                s.changed(ts_ms);
                s.touched.extend(file);
                Call::Other
            }
            "Write" => {
                s.changed(ts_ms);
                match file {
                    Some(f) => Call::Write {
                        known: !s.touched.insert(f.clone()),
                        file: f,
                    },
                    None => Call::Other,
                }
            }
            "SubagentHandback" => {
                s.handback = str_at(input, "message").map(chars);
                Call::Other
            }
            _ => Call::Other,
        };
        s.calls.insert(id.to_owned(), (name.to_owned(), call));
    }

    fn user(&mut self, s: &mut Stream, main: bool, v: &Value, message: &Value) {
        let content = message.get("content").unwrap_or(&Value::Null);
        let blocks = content.as_array().map_or(&[][..], Vec::as_slice);
        let mut results = false;
        for block in blocks {
            if str_at(block, "type") == Some("tool_result") {
                results = true;
                self.tool_result(s, v, block);
            }
        }
        if results {
            return;
        }
        let text = content_text(content);
        if text.starts_with("[Request interrupted by user") {
            s.interrupted = true;
            return;
        }
        let flag = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
        let origin = v.get("origin").and_then(|o| str_at(o, "kind"));
        if flag("isMeta") || flag("isCompactSummary") || origin.is_some_and(|o| o != "human") {
            return;
        }
        if main && s.interrupted {
            self.corrections += 1;
        }
        s.interrupted = false;
        s.epoch += 1;
        s.turn += 1;
    }

    fn tool_result(&mut self, s: &mut Stream, v: &Value, block: &Value) {
        let Some((name, call)) = str_at(block, "tool_use_id").and_then(|id| s.calls.get_mut(id))
        else {
            return;
        };
        let name = name.clone();
        let call = std::mem::replace(call, Call::Other);
        let text = content_text(block.get("content").unwrap_or(&Value::Null));
        let failed = block.get("is_error").and_then(Value::as_bool) == Some(true);
        let denial = str_at(v, "toolDenialKind");
        let refused = failed
            && (denial.is_some_and(|d| d != "interrupted")
                || text.starts_with("The user doesn't want to"));
        if refused {
            *self.refused.entry(name).or_default() += 1;
        }
        match call {
            Call::Command { index, scripted } => {
                let cmd = &mut s.commands[index];
                cmd.refused = refused;
                cmd.failed = failed && !refused;
                cmd.chars = chars(&text);
                if !failed {
                    for file in scripted {
                        *s.scripted.entry(file).or_default() += 1;
                    }
                }
            }
            Call::Write { file, known } => {
                let result = v.get("toolUseResult").and_then(|r| str_at(r, "type"));
                if !failed && result.map_or(known, |t| t == "update") {
                    *s.whole.entry(file).or_default() += 1;
                }
            }
            Call::Other => {}
        }
    }

    /// The facts of what has been read so far.
    pub fn facts(&self) -> Facts {
        let mut out = Facts {
            // A last line without its newline has not been read.
            skipped_lines: self.skipped
                + self
                    .streams
                    .values()
                    .filter(|s| !s.pending.iter().all(u8::is_ascii_whitespace))
                    .count() as u64,
            asked: self.asked.clone(),
            refused: self.refused.clone(),
            corrections: self.corrections,
            ..Facts::default()
        };
        self.spending(&mut out);
        self.command_facts(&mut out);
        self.files(&mut out);
        out.sequences = sequences(self.streams.values());
        out
    }

    fn spending(&self, out: &mut Facts) {
        let mut stages = self.stages.clone();
        stages.sort_by_key(|s| s.0);
        let mut rows: BTreeMap<RowKey, RowSum> = BTreeMap::new();
        for (name, s) in &self.streams {
            let role = if name.is_empty() {
                Role::Main
            } else {
                Role::Sub
            };
            let mut before: Option<&Request> = None;
            let mut ttl = FIVE_MINUTES_MS;
            for r in &s.requests {
                if let Some(b) = before
                    && r.ts_ms - b.ts_ms > ttl
                    && r.tokens.cache_write > 0
                {
                    out.expired_caches.count += 1;
                    out.expired_caches.tokens = out
                        .expired_caches
                        .tokens
                        .saturating_add(r.tokens.cache_write.min(b.tokens.input_all()));
                }
                if r.write_1h > 0 {
                    ttl = HOUR_MS;
                }
                before = Some(r);
                let split = r.split();
                let sum = &mut out.output;
                sum.thinking = sum.thinking.saturating_add(split.thinking);
                sum.text = sum.text.saturating_add(split.text);
                sum.tool_input = sum.tool_input.saturating_add(split.tool_input);
                let stage = stages
                    .iter()
                    .take_while(|(at, _)| *at <= r.ts_ms)
                    .last()
                    .map(|(_, name)| name.clone());
                let model = r.model.clone().unwrap_or_else(|| "unknown".into());
                let row = rows
                    .entry((model, role, stage))
                    .or_insert((TokenCounts::default(), Some(0)));
                let (sum, t) = (&mut row.0, &r.tokens);
                sum.input = sum.input.saturating_add(t.input);
                sum.cache_write = sum.cache_write.saturating_add(t.cache_write);
                sum.cache_read = sum.cache_read.saturating_add(t.cache_read);
                sum.output = sum.output.saturating_add(t.output);
                row.1 = row.1.zip(r.cost_nanos()).map(|(a, b)| a.saturating_add(b));
            }
            let start = s.requests.first().map_or(0, |r| r.tokens.input_all());
            if role == Role::Main {
                out.context.start = start;
                out.context.highest = s
                    .requests
                    .iter()
                    .map(|r| r.tokens.input_all())
                    .max()
                    .unwrap_or(0);
            } else {
                out.subagents.push(SubAgent {
                    kind: s.kind.clone(),
                    model: s.requests.iter().find_map(|r| r.model.clone()),
                    start_context: start,
                    returned_chars: s.handback.unwrap_or(s.last_text),
                });
            }
        }
        out.usage = rows
            .into_iter()
            .map(|((model, agent, stage), (tokens, nanos))| UsageRow {
                model,
                agent,
                stage,
                tokens,
                cost_micros: nanos.map(|n| n.saturating_add(500) / 1000),
            })
            .collect();
    }

    fn command_facts(&self, out: &mut Facts) {
        let mut commands: BTreeMap<&str, CommandFacts> = BTreeMap::new();
        let mut repeats: BTreeMap<&str, u64> = BTreeMap::new();
        let mut repairs: BTreeMap<(&str, &str), u64> = BTreeMap::new();
        let mut writes: Vec<i64> = self
            .streams
            .values()
            .flat_map(|s| s.writes.iter().copied())
            .collect();
        writes.sort_unstable();
        // Whether any agent wrote after `from` and before `to`.
        let written = |from: i64, to: i64| {
            writes
                .get(writes.partition_point(|w| *w <= from))
                .is_some_and(|w| *w < to)
        };
        for s in self.streams.values() {
            let run: Vec<&Cmd> = s.commands.iter().filter(|c| !c.refused).collect();
            let mut seen = HashMap::new();
            for (i, c) in run.iter().enumerate() {
                let entry = commands.entry(&c.form).or_default();
                entry.runs += 1;
                entry.failed += u64::from(c.failed);
                entry.output_chars = entry.output_chars.saturating_add(c.chars);
                if let Some(before) = seen.insert((c.epoch, &c.text), c.ts_ms)
                    && !written(before, c.ts_ms)
                {
                    *repeats.entry(&c.form).or_default() += 1;
                }
                if !c.failed {
                    continue;
                }
                let next = run[i + 1..]
                    .iter()
                    .take(REPAIR_WITHIN)
                    .find(|n| n.head == c.head && !n.failed);
                if let Some(n) = next.filter(|n| n.text != c.text) {
                    *repairs.entry((&c.form, &n.form)).or_default() += 1;
                }
            }
        }
        out.commands = commands
            .into_iter()
            .map(|(form, c)| CommandFacts {
                form: form.to_owned(),
                ..c
            })
            .collect();
        out.commands
            .sort_by_key(|c| std::cmp::Reverse((c.output_chars, c.runs)));
        out.repeats = repeats
            .into_iter()
            .map(|(form, count)| Counted {
                form: form.to_owned(),
                count,
            })
            .collect();
        out.repeats.sort_by_key(|r| std::cmp::Reverse(r.count));
        out.repairs = repairs
            .into_iter()
            .map(|((failed, fixed), count)| Repair {
                failed: failed.to_owned(),
                fixed: fixed.to_owned(),
                count,
            })
            .collect();
        out.repairs.sort_by_key(|r| std::cmp::Reverse(r.count));
    }

    /// The name a file goes by in the facts.
    fn file_name(&self, full: &str) -> String {
        let inside = self
            .root
            .as_deref()
            .and_then(|r| {
                let head = full.get(..r.len())?;
                // Windows paths do not tell cases apart.
                let same = if r.get(1..2) == Some(":") {
                    head.eq_ignore_ascii_case(r)
                } else {
                    head == r
                };
                same.then(|| &full[r.len()..])
            })
            .and_then(|rest| rest.strip_prefix('/'))
            .filter(|rest| !rest.split('/').any(|part| part == ".."));
        match inside {
            Some(name) if normal::is_secret_value(name) => "<secret>".into(),
            Some(name) => name.to_owned(),
            None => "<outside>".into(),
        }
    }

    fn files(&self, out: &mut Facts) {
        let mut reads: BTreeMap<&str, u64> = BTreeMap::new();
        let mut rewrites: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        for s in self.streams.values() {
            for (f, n) in &s.reads {
                *reads.entry(f).or_default() += n;
            }
            for (f, n) in &s.whole {
                rewrites.entry(self.file_name(f)).or_default().0 += n;
            }
            for (f, n) in &s.scripted {
                rewrites.entry(self.file_name(f)).or_default().1 += n;
            }
        }
        // Several paths go by one name, such as `<outside>`.
        let mut named: BTreeMap<String, u64> = BTreeMap::new();
        for (f, n) in reads.into_iter().filter(|(_, n)| *n > 1) {
            let sum = named.entry(self.file_name(f)).or_default();
            *sum = sum.saturating_add(n);
        }
        out.reads = named
            .into_iter()
            .map(|(file, count)| FileCount { file, count })
            .collect();
        out.reads
            .sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.file.cmp(&b.file)));
        out.rewrites = rewrites
            .into_iter()
            .map(|(file, (whole, script))| Rewrite {
                file,
                whole,
                script,
            })
            .collect();
    }
}

/// Runs of 3 to 6 commands that come back without overlapping themselves. A run that is part of a
/// longer one and comes back no more often is left out.
fn sequences<'a>(streams: impl Iterator<Item = &'a Stream>) -> Vec<Sequence> {
    let turns: Vec<Vec<&str>> = streams
        .flat_map(|s| {
            s.commands.chunk_by(|a, b| a.turn == b.turn).map(|turn| {
                turn.iter()
                    .filter(|c| !c.refused)
                    .map(|c| c.form.as_str())
                    .collect()
            })
        })
        .collect();
    let mut found: Vec<(Vec<&str>, u64)> = Vec::new();
    for len in SEQUENCE.rev() {
        // Per run: how often, and where it last ended.
        let mut counts: BTreeMap<&[&str], (u64, usize, usize)> = BTreeMap::new();
        for (t, turn) in turns.iter().enumerate() {
            for (i, w) in turn.windows(len).enumerate() {
                if w.iter().all(|c| *c == w[0]) {
                    continue;
                }
                let c = counts.entry(w).or_insert((0, usize::MAX, 0));
                if c.1 != t || i >= c.2 {
                    *c = (c.0 + 1, t, i + len);
                }
            }
        }
        let longer = found.len();
        for (w, (n, ..)) in counts {
            let covered = found[..longer]
                .iter()
                .any(|(l, m)| *m >= n && l.windows(len).any(|x| x == w));
            if n > 1 && !covered {
                found.push((w.to_vec(), n));
            }
        }
    }
    found.sort_by_key(|(w, n)| std::cmp::Reverse((*n, w.len())));
    found.truncate(MAX_SEQUENCES);
    found
        .into_iter()
        .map(|(commands, count)| Sequence {
            commands: commands.into_iter().map(str::to_owned).collect(),
            count,
        })
        .collect()
}

/// The request an assistant line belongs to, with its `usage` folded in. One message is written as
/// several lines, whose counts only grow.
fn request(s: &mut Stream, v: &Value, message: &Value, ts_ms: i64) -> Option<usize> {
    let usage = message.get("usage")?;
    let model = str_at(message, "model").and_then(model_id);
    if str_at(message, "model") == Some("<synthetic>") {
        return None;
    }
    let count = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
    let tokens = TokenCounts {
        input: count("input_tokens"),
        cache_write: count("cache_creation_input_tokens"),
        cache_read: count("cache_read_input_tokens"),
        output: count("output_tokens"),
    };
    let write_1h = usage
        .get("cache_creation")
        .and_then(|c| c.get("ephemeral_1h_input_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let thinking = usage
        .get("output_tokens_details")
        .and_then(|d| d.get("thinking_tokens"))
        .and_then(Value::as_u64);
    let key = match (str_at(message, "id"), str_at(v, "requestId")) {
        (None, None) => None,
        (a, b) => Some(format!("{}|{}", a.unwrap_or(""), b.unwrap_or(""))),
    };
    let index = match key.as_ref().and_then(|k| s.by_key.get(k)) {
        Some(i) => *i,
        None => {
            if let Some(k) = key {
                s.by_key.insert(k, s.requests.len());
            }
            s.requests.push(Request {
                ts_ms,
                model: model.clone(),
                ..Request::default()
            });
            s.requests.len() - 1
        }
    };
    let r = &mut s.requests[index];
    r.tokens.input = r.tokens.input.max(tokens.input);
    r.tokens.cache_write = r.tokens.cache_write.max(tokens.cache_write);
    r.tokens.cache_read = r.tokens.cache_read.max(tokens.cache_read);
    r.tokens.output = r.tokens.output.max(tokens.output);
    r.write_1h = r.write_1h.max(write_1h);
    r.thinking_tokens = r.thinking_tokens.max(thinking);
    Some(index)
}
