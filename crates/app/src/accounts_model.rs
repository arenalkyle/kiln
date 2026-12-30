//! The logic of the Accounts section of Settings, with no window: the eight account colours, what
//! a row says, new ids, and when an account may be removed.

use std::collections::BTreeSet;

use gpui::{Hsla, hsla};
use kiln_core::accounts::{First, Status};
use kiln_core::session::{SessionRecord, SessionState, split_command};
use kiln_core::settings::Account;
use kiln_core::{Dirs, Settings};

/// The command that signs in when the agent command is not Claude Code.
#[cfg(not(test))]
const CLAUDE: &str = "claude";
/// Tests never run the real one: it would read the user's login.
#[cfg(test)]
const CLAUDE: &str = "kiln-test-without-claude";

/// The colours of further accounts, as `[[accounts]] colour` names them, with hue (degrees) and
/// saturation. None is near the red, amber, green, blue or orange that already say something.
pub const COLOURS: [(&str, f32, f32); 8] = [
    ("lime", 92.0, 0.55),
    ("teal", 173.0, 0.60),
    ("indigo", 234.0, 0.60),
    ("violet", 258.0, 0.60),
    ("purple", 282.0, 0.55),
    ("magenta", 306.0, 0.55),
    ("pink", 332.0, 0.60),
    ("slate", 215.0, 0.18),
];

/// The colour called `name` in the theme, `None` for a name Kiln does not know.
pub fn colour(name: &str, dark: bool) -> Option<Hsla> {
    let (_, hue, saturation) = COLOURS.iter().find(|c| c.0 == name)?;
    let lightness = if dark { 0.72 } else { 0.34 };
    Some(hsla(hue / 360.0, *saturation, lightness, 1.0))
}

/// The first colour no account has, else one by turns. `first` is the first account's.
pub fn free_colour(accounts: &[Account], first: &str) -> &'static str {
    COLOURS
        .iter()
        .map(|c| c.0)
        .find(|name| *name != first && accounts.iter().all(|a| a.colour != *name))
        .unwrap_or(COLOURS[accounts.len() % COLOURS.len()].0)
}

/// An id no account and no left-over folder has. It comes from the time, so that the Sessions of
/// a removed account are not taken over by a later one.
pub fn new_id(accounts: &[Account], taken: impl Fn(&str) -> bool, seconds: u64) -> String {
    (seconds..)
        .map(|n| format!("account-{n:x}"))
        .find(|id| accounts.iter().all(|a| a.id != *id) && !taken(id))
        .unwrap_or_default()
}

/// The `claude` to sign in with: the one of the agent command, else the one on `PATH`.
pub fn program(agent_command: &str) -> String {
    split_command(agent_command)
        .into_iter()
        .next()
        .filter(|word| {
            let file = word.rsplit(['/', '\\']).next().unwrap_or(word);
            let stem = file.split('.').next().unwrap_or(file);
            stem.eq_ignore_ascii_case("claude") && word != "claude"
        })
        .unwrap_or_else(|| CLAUDE.to_owned())
}

/// Takes what the Accounts section writes without Save from `saved`.
pub fn keep_accounts(kept: &mut Settings, saved: &Settings) {
    kept.accounts.clone_from(&saved.accounts);
    kept.folder_accounts.clone_from(&saved.folder_accounts);
    kept.first_account_name
        .clone_from(&saved.first_account_name);
    kept.first_account_colour
        .clone_from(&saved.first_account_colour);
    kept.first_account_removed = saved.first_account_removed;
}

/// The user's own account, never the folder of a further one. In tests it is a folder of the
/// test's own data: none may reach the user's, and with none named `claude auth status` would
/// take the one Kiln's environment names.
pub fn users_first(dirs: &Dirs, settings: Option<&Settings>) -> Option<First> {
    if cfg!(test) {
        return std::path::absolute(dirs.data_dir().join("own-login"))
            .ok()
            .map(First::named);
    }
    let further = settings.map(|s| s.accounts.as_slice()).unwrap_or_default();
    First::of_user(dirs, further, |k| std::env::var_os(k))
}

