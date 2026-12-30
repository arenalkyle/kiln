//! `settings.toml`: user Settings stored in the OS-standard config dir.
//! Unknown keys survive a load/save round trip.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::patterns::HiddenWarnings;

/// Suggested ID prefix for new Workspaces (matches the `kiln-12` example in the glossary).
pub const DEFAULT_ID_PREFIX: &str = "kiln";

/// Default for Settings `review_timeout_secs`.
pub const DEFAULT_REVIEW_TIMEOUT_SECS: u64 = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewerCli {
    Codex,
    Copilot,
    #[default]
    None,
}

impl ReviewerCli {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Copilot => "copilot",
            Self::None => "none",
        }
    }
}

/// Default for Settings `idle_alert_minutes`.
pub const DEFAULT_IDLE_ALERT_MINUTES: u32 = 50;

/// Default for Settings `terminal_font_size`, in points.
pub const DEFAULT_TERMINAL_FONT_SIZE: u32 = 14;
/// The allowed range of Settings `terminal_font_size`, both ends included.
pub const TERMINAL_FONT_SIZE_MIN: u32 = 9;
pub const TERMINAL_FONT_SIZE_MAX: u32 = 28;
pub const TERMINAL_FONT_SIZE_RANGE: std::ops::RangeInclusive<u32> =
    TERMINAL_FONT_SIZE_MIN..=TERMINAL_FONT_SIZE_MAX;

/// A hand-edited size never stops the settings from loading: numbers are rounded and clamped,
/// anything else gives the default.
fn font_size_in_range<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<u32, D::Error> {
    let size = match toml::Value::deserialize(d)? {
        toml::Value::Integer(n) => n,
        toml::Value::Float(f) if f.is_finite() => f.round() as i64,
        _ => return Ok(DEFAULT_TERMINAL_FONT_SIZE),
    };
    let (min, max) = (TERMINAL_FONT_SIZE_MIN, TERMINAL_FONT_SIZE_MAX);
    Ok(size.clamp(min.into(), max.into()) as u32)
}

/// Default for Settings `trim_output_chars`, and what it may be.
pub const DEFAULT_TRIM_OUTPUT_CHARS: u32 = 8000;
pub const DEFAULT_STATUS_BAR_TEXT: u32 = 12;
pub const STATUS_BAR_TEXT_MIN: u32 = 11;
pub const STATUS_BAR_TEXT_MAX: u32 = 18;

fn status_text_in_range<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<u32, D::Error> {
    let size = match toml::Value::deserialize(d)? {
        toml::Value::Integer(n) => n,
        _ => return Ok(DEFAULT_STATUS_BAR_TEXT),
    };
    Ok(size.clamp(STATUS_BAR_TEXT_MIN.into(), STATUS_BAR_TEXT_MAX.into()) as u32)
}

pub const TRIM_OUTPUT_CHARS_RANGE: RangeInclusive<u32> = 1000..=1_000_000;
/// Default for Settings `fresh_suggest_tokens`; the range also holds for each model's value.
pub const DEFAULT_FRESH_SUGGEST_TOKENS: u64 = 200_000;
pub const FRESH_SUGGEST_TOKENS_RANGE: RangeInclusive<u64> = 10_000..=10_000_000;
/// What `[ghosts] max_running` may be.
pub const GHOSTS_MAX_RUNNING_RANGE: RangeInclusive<u32> = 1..=8;
/// What `[ghosts] stop_at_percent` may be.
pub const GHOSTS_STOP_AT_PERCENT_RANGE: RangeInclusive<u32> = 1..=100;
/// What `[retro] times` and `sessions` may be.
pub const RETRO_COUNT_RANGE: RangeInclusive<u32> = 1..=1000;
/// What `[retro] days` may be.
pub const RETRO_DAYS_RANGE: RangeInclusive<u32> = 1..=3650;

/// Settings `theme`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

/// The side of the window a panel is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
}

/// `[panel_sides]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelSides {
    pub sessions: Side,
    pub tickets: Side,
    pub diff: Side,
    pub todo: Side,
    pub ghosts: Side,
    pub plan: Side,
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for PanelSides {
    fn default() -> Self {
        Self {
            sessions: Side::Left,
            tickets: Side::Left,
            diff: Side::Right,
            todo: Side::Right,
            ghosts: Side::Right,
            plan: Side::Right,
            extra: toml::Table::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TopBar {
    pub order: Vec<String>,
    pub hidden: Vec<String>,
    #[serde(flatten)]
    pub extra: toml::Table,
}

/// One of `[[accounts]]`: a further Claude account (ADR-0019).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub colour: String,
    /// Its config folder; absent means Kiln's own place for this `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<PathBuf>,
    #[serde(flatten)]
    pub extra: toml::Table,
}

/// What Kiln does with a Ghost's pull request. Anything but `WhenGreen` means `Stop`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeRule {
    #[default]
    Stop,
    WhenGreen,
    /// Written by someone else; kept, and read as `Stop`.
    #[serde(untagged)]
    Other(toml::Value),
}

/// How Kiln merges. Anything but `Squash` means `Merge`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MergeMethod {
    #[default]
    Merge,
    Squash,
    /// Written by someone else; kept, and read as `Merge`.
    #[serde(untagged)]
    Other(toml::Value),
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// One of `[[repos]]`: a repository on this PC (ADR-0020, ADR-0021).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Repo {
    /// What a Ticket's `repo` calls it; blank means the folder's name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub path: PathBuf,
    #[serde(skip_serializing_if = "is_default")]
    pub merge: MergeRule,
    #[serde(skip_serializing_if = "is_default")]
    pub method: MergeMethod,
    /// All sub-Tickets of this repository go into one pull request.
    #[serde(skip_serializing_if = "is_default")]
    pub one_pr: bool,
    /// Commands a Ghost's work has to pass, run one after another in its worktree.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<String>,
    /// Names of the MCP servers a Ghost may use here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mcp_servers: Vec<String>,
    #[serde(flatten)]
    pub extra: toml::Table,
}

