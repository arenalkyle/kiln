//! A shell command in its normal form: what was done, without what it was done to. Paths,
//! numbers, hashes and quoted text become marks, and nothing that looks like a secret is kept.

use crate::scripts::looks_secret;

/// Longest normal form, in characters.
const MAX_CHARS: usize = 200;

/// One word of a command.
#[derive(Debug, Clone, Default)]
pub(super) struct Word {
    /// Without its quotes. Never stored in [`super::Facts`].
    pub raw: String,
    /// With quoted text replaced by `<str>`.
    pub shown: String,
}

/// A simple command of a command line, and the operator after it.
#[derive(Debug, Clone, Default)]
pub(super) struct Segment {
    pub words: Vec<Word>,
    op: &'static str,
}

/// Drops the bodies of heredocs and PowerShell here-strings.
fn without_documents(command: &str) -> String {
    let mut out = String::new();
    let mut end: Option<(String, bool)> = None;
    for line in command.lines() {
        if let Some((mark, here)) = &end {
            if *here {
                if let Some(rest) = line.trim_start().strip_prefix(mark.as_str()) {
                    out.push_str(rest);
                    out.push('\n');
                    end = None;
                }
            } else if line.trim() == mark {
                end = None;
            }
            continue;
        }
        let trimmed = line.trim_end();
        if trimmed.ends_with("@'") || trimmed.ends_with("@\"") {
            let quote = &trimmed[trimmed.len() - 1..];
            out.push_str(&trimmed[..trimmed.len() - 2]);
            out.push_str("<doc> ");
            end = Some((format!("{quote}@"), true));
            continue;
        }
        if let Some(at) = line.find("<<")
            && !line[at + 2..].starts_with('<')
            && !line[..at].ends_with('<')
        {
            let after = line[at + 2..].trim_start_matches('-').trim_start();
            let quoted = after.trim_start_matches(['\'', '"', '\\']);
            let mark: String = quoted
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if mark.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
                let rest = quoted[mark.len()..].trim_start_matches(['\'', '"']);
                out.push_str(&line[..at]);
                out.push_str(" <doc> ");
                out.push_str(rest);
                out.push('\n');
                end = Some((mark, false));
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// How deep quotes and substitutions are followed; past it the rest counts as quoted.
const MAX_DEPTH: usize = 16;

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

/// Takes the text of a quoted string up to its closing `quote`.
fn quoted(chars: &mut Chars, quote: char, powershell: bool, depth: usize, raw: &mut String) {
    while let Some(q) = chars.next() {
        if q == quote {
            break;
        }
        if quote == '"' {
            let escape = if powershell {
                q == '`'
            } else {
                q == '\\' && matches!(chars.peek(), Some('"' | '\\' | '`' | '$'))
            };
            if escape {
                raw.extend(chars.next());
                continue;
            }
            if q == '$' && chars.peek() == Some(&'(') {
                raw.push(q);
                substitution(chars, powershell, depth + 1, raw);
                continue;
            }
            if q == '$' && !powershell && chars.peek() == Some(&'{') {
                raw.push(q);
                raw.extend(chars.next());
                braces(chars, depth + 1, raw);
                continue;
            }
            if q == '`' && !powershell {
                raw.push(q);
                backticks(chars, depth + 1, raw);
                continue;
            }
        }
        raw.push(q);
    }
}

/// Takes a `$(…)` inside a quoted string, whose own quotes do not end that string.
fn substitution(chars: &mut Chars, powershell: bool, depth: usize, raw: &mut String) {
    if depth > MAX_DEPTH {
        raw.extend(chars.by_ref());
        return;
    }
    let mut open = 0usize;
    while let Some(c) = chars.next() {
        raw.push(c);
        match c {
            '(' => open += 1,
            ')' => {
                open = open.saturating_sub(1);
                if open == 0 {
                    return;
                }
            }
            '\'' | '"' => {
                quoted(chars, c, powershell, depth, raw);
                raw.push(c);
            }
            '\\' if !powershell => raw.extend(chars.next()),
            '`' if powershell => raw.extend(chars.next()),
            '`' => backticks(chars, depth + 1, raw),
            _ => {}
        }
    }
}

/// Takes a backtick substitution of a POSIX shell, whose own quotes do not end the string
/// around it.
fn backticks(chars: &mut Chars, depth: usize, raw: &mut String) {
    if depth > MAX_DEPTH {
        raw.extend(chars.by_ref());
        return;
    }
    while let Some(c) = chars.next() {
        raw.push(c);
        match c {
            '`' => return,
            '\\' => raw.extend(chars.next()),
            '\'' | '"' => {
                quoted(chars, c, false, depth, raw);
                raw.push(c);
            }
            _ => {}
        }
    }
}

/// Takes a `${…}` inside a double-quoted string. A single quote there may or may not open a
/// string, so everything left counts as quoted.
fn braces(chars: &mut Chars, depth: usize, raw: &mut String) {
    if depth > MAX_DEPTH {
        raw.extend(chars.by_ref());
        return;
    }
    while let Some(c) = chars.next() {
        raw.push(c);
        match c {
            '}' => return,
            '\\' => raw.extend(chars.next()),
            '\'' => raw.extend(chars.by_ref()),
            '"' => {
                quoted(chars, c, false, depth, raw);
                raw.push(c);
            }
            '`' => backticks(chars, depth + 1, raw),
            '$' if chars.peek() == Some(&'(') => substitution(chars, false, depth + 1, raw),
            '$' if chars.peek() == Some(&'{') => {
                raw.extend(chars.next());
                braces(chars, depth + 1, raw);
            }
            _ => {}
        }
    }
}

/// Splits a command line into its simple commands.
pub(super) fn segments(command: &str, powershell: bool) -> Vec<Segment> {
    let text = without_documents(command);
    let mut chars = text.chars().peekable();
    let mut out = Vec::new();
    let mut seg = Segment::default();
    let mut word: Option<Word> = None;
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' => {
                let w = word.get_or_insert_default();
                quoted(&mut chars, c, powershell, 0, &mut w.raw);
                w.shown.push_str("<str>");
            }
            '`' if powershell => {
                // Before a line end it continues the line, else the next character is literal.
                if let Some(n) = chars.next().filter(|n| !matches!(n, '\n' | '\r')) {
                    let w = word.get_or_insert_default();
                    w.raw.push(n);
                    w.shown.push(n);
                }
            }
            '\\' if !powershell && matches!(chars.peek(), Some('\n' | '\r')) => {
                chars.next();
            }
            '\\' if !powershell
                && matches!(chars.peek(), Some(' ' | '\'' | '"' | ';' | '|' | '&' | '(')) =>
            {
                let w = word.get_or_insert_default();
                if let Some(n) = chars.next() {
                    w.raw.push(n);
                    w.shown.push(n);
                }
            }
            '#' if word.is_none() => while chars.next_if(|c| *c != '\n').is_some() {},
            '&' if word.as_ref().is_some_and(|w| w.shown.ends_with('>')) => {
                let w = word.get_or_insert_default();
                w.raw.push(c);
                w.shown.push(c);
            }
            ';' | '\n' | '|' | '&' => {
                let op = match c {
                    '|' if chars.next_if_eq(&'|').is_some() => "||",
                    '|' => "|",
                    '&' if chars.next_if_eq(&'&').is_some() => "&&",
                    '&' => "&",
                    _ => ";",
                };
                seg.words.extend(word.take());
                if !seg.words.is_empty() {
                    seg.op = op;
                    out.push(std::mem::take(&mut seg));
                }
            }
            c if c.is_whitespace() => seg.words.extend(word.take()),
            c => {
                let w = word.get_or_insert_default();
                w.raw.push(c);
                w.shown.push(c);
            }
        }
    }
    seg.words.extend(word);
    if !seg.words.is_empty() {
        out.push(seg);
    }
    out
}

