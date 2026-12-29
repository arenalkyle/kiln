//! The warnings the user chose not to see again: command patterns such as `git checkout *`, and
//! the same-file warning. Kept in `settings.toml` (`docs/FORMATS.md`, "settings.toml").

use serde::{Deserialize, Serialize};

use crate::shellcmd::program;
use crate::warnings::{GIT_VALUED, after_xargs};

/// Why [`check`] refuses a pattern.
pub const NO_PROGRAM: &str = "Start with the name of a program";

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HiddenWarnings {
    /// Command patterns: `*` stands for zero or more words.
    pub patterns: Vec<String>,
    /// The same-file warning, for all files.
    pub same_file: bool,
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl HiddenWarnings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Whether the warning about one part of a command, given as its words, is hidden. The
    /// same-file warning has no words.
    pub fn hides(&self, words: &[String]) -> bool {
        if words.is_empty() {
            return self.same_file;
        }
        self.patterns.iter().any(|p| matches(p, words))
    }

    /// `self` with what was changed from `before` to `after`: what others changed meanwhile
    /// stays.
    pub fn with_changes(&self, before: &Self, after: &Self) -> Self {
        let mut out = self.clone();
        out.patterns
            .retain(|p| after.patterns.contains(p) || !before.patterns.contains(p));
        for pattern in &after.patterns {
            if !before.patterns.contains(pattern) && !out.patterns.contains(pattern) {
                out.patterns.push(pattern.clone());
            }
        }
        if after.same_file != before.same_file {
            out.same_file = after.same_file;
        }
        out
    }
}

/// The characters a one-line field drops, and how a pattern writes each.
const DROPPED: [(char, char); 3] = [('\n', '␊'), ('\r', '␍'), ('\t', '␉')];

/// The words of a pattern, `None` for the wildcard `*`. Double quotes hold a word with spaces
/// together, `\"` is a quote itself and `\*` a star itself; any other backslash is as written.
/// `␊`, `␍` and `␉` are a line feed, a carriage return and a tab.
fn tokens(pattern: &str) -> Vec<Option<String>> {
    let mut out = Vec::new();
    let mut word = None::<String>;
    let mut quoted = false;
    // Backslashes not yet written: before a quote, two of them are one.
    let mut slashes = 0;
    for c in pattern.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        if c == '"' {
            let word = word.get_or_insert_default();
            word.extend(std::iter::repeat_n('\\', slashes / 2));
            if slashes % 2 == 1 {
                word.push('"');
            } else {
                quoted = !quoted;
            }
        } else {
            if slashes > 0 {
                word.get_or_insert_default()
                    .extend(std::iter::repeat_n('\\', slashes));
            }
            if c.is_whitespace() && !quoted {
                out.extend(word.take());
            } else {
                let c = DROPPED.iter().find(|d| d.1 == c).map_or(c, |d| d.0);
                word.get_or_insert_default().push(c);
            }
        }
        slashes = 0;
    }
    if slashes > 0 {
        word.get_or_insert_default()
            .extend(std::iter::repeat_n('\\', slashes));
    }
    out.extend(word);
    out.into_iter()
        .map(|word| match word.as_str() {
            "*" => None,
            _ if is_star(&word) => Some(word[1..].to_owned()),
            _ => Some(word),
        })
        .collect()
}

/// Whether `word` is a `*`, with or without backslashes before it.
fn is_star(word: &str) -> bool {
    word.trim_start_matches('\\') == "*"
}

/// `word` as a pattern writes it, so that [`tokens`] reads it back.
fn written(word: &str) -> String {
    let spaced = word.is_empty() || word.contains(char::is_whitespace);
    let mut out = String::new();
    let mut slashes = 0;
    for c in word.chars() {
        if c == '"' {
            out.extend(std::iter::repeat_n('\\', slashes + 1));
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        out.push(DROPPED.iter().find(|d| d.0 == c).map_or(c, |d| d.1));
    }
    if spaced {
        out.extend(std::iter::repeat_n('\\', slashes));
        out = format!("\"{out}\"");
    } else if is_star(&out) {
        out.insert(0, '\\');
    }
    out
}

/// `pattern` trimmed, or why it cannot be saved.
pub fn check(pattern: &str) -> Result<&str, &'static str> {
    match tokens(pattern).first() {
        Some(Some(first))
            if !first.is_empty() && !first.contains('*') && !first.starts_with('-') =>
        {
            Ok(pattern.trim())
        }
        _ => Err(NO_PROGRAM),
    }
}