/// `[models]`: the Claude model for each job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Models {
    pub search: String,
    pub run: String,
    pub build: String,
    pub review: String,
    pub hard: String,
    pub retro: String,
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for Models {
    fn default() -> Self {
        Self {
            search: "haiku".into(),
            run: "haiku".into(),
            build: "sonnet".into(),
            review: "haiku".into(),
            hard: "opus".into(),
            retro: "haiku".into(),
            extra: toml::Table::new(),
        }
    }
}

/// `[ghosts]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ghosts {
    pub on: bool,
    pub max_running: u32,
    /// No new step starts at or over this share of the account's 5-hour limit.
    pub stop_at_percent: u32,
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for Ghosts {
    fn default() -> Self {
        Self {
            on: false,
            max_running: 2,
            stop_at_percent: 80,
            extra: toml::Table::new(),
        }
    }
}

/// `[retro]` (ADR-0024).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Retro {
    pub on: bool,
    /// Also read Claude Sessions run outside Kiln.
    pub outside: bool,
    /// A pattern raises a card after this many sightings,
    pub times: u32,
    /// in at least this many Sessions,
    pub sessions: u32,
    /// within this many days.
    pub days: u32,
    /// Smaller Sessions are not read.
    pub min_tokens: u64,
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for Retro {
    fn default() -> Self {
        Self {
            on: false,
            outside: false,
            times: 3,
            sessions: 2,
            days: 30,
            min_tokens: 200_000,
            extra: toml::Table::new(),
        }
    }
}

/// `[phone]` (ADR-0023).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Phone {
    pub on: bool,
    /// The server's port; 0 until one is picked, and then kept.
    pub port: u16,
    /// Also keep the computer awake while something waits for an answer.
    pub keep_awake: bool,
    /// Kinds of notification switched off.
    pub notify_off: Vec<String>,
    /// An ntfy address for notifications; blank means none.
    pub ntfy: String,
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for Phone {
    fn default() -> Self {
        Self {
            on: false,
            port: 0,
            keep_awake: true,
            notify_off: Vec::new(),
            ntfy: String::new(),
            extra: toml::Table::new(),
        }
    }
}

/// A value in the file that this build cannot use. A setting's value reads as the default, and
/// saving writes it back while the setting stays at the default. An entry of a list is left out of
/// the list, and saving always writes it back.
#[derive(Debug, Clone, PartialEq)]
pub struct Rejected {
    /// The setting's name, as in `docs/FORMATS.md`.
    pub key: &'static str,
    path: Vec<String>,
    /// Its place in the file's list, for an entry of one.
    index: Option<usize>,
    value: toml::Value,
}

/// Every key added with Phase 44 and what it accepts; a table or list comes before what is in it,
/// `*` is each entry of a table and `[]` each entry of a list.
type Rule = (&'static str, fn(&toml::Value) -> bool);

fn is<T: DeserializeOwned>(v: &toml::Value) -> bool {
    T::deserialize(v.clone()).is_ok()
}

fn whole<T: TryFrom<i64> + PartialOrd>(v: &toml::Value, range: RangeInclusive<T>) -> bool {
    v.as_integer()
        .and_then(|n| T::try_from(n).ok())
        .is_some_and(|n| range.contains(&n))
}

fn name(v: &toml::Value) -> bool {
    v.as_str().is_some_and(|s| !s.trim().is_empty())
}

const RULES: &[Rule] = &[
    ("hidden_warnings", toml::Value::is_table),
    ("hidden_warnings.patterns", toml::Value::is_array),
    ("hidden_warnings.patterns.[]", is::<String>),
    ("hidden_warnings.same_file", is::<bool>),
    ("theme", is::<ThemeChoice>),
    ("shell", is::<String>),
    ("status_bar_hidden", toml::Value::is_array),
    ("status_bar_hidden.[]", is::<String>),
    ("shortcuts", toml::Value::is_table),
    ("shortcuts.*", is::<String>),
    ("panel_sides", toml::Value::is_table),
    ("panel_sides.sessions", is::<Side>),
    ("panel_sides.tickets", is::<Side>),
    ("panel_sides.diff", is::<Side>),
    ("panel_sides.todo", is::<Side>),
    ("panel_sides.ghosts", is::<Side>),
    ("panel_sides.plan", is::<Side>),
    ("top_bar", toml::Value::is_table),
    ("top_bar.order", toml::Value::is_array),
    ("top_bar.order.[]", is::<String>),
    ("top_bar.hidden", toml::Value::is_array),
    ("top_bar.hidden.[]", is::<String>),
    ("first_account_name", is::<String>),
    ("first_account_colour", is::<String>),
    ("first_account_removed", is::<bool>),
    ("status_bar_text", toml::Value::is_integer),
    ("result_cards", is::<bool>),
    ("tree_pages", is::<bool>),
    ("accounts", toml::Value::is_array),
    ("accounts.[]", is::<Account>),
    ("pinned_folders", toml::Value::is_array),
    ("pinned_folders.[]", is::<PathBuf>),
    ("folder_accounts", toml::Value::is_table),
    ("folder_accounts.*", is::<String>),
    ("trim_output", is::<bool>),
    ("trim_output_chars", |v| whole(v, TRIM_OUTPUT_CHARS_RANGE)),
    ("fresh_suggest_tokens", |v| {
        whole(v, FRESH_SUGGEST_TOKENS_RANGE)
    }),
    ("fresh_suggest_models", toml::Value::is_table),
    ("fresh_suggest_models.*", |v| {
        whole(v, FRESH_SUGGEST_TOKENS_RANGE)
    }),
    ("models", toml::Value::is_table),
    ("models.search", name),
    ("models.run", name),
    ("models.build", name),
    ("models.review", name),
    ("models.hard", name),
    ("models.retro", name),
    ("ghosts", toml::Value::is_table),
    ("ghosts.on", is::<bool>),
    ("ghosts.max_running", |v| whole(v, GHOSTS_MAX_RUNNING_RANGE)),
    ("ghosts.stop_at_percent", |v| {
        whole(v, GHOSTS_STOP_AT_PERCENT_RANGE)
    }),
    ("repos", toml::Value::is_array),
    ("repos.[]", is::<Repo>),
    ("retro", toml::Value::is_table),
    ("retro.on", is::<bool>),
    ("retro.outside", is::<bool>),
    ("retro.times", |v| whole(v, RETRO_COUNT_RANGE)),
    ("retro.sessions", |v| whole(v, RETRO_COUNT_RANGE)),
    ("retro.days", |v| whole(v, RETRO_DAYS_RANGE)),
    ("retro.min_tokens", is::<u64>),
    ("phone", toml::Value::is_table),
    ("phone.on", is::<bool>),
    ("phone.port", is::<u16>),
    ("phone.keep_awake", is::<bool>),
    ("phone.notify_off", toml::Value::is_array),
    ("phone.notify_off.[]", is::<String>),
    ("phone.ntfy", is::<String>),
];

/// The table at `path` below `table`, if every step is one.
fn table_at<'a>(table: &'a mut toml::Table, path: &[&str]) -> Option<&'a mut toml::Table> {
    path.iter()
        .try_fold(table, |t, key| t.get_mut(*key)?.as_table_mut())
}