/// Whether a Session of the account `id` (`None` is the first) runs in this Kiln.
pub fn runs_in(sessions: &[SessionRecord], id: Option<&str>, own_pid: u32) -> bool {
    sessions.iter().any(|s| {
        s.account.as_deref() == id
            && s.state != SessionState::Ended
            && s.pid.is_none_or(|p| p == own_pid)
    })
}

/// Whether a Claude that Kiln started may be on the account `id`: a Session, a Ghost on one of
/// `ghosts`, or a retro, which reads Sessions of every account.
pub fn used(
    sessions: &[SessionRecord],
    ghosts: &BTreeSet<Option<String>>,
    retro: bool,
    id: Option<&str>,
    own_pid: u32,
) -> bool {
    retro || ghosts.contains(&id.map(str::to_owned)) || runs_in(sessions, id, own_pid)
}

/// Takes the account `id` out of the settings. Gives the folders that had it as theirs.
pub fn take_out(settings: &mut Settings, id: &str) -> Vec<String> {
    settings.accounts.retain(|a| a.id != id);
    let folders: Vec<String> = settings
        .folder_accounts
        .iter()
        .filter(|(_, of)| *of == id)
        .map(|(folder, _)| folder.clone())
        .collect();
    settings.folder_accounts.retain(|_, of| of != id);
    folders
}

/// Undoes `take_out`. A folder that has another account by now keeps that one.
pub fn put_back(settings: &mut Settings, account: Account, folders: Vec<String>) {
    for folder in folders {
        settings
            .folder_accounts
            .entry(folder)
            .or_insert_with(|| account.id.clone());
    }
    settings.accounts.push(account);
}

/// What is known of an account's login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Login {
    Checking,
    In {
        email: Option<String>,
        plan: Option<String>,
    },
    Out,
    /// `claude` gave no answer, and why.
    Unknown(String),
}

impl Login {
    pub fn from_status(status: kiln_core::Result<Status>) -> Self {
        match status {
            Ok(s) if s.logged_in => Self::In {
                email: s.email,
                plan: s.plan,
            },
            Ok(_) => Self::Out,
            Err(e) => Self::Unknown(e.to_string()),
        }
    }

    pub fn email(&self) -> Option<&str> {
        match self {
            Self::In { email, .. } => email.as_deref(),
            _ => None,
        }
    }

    pub fn plan_words(&self) -> Option<String> {
        let Self::In { plan: Some(p), .. } = self else {
            return None;
        };
        let mut chars = p.chars();
        let first = chars.next().map(|c| c.to_uppercase().to_string());
        Some(format!(
            "{}{} plan",
            first.unwrap_or_default(),
            chars.as_str()
        ))
    }

    /// The line of a row: email, plan and whether it is signed in.
    pub fn line(&self) -> String {
        match self {
            Self::Checking => "Checking the login".to_owned(),
            Self::In { email, .. } => email
                .iter()
                .cloned()
                .chain(self.plan_words())
                .chain(["Signed in".to_owned()])
                .collect::<Vec<_>>()
                .join(" · "),
            Self::Out => "Signed out".to_owned(),
            Self::Unknown(why) => format!("Could not check the login: {why}"),
        }
    }
}

/// One row of the section as it is to be drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// `None` for the first account.
    pub id: Option<String>,
    pub name: String,
    /// Empty while the first account has been given none.
    pub colour: String,
    pub line: String,
    /// Claude waits for the browser; Cancel is offered.
    pub waiting: bool,
    pub can_sign_in: bool,
    pub can_remove: bool,
    /// Remove is off because Claude runs on this account.
    pub in_use: bool,
    /// The row asks whether to remove.
    pub confirming: bool,
}

/// What else decides what a row offers.
#[derive(Debug, Clone, Copy, Default)]
pub struct RowState {
    /// This account's sign-in waits for the browser.
    pub waiting: bool,
    /// Some sign-in is under way; there is one at a time.
    pub signing_in: bool,
    pub in_use: bool,
    pub confirming: bool,
}

