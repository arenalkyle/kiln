//! `settings.toml`: user Settings stored in the OS-standard config dir.
//! Unknown keys survive a load/save round trip.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::dirs::Dirs;
use crate::error::{Error, Result};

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
    /// Command that writes the Catch-up brief's summaries: the prompt on stdin, the answer on
    /// stdout. Blank means `claude -p` without tools; `off` turns summaries off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary_command: Option<String>,
    /// Command for "Open in external editor" (`{path}` is replaced, else the path is appended).
    /// Blank means the system's default application.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub editor_command: String,
    pub done_retention_days: u32,
    pub external_prefixes: Vec<ExternalPrefix>,
    /// Raise a result Info card when a Scratch Session ends (off by default).
    pub scratch_result_cards: bool,
    /// Desktop notifications when a Claude Session needs the user (on by default).
    pub notifications: bool,
    /// Also when a Claude Session finishes its turn; only while `notifications` is on.
    pub notify_when_finished: bool,
    /// Ask Claude Code for its classic renderer in Kiln's terminals, so that the conversation is
    /// in Kiln's scrollback with a real scrollbar (on by default).
    pub claude_scrollback: bool,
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
            summary_command: None,
            editor_command: String::new(),
            done_retention_days: 30,
            terminal_font_size: DEFAULT_TERMINAL_FONT_SIZE,
            external_prefixes: Vec::new(),
            scratch_result_cards: false,
            notifications: true,
            notify_when_finished: true,
            claude_scrollback: true,
            idle_alert_minutes: DEFAULT_IDLE_ALERT_MINUTES,
            keep_awake: true,
            sounds: true,
            sound_permission: true,
            sound_idle: true,
            sound_finished: false,
            muted: false,
            no_comment_repos: Vec::new(),
            extra: toml::Table::new(),
        }
    }
}

impl Settings {
    /// Age in days after which a Session's git snapshots are pruned: twice the Done retention,
    /// never under a week.
    pub fn snapshot_prune_days(&self) -> u32 {
        self.done_retention_days.saturating_mul(2).max(7)
    }

    /// Load from `path`; a missing file yields defaults.
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|e| Error::Parse {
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

    pub fn to_toml_string(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|e| Error::Serialize {
            what: "settings",
            message: e.to_string(),
        })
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
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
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

    #[test]
    fn terminal_font_size_round_trips_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        // A file written before the key existed keeps working at the default size.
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

    #[test]
    fn tickets_are_off_until_switched_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        // A file written before the key existed, by a user who has Tickets.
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
        // A file written before the keys existed.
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
        // no temp files left behind
        let names: Vec<_> = fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(names.len(), 1);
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
}