/// Takes out of `table` what the rules refuse.
fn reject(table: &mut toml::Table) -> Vec<Rejected> {
    let mut out = Vec::new();
    for &(rule, accepts) in RULES {
        let mut parents: Vec<&str> = rule.split('.').collect();
        let Some(leaf) = parents.pop() else { continue };
        let owned = |p: &[&str]| p.iter().map(|k| (*k).to_owned()).collect::<Vec<_>>();
        if leaf == "[]" {
            let Some(list) = parents.pop() else { continue };
            let Some(entries) = table_at(table, &parents)
                .and_then(|t| t.get_mut(list))
                .and_then(toml::Value::as_array_mut)
            else {
                continue;
            };
            let mut index = 0;
            entries.retain(|value| {
                let ok = accepts(value);
                if !ok {
                    out.push(Rejected {
                        key: rule.trim_end_matches(".[]"),
                        path: owned(&parents).into_iter().chain([list.into()]).collect(),
                        index: Some(index),
                        value: value.clone(),
                    });
                }
                index += 1;
                ok
            });
            continue;
        }
        let Some(at) = table_at(table, &parents) else {
            continue;
        };
        let refused: Vec<String> = at
            .iter()
            .filter(|(k, v)| (leaf == "*" || *k == leaf) && !accepts(v))
            .map(|(k, _)| k.clone())
            .collect();
        for k in refused {
            let Some(value) = at.remove(&k) else { continue };
            out.push(Rejected {
                key: rule.trim_end_matches(".*"),
                path: owned(&parents).into_iter().chain([k]).collect(),
                index: None,
                value,
            });
        }
    }
    out
}

/// Puts a rejected value back: a setting where nothing else is, a list entry at its old place.
fn restore(table: &mut toml::Table, r: &Rejected) {
    let Some((last, parents)) = r.path.split_last() else {
        return;
    };
    let mut at = table;
    for key in parents {
        let next = at
            .entry(key.clone())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        let Some(next) = next.as_table_mut() else {
            return;
        };
        at = next;
    }
    let Some(index) = r.index else {
        at.entry(last.clone()).or_insert_with(|| r.value.clone());
        return;
    };
    let list = at
        .entry(last.clone())
        .or_insert_with(|| toml::Value::Array(Vec::new()));
    if let Some(list) = list.as_array_mut() {
        list.insert(index.min(list.len()), r.value.clone());
    }
}

/// Leaves out of `table` the added keys that are at their default, then puts the rejected values
/// back where nothing else is.
fn as_written(table: &mut toml::Table, defaults: &toml::Table, rejected: &[Rejected]) {
    for &(key, _) in RULES {
        match key.split_once('.') {
            None => {
                if table
                    .get(key)
                    .is_some_and(|v| defaults.get(key) == Some(v) && !v.is_table())
                {
                    table.remove(key);
                }
            }
            Some((parent, leaf)) => {
                let default = defaults.get(parent).and_then(|t| t.get(leaf));
                if let Some(t) = table.get_mut(parent).and_then(toml::Value::as_table_mut)
                    && t.get(leaf).is_some_and(|v| default == Some(v))
                {
                    t.remove(leaf);
                }
            }
        }
    }
    for &(key, _) in RULES {
        if table
            .get(key)
            .and_then(toml::Value::as_table)
            .is_some_and(toml::Table::is_empty)
        {
            table.remove(key);
        }
    }
    for r in rejected {
        restore(table, r);
    }
}