pub fn row(
    id: Option<&str>,
    name: &str,
    colour: &str,
    login: Option<&Login>,
    state: RowState,
) -> Row {
    let line = if state.waiting {
        "Waiting for the browser".to_owned()
    } else {
        login.unwrap_or(&Login::Checking).line()
    };
    Row {
        id: id.map(str::to_owned),
        name: name.to_owned(),
        colour: colour.to_owned(),
        line,
        waiting: state.waiting,
        can_sign_in: !state.signing_in,
        can_remove: !state.in_use && !state.signing_in,
        in_use: state.in_use,
        confirming: state.confirming && !state.in_use && !state.signing_in,
    }
}

/// What removing the first account takes away, asked before it is done.
pub const FIRST_REMOVAL_TEXT: &str = "Signs Claude out on this PC, also in terminals outside \
     Kiln. Saved MCP logins and plugin secrets are lost too, and signing in again runs Claude's \
     setup again. Its folder is not deleted.";

/// What removing a further account takes away, asked before it is done. `own` is whether the folder is Kiln's.
pub fn removal_text(own: bool) -> &'static str {
    if own {
        "Removes the login and this account's conversations on this PC, not the account itself."
    } else {
        "Signs this account out on this PC. Its folder is one you chose and stays, and so does \
         the account itself."
    }
}

#[cfg(test)]
mod tests {
    use gpui::Rgba;
    use gpui_component::{Theme, ThemeMode};

    use super::*;