/// The simple commands that do something: without changes of folder and the `rtk` wrapper.
pub(super) fn steps(command: &str, powershell: bool) -> Vec<Segment> {
    let mut all = segments(command, powershell);
    for s in &mut all {
        while s.words.len() > 1 && matches!(s.words[0].raw.as_str(), "rtk" | "proxy") {
            s.words.remove(0);
        }
    }
    if all.iter().any(|s| !is_move(s)) {
        all.retain(|s| !is_move(s));
    }
    all
}

fn is_move(s: &Segment) -> bool {
    matches!(
        s.words[0].raw.as_str(),
        "cd" | "pushd" | "popd" | "Set-Location"
    )
}

/// The normal form of a command line, read as PowerShell or else as a POSIX shell.
pub fn normal_form(command: &str, powershell: bool) -> String {
    let guarded = looks_secret(command);
    let steps = steps(command, powershell);
    let mut out = String::new();
    for (i, s) in steps.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&if guarded {
            guarded_segment(&s.words)
        } else {
            let fed = s.op == "|" && steps.get(i + 1).is_some_and(reads_password);
            segment(&s.words, fed)
        });
        // What follows an unquoted key on further lines is the key itself.
        if guarded
            && s.words
                .iter()
                .any(|w| w.raw.to_ascii_lowercase().contains("-----begin"))
        {
            break;
        }
        if i + 1 < steps.len() {
            if s.op != ";" {
                out.push(' ');
            }
            out.push_str(s.op);
        }
    }
    match out.char_indices().nth(MAX_CHARS) {
        Some((end, _)) => format!("{}…", &out[..end]),
        None => out,
    }
}