/// An External ticket prefix (e.g. `UX`) and the URL template for its tickets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalPrefix {
    pub prefix: String,
    /// URL with `{id}` replaced by the full ID.
    pub url_template: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<PathBuf>,
    /// Whether the Ticket UI (sidebar, chips, Ticket cards, Working Doc) is shown. Off by
    /// default; Ticket files, the CLI and the hook work either way.
    pub tickets_enabled: bool,
    pub id_prefix: String,
    pub agent_command: String,
    /// Command that starts the Playwright MCP server (e.g. `npx @playwright/mcp@latest`).
    /// When set, a Claude Session gets its own browser (ADR-0008); empty means off.
    pub playwright_mcp_command: String,
    pub reviewer_cli: ReviewerCli,
    /// Overrides the reviewer's built-in command template (placeholders `{prompt_file}`,
    /// `{schema_file}`, `{output_file}`, `{cwd}`, `{prompt_dir}`); blank means the default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewer_command: Option<String>,
    /// A review that runs longer than this is killed and recorded as failed.
    pub review_timeout_secs: u64,
    /// Command for "Open in external editor" (`{path}` is replaced, else the path is appended).
    /// Blank means the system's default application.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub editor_command: String,
    pub done_retention_days: u32,
    pub external_prefixes: Vec<ExternalPrefix>,
    /// Desktop notifications when a Claude Session needs the user (on by default).
    pub notifications: bool,
    /// Also when a Claude Session finishes its turn; only while `notifications` is on.
    pub notify_when_finished: bool,
    /// Ask Claude Code for its classic renderer in Kiln's terminals, so that the conversation is
    /// in Kiln's scrollback with a real scrollbar (on by default).
    pub claude_scrollback: bool,
    /// Sessions print in full and the view folds it (ADR-0034; off by default).
    pub claude_folding: bool,
    /// Alert when a Claude Session has had no message for this long; 0 turns it off.
    pub idle_alert_minutes: u32,
    /// Keep the computer awake while a Claude works.
    pub keep_awake: bool,
    /// Kiln's own sounds; the switches below only count while this is on.
    pub sounds: bool,
    /// When Claude needs permission or an answer.
    pub sound_permission: bool,
    /// With the idle alert.
    pub sound_idle: bool,
    /// When Claude finishes a turn (off by default).
    pub sound_finished: bool,
    /// No sound and no desktop notification, whatever the switches above say; the title bar's
    /// bell sets it.
    pub muted: bool,
    /// Main checkouts of repositories where Claude writes no code comments (see the Primer).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub no_comment_repos: Vec<PathBuf>,
    /// Text size of Kiln's terminals, in points; `TERMINAL_FONT_SIZE_MIN` to `_MAX`.
    /// A value outside the range in the file is brought into it on load.
    #[serde(deserialize_with = "font_size_in_range")]
    pub terminal_font_size: u32,
    /// The colours of the window.
    pub theme: ThemeChoice,
    /// Command of the shell in new terminals; blank means the system's.
    pub shell: String,
    /// Status bar items switched off.
    pub status_bar_hidden: Vec<String>,
    /// Keys the user changed, by action name.
    pub shortcuts: BTreeMap<String, String>,
    pub panel_sides: PanelSides,
    pub top_bar: TopBar,
    pub first_account_name: String,
    /// The colour name of your own login; blank means none.
    pub first_account_colour: String,
    /// Your own login is taken off Kiln's list (ADR-0031). Its folder stays.
    pub first_account_removed: bool,
    #[serde(deserialize_with = "status_text_in_range")]
    pub status_bar_text: u32,
    pub result_cards: bool,
    pub tree_pages: bool,
    /// Claude accounts besides the one of `~/.claude`.
    pub accounts: Vec<Account>,
    /// Folders kept at the top of the start box.
    pub pinned_folders: Vec<PathBuf>,
    /// The account id last used in a folder, by the folder's path.
    pub folder_accounts: BTreeMap<String, String>,
    /// Shorten long command output before Claude reads it.
    pub trim_output: bool,
    /// The length that output is shortened to.
    pub trim_output_chars: u32,
    /// A context over this many tokens makes Kiln suggest a fresh Session.
    pub fresh_suggest_tokens: u64,
    /// The same limit for single models, by model name.
    pub fresh_suggest_models: BTreeMap<String, u64>,
    pub models: Models,
    pub ghosts: Ghosts,
    pub repos: Vec<Repo>,
    pub retro: Retro,
    pub phone: Phone,
    /// The warnings not to be shown again.
    #[serde(skip_serializing_if = "HiddenWarnings::is_default")]
    pub hidden_warnings: HiddenWarnings,
    /// What the file held that this build cannot use.
    #[serde(skip)]
    pub rejected: Vec<Rejected>,
    /// Keys this build does not know; kept so saving never drops them.
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            workspace_path: None,
            tickets_enabled: false,
            id_prefix: DEFAULT_ID_PREFIX.into(),
            agent_command: "claude".into(),
            playwright_mcp_command: String::new(),
            reviewer_cli: ReviewerCli::None,
            reviewer_command: None,
            review_timeout_secs: DEFAULT_REVIEW_TIMEOUT_SECS,
            editor_command: String::new(),
            done_retention_days: 30,
            terminal_font_size: DEFAULT_TERMINAL_FONT_SIZE,
            external_prefixes: Vec::new(),
            notifications: true,
            notify_when_finished: true,
            claude_scrollback: true,
            claude_folding: false,
            idle_alert_minutes: DEFAULT_IDLE_ALERT_MINUTES,
            keep_awake: true,
            sounds: true,
            sound_permission: true,
            sound_idle: true,
            sound_finished: false,
            muted: false,
            no_comment_repos: Vec::new(),
            theme: ThemeChoice::System,
            shell: String::new(),
            status_bar_hidden: Vec::new(),
            shortcuts: BTreeMap::new(),
            panel_sides: PanelSides::default(),
            top_bar: TopBar::default(),
            first_account_name: String::new(),
            first_account_colour: String::new(),
            first_account_removed: false,
            status_bar_text: DEFAULT_STATUS_BAR_TEXT,
            result_cards: true,
            tree_pages: false,
            accounts: Vec::new(),
            pinned_folders: Vec::new(),
            folder_accounts: BTreeMap::new(),
            trim_output: true,
            trim_output_chars: DEFAULT_TRIM_OUTPUT_CHARS,
            fresh_suggest_tokens: DEFAULT_FRESH_SUGGEST_TOKENS,
            fresh_suggest_models: BTreeMap::new(),
            models: Models::default(),
            ghosts: Ghosts::default(),
            repos: Vec::new(),
            retro: Retro::default(),
            phone: Phone::default(),
            hidden_warnings: HiddenWarnings::default(),
            rejected: Vec::new(),
            extra: toml::Table::new(),
        }
    }
}