/// `words` with the program as its bare name.
fn named(mut words: Vec<String>) -> Vec<String> {
    if let Some(first) = words.first_mut() {
        *first = program(first);
    }
    words
}

/// Where git's subcommand is in `words`, past the options before it.
fn git_subcommand(words: &[String]) -> Option<usize> {
    if program(words.first()?) != "git" {
        return None;
    }
    let mut at = 1;
    while let Some(word) = words.get(at) {
        if !word.starts_with('-') {
            return Some(at);
        }
        at += if GIT_VALUED.contains(&word.as_str()) {
            2
        } else {
            1
        };
    }
    None
}

/// The command `xargs` runs, when `words` are those of a warning about it: the pipeline that
/// feeds it, then `xargs` and its command.
fn fed(words: &[String]) -> Option<&[String]> {
    let (name, args) = words.rsplit(|w| w == "|").next()?.split_first()?;
    (program(name) == "xargs").then(|| after_xargs(args))
}

fn glob(pattern: &[Option<String>], words: &[String]) -> bool {
    match pattern.split_first() {
        None => words.is_empty(),
        Some((None, rest)) => (0..=words.len()).any(|at| glob(rest, &words[at..])),
        Some((Some(first), rest)) => words
            .split_first()
            .is_some_and(|(word, more)| word == first && glob(rest, more)),
    }
}

/// Whether `pattern` matches the words of one part of a command, as run or without the options
/// before the subcommand. For what `xargs` runs, a pattern with neither `|` nor `xargs` first is
/// matched against that command alone; any other against the whole pipeline.
pub fn matches(pattern: &str, words: &[String]) -> bool {
    if check(pattern).is_err() {
        return false;
    }
    let mut pattern = tokens(pattern);
    if let Some(Some(first)) = pattern.first_mut() {
        *first = program(first);
    }
    let whole = pattern.iter().any(|w| w.as_deref() == Some("|"))
        || pattern
            .first()
            .is_some_and(|w| w.as_deref() == Some("xargs"));
    let words = fed(words).filter(|_| !whole).unwrap_or(words);
    let run = named(words.to_vec());
    let bare = git_subcommand(&run).map(|at| [&run[..1], &run[at..]].concat());
    glob(&pattern, &run) || bare.is_some_and(|bare| glob(&pattern, &bare))
}

