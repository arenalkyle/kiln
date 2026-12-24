//! Takes this computer's folders out of what a phone is told. Applied where text leaves for the
//! phone, so it covers whatever Kiln wrote into a card, a run or an error.

use std::path::{Path, PathBuf};

use kiln_core::ghost::director::load_state;
use kiln_core::settings::Settings;
use serde_json::Value;

use crate::terminal_area::PhoneView;

/// The folders Kiln knows of, longest first, each with what stands for it.
pub struct Roots(Vec<(Vec<char>, String)>);

impl Roots {
    /// The repositories, worktrees, app data, config, Workspace and home folder of `view`.
    pub fn of(view: &PhoneView) -> Self {
        let mut folders = vec![
            view.dirs.data_dir().to_owned(),
            view.dirs.config_dir().to_owned(),
            view.ws.root().to_owned(),
        ];
        if let Ok(settings) = Settings::load_from(&view.dirs) {
            folders.extend(settings.repos.into_iter().map(|r| r.path));
            folders.extend(settings.no_comment_repos);
        }
        if let Ok(state) = load_state(&view.dirs) {
            folders.extend(state.runs.into_values().map(|r| r.worktree));
        }
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        Self::new(folders, home.map(PathBuf::from))
    }

    fn new(folders: Vec<PathBuf>, home: Option<PathBuf>) -> Self {
        let mut roots = Vec::new();
        for folder in folders {
            add(&mut roots, &folder, None);
        }
        if let Some(home) = home {
            add(&mut roots, &home, Some("~"));
        }
        roots.sort_by_key(|(root, _)| std::cmp::Reverse(root.len()));
        Self(roots)
    }

    /// `text` with every known folder cut off the paths below it. A folder on its own becomes
    /// its name, home becomes `~`. What `keep` lists stays as it is: it is what the user is
    /// asked to approve.
    pub fn scrub(&self, text: &str, keep: &[&str]) -> String {
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        let mut byte = 0;
        while at < chars.len() {
            if let Some(kept) = keep
                .iter()
                .find(|k| !k.is_empty() && text[byte..].starts_with(*k))
            {
                out.push_str(kept);
                at += kept.chars().count();
                byte += kept.len();
                continue;
            }
            let found = self.0.iter().find_map(|(root, short)| {
                matched(root, &chars[at..]).map(|len| (len, short.as_str()))
            });
            let Some((len, short)) = found else {
                out.push(chars[at]);
                byte += chars[at].len_utf8();
                at += 1;
                continue;
            };
            // Windows' long path prefix goes with the folder.
            if out.ends_with(r"\\?\") {
                out.truncate(out.len() - 4);
            }
            byte += chars[at..at + len]
                .iter()
                .map(|c| c.len_utf8())
                .sum::<usize>();
            at += len;
            let below = chars[at..].iter().take_while(|c| is_separator(**c)).count();
            let more = chars.get(at + below).is_some_and(|c| is_name(*c));
            if short != "~" && below > 0 && more {
                byte += below;
                at += below;
            } else {
                out.push_str(short);
            }
        }
        out
    }

    /// [`Roots::scrub`] on every string in `value`.
    pub fn scrub_all(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.scrub(text, &[]),
            Value::Array(all) => all.iter_mut().for_each(|v| self.scrub_all(v)),
            Value::Object(all) => all.values_mut().for_each(|v| self.scrub_all(v)),
            _ => {}
        }
    }
}

/// Adds `folder` as written and as the file system resolves it. A relative path and the root of
/// a drive are left out.
fn add(roots: &mut Vec<(Vec<char>, String)>, folder: &Path, stands: Option<&str>) {
    if folder.as_os_str().is_empty() {
        return;
    }
    let written = std::path::absolute(folder).ok();
    let resolved = folder.canonicalize().ok();
    for path in written.into_iter().chain(resolved) {
        let Some(name) = path.file_name() else {
            continue;
        };
        let text = path.to_string_lossy();
        let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
        let short = stands.map_or_else(|| name.to_string_lossy().into_owned(), str::to_owned);
        roots.push((text.trim_end_matches(is_separator).chars().collect(), short));
    }
}

fn is_separator(c: char) -> bool {
    c == '/' || c == '\\'
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.')
}

/// How many characters of `text` spell `root`: any separator, doubled or not, and on Windows
/// any case. `None` when `text` goes on with more of the last name.
fn matched(root: &[char], text: &[char]) -> Option<usize> {
    let mut at = 0;
    for &want in root {
        let have = *text.get(at)?;
        if is_separator(want) {
            let run = text[at..].iter().take_while(|c| is_separator(**c)).count();
            if run == 0 {
                return None;
            }
            at += run;
        } else if have == want || (cfg!(windows) && have.to_lowercase().eq(want.to_lowercase())) {
            at += 1;
        } else {
            return None;
        }
    }
    let longer = text
        .get(at)
        .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '-'));
    (!longer).then_some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_folders_leave_the_text_and_what_is_approved_stays() {
        let base = std::env::temp_dir().join("kiln-redact");
        let repo = base.join("home").join("app");
        let roots = Roots::new(vec![repo.clone()], Some(base.join("home")));
        let written = repo.to_string_lossy().into_owned();
        let forward = written.replace('\\', "/");

        assert_eq!(roots.scrub(&format!("in {written}."), &[]), "in app.");
        assert_eq!(roots.scrub(&format!("'{forward}/a.rs'"), &[]), "'a.rs'");
        let doubled = format!("{:?}", repo.join("a.rs"));
        assert_eq!(roots.scrub(&doubled, &[]), "\"a.rs\"");
        let beside = base.join("home").join("app-two");
        let beside = roots.scrub(&beside.to_string_lossy(), &[]);
        assert!(
            beside.starts_with('~') && beside.ends_with("app-two"),
            "{beside}"
        );
        if cfg!(windows) {
            assert_eq!(roots.scrub(&written.to_uppercase(), &[]), "app");
            assert_eq!(roots.scrub(&format!(r"\\?\{written}"), &[]), "app");
        }
        let command = format!("Bash(rm {written}/x)");
        let body = format!("- `{command}` in {written}");
        assert_eq!(
            roots.scrub(&body, &[&command]),
            format!("- `{command}` in app")
        );
    }
}