/// The program of a word: its file name, without `.exe`.
fn base_name(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or("");
    name.strip_suffix(".exe").unwrap_or(name)
}

/// Where the subcommand is among `words`, which start at the program. Git, Cargo and the
/// package managers take options of their own before it.
pub(super) fn subcommand<S: AsRef<str>>(words: &[S]) -> Option<usize> {
    let program = base_name(words.first()?.as_ref());
    let valued: &[&str] = match program {
        "git" => &[
            "-C",
            "-c",
            "--git-dir",
            "--work-tree",
            "--namespace",
            "--super-prefix",
            "--config-env",
        ],
        "cargo" => &["-C", "-Z", "--config", "--color"],
        "npm" => &["-C", "--prefix", "-w", "--workspace", "--loglevel"],
        "pnpm" => &["-C", "--dir", "-F", "--filter", "--loglevel"],
        "yarn" | "bun" => &["--cwd"],
        "apt" | "apt-get" | "brew" | "winget" | "choco" | "scoop" | "dnf" | "pipx" => &[],
        _ => return (words.len() > 1).then_some(1),
    };
    let mut i = 1;
    while let Some(w) = words.get(i).map(AsRef::as_ref) {
        if valued.contains(&w) {
            i += 2;
        } else if w.starts_with('-') || (program == "cargo" && w.starts_with('+')) {
            i += 1;
        } else {
            return Some(i);
        }
    }
    None
}

/// Whether a command is `sudo` told to read the password from its input.
fn reads_password(s: &Segment) -> bool {
    s.words.iter().any(|w| base_name(&w.raw) == "sudo")
        && s.words.iter().any(|w| {
            w.raw == "--stdin"
                || (w.raw.starts_with('-') && !w.raw.starts_with("--") && w.raw.contains('S'))
        })
}

/// What a flag of a known program hides.
enum Hides {
    /// The next word.
    Next,
    /// What is attached to it: the word as it is kept.
    Attached(String),
}

/// Programs with flags of their own that take a credential.
const WITH_SECRET_FLAGS: [&str; 10] = [
    "curl",
    "redis-cli",
    "zip",
    "unzip",
    "7z",
    "7za",
    "7zz",
    "openssl",
    "keytool",
    "smbclient",
];

/// A short flag, or a cluster of them, with one of `letters`: its value is what follows the
/// letter, else the next word.
fn cluster(word: &str, letters: &[char]) -> Option<Hides> {
    let flags = word.strip_prefix('-').filter(|f| !f.starts_with('-'))?;
    let at = flags.find(letters)?;
    if !flags[..at]
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '#')
    {
        return None;
    }
    Some(if at + 1 == flags.len() {
        Hides::Next
    } else {
        Hides::Attached(format!("-{}<secret>", &flags[..=at]))
    })
}

fn hides(program: &str, word: &str) -> Option<Hides> {
    let long = |names: &[&str]| {
        let (name, value) = match word.split_once('=') {
            Some((name, _)) => (name, true),
            None => (word, false),
        };
        names.contains(&name).then(|| {
            if value {
                Hides::Attached(format!("{name}=<secret>"))
            } else {
                Hides::Next
            }
        })
    };
    match program {
        "curl" => long(&["--user", "--proxy-user"]).or_else(|| cluster(word, &['u', 'U'])),
        "redis-cli" => long(&["--pass"]).or_else(|| cluster(word, &['a'])),
        "zip" | "unzip" => long(&["--password"]).or_else(|| cluster(word, &['P'])),
        "7z" | "7za" | "7zz" => {
            (word.len() > 2 && word.starts_with("-p")).then(|| Hides::Attached("-p<secret>".into()))
        }
        "openssl" => matches!(word, "-k" | "-K").then_some(Hides::Next),
        "keytool" => (word.starts_with('-') && (word.ends_with("pass") || word == "-new"))
            .then_some(Hides::Next),
        "smbclient" => long(&["--user"]).or_else(|| cluster(word, &['U'])),
        _ => None,
    }
}

