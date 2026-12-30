//! The warnings the user chose not to see again: command patterns such as `git checkout *`, and
//! the same-file warning. Kept in `settings.toml` (`docs/FORMATS.md`, "settings.toml").

use serde::{Deserialize, Serialize};

use crate::shellcmd::{Shell, parts, program};
use crate::warnings::{FILE_DELETERS, GIT_VALUED, plain_deletion};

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
    // An apostrophe is quoted too: a shell would read a bare one as an open quote.
    let held = word.is_empty() || word.contains('\'') || word.contains(char::is_whitespace);
    let mut out = String::new();
    let mut slashes = 0;
    for c in word.chars() {
        if c == '"' {
            out.extend(std::iter::repeat_n('\\', slashes + 1));
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        out.push(dropped_as_symbol(c));
    }
    if held {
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
        // `*.sh` or `f=*.log;` start a whole command as run; only a `*` alone is no program.
        Some(Some(first)) if !first.is_empty() && !is_star(first) && !first.starts_with('-') => {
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

/// The words kept for a command hidden only as a whole: an empty word, which no program is,
/// then the whole command as run.
pub(crate) fn piped_words(command: &str) -> Vec<String> {
    vec![String::new(), command.to_owned()]
}

fn whole_command(words: &[String]) -> Option<&str> {
    match words {
        [mark, command] if mark.is_empty() => Some(command),
        _ => None,
    }
}

/// Whether `words` are those of a command hidden only as a whole.
pub fn is_piped(words: &[String]) -> bool {
    whole_command(words).is_some()
}

/// The pattern for a whole command: as run, with what a field drops and a lone `*` written out.
fn written_command(command: &str) -> String {
    command
        .trim()
        .split_inclusive(char::is_whitespace)
        .flat_map(|chunk| {
            let star = is_star(chunk.trim_end()).then_some('\\');
            star.into_iter().chain(chunk.chars())
        })
        .map(dropped_as_symbol)
        .collect()
}

fn dropped_as_symbol(c: char) -> char {
    DROPPED.iter().find(|d| d.0 == c).map_or(c, |d| d.1)
}

/// A saved `pattern` as a one-line field can hold it, with the same meaning: in quotes a line
/// break or tab becomes its symbol, between words a space.
pub fn shown(pattern: &str) -> String {
    let mut quoted = false;
    let mut slashes = 0;
    pattern
        .chars()
        .map(|c| {
            if c == '"' && slashes % 2 == 0 {
                quoted = !quoted;
            }
            slashes = if c == '\\' { slashes + 1 } else { 0 };
            match dropped_as_symbol(c) {
                symbol if symbol != c && !quoted => ' ',
                symbol => symbol,
            }
        })
        .collect()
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

fn deletes_files(words: &[String]) -> bool {
    words
        .first()
        .is_some_and(|w| FILE_DELETERS.contains(&program(w).as_str()))
}

/// Whether the quotes of `pattern` read one way only: each is closed, and no empty pair (`""`
/// or `''`) touches another character, which shells and patterns read differently.
fn quoting_is_clear(pattern: &str) -> bool {
    let chars: Vec<char> = pattern.chars().collect();
    let blank = |at: Option<usize>| {
        at.and_then(|at| chars.get(at))
            .is_none_or(|c| c.is_whitespace())
    };
    // The quote a shell is inside, and whether a pattern, which knows only `"`, is inside one.
    let mut quote = None;
    let mut grouped = false;
    let mut slashes = 0;
    for (at, &c) in chars.iter().enumerate() {
        if c == '\'' || c == '"' && slashes % 2 == 0 {
            // Between double quotes an apostrophe is text.
            let text = c == '\'' && quote == Some('"');
            let pair = chars.get(at + 1) == Some(&c);
            let alone = quote.is_none() && blank(at.checked_sub(1)) && blank(Some(at + 2));
            if pair && !text && !alone {
                return false;
            }
            grouped ^= c == '"';
            match quote {
                None => quote = Some(c),
                Some(open) if open == c => quote = None,
                _ => {}
            }
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
    }
    quote.is_none() && !grouped
}

/// Whether a shell reads `pattern` as one plain deletion, so that its words mean what a
/// command's words do. A `*` on its own is the typed wildcard. `'` and `\"` are text to a
/// pattern, so they are no quotes here.
fn is_plain_deletion(pattern: &str) -> bool {
    if !quoting_is_clear(pattern) {
        return false;
    }
    let kept: Vec<&str> = pattern.split(' ').filter(|w| *w != "*").collect();
    let starred = kept.len() < pattern.split(' ').count();
    let mut text = String::new();
    let mut slashes = 0;
    for c in kept.join(" ").chars() {
        // After an odd number of backslashes a quote is one of the word's characters.
        if c == '"' && slashes % 2 == 1 {
            text.pop();
            text.push('x');
        } else if c == '\'' {
            text.push('x');
        } else {
            text.push(DROPPED.iter().find(|d| d.1 == c).map_or(c, |d| d.0));
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
    }
    [Shell::Posix, Shell::PowerShell].into_iter().any(|shell| {
        matches!(parts(&text, shell).as_slice(),
            [part] if plain_deletion(&part.words, part.unclear, starred))
    })
}

/// Whether `pattern` matches the words of one part of a command, as run or without the options
/// before the subcommand. Words kept whole are matched only by the whole command, and a file
/// deletion's words only by a pattern that is itself a plain deletion.
pub fn matches(pattern: &str, words: &[String]) -> bool {
    let Ok(trimmed) = check(pattern) else {
        return false;
    };
    if let Some(command) = whole_command(words) {
        return trimmed == written_command(command);
    }
    // Read as words, empty quotes vanish and a wildcard widens: any other pattern of a deletion
    // hides its own whole command only.
    if deletes_files(words) && !is_plain_deletion(trimmed) {
        return false;
    }
    let mut pattern = tokens(pattern);
    if let Some(Some(first)) = pattern.first_mut() {
        *first = program(first);
    }
    let run = named(words.to_vec());
    let bare = git_subcommand(&run).map(|at| [&run[..1], &run[at..]].concat());
    glob(&pattern, &run) || bare.is_some_and(|bare| glob(&pattern, &bare))
}

/// The pattern offered for a command: program, subcommand and `*`, else the command as run.
/// For words kept whole, the whole command.
pub fn propose(words: &[String]) -> String {
    if let Some(command) = whole_command(words) {
        return written_command(command);
    }
    if let Some(at) = git_subcommand(words) {
        return format!("git {} *", written(&words[at]));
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
            r#"rm -rf "it's""#,
            r#"rm -rf "a''b""#,
            r#"rm -rf 'a""b'"#,
            r#"rm -rf '"' """#,
        ] {
            let words = words(command);
            let pattern = propose(&words);
            assert!(matches(&pattern, &words), "{command} -> {pattern}");
        }
        for (first, second, shell) in LOOKALIKES {
            for command in [first, second] {
                let words = warned_in(command, shell);
                let pattern = propose(&words);
                assert!(matches(&pattern, &words), "{command} -> {pattern}");
            }
        }
    }

    /// The words patterns match, for the command in `command` that destroys.
    fn warned_in(command: &str, shell: Shell) -> Vec<String> {
        let parts = parts(command, shell);
        let found = (0..parts.len()).find_map(|at| destructive(&parts, at, "/repo", shell));
        found.expect(command).words_for(command)
    }

    fn warned(command: &str) -> Vec<String> {
        warned_in(command, Shell::Posix)
    }

    /// Accepting the offer for `first` hides it again, and not `second`.
    fn hides_only_itself(first: &str, second: &str, shell: Shell) {
        let pattern = propose(&warned_in(first, shell));
        assert!(check(&pattern).is_ok(), "{pattern}");
        assert!(
            matches(&pattern, &warned_in(first, shell)),
            "{first} -> {pattern}"
        );
        assert!(
            !matches(&pattern, &warned_in(second, shell)),
            "{second} -> {pattern}"
        );
    }

    #[test]
    fn a_piped_deletion_is_hidden_by_its_whole_command_only() {
        for (first, second) in [
            ("ls build | xargs rm -rf", "ls -d /* | xargs rm -rf"),
            ("ls build | xargs rm -rf", "ls -d /tmp | xargs rm -rf"),
            (
                "for f in a b; do echo $f; done | xargs rm -rf",
                "for f in /*; do echo $f; done | xargs rm -rf",
            ),
            ("(ls a; ls b) | xargs rm -rf", "(ls /; ls b) | xargs rm -rf"),
            (
                "sh -c 'ls a; ls b' | xargs rm -rf",
                "sh -c 'ls /; ls b' | xargs rm -rf",
            ),
            (
                "ls a | sh -c 'cd x; xargs rm -rf'",
                "ls / | sh -c 'cd x; xargs rm -rf'",
            ),
            ("ls a | (cd x; xargs rm -rf)", "ls / | (cd x; xargs rm -rf)"),
            (
                "ls a | while read f; do rm -rf \"$f\"; done",
                "ls / | while read f; do rm -rf \"$f\"; done",
            ),
            (
                "git ls-files x | xargs rm -rf",
                "git -C /other ls-files x | xargs rm -rf",
            ),
            ("ls * | xargs rm -rf", "ls src | xargs rm -rf"),
        ] {
            hides_only_itself(first, second, Shell::Posix);
        }
        for end in [
            "| Remove-Item -Recurse -Force",
            "| ri -Recurse",
            "| % { Remove-Item -Recurse $_ }",
        ] {
            hides_only_itself(
                &format!("Get-ChildItem a -Recurse {end}"),
                &format!("Get-ChildItem C:\\ -Recurse {end}"),
                Shell::PowerShell,
            );
        }
    }

    const LOOKALIKES: [(&str, &str, Shell); 65] = {
        use Shell::{Posix, PowerShell};
        [
            (r#"rm -rf "my dir"/*"#, r#"rm -rf "my dir/*""#, Posix),
            (r"rm -rf my\ dir/*", r#"rm -rf "my dir/*""#, Posix),
            (r#"rm -rf ~/"my dir""#, r#"rm -rf "~/my dir""#, Posix),
            ("rm -rf $HOME/'my dir'", "rm -rf '$HOME/my dir'", Posix),
            (
                r#"Remove-Item -Recurse "C:\my dir"\*"#,
                r#"Remove-Item -Recurse "C:\my dir\*""#,
                PowerShell,
            ),
            (r#"rm -rf "{a,b}""#, "rm -rf {a,b}", Posix),
            (
                "Remove-Item -Recurse 'a,b'",
                "Remove-Item -Recurse a,b",
                PowerShell,
            ),
            ("rm -rf ''~", "rm -rf ~", Posix),
            ("rm -rf ~''", "rm -rf ~", Posix),
            (r"rm -rf \\*", r"rm -rf \*", Posix),
            (r#"rm -rf "/srv/*""#, "rm -rf /srv/*", Posix),
            (
                "Remove-Item -Recurse 'it''s'",
                "Remove-Item -Recurse its",
                PowerShell,
            ),
            (
                "cmd /c rd /s \"C:\\a b\"",
                "cmd /c rd /s C:\\a b",
                PowerShell,
            ),
            // Variables and relative wildcards name other files elsewhere.
            ("cd a; rm -rf ./*", "cd /; rm -rf ./*", Posix),
            ("rm -rf *", "cd /; rm -rf *", Posix),
            ("cd a; rm -rf *", "cd /; rm -rf *", Posix),
            ("f=a; rm -rf $f", "f=/; rm -rf $f", Posix),
            ("cd a; rm -rf src/*.o", "cd /; rm -rf src/*.o", Posix),
            (
                "for f in a; do rm -rf $f; done",
                "for f in /; do rm -rf $f; done",
                Posix,
            ),
            (
                "$d='a'; Remove-Item -Recurse $d",
                "$d='/'; Remove-Item -Recurse $d",
                PowerShell,
            ),
            // Quotes that vanish from a pattern, and paths relative to where it is run.
            (r#"rm -rf ""*"#, "rm -rf /", Posix),
            (r#"rm -rf ""*"#, "rm -rf ~", Posix),
            (r#"rm -rf ""*"#, "rm -rf src", Posix),
            (r#"rm -rf *"""#, "rm -rf /", Posix),
            (r#"rm -rf *"""#, "rm -rf ~", Posix),
            (r#"rm -rf *"""#, "rm -rf src", Posix),
            (r#"rm -rf ""~"#, "rm -rf ~", Posix),
            (r#"rm -rf ~"""#, "rm -rf ~", Posix),
            (r#"rm -rf ""~/src"#, "rm -rf ~/src", Posix),
            (r#"rm -rf ~""/src"#, "rm -rf ~/src", Posix),
            (r#"rm -rf s""*"#, "rm -rf src", Posix),
            (
                r#"Remove-Item -Recurse ""~"#,
                "Remove-Item -Recurse ~",
                PowerShell,
            ),
            ("rm -rf ''*", "rm -rf /", Posix),
            ("rm -rf ''*", "rm -rf ~", Posix),
            ("rm -rf ''*", "rm -rf src", Posix),
            ("rm -rf *''", "rm -rf /", Posix),
            ("rm -rf *''", "rm -rf ~", Posix),
            ("rm -rf *''", "rm -rf src", Posix),
            ("rm -rf ''~/src", "rm -rf ~/src", Posix),
            ("rm -rf ~''/src", "rm -rf ~/src", Posix),
            ("rm -rf s''*", "rm -rf src", Posix),
            (
                "Remove-Item -Recurse ''~",
                "Remove-Item -Recurse ~",
                PowerShell,
            ),
            ("find . -delete", "cd /; find . -delete", Posix),
            ("cd build; find . -delete", "cd /; find . -delete", Posix),
            ("find -delete", "cd /; find -delete", Posix),
            ("cd build; find -delete", "cd /; find -delete", Posix),
            ("find ./ -delete", "cd /; find ./ -delete", Posix),
            ("cd build; find ./ -delete", "cd /; find ./ -delete", Posix),
            ("rm -rf .", "cd /; rm -rf .", Posix),
            ("cd build; rm -rf .", "cd /; rm -rf .", Posix),
            ("rm -rf ./", "cd /; rm -rf ./", Posix),
            ("cd build; rm -rf ./", "cd /; rm -rf ./", Posix),
            ("rm -rf ..", "cd /; rm -rf ..", Posix),
            ("cd build; rm -rf ..", "cd /; rm -rf ..", Posix),
            ("rm -rf ../x", "cd /; rm -rf ../x", Posix),
            ("cd build; rm -rf ../x", "cd /; rm -rf ../x", Posix),
            ("rm -rf ./src", "cd /; rm -rf ./src", Posix),
            ("cd build; rm -rf ./src", "cd /; rm -rf ./src", Posix),
            (
                "Remove-Item -Recurse .",
                "cd /; Remove-Item -Recurse .",
                PowerShell,
            ),
            // Quoting the two shells read differently, and a bare drive.
            (
                r#"Remove-Item -Recurse """/""""#,
                "Remove-Item -Recurse /",
                PowerShell,
            ),
            (r#"rm -r """/""""#, "rm -r /", PowerShell),
            (r#"rm -r """C:/""""#, "rm -r C:/", PowerShell),
            (
                r#"Remove-Item -Recurse """src""""#,
                "Remove-Item -Recurse src",
                PowerShell,
            ),
            (
                r#"Remove-Item -Recurse "a""b""#,
                "Remove-Item -Recurse ab",
                PowerShell,
            ),
            (
                "Remove-Item -Recurse C:",
                r#"cd D:\x; Remove-Item -Recurse C:"#,
                PowerShell,
            ),
        ]
    };

    #[test]
    fn a_pattern_that_is_not_a_simple_deletion_hides_only_itself() {
        use Shell::{Posix, PowerShell};
        let awkward = [
            r#"rm -rf ""*"#,
            r#"rm -rf *"""#,
            "rm -rf ''*",
            r#"rm -rf ""/*"#,
            r#"rm -rf /""*"#,
            r#"rm -rf "*""#,
            r#"rm -rf ?"""#,
            r#"rm -rf [a-z]"""#,
            r#"rm -rf $HOME"""#,
            r#"rm -rf """$d""#,
            "rm -rf ${d}",
            r#"rm -rf ~"""#,
            r#"rm -rf """~/src"#,
            "rm -rf src/*",
            "rm -rf .",
            "rm -rf ../src",
            "find . -delete",
            "find -delete",
            r#"rm -rf """src""""#,
            "rm -r '",
            "rm -rf C:",
        ];
        let dangerous = [
            "rm -rf /",
            "rm -rf ~",
            "rm -rf src",
            "rm -rf /srv",
            "rm -rf ~/src",
            "rm -rf $HOME",
            "cd /; rm -rf *",
            "cd /; rm -rf .",
            "cd /; find . -delete",
            "find / -delete",
            r#"rm -r "'""#,
        ];
        for shell in [Posix, PowerShell] {
            for pattern in awkward {
                for command in dangerous.iter().chain(&awkward) {
                    let parts = parts(command, shell);
                    let found =
                        (0..parts.len()).find_map(|at| destructive(&parts, at, "/repo", shell));
                    // PowerShell reads some of these as deleting nothing.
                    let Some(found) = found else { continue };
                    let words = found.words_for(command);
                    assert_eq!(
                        matches(pattern, &words),
                        pattern == *command && is_piped(&words),
                        "{pattern} -> {command}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_deletion_that_looks_like_another_is_hidden_by_its_own_text_only() {
        for (first, second, shell) in LOOKALIKES {
            hides_only_itself(first, second, shell);
            hides_only_itself(second, first, shell);
        }
        // The same across shells.
        let posix = warned(r#"rm -r ""\src"#);
        let other = warned_in(r"rm -r \src", Shell::PowerShell);
        assert!(!matches(&propose(&posix), &other));
        assert!(!matches(&propose(&other), &posix));
    }

    /// Words of up to three fragments, as commands and as saved patterns, in both shells.
    #[test]
    fn a_pattern_with_ambiguous_quoting_matches_no_other_text() {
        const FRAGMENTS: [&str; 12] = [
            "\"\"", "''", "\"", "'", "/", "C:", "src", "a", ".", "\\", "*", "~",
        ];
        let mut words = vec![String::new()];
        let mut from = 0;
        for _ in 0..3 {
            let to = words.len();
            for at in from..to {
                for fragment in FRAGMENTS {
                    words.push(format!("{}{fragment}", words[at]));
                }
            }
            from = to;
        }
        // The empty word, and the typed wildcard.
        words.retain(|w| !w.is_empty() && w != "*");
        let mut deleted = std::collections::HashMap::<Vec<String>, Vec<String>>::new();
        let mut patterns = Vec::new();
        for (name, shell) in [
            ("rm -r", Shell::Posix),
            ("Remove-Item -Recurse", Shell::PowerShell),
        ] {
            for word in &words {
                let command = format!("{name} {word}");
                let parts = parts(&command, shell);
                let found = (0..parts.len()).find_map(|at| destructive(&parts, at, "/repo", shell));
                if let Some(found) = found {
                    let run = found.words_for(&command);
                    deleted.entry(run).or_default().push(command.clone());
                }
                patterns.push((command, word));
            }
        }
        for (pattern, word) in patterns {
            // `\"` is a quote itself in a pattern, and apostrophes between double quotes are
            // text to both shells.
            let bare = word
                .replace(r"\\", "s")
                .replace("\\\"", "q")
                .replace("\"'\"", "q")
                .replace("\"''\"", "q");
            let odd = |quote| bare.matches(quote).count() % 2 == 1;
            let paired = bare.contains("\"\"") || bare.contains("''");
            let ambiguous = odd('"') || odd('\'') || paired && bare != "\"\"" && bare != "''";
            if !ambiguous {
                continue;
            }
            let Some(read) = tokens(&pattern).into_iter().collect::<Option<Vec<_>>>() else {
                continue;
            };
            for command in deleted.get(&read).into_iter().flatten() {
                assert!(
                    *command == pattern || !matches(&pattern, &read),
                    "{pattern} -> {command}"
                );
            }
        }
    }

    #[test]
    fn a_deletion_of_simple_words_is_offered_by_its_words() {
        for (command, offer, shell) in [
            ("cd a; rm -rf src", "rm -rf src", Shell::Posix),
            (
                "rm -rf /srv/x/* 2>/dev/null",
                "rm -rf /srv/x/*",
                Shell::Posix,
            ),
            ("rm -rf ~/src/*", "rm -rf ~/src/*", Shell::Posix),
            ("rm -rf \"my dir\"", "rm -rf \"my dir\"", Shell::Posix),
            (
                r"Remove-Item -Recurse C:\work\*",
                r"Remove-Item -Recurse C:\work\*",
                Shell::PowerShell,
            ),
        ] {
            let words = warned_in(command, shell);
            assert_eq!(propose(&words), offer, "{command}");
            assert!(matches(offer, &words), "{command}");
        }
        // An escaped star is not simple: no short offer for one shell to share with the other.
        for shell in [Shell::Posix, Shell::PowerShell] {
            let words = warned_in(r"rm -r \*", shell);
            assert_eq!(propose(&words), r"rm -r \\*");
            assert!(!matches(r"rm -r \*", &words));
        }
        // A typed wildcard covers these, and no deletion kept whole.
        assert!(matches("rm *", &warned("rm -rf src")));
        assert!(!matches("rm *", &warned("rm -rf ./*")));
    }

    /// Each of a pair is hidden by its own offer, and the other by neither.
    #[test]
    fn a_deletion_whose_words_lose_its_meaning_is_hidden_by_its_own_text_only() {
        use Shell::{Posix, PowerShell};
        for (first, second, shell) in [
            ("rm -rf '~'", "rm -rf ~", Posix),
            ("rm -rf \"~\"", "rm -rf ~", Posix),
            ("rm -rf \\~", "rm -rf ~", Posix),
            ("rm -rf '*'", "rm -rf *", Posix),
            ("rm -rf \"*\"", "rm -rf *", Posix),
            ("rm -rf \\*", "rm -rf *", Posix),
            ("rm -rf '$HOME'", "rm -rf $HOME", Posix),
            ("rm -rf \"$HOME\"", "rm -rf $HOME", Posix),
            ("rm -rf \\$HOME", "rm -rf $HOME", Posix),
            (
                "rm -rf `ls a | head -1`",
                "rm -rf `ls a | grep -v a`",
                Posix,
            ),
            ("rm -rf `echo a; echo b`", "rm -rf `echo a; echo c`", Posix),
            ("rm -rf `cat < a`", "rm -rf `cat < b`", Posix),
            (
                "rm -rf $( (ls a) | head -1)",
                "rm -rf $( (ls a) | tail -1)",
                Posix,
            ),
            (
                "Remove-Item -Recurse (gci a | select -First 1)",
                "Remove-Item -Recurse (gci a | select -Last 1)",
                PowerShell,
            ),
            ("rm -rf !(a|b)", "rm -rf !(a|c)", Posix),
            ("rm -rf !(a|b)", "rm -rf !(a)", Posix),
            ("(rm -rf src) |& cat", "(rm -rf /) |& cat", Posix),
            ("sh -c \"rm -rf '~'\"", "sh -c \"rm -rf ~\"", Posix),
        ] {
            hides_only_itself(first, second, shell);
            hides_only_itself(second, first, shell);
        }
    }

    #[test]
    fn a_pattern_short_of_the_whole_command_hides_nothing_piped() {
        for command in [
            "ls build | xargs rm -rf",
            "ls / | xargs -d '|' rm -rf",
            "git clean -n | xargs -d '|' rm -rf",
        ] {
            let words = warned(command);
            for pattern in ["rm -rf", "rm -rf *", "ls *", "xargs *", "git clean *"] {
                assert!(!matches(pattern, &words), "{pattern} -> {command}");
            }
        }
        let piped = propose(&warned("git ls-files x | xargs -d '|' rm -rf"));
        assert_ne!(piped, "git ls-files *");
    }

    #[test]
    fn a_deletion_after_a_pipe_or_under_xargs_is_offered_whole() {
        use Shell::{Posix, PowerShell};
        // `X` is what the second command swaps for `/`.
        for (command, offer, shell) in [
            (
                "Get-ChildItem X | Remove-Item -Recurse -Force -WarningAction SilentlyContinue",
                "Get-ChildItem X | Remove-Item -Recurse -Force -WarningAction SilentlyContinue",
                PowerShell,
            ),
            (
                "Get-ChildItem X | Remove-Item -Recurse -Force -ErrorVariable err",
                "Get-ChildItem X | Remove-Item -Recurse -Force -ErrorVariable err",
                PowerShell,
            ),
            (
                "Get-ChildItem X | Remove-Item -Recurse -Force *>$null",
                "Get-ChildItem X | Remove-Item -Recurse -Force *>$null",
                PowerShell,
            ),
            (
                "gci X | % { Write-Host $($_.Name.Trim()); ri -Recurse $_ }",
                "gci X | % { Write-Host $($_.Name.Trim()); ri -Recurse $_ }",
                PowerShell,
            ),
            (
                "ls X | { n=$((1+2)); xargs rm -rf; }",
                "ls X | { n=$((1+2)); xargs rm -rf; }",
                Posix,
            ),
            (
                "ls X | { case $x in\n a) echo;;\n esac\n xargs rm -rf; }",
                "ls X | { case $x in␊ a) echo;;␊ esac␊ xargs rm -rf; }",
                Posix,
            ),
            ("ls X | rm -rf `cat`", "ls X | rm -rf `cat`", Posix),
            (
                r"printf 'X\0' | find -files0-from - -delete",
                r"printf 'X\0' | find -files0-from - -delete",
                Posix,
            ),
            (
                "git diff --name-only X | git checkout --pathspec-from-file=-",
                "git diff --name-only X | git checkout --pathspec-from-file=-",
                Posix,
            ),
            (
                "f() { xargs rm -rf; }; ls X | f",
                "f() { xargs rm -rf; }; ls X | f",
                Posix,
            ),
            (
                "ls X | while read d; do cd \"$d\"; rm -rf ./*; done",
                "ls X | while read d; do cd \"$d\"; rm -rf ./*; done",
                Posix,
            ),
            ("ls X | xargs rm -rf", "ls X | xargs rm -rf", Posix),
            ("ls X |& xargs rm -rf", "ls X |& xargs rm -rf", Posix),
            (
                "echo $(ls X | cat); rm -rf y",
                "echo $(ls X | cat); rm -rf y",
                Posix,
            ),
            ("ls X | cat; rm -rf src", "ls X | cat; rm -rf src", Posix),
            (
                "x=\"$(ls X | cat)\"; rm -rf y",
                "x=\"$(ls X | cat)\"; rm -rf y",
                Posix,
            ),
            ("xargs -a X rm -rf", "xargs -a X rm -rf", Posix),
            ("xargs rm -rf < X", "xargs rm -rf < X", Posix),
            ("./*.sh X | xargs rm -rf", "./*.sh X | xargs rm -rf", Posix),
            ("*.sh X | xargs rm -rf", "*.sh X | xargs rm -rf", Posix),
            (
                "f=*.log; ls X $f | xargs rm -rf",
                "f=*.log; ls X $f | xargs rm -rf",
                Posix,
            ),
        ] {
            let of = |x: &str| command.replace('X', x);
            let words = warned_in(&of("build"), shell);
            let pattern = propose(&words);
            assert_eq!(pattern, offer.replace('X', "build"), "{command}");
            assert_eq!(check(&pattern), Ok(pattern.as_str()), "{command}");
            assert!(matches(&pattern, &words), "{command}");
            assert!(!matches(&pattern, &warned_in(&of("/"), shell)), "{command}");
        }
    }

    #[test]
    fn a_command_with_no_pipe_before_and_no_xargs_is_offered_as_before() {
        for (command, offer) in [
            ("rm -rf src; ls | cat", "rm -rf src"),
            ("rm -rf src | cat", "rm -rf src"),
            ("git log | head -3; git checkout .", "git checkout *"),
            ("git log --oneline | head; git reset --hard", "git reset *"),
            (
                "cargo test 2>&1 | tail -5 && git reset --hard",
                "git reset *",
            ),
            ("x=$(a | b); git reset --hard", "git reset *"),
            ("a || rm -rf b", "rm -rf b"),
            ("x=$(a || b); rm -rf src", "rm -rf src"),
            ("echo \"$(a || b)\" \"c|d\"; rm -rf src", "rm -rf src"),
            ("echo 'a|b' \"c|d\" e\\|f; rm -rf src", "rm -rf src"),
            ("echo >| log; rm -rf src # a|b", "rm -rf src"),
            ("cat <<E\na|b\nE\nrm -rf src", "rm -rf src"),
            ("git reset --hard && ls | cat", "git reset *"),
        ] {
            let words = warned(command);
            assert_eq!(propose(&words), offer, "{command}");
            assert!(matches(offer, &words), "{command}");
        }
    }

    #[test]
    fn a_piped_offer_hides_the_same_command_after_a_restart_and_old_entries_hide_none() {
        let command = "ls a |\r\n\txargs rm -rf '*'";
        let hidden = HiddenWarnings {
            patterns: vec![propose(&warned(command))],
            ..Default::default()
        };
        let read: HiddenWarnings = toml::from_str(&toml::to_string(&hidden).unwrap()).unwrap();
        assert!(read.hides(&warned(command)), "{:?}", read.patterns);
        // What was stored for a piped command before: its last part alone.
        let old = ["rm", "-rf"].map(str::to_owned);
        assert!(!matches(&propose(&old), &warned("ls a | xargs rm -rf")));
    }

    #[test]
    fn a_saved_line_break_or_tab_is_shown_with_the_same_meaning() {
        let words = ["psql", "-c", "\nDROP\tTABLE\r\n"].map(str::to_owned);
        for saved in ["psql -c \"\nDROP\tTABLE\r\n\"", "psql\t-c\n*"] {
            let field = shown(saved);
            assert!(!field.contains(['\n', '\r', '\t']), "{field:?}");
            assert!(
                matches(saved, &words) && matches(&field, &words),
                "{field:?}"
            );
        }
    }

    #[test]
    fn a_star_in_a_command_is_proposed_as_itself() {
        let pattern = propose(&words("echo '*'"));
        assert_eq!(pattern, r"echo \*");
        assert!(matches(&pattern, &words("echo '*'")));
        for other in ["echo /", "echo '~'"] {
            assert!(!matches(&pattern, &words(other)), "{other}");
        }
    }

    #[test]
    fn a_pattern_without_a_program_is_refused_and_matches_nothing() {
        for pattern in ["", "  ", "*", "\\*", "\"*\"", "* checkout", "-rf", "\"\""] {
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
