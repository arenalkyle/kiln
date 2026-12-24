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

/// Splits a command line into its simple commands.
pub(super) fn segments(command: &str) -> Vec<Segment> {
    let text = without_documents(command);
    let mut chars = text.chars().peekable();
    let mut out = Vec::new();
    let mut seg = Segment::default();
    let mut word: Option<Word> = None;
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' => {
                let w = word.get_or_insert_default();
                while let Some(q) = chars.next() {
                    if q == c {
                        break;
                    }
                    if q == '\\' && c == '"' && matches!(chars.peek(), Some('"' | '\\')) {
                        w.raw.extend(chars.next());
                        continue;
                    }
                    w.raw.push(q);
                }
                w.shown.push_str("<str>");
            }
            '\\' if matches!(chars.peek(), Some('\n' | '\r')) => {
                chars.next();
            }
            '\\' if matches!(chars.peek(), Some(' ' | '\'' | '"' | ';' | '|' | '&' | '(')) => {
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
pub(super) fn steps(command: &str) -> Vec<Segment> {
    let mut all = segments(command);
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

/// The normal form of a command line.
pub fn normal_form(command: &str) -> String {
    let guarded = looks_secret(command);
    let steps = steps(command);
    let mut out = String::new();
    for (i, s) in steps.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&if guarded {
            guarded_segment(&s.words)
        } else {
            segment(&s.words)
        });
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

/// A command line that mentions a credential keeps only its programs, the subcommand of a few
/// known ones and the names of its flags.
fn guarded_segment(words: &[Word]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut program = "";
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
        } else if i == 1
            && matches!(
                program,
                "git" | "cargo" | "gh" | "docker" | "npm" | "kubectl" | "kiln"
            )
            && is_plain_word(&w.shown)
        {
            w.shown.clone()
        } else if w.shown.starts_with('-') {
            let name = w.shown.split('=').next().unwrap_or("");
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

fn segment(words: &[Word]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut started = false;
    let mut secret_next = false;
    let mut curl = false;
    for w in words {
        let next = if secret_next {
            "<secret>".to_owned()
        } else if !started && !is_assignment(&w.shown) {
            started = true;
            curl = w.raw == "curl";
            program_name(w)
        } else if curl && out.last().is_some_and(|p| p == "-u" || p == "--user") {
            "<secret>".to_owned()
        } else {
            argument(&w.shown)
        };
        secret_next =
            !secret_next && (is_secret_flag(&w.shown) || w.raw.eq_ignore_ascii_case("bearer"));
        out.push(next);
    }
    out.join(" ")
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
    w.starts_with('-') && !w.contains('=') && is_secret_name(w)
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