impl Settings {
    /// The names of the settings the file gave a value this build cannot use, each once.
    pub fn unusable_keys(&self) -> Vec<&'static str> {
        let merge = self
            .repos
            .iter()
            .any(|r| matches!(r.merge, MergeRule::Other(_)));
        let method = self
            .repos
            .iter()
            .any(|r| matches!(r.method, MergeMethod::Other(_)));
        let keys: BTreeSet<_> = self
            .rejected
            .iter()
            .map(|r| r.key)
            .chain(merge.then_some("repos.merge"))
            .chain(method.then_some("repos.method"))
            .collect();
        keys.into_iter().collect()
    }

    /// Goes through text both ways: a `toml::Value` would turn an unknown date into a string.
    fn parse(text: &str) -> std::result::Result<Self, toml::de::Error> {
        let mut table: toml::Table = toml::from_str(text)?;
        let rejected = reject(&mut table);
        if rejected.is_empty() {
            return toml::from_str(text);
        }
        let kept = toml::to_string(&table).map_err(serde::de::Error::custom)?;
        let mut settings: Self =
            toml::from_str(&kept).map_err(|e| serde::de::Error::custom(e.message()))?;
        settings.rejected = rejected;
        Ok(settings)
    }

    /// Age in days after which a Session's git snapshots are pruned: twice the Done retention,
    /// never under a week.
    pub fn snapshot_prune_days(&self) -> u32 {
        self.done_retention_days.saturating_mul(2).max(7)
    }

    /// Load from `path`; a missing file yields defaults.
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|e| Error::Parse {
                path: path.to_path_buf(),
                message: e.to_string(),
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(Error::io("read", path, e)),
        }
    }

    pub fn load_from(dirs: &Dirs) -> Result<Self> {
        Self::load(&dirs.settings_file())
    }

    /// Goes through text: `toml::Table::try_from` would turn an unknown date into a table.
    pub fn to_toml_string(&self) -> Result<String> {
        let failed = |e: toml::ser::Error| Error::Serialize {
            what: "settings",
            message: e.to_string(),
        };
        let table = |settings: &Self| -> Result<toml::Table> {
            let text = toml::to_string(settings).map_err(failed)?;
            toml::from_str(&text).map_err(|e| Error::Serialize {
                what: "settings",
                message: e.to_string(),
            })
        };
        let defaults = table(&Self::default())?;
        let mut table = table(self)?;
        as_written(&mut table, &defaults, &self.rejected);
        toml::to_string_pretty(&table).map_err(failed)
    }

    /// Atomic write: temp file in the same dir, then rename.
    pub fn save(&self, path: &Path) -> Result<()> {
        write_atomic(path, self.to_toml_string()?.as_bytes())
    }

    pub fn save_to(&self, dirs: &Dirs) -> Result<()> {
        self.save(&dirs.settings_file())
    }
}

/// The variable that makes Claude Code draw on the normal screen
/// (<https://code.claude.com/docs/en/env-vars>).
pub const ENV_CLASSIC_RENDERER: &str = "CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN";
/// The other variable the user can choose a renderer with.
const ENV_NO_FLICKER: &str = "CLAUDE_CODE_NO_FLICKER";

impl Settings {
    /// What a terminal Kiln opens gets added to its environment for
    /// [`Self::claude_scrollback`]: nothing when off, or when the user already chose a renderer
    /// with a variable (`set` tells whether one is in Kiln's environment).
    pub fn terminal_env(&self, set: impl Fn(&str) -> bool) -> Vec<(String, String)> {
        if !self.claude_scrollback || set(ENV_CLASSIC_RENDERER) || set(ENV_NO_FLICKER) {
            return Vec::new();
        }
        vec![(ENV_CLASSIC_RENDERER.to_owned(), "1".to_owned())]
    }

    /// Whether a Session started now prints in full: the switch is on and its Claude is asked
    /// for the normal mode, by Kiln or by a variable of the user's.
    pub fn full_output(&self, set: impl Fn(&str) -> bool) -> bool {
        self.claude_folding
            && !set(ENV_NO_FLICKER)
            && (self.claude_scrollback || set(ENV_CLASSIC_RENDERER))
    }
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs::create_dir_all(parent).map_err(|e| Error::io("create", parent, e))?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{name}.{}.{call}.tmp", std::process::id()));
    let write = || -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        Error::io("write", path, e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let s = Settings::load(&dir.path().join("settings.toml")).unwrap();
        assert_eq!(s, Settings::default());
        assert_eq!(s.agent_command, "claude");
        assert_eq!(s.done_retention_days, 30);
        assert_eq!(s.reviewer_cli, ReviewerCli::None);
        assert_eq!(s.workspace_path, None);
    }

    #[test]
    fn full_output_needs_the_switch_and_the_normal_mode() {
        let mut s = Settings::default();
        assert!(!s.full_output(|_| false), "off by default");
        s.claude_folding = true;
        assert!(s.full_output(|_| false));
        assert!(!s.full_output(|k| k == ENV_NO_FLICKER));
        s.claude_scrollback = false;
        assert!(!s.full_output(|_| false));
        assert!(s.full_output(|k| k == ENV_CLASSIC_RENDERER));
    }

    #[test]
    fn claude_gets_scrollback_unless_off_or_already_chosen() {
        let mut s = Settings::default();
        assert_eq!(
            s.terminal_env(|_| false),
            [(ENV_CLASSIC_RENDERER.to_owned(), "1".to_owned())]
        );
        for chosen in [ENV_CLASSIC_RENDERER, ENV_NO_FLICKER] {
            assert!(s.terminal_env(|k| k == chosen).is_empty());
        }
        s.claude_scrollback = false;
        assert!(s.terminal_env(|_| false).is_empty());
    }