/// A command line that mentions a credential keeps only its programs, the subcommand of a few
/// known ones and the names of its flags.
fn guarded_segment(words: &[Word]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut program = "";
    let start = words.iter().take_while(|w| is_assignment(&w.shown)).count();
    let raw: Vec<&str> = words[start..].iter().map(|w| w.raw.as_str()).collect();
    let sub = subcommand(&raw).map(|i| start + i);
    for (i, w) in words.iter().enumerate() {
        let next = if i == 0 || (program.is_empty() && is_assignment(&w.shown)) {
            if is_assignment(&w.shown) {
                format!("{}=<val>", w.shown.split('=').next().unwrap_or(""))
            } else {
                program = &w.raw;
                program_name(w)
            }
        } else if program.is_empty() {
            program = &w.raw;
            program_name(w)
        } else if Some(i) == sub
            && matches!(
                base_name(program),
                "git" | "cargo" | "gh" | "docker" | "npm" | "kubectl" | "kiln"
            )
            && is_plain_word(&w.shown)
        {
            w.shown.clone()
        } else if w.shown.starts_with('-') {
            let name = w.shown.split('=').next().unwrap_or("");
            // A short flag may have its value attached (`-pVALUE`): only the letter is kept.
            let name = match name.char_indices().nth(2) {
                Some((end, _)) if !name.starts_with("--") => &name[..end],
                _ => name,
            };
            if is_plain_word(name) {
                name.to_owned()
            } else {
                "<arg>".to_owned()
            }
        } else {
            "<arg>".to_owned()
        };
        out.push(next);
    }
    out.join(" ")
}

fn is_plain_word(w: &str) -> bool {
    w.len() <= 24 && !w.is_empty() && w.chars().all(|c| c.is_ascii_lowercase() || c == '-')
}

/// `fed` is a command whose output is read as a password.
fn segment(words: &[Word], fed: bool) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut started = false;
    let mut secret_next = false;
    let mut tool = String::new();
    // A program that takes `-pVALUE`, one that takes `-p VALUE`, and one whose every argument
    // may be a credential.
    let (mut attached, mut spaced, mut private) = (false, false, fed);
    let mut before = String::new();
    for w in words {
        let attached_value =
            |flag: &str| w.raw.len() > flag.len() && w.raw.starts_with(flag) && attached;
        let hidden = hides(&tool, &w.raw);
        let flag_takes_next = matches!(hidden, Some(Hides::Next));
        let next = if secret_next {
            "<secret>".to_owned()
        } else if !started && !is_assignment(&w.shown) {
            started = true;
            program_name(w)
        } else if let Some(Hides::Attached(kept)) = hidden {
            kept
        } else if attached_value("-p") {
            "-p<secret>".to_owned()
        } else if private {
            private_argument(&w.shown)
        } else if w.raw.starts_with("pass:") || w.raw.contains("=pass:") {
            "<secret>".to_owned()
        } else {
            argument(&w.shown)
        };
        secret_next = (!secret_next
            && (flag_takes_next
                || is_secret_flag(&w.shown)
                || w.raw.eq_ignore_ascii_case("bearer")))
            || (spaced && w.raw == "-p");
        let name = w.raw.rsplit(['/', '\\']).next().unwrap_or("");
        let name = name.to_ascii_lowercase();
        let name = name.strip_suffix(".exe").unwrap_or(&name);
        if tool.is_empty() && WITH_SECRET_FLAGS.contains(&name) {
            name.clone_into(&mut tool);
        }
        spaced |= name == "sshpass";
        private |= name == "login"
            || name == "convertto-securestring"
            || (matches!(before.as_str(), "net" | "net1") && matches!(name, "use" | "user"));
        attached |=
            spaced || name == "login" || name.starts_with("mysql") || name.starts_with("mariadb");
        before = name.to_owned();
        out.push(next);
    }
    out.join(" ")
}

