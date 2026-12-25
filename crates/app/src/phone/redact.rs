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

    pub(crate) fn new(folders: Vec<PathBuf>, home: Option<PathBuf>) -> Self {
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
            let unknown = match found {
                Some(_) => None,
                None => unknown_path(&chars, at).and_then(|path| {
                    let kept = (at + 1..at + path.0)
                        .find(|&i| chars[i - 1] == ' ' && starts_kept(&chars[i..], keep));
                    match kept {
                        Some(end) => unknown_path(&chars[..end], at),
                        None => Some(path),
                    }
                }),
            };
            let Some(len) = found
                .map(|(len, _)| len)
                .or_else(|| unknown.as_ref().map(|(len, _)| *len))
            else {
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
            let Some((_, short)) = found else {
                out.extend(unknown.map(|(_, stands)| stands));
                continue;
            };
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

fn starts_kept(text: &[char], keep: &[&str]) -> bool {
    keep.iter().any(|k| {
        let mut text = text.iter();
        !k.is_empty() && k.chars().all(|c| text.next() == Some(&c))
    })
}

/// What may stand before a path, besides whitespace: punctuation, markdown marks and dashes and
/// quotes of typography.
const OPENS: &str = "\"'`([{<=,;:*_>|—“”‘’";

/// What stays outside a path that ends in it.
const CLOSES: &str = ".,;:!?)]}*_—“”‘’";

/// How many words ahead a folder name with spaces is looked for.
const REACH: usize = 5;

/// Whether a path ends before `c`.
fn ends_path(c: char) -> bool {
    c.is_whitespace() || "\"'`<>|".contains(c)
}

/// How an absolute path begins.
struct Start {
    /// Where its names begin.
    body: usize,
    /// Its names that are not folders: a share's server.
    hosts: usize,
    /// How many names it has at least.
    names: usize,
    /// Its names may hold spaces.
    spaced: bool,
    /// A drive letter, whose names are spelled in any case.
    drive: bool,
}

/// The drive, share or Unix path that begins at `at`, on every platform the same.
fn path_start(chars: &[char], at: usize) -> Option<Start> {
    let first = *chars.get(at)?;
    let before = at.checked_sub(1).map(|i| chars[i]);
    let opens = before.is_none_or(|c| c.is_whitespace() || OPENS.contains(c));
    let separator = |i: usize| chars.get(i).is_some_and(|c| is_separator(*c));
    let run = |from: usize, take: fn(char) -> bool| {
        let rest = chars.get(from..).unwrap_or_default();
        rest.iter().take_while(|c| take(**c)).count()
    };

    if first.is_ascii_alphabetic() && chars.get(at + 1) == Some(&':') && separator(at + 2) {
        let after = before == Some('/') || chars[..at].ends_with(&['\\', '\\', '?', '\\']);
        return (opens || after).then_some(Start {
            body: at + 2,
            hosts: 0,
            names: 1,
            spaced: true,
            drive: true,
        });
    }
    if !opens {
        return None;
    }
    if first == '\\' && chars.get(at + 1) == Some(&'\\') {
        let mut server = at + run(at, is_separator);
        if chars.get(server) == Some(&'?') {
            server += 1 + run(server + 1, is_separator);
            if !chars.get(server..)?.starts_with(&['U', 'N', 'C']) || !separator(server + 3) {
                return None;
            }
            server += 3 + run(server + 3, is_separator);
        }
        let name = run(server, |c| is_name(c) || c == '$');
        let share = server + name + run(server + name, is_separator);
        let shared = share > server + name && chars.get(share).is_some_and(|c| !ends_path(*c));
        return (name > 0 && shared).then_some(Start {
            body: server,
            hosts: 1,
            names: 2,
            spaced: true,
            drive: false,
        });
    }
    if first == '/' {
        let slashes = run(at, is_separator);
        let mut name = at + slashes;
        let mut folder: String = chars[name..]
            .iter()
            .take_while(|c| !is_separator(**c) && !ends_path(**c))
            .collect();
        // `/c/` and `/mnt/c/` are a drive as a Unix shell writes it; `://c/` is a web address.
        if folder == "mnt" {
            let below = name + folder.len() + run(name + folder.len(), is_separator);
            if chars.get(below).is_some_and(char::is_ascii_alphabetic) && separator(below + 1) {
                name = below;
                folder = chars[below].to_string();
            }
        }
        let letter = folder.len() == 1 && folder.chars().all(|c| c.is_ascii_alphabetic());
        if letter && separator(name + 1) && !(before == Some(':') && slashes == 2) {
            return Some(Start {
                body: name + 1,
                hosts: 0,
                names: 1,
                spaced: true,
                drive: true,
            });
        }
        let spaced = match folder.as_str() {
            "Users" | "Volumes" | "Library" | "Applications" => true,
            "home" | "root" | "var" | "tmp" | "private" | "etc" | "opt" | "usr" | "srv" | "mnt"
            | "media" | "data" | "workspaces" | "nix" => false,
            _ => return None,
        };
        return Some(Start {
            body: at,
            hosts: 0,
            names: 2,
            spaced,
            drive: false,
        });
    }
    None
}

/// The absolute path of no folder Kiln knows that begins at `at`: how many characters it is, and
/// what stands for it, its last name or `~` for a home folder.
fn unknown_path(chars: &[char], at: usize) -> Option<(usize, String)> {
    let start = path_start(chars, at)?;
    let word_end = |from: usize| {
        let rest = chars[from..].iter().take_while(|c| !ends_path(**c));
        from + rest.count()
    };
    // Where the path goes on to: the end of a word on the same line that has a separator, with
    // no web address and no other path before it.
    let goes_on = |mut last: usize| {
        for _ in 0..REACH {
            let next = last + chars[last..].iter().take_while(|c| **c == ' ').count();
            let after = word_end(next);
            let word = &chars[next..after];
            let opening = word.iter().take_while(|c| OPENS.contains(**c)).count();
            if next == last
                || word.windows(3).any(|w| w == [':', '/', '/'])
                || path_start(chars, next + opening).is_some()
            {
                break;
            }
            if word.iter().any(|c| is_separator(*c)) {
                return Some(after);
            }
            last = after;
        }
        None
    };
    let mut end = word_end(start.body);
    while let Some(on) = goes_on(end).filter(|_| start.spaced) {
        end = on;
    }
    while end > start.body && CLOSES.contains(chars[end - 1]) {
        end -= 1;
    }
    let text: String = chars[start.body..end].iter().collect();
    let names: Vec<&str> = text.split(is_separator).filter(|n| !n.is_empty()).collect();
    if names.len() < start.names {
        return None;
    }
    let is_home = |folder: &str| {
        ["Users", "home"]
            .iter()
            .any(|h| folder == *h || (start.drive && folder.eq_ignore_ascii_case(h)))
    };
    let stands = match names.get(start.hosts..) {
        Some([folder, _]) if is_home(folder) => "~",
        _ => names.last()?,
    };
    Some((end - at, stands.to_owned()))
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

    #[test]
    fn an_unknown_absolute_path_keeps_only_its_name() {
        let roots = Roots::new(Vec::new(), None);
        for (text, told) in [
            (r"read C:\Clients\Acme\plan.md now", "read plan.md now"),
            (r"in \\nas\finance\2026\q4.xlsx.", "in q4.xlsx."),
            ("see /Users/ana/Secret/notes.txt:12", "see notes.txt:12"),
            ("at /srv/acme/db.sql, then", "at db.sql, then"),
            ("cd /home/bo", "cd ~"),
            (r"C:\Users\Ana Maria\x\a.txt", "a.txt"),
            (r"C:\Program Files\Tool\run.exe -v", "run.exe -v"),
            ("file:///C:/Clients/a.html", "file:///a.html"),
        ] {
            assert_eq!(roots.scrub(text, &[]), told, "{text}");
        }
    }

    #[test]
    fn a_path_in_markdown_or_typography_keeps_only_its_name() {
        let roots = Roots::new(Vec::new(), None);
        for (text, told) in [
            (r"**C:\Clients\Acme\p.md**", "**p.md**"),
            ("*/home/bo/x*", "*x*"),
            (r"“C:\Clients\x”", "“x”"),
            (r"‘C:\Clients\x’", "‘x’"),
            (r"—C:\Clients\x", "—x"),
            (r"_C:\Clients\x_", "_x_"),
            (">/srv/acme/x", ">x"),
            ("|/srv/acme/x|", "|x|"),
        ] {
            assert_eq!(roots.scrub(text, &[]), told, "{text}");
        }
    }

    #[test]
    fn a_drive_written_as_a_folder_keeps_only_its_name() {
        let roots = Roots::new(Vec::new(), None);
        for (text, told) in [
            ("/c/Users/bob/proj/a.rs", "a.rs"),
            ("/mnt/c/Users/bob", "~"),
        ] {
            assert_eq!(roots.scrub(text, &[]), told, "{text}");
        }
    }

    #[test]
    fn folders_with_several_spaces_leave_and_a_url_stays() {
        let roots = Roots::new(Vec::new(), None);
        for (text, told) in [
            (r"C:\Clients\Big Acme Corp\x.txt", "x.txt"),
            (r"C:\Users\x\OneDrive - Acme Ltd\x.txt", "x.txt"),
            (r"C:\Program Files (x86)\Acme\x.txt", "x.txt"),
            (
                r"C:\a\b.txt https://example.com/z",
                "b.txt https://example.com/z",
            ),
        ] {
            assert_eq!(roots.scrub(text, &[]), told, "{text}");
        }
    }

    #[test]
    fn what_is_not_a_folder_stays() {
        let roots = Roots::new(Vec::new(), None);
        for text in [
            "https://example.com/home/a/b",
            "GET /api/cards/1",
            "run /help",
            "src/app/main.rs",
            "a // b",
            "~/notes/x",
            r"match \d+",
        ] {
            assert_eq!(roots.scrub(text, &[]), text);
        }
    }

    #[test]
    fn a_command_asked_about_keeps_its_paths() {
        let roots = Roots::new(Vec::new(), None);
        assert_eq!(
            roots.scrub(
                "Run rm /home/bo/x.txt in /home/bo/proj/y",
                &["rm /home/bo/x.txt"]
            ),
            "Run rm /home/bo/x.txt in y"
        );
        assert_eq!(
            roots.scrub(r"in C:\a\b ./run.sh x", &["./run.sh x"]),
            "in b ./run.sh x"
        );
    }
}