    /// At `fs::write(&path, "id_prefix = …`: A file written before the key existed keeps working at
    /// the default size.
    #[test]
    fn terminal_font_size_round_trips_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        fs::write(&path, "id_prefix = \"TIX\"\n").unwrap();
        let mut s = Settings::load(&path).unwrap();
        assert_eq!(s.terminal_font_size, DEFAULT_TERMINAL_FONT_SIZE);
        s.terminal_font_size = 18;
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap().terminal_font_size, 18);
    }

    #[test]
    fn terminal_font_size_out_of_range_is_clamped_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        for (written, read) in [
            ("-3", 9),
            ("0", 9),
            ("400", 28),
            ("9999999999", 28),
            ("17.6", 18),
            ("\"big\"", DEFAULT_TERMINAL_FONT_SIZE),
        ] {
            fs::write(&path, format!("terminal_font_size = {written}\n")).unwrap();
            let s = Settings::load(&path).unwrap();
            assert_eq!(s.terminal_font_size, read, "{written}");
        }
    }

    /// At `fs::write(&path, "id_prefix = …`: A file written before the key existed, by a user who
    /// has Tickets.
    #[test]
    fn tickets_are_off_until_switched_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        fs::write(&path, "id_prefix = \"TIX\"\n").unwrap();
        let mut s = Settings::load(&path).unwrap();
        assert!(!s.tickets_enabled);
        s.tickets_enabled = true;
        s.save(&path).unwrap();
        assert!(Settings::load(&path).unwrap().tickets_enabled);
    }

    #[test]
    fn notifications_are_on_until_switched_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        fs::write(&path, "id_prefix = \"TIX\"\n").unwrap();
        let mut s = Settings::load(&path).unwrap();
        assert!(s.notifications && s.notify_when_finished);
        s.notifications = false;
        s.notify_when_finished = false;
        s.save(&path).unwrap();
        let again = Settings::load(&path).unwrap();
        assert!(!again.notifications && !again.notify_when_finished);
    }

    #[test]
    fn an_older_file_gets_the_alert_and_sound_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        fs::write(&path, "id_prefix = \"TIX\"\n").unwrap();
        let mut s = Settings::load(&path).unwrap();
        assert_eq!(s.idle_alert_minutes, 50);
        assert!(s.sounds && s.sound_permission && s.sound_idle && !s.sound_finished);
        s.idle_alert_minutes = 0;
        s.sounds = false;
        s.save(&path).unwrap();
        let again = Settings::load(&path).unwrap();
        assert!(again.idle_alert_minutes == 0 && !again.sounds);
    }

    #[test]
    fn keep_awake_is_on_until_turned_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        fs::write(&path, "id_prefix = \"TIX\"\n").unwrap();
        let mut s = Settings::load(&path).unwrap();
        assert!(s.keep_awake);
        s.keep_awake = false;
        s.save(&path).unwrap();
        assert!(!Settings::load(&path).unwrap().keep_awake);
    }

    #[test]
    fn muted_is_off_until_set_and_survives_a_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "id_prefix = \"TIX\"\n").unwrap();
        let mut s = Settings::load(&path).unwrap();
        assert!(!s.muted);
        s.muted = true;
        s.save(&path).unwrap();
        assert!(Settings::load(&path).unwrap().muted);
    }

    #[test]
    fn round_trip_preserves_unknown_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("settings.toml");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"
id_prefix = "TIX"
reviewer_cli = "codex"
future_flag = true

[future_table]
answer = 42

[[external_prefixes]]
prefix = "UX"
url_template = "https://example.test/{id}"
"#,
        )
        .unwrap();
        let mut s = Settings::load(&path).unwrap();
        assert_eq!(s.id_prefix, "TIX");
        assert_eq!(s.reviewer_cli, ReviewerCli::Codex);
        assert_eq!(s.external_prefixes.len(), 1);
        s.workspace_path = Some(PathBuf::from("ws"));
        s.save(&path).unwrap();

        let again = Settings::load(&path).unwrap();
        assert_eq!(again, s);
        assert_eq!(again.extra["future_flag"].as_bool(), Some(true));
        assert_eq!(again.extra["future_table"]["answer"].as_integer(), Some(42));
        let names: Vec<_> = fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(names.len(), 1);
    }

    const EVERY_KEY: &str = r##"
theme = "dark"
shell = "fish"
status_bar_hidden = ["spend", "lines"]
pinned_folders = ["a/b"]
trim_output = false
trim_output_chars = 9000
fresh_suggest_tokens = 150000
first_account_name = "Home"
first_account_colour = "teal"
first_account_removed = true
status_bar_text = 14
result_cards = false
tree_pages = true

[shortcuts]
new_shell = "ctrl-alt-t"

[panel_sides]
sessions = "right"
tickets = "right"
diff = "left"
todo = "left"
ghosts = "left"
plan = "left"

[hidden_warnings]
patterns = ["git checkout *"]
same_file = true

[[accounts]]
id = "work"
name = "Work"
colour = "teal"
dir = "accounts/work"

[folder_accounts]
"a/b.c" = "work"

[fresh_suggest_models]
"model-4.5" = 500000

[models]
search = "s"
run = "r"
build = "b"
review = "v"
hard = "h"
retro = "t"

[ghosts]
on = true
max_running = 4
stop_at_percent = 90

[[repos]]
name = "kiln"
path = "code/kiln"
merge = "when_green"
method = "squash"
one_pr = true
mcp_servers = ["docs"]

[retro]
on = true
outside = true
times = 4
sessions = 3
days = 14
min_tokens = 1000

[phone]
on = true
port = 4123
keep_awake = false
notify_off = ["question"]
ntfy = "https://example.test/topic"