/// An argument after `login` or `net use`: only the names of flags are kept.
fn private_argument(w: &str) -> String {
    // PowerShell also attaches a value with a colon: `-String:value`.
    let colon = w.starts_with('-').then(|| w.split_once(':')).flatten();
    if let Some((name, _)) = colon {
        return format!("{}:<secret>", argument(name));
    }
    match w.split_once('=') {
        Some((name, _)) => format!("{}=<secret>", argument(name)),
        None if w.starts_with('-') => argument(w),
        None => "<secret>".into(),
    }
}

fn program_name(w: &Word) -> String {
    let name = w.shown.rsplit(['/', '\\']).next().unwrap_or("");
    let name = name.strip_suffix(".exe").unwrap_or(name);
    if name.is_empty() || is_secret_value(name) {
        argument(&w.shown)
    } else {
        name.to_owned()
    }
}

fn is_assignment(w: &str) -> bool {
    !w.starts_with('-')
        && w.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | ':'))
        })
}

fn is_secret_name(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "token",
        "secret",
        "key",
        "auth",
        "credential",
    ]
    .iter()
    .any(|m| low.contains(m))
}

fn is_secret_flag(w: &str) -> bool {
    w.starts_with('-')
        && !w.contains('=')
        && (is_secret_name(w) || matches!(w, "-pw" | "-pass" | "-passin" | "-passout"))
}

/// A value with the shape of a known kind of key.
pub(super) fn is_secret_value(w: &str) -> bool {
    const PREFIXES: [&str; 8] = [
        "sk-",
        "ghp_",
        "gho_",
        "ghs_",
        "xoxb-",
        "xoxp-",
        "akia",
        "github_pat_",
    ];
    let low = w.to_ascii_lowercase();
    low.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .any(|part| {
            PREFIXES
                .iter()
                .any(|p| part.starts_with(p) && part.len() >= p.len() + 12)
        })
}

fn argument(w: &str) -> String {
    if is_secret_value(w) {
        return "<secret>".into();
    }
    let redirect = w.trim_start_matches(|c: char| c.is_ascii_digit());
    if redirect.starts_with(['>', '<']) && !redirect.starts_with("<str>") && !is_mark(redirect) {
        let target = redirect.trim_start_matches(['>', '<', '&']);
        let op = &w[..w.len() - target.len()];
        return if target.is_empty() || target.chars().all(|c| c.is_ascii_digit()) {
            w.to_owned()
        } else {
            format!("{op}{}", argument(target))
        };
    }
    if is_assignment(w) {
        return format!("{}=<val>", w.split('=').next().unwrap_or(""));
    }
    if w.starts_with('-')
        && let Some((flag, value)) = w.split_once('=')
    {
        let value = if is_secret_name(flag) {
            "<secret>".into()
        } else {
            argument(value)
        };
        return format!("{}={value}", numbers(flag));
    }
    if is_mark(w) {
        return w.to_owned();
    }
    if w.contains("://") {
        return "<url>".into();
    }
    if w.contains('@') && !w.starts_with('@') {
        return "<addr>".into();
    }
    if is_path(w) {
        return "<path>".into();
    }
    let bare = w.trim_start_matches('-');
    let digit = bare.chars().any(|c| c.is_ascii_digit());
    let letter = bare.chars().any(|c| c.is_ascii_alphabetic());
    if digit && bare.len() >= 7 && bare.chars().all(|c| c.is_ascii_hexdigit()) && letter {
        return "<hash>".into();
    }
    if digit && letter && bare.len() >= 16 {
        return "<id>".into();
    }
    numbers(w)
}

fn is_mark(w: &str) -> bool {
    w == "<str>" || w == "<doc>"
}

/// Separators, `~`, or a file name with an extension.
fn is_path(w: &str) -> bool {
    if w.contains(['/', '\\']) || w == "." || w == ".." || w.starts_with('~') {
        return true;
    }
    !w.starts_with(['-', '$'])
        && w.rsplit_once('.').is_some_and(|(_, ext)| {
            (1..=8).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
                && ext.chars().any(|c| c.is_ascii_alphabetic())
        })
}

/// Replaces each number with `<n>`; digits that belong to a name (`u64`, `python3`) stay.
fn numbers(w: &str) -> String {
    let mut out = String::new();
    let mut chars = w.chars().peekable();
    let mut in_name = false;
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() && !in_name {
            while chars
                .next_if(|n| n.is_ascii_digit() || matches!(n, '.' | ','))
                .is_some()
            {}
            out.push_str("<n>");
        } else {
            in_name = c.is_ascii_alphabetic() || (in_name && c.is_ascii_digit());
            out.push(c);
        }
    }
    out
}
