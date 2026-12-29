//! The warnings the user chose not to see again: command patterns such as `git checkout *`, and
//! the same-file warning. Kept in `settings.toml` (`docs/FORMATS.md`, "settings.toml").

use serde::{Deserialize, Serialize};

use crate::shellcmd::program;
use crate::warnings::GIT_VALUED;

/// Why [`check`] refuses a pattern.
pub const NO_PROGRAM: &str = "Start with the name of a program";

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HiddenWarnings {
    /// Command patterns: `*` stands for zero or more words.
    pub patterns: Vec<String>,
    /// The same-file warning, for all files.
    pub same_file: bool,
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
}

/// The words of a pattern; double quotes hold one with spaces together.
fn tokens(pattern: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = None::<String>;
    let mut quoted = false;
    for c in pattern.chars() {
        if c == '"' {
            quoted = !quoted;
            word.get_or_insert_default();
        } else if c.is_whitespace() && !quoted {
            out.extend(word.take());
        } else {
            word.get_or_insert_default().push(c);
        }
    }
    out.extend(word);
    out
}

/// `pattern` trimmed, or why it cannot be saved.
pub fn check(pattern: &str) -> Result<&str, &'static str> {
    match tokens(pattern).first() {
        Some(first) if !first.is_empty() && !first.contains('*') && !first.starts_with('-') => {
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

fn glob(pattern: &[String], words: &[String]) -> bool {
    match pattern.split_first() {
        None => words.is_empty(),
        Some((first, rest)) if first == "*" => (0..=words.len()).any(|at| glob(rest, &words[at..])),
        Some((first, rest)) => words
            .split_first()
            .is_some_and(|(word, more)| word == first && glob(rest, more)),
    }
}

/// Whether `pattern` matches the words of one part of a command, as run or without the options
/// before the subcommand.
pub fn matches(pattern: &str, words: &[String]) -> bool {
    if check(pattern).is_err() {
        return false;
    }
    let pattern = named(tokens(pattern));
    let run = named(words.to_vec());
    let bare = git_subcommand(&run).map(|at| [&run[..1], &run[at..]].concat());
    glob(&pattern, &run) || bare.is_some_and(|bare| glob(&pattern, &bare))
}

/// The pattern offered for a command: program, subcommand and `*`, else the command as run.
pub fn propose(words: &[String]) -> String {
    if let Some(at) = git_subcommand(words) {
        return format!("git {} *", words[at]);
    }
    let quoted = |w: &String| match w.is_empty() || w.contains(char::is_whitespace) {
        true => format!("\"{w}\""),
        false => w.clone(),
    };
    words.iter().map(quoted).collect::<Vec<_>>().join(" ")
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
    fn a_chained_command_keeps_the_parts_no_pattern_matches() {
        let hidden = HiddenWarnings {
            patterns: vec!["git checkout *".into()],
            same_file: false,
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