/// The pattern offered for a command: program, subcommand and `*`, else the command as run.
pub fn propose(words: &[String]) -> String {
    let run = fed(words).unwrap_or(words);
    if let Some(at) = git_subcommand(run) {
        return format!("git {} *", written(&run[at]));
    }
    words
        .iter()
        .map(|w| written(w))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shellcmd::{Shell, parts};
    use crate::warnings::destructive;

    fn words(command: &str) -> Vec<String> {
        parts(command, Shell::Posix).remove(0).words
    }

    #[test]
    fn a_command_is_proposed_as_program_subcommand_and_star_else_as_run() {
        assert_eq!(propose(&words("git checkout main")), "git checkout *");
        assert_eq!(propose(&words("git -C dir checkout .")), "git checkout *");
        assert_eq!(propose(&words("rm -rf build")), "rm -rf build");
        let spaced = words("rm -rf 'my dir'");
        assert!(matches(&propose(&spaced), &spaced));
    }

    #[test]
    fn every_proposal_matches_its_own_words() {
        for command in [
            r#"psql -c 'DROP TABLE "users"'"#,
            r#"rm -rf '"q'"#,
            r#"rm -rf 'a\"b c'"#,
            r"rm -rf 'C:\Users\me\build'",
            r"rm -rf 'C:\my dir\'",
            r"rm -rf 'C:\tmp\'",
            r"rm -rf '\\server\share'",
            r"rm -rf 'C:\tmp\*'",
            r"rm -rf '\*' x",
            "rm -rf '' build",
        ] {
            let words = words(command);
            let pattern = propose(&words);
            assert!(matches(&pattern, &words), "{command} -> {pattern}");
        }
    }

    /// The words patterns match, for the command that destroys in a pipeline.
    fn fed(command: &str) -> Vec<String> {
        let parts = parts(command, Shell::Posix);
        (0..parts.len())
            .find_map(|at| destructive(&parts, at, "/repo", Shell::Posix))
            .expect("a warning")
            .words
    }

    #[test]
    fn accepting_what_xargs_was_fed_never_hides_another_listing() {
        for (first, second) in [
            ("ls build | xargs rm -rf", "ls -d /* | xargs rm -rf"),
            ("ls build | xargs rm -rf", "ls src | xargs rm -rf"),
            ("ls build | xargs rm -rf", "xargs -a list rm -rf"),
            ("xargs -a list rm -rf", "ls -d /* | xargs rm -rf"),
            (
                "git ls-files x | xargs rm -rf",
                "git ls-files | xargs rm -rf",
            ),
        ] {
            let pattern = propose(&fed(first));
            assert!(matches(&pattern, &fed(first)), "{first} -> {pattern}");
            assert!(!matches(&pattern, &fed(second)), "{second} -> {pattern}");
        }
        assert_eq!(
            propose(&fed("echo main | xargs git reset --hard")),
            "git reset *"
        );
    }

    #[test]
    fn a_pattern_without_a_pipe_still_matches_what_xargs_runs() {
        let piped = fed("ls build | xargs rm -rf");
        assert!(matches("rm -rf", &piped));
        assert!(matches("rm -rf *", &piped));
        assert!(!matches("ls *", &piped));
        assert!(!matches("git clean *", &fed("git clean -n | xargs rm -rf")));
    }

    #[test]
    fn a_star_in_a_command_is_proposed_as_itself() {
        let pattern = propose(&words("rm -rf '*'"));
        assert_eq!(pattern, r"rm -rf \*");
        assert!(matches(&pattern, &words("rm -rf '*'")));
        for other in ["rm -rf /", "rm -rf '~'"] {
            assert!(!matches(&pattern, &words(other)), "{other}");
        }
    }

    #[test]
    fn a_pattern_without_a_program_is_refused_and_matches_nothing() {
        for pattern in ["", "  ", "*", "* checkout", "-rf", "\"\""] {
            assert_eq!(check(pattern), Err(NO_PROGRAM), "{pattern:?}");
            assert!(!matches(pattern, &words("git checkout .")), "{pattern:?}");
        }
        assert_eq!(check(" git checkout * "), Ok("git checkout *"));
    }

    #[test]
    fn a_pattern_matches_whole_words_and_skips_options_before_the_subcommand() {
        let hit = |p, c| matches(p, &words(c));
        assert!(hit("git checkout *", "git checkout main"));
        assert!(hit("git checkout *", "git checkout"));
        assert!(hit("git checkout *", "git -C dir checkout ."));
        assert!(hit("git checkout *", "/usr/bin/git.exe -c a=b checkout ."));
        assert!(hit("git -C dir checkout *", "git -C dir checkout ."));
        assert!(!hit("git -C dir checkout *", "git checkout ."));
        assert!(!hit("git check *", "git checkout main"));
        assert!(!hit("git checkout *", "git switch main"));
        assert!(!hit("rm -rf build", "rm -rf build src"));
    }

    #[test]
    fn only_the_changes_made_are_applied_and_unknown_keys_stay() {
        let read: HiddenWarnings = toml::from_str("future = 1").unwrap();
        assert!(!read.is_default());
        assert!(toml::to_string(&read).unwrap().contains("future = 1"));

        let of = |patterns: &[&str]| HiddenWarnings {
            patterns: patterns.iter().map(|p| (*p).to_owned()).collect(),
            ..read.clone()
        };
        let disk = HiddenWarnings {
            same_file: true,
            ..of(&["kept", "added elsewhere", "dropped here"])
        };
        let before = of(&["kept", "dropped here", "dropped elsewhere"]);
        let after = of(&["kept", "dropped elsewhere", "added here"]);
        let merged = disk.with_changes(&before, &after);
        assert_eq!(merged.patterns, ["kept", "added elsewhere", "added here"]);
        assert!(merged.same_file);
        assert_eq!(merged.extra, read.extra);
    }

    #[test]
    fn a_chained_command_keeps_the_parts_no_pattern_matches() {
        let hidden = HiddenWarnings {
            patterns: vec!["git checkout *".into()],
            ..HiddenWarnings::default()
        };
        let shown = |command: &str| {
            let parts = parts(command, Shell::Posix);
            (0..parts.len())
                .filter_map(|i| destructive(&parts, i, "/nowhere", Shell::Posix))
                .filter(|found| !hidden.hides(&found.words))
                .map(|found| found.command)
                .collect::<Vec<_>>()
        };
        assert_eq!(shown("git checkout main"), [""; 0]);
        assert_eq!(shown("git checkout . && rm -rf y"), ["rm -rf y"]);
        assert_eq!(shown("git checkout x && rm -rf y"), ["rm -rf y"]);
        assert_eq!(shown("ls | xargs rm -rf"), ["xargs rm -rf"]);
        assert!(matches("rm *", &words("rm -rf y")));
        assert!(!hidden.hides(&[]));
    }
}