    #[gpui::test]
    fn the_account_colours_are_visible_apart_and_say_nothing_else(cx: &mut gpui::TestAppContext) {
        let luminance = |colour: Hsla| {
            let c = Rgba::from(colour);
            let linear = |v: f32| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
        };
        let apart = |a: Hsla, b: Hsla| {
            let d = (a.h - b.h).abs() * 360.0;
            d.min(360.0 - d)
        };
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::tokens::init(cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, None, cx);
                let t = Theme::global(cx);
                let dark = mode == ThemeMode::Dark;
                let meant = [
                    t.danger,
                    t.warning,
                    t.success,
                    t.info,
                    t.primary,
                    crate::tokens::waiting(dark),
                ];
                for (i, (name, ..)) in COLOURS.iter().enumerate() {
                    let c = colour(name, dark).expect("a colour");
                    for bg in [t.background, t.sidebar] {
                        let (a, b) = (luminance(c), luminance(bg));
                        let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                        assert!(ratio >= 3.0, "{mode:?} {name}: {ratio:.2}");
                    }
                    for m in meant {
                        assert!(c.s < 0.35 || apart(c, m) >= 20.0, "{mode:?} {name}");
                    }
                    for (other, ..) in &COLOURS[i + 1..] {
                        let o = colour(other, dark).expect("a colour");
                        assert!(
                            apart(c, o) >= 18.0 || (c.s - o.s).abs() > 0.3,
                            "{name} {other}"
                        );
                    }
                }
            }
        });
    }

    #[test]
    fn a_row_says_what_is_known_of_the_login() {
        let status = |logged_in| Status {
            logged_in,
            email: Some("a@example.com".into()),
            plan: Some("max".into()),
        };
        assert_eq!(
            Login::from_status(Ok(status(true))).line(),
            "a@example.com · Max plan · Signed in"
        );
        assert_eq!(Login::from_status(Ok(status(false))), Login::Out);
        assert_eq!(Login::Out.line(), "Signed out");
        assert_eq!(Login::Checking.line(), "Checking the login");
        let failed = Login::from_status(Err(kiln_core::Error::Session("no claude".into())));
        assert!(failed.line().contains("no claude"), "{}", failed.line());
    }

    #[test]
    fn what_a_row_offers_follows_its_state() {
        let idle = RowState::default();
        let out = Login::Out;
        let signed_in = Login::In {
            email: None,
            plan: None,
        };
        let first = row(None, "Own", "teal", Some(&signed_in), idle);
        assert!(first.can_sign_in && first.can_remove);
        assert_eq!(first.colour, "teal");
        let checking = row(None, "Own", "", None, idle);
        assert_eq!(checking.line, "Checking the login");

        let further = row(Some("a"), "Work", "teal", Some(&out), idle);
        assert!(further.can_sign_in && further.can_remove);
        let used = RowState {
            in_use: true,
            confirming: true,
            ..idle
        };
        let used = row(Some("a"), "Work", "teal", Some(&out), used);
        assert!(used.in_use && !used.can_remove && !used.confirming);
        let waiting = RowState {
            waiting: true,
            signing_in: true,
            ..idle
        };
        let waiting = row(Some("a"), "Work", "teal", None, waiting);
        assert_eq!(waiting.line, "Waiting for the browser");
        assert!(!waiting.can_sign_in && !waiting.can_remove);
    }

    #[test]
    fn a_removed_account_is_put_back_with_its_folders() {
        let account = Account {
            id: "a".into(),
            ..Account::default()
        };
        let mut settings = Settings {
            accounts: vec![account.clone()],
            ..Settings::default()
        };
        for (folder, of) in [("one", "a"), ("two", "a"), ("three", "b")] {
            settings.folder_accounts.insert(folder.into(), of.into());
        }
        let before = settings.clone();
        let folders = take_out(&mut settings, "a");
        assert!(settings.accounts.is_empty());
        assert_eq!(settings.folder_accounts.len(), 1);
        put_back(&mut settings, account.clone(), folders.clone());
        assert_eq!(settings, before);

        take_out(&mut settings, "a");
        settings.folder_accounts.insert("one".into(), "b".into());
        put_back(&mut settings, account, folders);
        assert_eq!(settings.folder_accounts["one"], "b");
        assert_eq!(settings.folder_accounts["two"], "a");
    }

    #[test]
    fn colours_and_ids_do_not_repeat() {
        let account = |id: &str, colour: &str| Account {
            id: id.into(),
            colour: colour.into(),
            ..Account::default()
        };
        assert_eq!(free_colour(&[], ""), "lime");
        assert_eq!(free_colour(&[account("a", "lime")], "teal"), "indigo");
        let taken = [account("account-a", "")];
        assert_eq!(new_id(&taken, |id| id == "account-b", 10), "account-c");
    }

    #[test]
    fn the_program_is_the_claude_of_the_agent_command() {
        assert_eq!(
            program("\"/opt/my tools/claude\" -x"),
            "/opt/my tools/claude"
        );
        assert_eq!(program("claude --model x"), CLAUDE);
        assert_eq!(program("another-agent"), CLAUDE);
    }

    #[test]
    fn an_account_with_a_running_session_is_in_use() {
        let session = |account: &str, state, pid| SessionRecord {
            account: Some(account.into()),
            state,
            pid,
            ..record()
        };
        let sessions = [
            session("a", SessionState::Ended, Some(1)),
            session("b", SessionState::Running, Some(1)),
            session("c", SessionState::Starting, Some(2)),
        ];
        assert!(!runs_in(&sessions, Some("a"), 1));
        assert!(runs_in(&sessions, Some("b"), 1));
        assert!(!runs_in(&sessions, Some("c"), 1), "another run's");
        assert!(!runs_in(&sessions, None, 1));
        let first = SessionRecord {
            account: None,
            state: SessionState::Running,
            pid: Some(1),
            ..record()
        };
        assert!(
            runs_in(std::slice::from_ref(&first), None, 1),
            "the first account"
        );

        let ghosts = BTreeSet::from([Some("g".to_owned()), None]);
        assert!(used(&[], &ghosts, false, Some("g"), 1));
        assert!(used(&[], &ghosts, false, None, 1));
        assert!(!used(&[], &ghosts, false, Some("a"), 1));
        assert!(used(&[], &ghosts, true, Some("a"), 1), "a retro");
        assert!(used(&[first], &BTreeSet::new(), false, None, 1));
    }

    fn record() -> SessionRecord {
        SessionRecord {
            id: "s".into(),
            state: SessionState::Running,
            binding: kiln_core::session::Binding::Scratch,
            workspace: String::new(),
            cwd: String::new(),
            agent: String::new(),
            branch: None,
            terminal: None,
            pid: None,
            started_at: kiln_core::time::OffsetDateTime::UNIX_EPOCH,
            last_event_at: None,
            ended_at: None,
            end_reason: None,
            exit_code: None,
            agent_session: None,
            events: 0,
            subagent_events: 0,
            prompts: 0,
            tools: 0,
            skipped_lines: 0,
            account: None,
        }
    }
}