[top_bar]
order = ["ghosts", "todo"]
hidden = ["todo"]
"##;

    fn load_text(text: &str) -> (tempfile::TempDir, PathBuf, Settings) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        fs::write(&path, text).unwrap();
        let s = Settings::load(&path).unwrap();
        (dir, path, s)
    }

    fn written(path: &Path) -> toml::Table {
        toml::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn an_older_file_loads_the_added_defaults_and_saves_without_them() {
        let (_dir, path, s) = load_text("id_prefix = \"TIX\"\n");
        assert_eq!(
            s,
            Settings {
                id_prefix: "TIX".into(),
                ..Settings::default()
            }
        );
        assert_eq!(s.panel_sides.diff, Side::Right);
        assert_eq!(s.panel_sides.tickets, Side::Left);
        assert_eq!((s.trim_output, s.trim_output_chars), (true, 8000));
        assert_eq!(s.fresh_suggest_tokens, 200_000);
        assert_eq!((s.ghosts.max_running, s.ghosts.stop_at_percent), (2, 80));
        assert_eq!((s.retro.times, s.retro.sessions, s.retro.days), (3, 2, 30));
        assert_eq!(s.retro.min_tokens, 200_000);
        assert!(!s.phone.on && s.phone.keep_awake && s.phone.port == 0);
        assert_eq!(s.models.hard, "opus");
        s.save(&path).unwrap();
        let file = written(&path);
        for (key, _) in RULES {
            assert!(!file.contains_key(*key), "{key}");
        }
    }

    #[test]
    fn every_added_key_makes_a_round_trip() {
        let (_dir, path, s) = load_text(EVERY_KEY);
        assert!(s.unusable_keys().is_empty());
        let file: toml::Table = toml::from_str(EVERY_KEY).unwrap();
        for &(key, _) in RULES {
            if !key.ends_with('*') && !key.ends_with("[]") {
                let (table, leaf) = match key.split_once('.') {
                    Some((p, l)) => (file[p].as_table().unwrap(), l),
                    None => (&file, key),
                };
                assert!(table.contains_key(leaf), "{key} is not tested");
            }
        }
        s.save(&path).unwrap();
        let saved = written(&path);
        for (key, value) in &file {
            assert_eq!(saved.get(key), Some(value), "{key}");
        }
        assert_eq!(Settings::load(&path).unwrap(), s);
    }

    #[test]
    fn unknown_keys_inside_the_added_tables_stay() {
        let text = "[ghosts]\nsoon = 1\n[panel_sides]\nnotes = \"left\"\n\
                    [[accounts]]\nid = \"a\"\nplan = \"max\"\n";
        let (_dir, path, s) = load_text(text);
        s.save(&path).unwrap();
        let file = written(&path);
        assert_eq!(file["ghosts"]["soon"].as_integer(), Some(1));
        assert_eq!(file["panel_sides"]["notes"].as_str(), Some("left"));
        assert_eq!(file["accounts"][0]["plan"].as_str(), Some("max"));
    }

    #[test]
    fn an_unusable_value_reads_as_the_default_is_named_and_kept() {
        let text = "theme = \"purple\"\ntrim_output = \"no\"\ntrim_output_chars = 5\n\
                    retro = 3\n[ghosts]\non = true\nmax_running = 40\n\
                    [models]\nrun = \"\"\n[[repos]]\npath = \"p\"\nmerge = \"always\"\n";
        let (_dir, path, s) = load_text(text);
        assert_eq!(s.theme, ThemeChoice::System);
        assert!(s.trim_output && s.ghosts.on);
        assert_eq!(s.trim_output_chars, DEFAULT_TRIM_OUTPUT_CHARS);
        assert_eq!(s.ghosts.max_running, 2);
        assert_eq!(s.models.run, "haiku");
        assert_eq!(
            s.unusable_keys(),
            [
                "ghosts.max_running",
                "models.run",
                "repos.merge",
                "retro",
                "theme",
                "trim_output",
                "trim_output_chars",
            ]
        );
        s.save(&path).unwrap();
        let file = written(&path);
        assert_eq!(file["theme"].as_str(), Some("purple"));
        assert_eq!(file["trim_output_chars"].as_integer(), Some(5));
        assert_eq!(file["retro"].as_integer(), Some(3));
        assert_eq!(file["ghosts"]["max_running"].as_integer(), Some(40));
        assert_eq!(file["repos"][0]["merge"].as_str(), Some("always"));

        let mut changed = s.clone();
        changed.theme = ThemeChoice::Dark;
        changed.save(&path).unwrap();
        assert_eq!(written(&path)["theme"].as_str(), Some("dark"));
    }

    #[test]
    fn unknown_dates_stay_dates_with_and_without_a_rejected_value() {
        let dates = "made = 2026-01-02\n[later]\nat = 07:30:00\n\
                     [ghosts]\nsince = 2026-01-02T03:04:05Z\n";
        for refused in ["", "theme = \"purple\"\n"] {
            let (_dir, path, s) = load_text(&format!("{refused}{dates}"));
            s.save(&path).unwrap();
            let again = Settings::load(&path).unwrap();
            assert_eq!(again, s, "{refused}");
            again.save(&path).unwrap();
            let file = written(&path);
            assert!(file["made"].is_datetime(), "{refused}{file}");
            assert!(file["later"]["at"].is_datetime(), "{refused}{file}");
            assert!(file["ghosts"]["since"].is_datetime(), "{refused}{file}");
        }
    }

    #[test]
    fn a_bad_entry_of_a_list_is_kept_in_place_when_another_is_added() {
        let text = "pinned_folders = [3, \"a\"]\n\
                    [[accounts]]\nname = \"no id\"\n[[accounts]]\nid = \"a\"\n\
                    [[repos]]\npath = \"p\"\nmerge = \"when_green\"\none_pr = \"yes\"\n\
                    [[repos]]\npath = \"q\"\n\
                    [phone]\nnotify_off = [\"question\", 1]\n";
        let (_dir, path, mut s) = load_text(text);
        assert_eq!(s.accounts.len(), 1);
        assert_eq!(s.repos.len(), 1);
        assert_eq!(s.repos[0].path, PathBuf::from("q"));
        assert_eq!(s.pinned_folders, [PathBuf::from("a")]);
        assert_eq!(s.phone.notify_off, ["question"]);
        assert_eq!(
            s.unusable_keys(),
            ["accounts", "phone.notify_off", "pinned_folders", "repos"]
        );
        s.accounts.push(Account {
            id: "b".into(),
            ..Account::default()
        });
        s.repos.push(Repo {
            path: "r".into(),
            ..Repo::default()
        });
        s.pinned_folders.push("b".into());
        s.save(&path).unwrap();
        let file = written(&path);
        let accounts = file["accounts"].as_array().unwrap();
        assert_eq!(accounts.len(), 3);
        assert_eq!(accounts[0]["name"].as_str(), Some("no id"));
        assert_eq!(accounts[2]["id"].as_str(), Some("b"));
        let repos = file["repos"].as_array().unwrap();
        assert_eq!(repos.len(), 3);
        assert_eq!(repos[0]["one_pr"].as_str(), Some("yes"));
        assert_eq!(repos[0]["merge"].as_str(), Some("when_green"));
        assert_eq!(repos[2].as_table().unwrap().len(), 1);
        assert_eq!(file["pinned_folders"][0].as_integer(), Some(3));
        assert_eq!(file["pinned_folders"].as_array().unwrap().len(), 3);
        assert_eq!(file["phone"]["notify_off"][1].as_integer(), Some(1));
        assert_eq!(Settings::load(&path).unwrap().accounts.len(), 2);
    }

    #[test]
    fn invalid_toml_is_a_parse_error() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.toml");
        fs::write(&p, "id_prefix = [").unwrap();
        assert!(matches!(Settings::load(&p), Err(Error::Parse { .. })));
    }

    #[test]
    fn dirs_override_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::new(dir.path().join("cfg"), dir.path().join("data"));
        Settings::default().save_to(&dirs).unwrap();
        assert!(dir.path().join("cfg").join("settings.toml").is_file());
        assert_eq!(Settings::load_from(&dirs).unwrap(), Settings::default());
    }

    #[test]
    fn the_new_keys_have_their_defaults() {
        let s = Settings::default();
        assert_eq!(s.first_account_name, "");
        assert_eq!(s.first_account_colour, "");
        assert!(!s.first_account_removed);
        assert!(s.top_bar.order.is_empty() && s.top_bar.hidden.is_empty());
        assert_eq!(s.status_bar_text, 12);
        assert!(s.result_cards);
        assert!(!s.tree_pages);
        assert_eq!(s.models.review, "haiku");
        assert_eq!(s.models.build, "sonnet");
    }

    #[test]
    fn the_first_accounts_colour_and_removal_are_saved_and_read_back() {
        let (_dir, path, mut s) = load_text("first_account_name = \"Work\"\n");
        assert!(!s.first_account_removed && s.first_account_colour.is_empty());
        s.first_account_colour = "teal".into();
        s.first_account_removed = true;
        s.save(&path).unwrap();
        let again = Settings::load(&path).unwrap();
        assert_eq!(again.first_account_name, "Work");
        assert_eq!(again.first_account_colour, "teal");
        assert!(again.first_account_removed);
    }

    #[test]
    fn the_new_keys_make_a_round_trip() {
        let text = "first_account_name = \"Home\"\nstatus_bar_text = 14\nresult_cards = false\n\
                    tree_pages = true\n[top_bar]\norder = [\"ghosts\", \"bogus\"]\n\
                    hidden = [\"todo\"]\nlater = 1\n";
        let (_dir, path, s) = load_text(text);
        s.save(&path).unwrap();
        let again = Settings::load(&path).unwrap();
        assert_eq!(again, s);
        assert_eq!(again.first_account_name, "Home");
        assert_eq!(again.status_bar_text, 14);
        assert!(!again.result_cards && again.tree_pages);
        assert_eq!(again.top_bar.order, ["ghosts", "bogus"]);
        assert_eq!(again.top_bar.hidden, ["todo"]);
        assert_eq!(again.top_bar.extra["later"].as_integer(), Some(1));
    }

    #[test]
    fn status_bar_text_is_clamped() {
        for (value, clamped) in [(5, 11), (-3, 11), (18, 18), (40, 18)] {
            let (_dir, _path, s) = load_text(&format!("status_bar_text = {value}\n"));
            assert_eq!(s.status_bar_text, clamped, "{value}");
            assert!(s.unusable_keys().is_empty(), "{value}");
        }
    }

    #[test]
    fn a_status_bar_text_that_is_not_a_whole_number_reads_as_12() {
        let (_dir, path, s) = load_text("status_bar_text = 14.5\n");
        assert_eq!(s.status_bar_text, 12);
        assert_eq!(s.unusable_keys(), ["status_bar_text"]);
        s.save(&path).unwrap();
        assert_eq!(written(&path)["status_bar_text"].as_float(), Some(14.5));
    }

    #[test]
    fn a_written_review_model_is_kept() {
        let (_dir, _path, s) = load_text("[models]\nreview = \"sonnet\"\n");
        assert_eq!(s.models.review, "sonnet");
    }

    #[test]
    fn an_old_summary_command_loads_and_is_kept() {
        let (_dir, path, s) = load_text("summary_command = \"claude -p\"\nid_prefix = \"AB\"\n");
        assert!(s.unusable_keys().is_empty());
        assert_eq!(s.id_prefix, "AB");
        let kept = s.extra.get("summary_command").and_then(|v| v.as_str());
        assert_eq!(kept, Some("claude -p"));
        s.save(&path).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("summary_command = \"claude -p\""), "{saved}");
    }

    #[test]
    fn the_old_scratch_result_cards_key_leaves_result_cards_on() {
        let (_dir, _path, s) = load_text("scratch_result_cards = true\n");
        assert!(s.result_cards);
    }
}
