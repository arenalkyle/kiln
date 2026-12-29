//! Claude accounts (ADR-0019): where each account's config folder is, signing in and out through
//! `claude auth`, and removing a further account's folder. Kiln never reads, copies or stores a
//! credential; Claude Code does the signing in.
//!
//! The `dir` taken by [`status`], [`sign_in`] and [`sign_out`] is `None` for the first account,
//! which is used as it is: setting `CLAUDE_CONFIG_DIR` to `~/.claude` would move its
//! `.claude.json`.

pub mod share;

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::review::exec::{kill_pid_tree, resolve_program};
use crate::settings::{Account, Settings};

/// The environment variable that names a Claude Code config folder.
pub const ENV_CLAUDE_DIR: &str = "CLAUDE_CONFIG_DIR";

/// Variables that are a login. A further account never gets them from Kiln's environment.
pub const LOGIN_ENV: [&str; 3] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
];

/// How long `claude auth status` and `claude auth logout` may take.
const AUTH_LIMIT: Duration = Duration::from_secs(30);

/// The first account: the user's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct First {
    /// Its config folder.
    pub dir: PathBuf,
    /// Its `.claude.json`, which is inside the folder only when `CLAUDE_CONFIG_DIR` names it.
    pub json: PathBuf,
}

impl First {
    /// `CLAUDE_CONFIG_DIR` of Kiln's environment, else `~/.claude`.
    pub fn from_env(env: impl Fn(&str) -> Option<OsString>) -> Option<Self> {
        let get = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        if let Some(dir) = get(ENV_CLAUDE_DIR) {
            return Some(Self::named(dir));
        }
        let home = get(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
        Some(Self {
            dir: home.join(".claude"),
            json: home.join(".claude.json"),
        })
    }

    pub fn of_user(
        dirs: &Dirs,
        further: &[Account],
        env: impl Fn(&str) -> Option<OsString>,
    ) -> Option<Self> {
        let of_further = |dir: &Path| {
            in_app_data(dirs, dir)
                || further
                    .iter()
                    .any(|a| folder(dirs, a).is_ok_and(|f| f == dir))
        };
        Self::from_env(|k| env(k).filter(|v| k != ENV_CLAUDE_DIR || !of_further(Path::new(v))))
    }

    /// The folder `claude auth` is told, only when `CLAUDE_CONFIG_DIR` names it: naming
    /// `~/.claude` would move its `.claude.json`.
    pub fn auth_dir(&self) -> Option<&Path> {
        (self.json == self.dir.join(".claude.json")).then_some(self.dir.as_path())
    }

    /// A first account whose folder is named by `CLAUDE_CONFIG_DIR`.
    pub fn named(dir: PathBuf) -> Self {
        Self {
            json: dir.join(".claude.json"),
            dir,
        }
    }
}

pub(crate) fn in_app_data(dirs: &Dirs, dir: &Path) -> bool {
    dir.starts_with(dirs.data_dir())
}

/// Kiln's own place for the folder of the further account `id`.
fn own_folder(dirs: &Dirs, id: &str) -> Result<PathBuf> {
    let safe = !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    if !safe {
        return Err(Error::Session(format!("unusable account id {id:?}")));
    }
    Ok(dirs.data_dir().join("accounts").join(id))
}

/// The config folder of a further account. A relative `dir` of Settings is in local app data.
pub fn folder(dirs: &Dirs, account: &Account) -> Result<PathBuf> {
    match &account.dir {
        Some(dir) => Ok(dirs.data_dir().join(dir)),
        None => own_folder(dirs, &account.id),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Profile {
    pub display_name: Option<String>,
    pub full_name: Option<String>,
    pub email: Option<String>,
}

pub fn read_profile(claude_json: &Path) -> Profile {
    let Some(v) = std::fs::read_to_string(claude_json)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return Profile::default();
    };
    let field = |k: &str| v.get("oauthAccount")?.get(k)?.as_str().and_then(filled);
    Profile {
        display_name: field("displayName"),
        full_name: field("fullName"),
        email: field("emailAddress"),
    }
}

fn filled(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

pub fn claude_json(
    dirs: &Dirs,
    first: Option<&First>,
    settings: &Settings,
    id: Option<&str>,
) -> Option<PathBuf> {
    let Some(id) = id else {
        return first.map(|f| f.json.clone());
    };
    let account = settings.accounts.iter().find(|a| a.id == id)?;
    Some(folder(dirs, account).ok()?.join(".claude.json"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountName {
    pub id: Option<String>,
    pub name: String,
    pub email: Option<String>,
}

pub fn account_names(
    settings: &Settings,
    status_email: &dyn Fn(Option<&str>) -> Option<String>,
    profile: &dyn Fn(Option<&str>) -> Profile,
) -> Vec<AccountName> {
    let first = (
        None,
        settings.first_account_name.as_str(),
        "Main account".to_owned(),
    );
    let further = settings.accounts.iter().enumerate().map(|(n, a)| {
        (
            Some(a.id.as_str()),
            a.name.as_str(),
            format!("Account {}", n + 2),
        )
    });
    let mut all: Vec<AccountName> = std::iter::once(first)
        .chain(further)
        .map(|(id, nickname, fallback)| {
            let known = profile(id);
            let status = status_email(id).as_deref().and_then(filled);
            let current = status.is_none() || status == known.email;
            let email = status.or(known.email);
            let nickname = filled(nickname)
                .filter(|n| !email.as_ref().is_some_and(|e| e.eq_ignore_ascii_case(n)));
            let name = nickname
                .or_else(|| known.display_name.filter(|_| current))
                .or_else(|| known.full_name.filter(|_| current))
                .or_else(|| email.clone())
                .unwrap_or(fallback);
            AccountName {
                id: id.map(str::to_owned),
                name,
                email,
            }
        })
        .collect();
    let shown: Vec<String> = all.iter().map(|a| a.name.clone()).collect();
    for account in &mut all {
        if shown.iter().filter(|n| **n == account.name).count() > 1
            && let Some(email) = &account.email
        {
            account.name.clone_from(email);
        }
    }
    all
}

/// Deletes a removed account's folder: its login and conversations. Links in it are removed as
/// links, never what they point to. Only Kiln's own folder is deleted; for one the user chose,
/// nothing happens and the answer is `false`. Refuses a folder that is, or holds, the first
/// account's.
pub fn remove_folder(dirs: &Dirs, account: &Account, first: &First) -> Result<bool> {
    let own = own_folder(dirs, &account.id)?;
    if folder(dirs, account)? != own {
        return Ok(false);
    }
    if share::is_link(&own) {
        share::unlink(&own)?;
        return Ok(true);
    }
    if !own.exists() {
        return Ok(true);
    }
    if share::overlap(&own, &first.dir) {
        return Err(Error::Session(
            "that folder holds the first account; it is not removed".into(),
        ));
    }
    share::remove_tree(&own)?;
    Ok(true)
}

/// What `claude auth status --json` says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Status {
    pub logged_in: bool,
    pub email: Option<String>,
    /// The subscription, such as `max`.
    pub plan: Option<String>,
}

fn parse_status(text: &str) -> Option<Status> {
    let v: Value = serde_json::from_str(text.trim()).ok()?;
    let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    Some(Status {
        logged_in: v.get("loggedIn")?.as_bool()?,
        email: text("email"),
        plan: text("subscriptionType"),
    })
}

fn auth(program: &str, args: &[&str], dir: Option<&Path>) -> Command {
    let mut cmd = Command::new(resolve_program(program));
    cmd.arg("auth").args(args);
    if let Some(dir) = dir {
        for name in LOGIN_ENV {
            cmd.env_remove(name);
        }
        cmd.env(ENV_CLAUDE_DIR, dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd
}

fn start(mut cmd: Command) -> Result<Child> {
    cmd.spawn()
        .map_err(|e| Error::Session(format!("could not run claude: {e}")))
}

fn end(child: &mut Child) {
    kill_pid_tree(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

/// The exit status and standard output of a short `claude auth` command.
fn run(mut cmd: Command) -> Result<(ExitStatus, String)> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = start(cmd)?;
    let mut pipe = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(pipe) = &mut pipe {
            let _ = pipe.read_to_string(&mut text);
        }
        text
    });
    let begun = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if begun.elapsed() < AUTH_LIMIT => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                end(&mut child);
                return Err(Error::Session("claude auth did not answer".into()));
            }
        }
    };
    Ok((status, reader.join().unwrap_or_default()))
}

/// Whether the account is signed in, and as whom. Takes a while: not for the UI thread.
pub fn status(program: &str, dir: Option<&Path>) -> Result<Status> {
    answered(auth(program, &["status", "--json"], dir))
}

fn answered(cmd: Command) -> Result<Status> {
    let (_, out) = run(cmd)?;
    parse_status(&out).ok_or_else(|| Error::Session("claude auth status gave no answer".into()))
}

/// [`status`] of the first account, whatever folder Kiln's environment names.
pub fn status_first(program: &str, first: &First) -> Result<Status> {
    answered(status_of_first(program, first))
}

/// What work that needs an account fails with when there is none.
pub const NO_ACCOUNT: &str = "Add an account first";

/// The account that does the work asked of `picked` (blank or `None` is the first account). While
/// the first account is removed (ADR-0031), the first of the further ones takes its place.
pub fn serving(settings: &Settings, picked: Option<&str>) -> Result<Option<String>> {
    if let Some(id) = picked.filter(|id| !id.is_empty()) {
        return Ok(Some(id.to_owned()));
    }
    if !settings.first_account_removed {
        return Ok(None);
    }
    match settings.accounts.first() {
        Some(account) => Ok(Some(account.id.clone())),
        None => Err(Error::Session(NO_ACCOUNT.into())),
    }
}

/// Signs the account out. Takes a while: not for the UI thread.
pub fn sign_out(program: &str, dir: Option<&Path>) -> Result<()> {
    logout(auth(program, &["logout"], dir))
}

/// Signs the first account out, which also signs out Claude Code outside Kiln. Nothing in its
/// folder is deleted by Kiln. Takes a while: not for the UI thread.
pub fn sign_out_first(program: &str, first: &First) -> Result<()> {
    logout(logout_first(program, first))
}

/// Keeps the login variables, also when the folder is named: the first account may log in by key.
fn status_of_first(program: &str, first: &First) -> Command {
    let mut cmd = auth(program, &["status", "--json"], None);
    match first.auth_dir() {
        Some(dir) => cmd.env(ENV_CLAUDE_DIR, dir),
        // Kiln's environment may name another account's folder.
        None => cmd.env_remove(ENV_CLAUDE_DIR),
    };
    cmd
}

fn logout_first(program: &str, first: &First) -> Command {
    auth_first(program, &["logout"], first)
}

fn auth_first(program: &str, args: &[&str], first: &First) -> Command {
    let mut cmd = auth(program, args, first.auth_dir());
    if first.auth_dir().is_none() {
        // Kiln's environment may name another account's folder.
        cmd.env_remove(ENV_CLAUDE_DIR);
    }
    cmd
}

fn logout(cmd: Command) -> Result<()> {
    let (status, _) = run(cmd)?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::Session(format!("claude auth logout: {status}")))
    }
}

/// A running `claude auth login`. Dropping it cancels it.
#[derive(Debug)]
pub struct SignIn {
    child: Child,
    done: bool,
}

impl SignIn {
    /// `None` while Claude waits for the browser, then whether it signed in.
    pub fn poll(&mut self) -> Option<bool> {
        match self.child.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) => {
                self.done = true;
                Some(status.success())
            }
            Err(_) => Some(false),
        }
    }

    /// Stops the sign-in and everything it started.
    pub fn cancel(self) {
        drop(self);
    }
}

impl Drop for SignIn {
    fn drop(&mut self) {
        if !self.done && matches!(self.child.try_wait(), Ok(None) | Err(_)) {
            end(&mut self.child);
        }
    }
}

/// Starts `claude auth login` in the account's folder, which is made if needed; Claude opens the
/// browser. Its input stays open so that it waits for the browser.
pub fn sign_in(program: &str, dir: Option<&Path>) -> Result<SignIn> {
    if let Some(dir) = dir {
        std::fs::create_dir_all(dir).map_err(|e| Error::io("create", dir, e))?;
    }
    waiting(auth(program, &["login"], dir))
}

/// [`sign_in`] of the first account, whatever folder Kiln's environment names.
pub fn sign_in_first(program: &str, first: &First) -> Result<SignIn> {
    waiting(auth_first(program, &["login"], first))
}

fn waiting(mut cmd: Command) -> Result<SignIn> {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(SignIn {
        child: start(cmd)?,
        done: false,
    })
}

#[cfg(test)]
mod tests;
