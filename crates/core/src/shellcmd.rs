//! Splits a shell command line into its parts and the operators between them, for recognising
//! what an agent ran. It is not a shell: it knows quotes, escapes, line continuations,
//! redirects, heredocs and comments, and looks one level into `bash -c` and friends.
//! `scripts.rs` and `drift.rs` keep their own splitters.

/// Which shell's quoting applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Posix,
    PowerShell,
}

/// What joins a part to the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    And,
    Or,
    Pipe,
    /// `;` or a newline.
    Seq,
    Background,
}

/// One simple command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Part {
    /// Words past wrappers such as `VAR=value`, `sudo` or `rtk`.
    pub words: Vec<String>,
    /// The operator after this part; `None` for the last one.
    pub next: Option<Op>,
    /// Standard output goes to a file, so the call's output does not show it.
    pub redirected: bool,
    /// Standard error goes to a file.
    pub stderr_lost: bool,
    /// Standard error joins standard output (`2>&1`, `|&`).
    pub merged: bool,
    /// Negated with `!`.
    pub negated: bool,
    /// Run under `timeout`, which may kill it without a word.
    pub timed: bool,
    /// Standard input is a pipe, its own or that of a group or loop it is in.
    pub piped: bool,
    /// A substitution in it, or in a part before it, holds a pipe.
    pub substituted_pipe: bool,
    /// Its words may not tell what it acts on: not all of them are [`simple`], or a bracket
    /// or block cuts it.
    pub unclear: bool,
    /// The bodies of the heredocs fed to it.
    pub heredoc: String,
}

/// The parts of `command`, wrappers removed and one level of `-c` scripts expanded.
pub fn parts(command: &str, shell: Shell) -> Vec<Part> {
    let mut out = Vec::new();
    for mut part in split(command, shell) {
        unwrap(&mut part);
        match inner_script(&part.words).or_else(|| fed_script(&part)) {
            Some((script, inner_shell)) => {
                // `cmd` and PowerShell join their words, which loses the quoting around them.
                let joined = inner_shell == Shell::PowerShell
                    && part.words.iter().any(|w| w.contains(char::is_whitespace))
                    && part.words.last() != Some(&script);
                let mut inner = split(&script, inner_shell);
                for p in &mut inner {
                    unwrap(p);
                    p.redirected |= part.redirected;
                    p.stderr_lost |= part.stderr_lost;
                    p.merged |= part.merged;
                    p.negated |= part.negated;
                    p.timed |= part.timed;
                    p.piped |= part.piped;
                    p.substituted_pipe |= part.substituted_pipe;
                    p.unclear |= part.unclear || joined;
                }
                if let Some(last) = inner.last_mut() {
                    last.next = part.next;
                }
                out.append(&mut inner);
            }
            None => out.push(part),
        }
    }
    out
}

/// The file name of a program word, lowercase, without `.exe`, `.cmd`, `.bat` or `.ps1`.
pub fn program(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let name = name.to_ascii_lowercase();
    for ext in [".exe", ".cmd", ".bat", ".ps1"] {
        if let Some(stem) = name.strip_suffix(ext) {
            return stem.to_owned();
        }
    }
    name
}

fn inner_script(words: &[String]) -> Option<(String, Shell)> {
    let name = program(words.first()?);
    let (flags, shell): (&[&str], Shell) = match name.as_str() {
        "bash" | "sh" | "zsh" => (&["-c", "-lc"], Shell::Posix),
        "powershell" | "pwsh" => (&["-c", "-command"], Shell::PowerShell),
        "cmd" => (&["/c", "//c"], Shell::PowerShell),
        _ => return None,
    };
    let at = words
        .iter()
        .position(|w| flags.iter().any(|f| w.eq_ignore_ascii_case(f)))?;
    let rest = &words[at + 1..];
    let script = if shell == Shell::Posix {
        rest.first()?.clone()
    } else {
        rest.join(" ")
    };
    (!script.is_empty()).then_some((script, shell))
}

/// A shell that reads its script from a heredoc.
fn fed_script(part: &Part) -> Option<(String, Shell)> {
    let (name, args) = part.words.split_first()?;
    let shell = matches!(program(name).as_str(), "bash" | "sh" | "zsh");
    (shell && args.iter().all(|a| a.starts_with('-')) && !part.heredoc.is_empty())
        .then(|| (part.heredoc.clone(), Shell::Posix))
}

/// The options of a wrapper that take the next word.
fn valued(wrapper: &str) -> &'static [&'static str] {
    match wrapper {
        "sudo" => &["-u", "-g", "-h", "-p", "-C", "-D", "-r", "-t", "-U"],
        "env" => &["-u", "-C"],
        "time" => &["-o", "-f"],
        _ => &[],
    }
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn unwrap(part: &mut Part) {
    let words = &mut part.words;
    let mut i = 0;
    while i < words.len() {
        let word = words[i].as_str();
        if word == "!" {
            part.negated = true;
            i += 1;
        } else if is_assignment(word) || matches!(word, "&" | "do" | "then" | "else") {
            i += 1;
        } else {
            match program(word).as_str() {
                wrapper @ ("sudo" | "nohup" | "time" | "env") => {
                    i += 1;
                    while let Some(flag) = words.get(i).filter(|w| w.starts_with('-')) {
                        i += if valued(wrapper).contains(&flag.as_str()) {
                            2
                        } else {
                            1
                        };
                    }
                }
                "timeout" => {
                    part.timed = true;
                    i += 1;
                    while let Some(flag) = words.get(i).filter(|w| w.starts_with('-')) {
                        i += if matches!(flag.as_str(), "-k" | "-s") {
                            2
                        } else {
                            1
                        };
                    }
                    i += 1;
                }
                "rtk" => {
                    i += 1;
                    if words.get(i).is_some_and(|w| w == "proxy") {
                        i += 1;
                    }
                }
                _ => break,
            }
        }
    }
    words.drain(..i.min(words.len()));
}

/// Whether a word, as written, is what the program gets: plain text, quoted only around text
/// the shell takes as it stands, or an absolute or `~/` path with unquoted wildcards.
fn simple(word: &[char], shell: Shell) -> bool {
    let posix = shell == Shell::Posix;
    let special = |c: char| "~*?[]{}()<>|&;,!#@%^$`".contains(c) || posix && c == '\\';
    if !word.iter().any(|c| matches!(c, '\'' | '"')) {
        // A leading `~` is the home folder.
        let home =
            matches!(word, ['~'] | ['~', '/', ..]) || !posix && word.starts_with(&['~', '\\']);
        let drive = matches!(word, [d, ':', '/' | '\\', ..] if d.is_ascii_alphabetic());
        let absolute = home
            || word.first() == Some(&'/')
            || !posix && (drive || word.starts_with(&['\\', '\\']));
        return word[usize::from(home)..]
            .iter()
            .all(|&c| !special(c) || absolute && "*?[]".contains(c));
    }
    let mut quote = None;
    for (i, &c) in word.iter().enumerate() {
        if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            // PowerShell reads a doubled quote as the quote itself.
            if !posix && i > 0 && word[i - 1] == c {
                return false;
            }
            quote = Some(c);
        } else if special(c) {
            return false;
        }
    }
    quote.is_none()
}

struct Splitter<'a> {
    chars: &'a [char],
    shell: Shell,
    /// Where the character being read is, and where the word being read starts.
    at: usize,
    start: usize,
    parts: Vec<Part>,
    part: Part,
    word: String,
    in_word: bool,
    /// The next word is a redirect target.
    target: bool,
    /// A pipe leads to the part being read.
    after_pipe: bool,
    /// A substitution read so far holds a pipe.
    substituted_pipe: bool,
    /// For each open bracket, and each open loop or branch: whether a pipe feeds it.
    groups: Vec<bool>,
    blocks: Vec<bool>,
}

impl Splitter<'_> {
    fn begin_word(&mut self) {
        if !self.in_word {
            self.start = self.at;
            self.in_word = true;
        }
    }

    fn push(&mut self, c: char) {
        self.begin_word();
        self.word.push(c);
    }

    fn end_word(&mut self) {
        if std::mem::take(&mut self.in_word) {
            let word = std::mem::take(&mut self.word);
            if !std::mem::take(&mut self.target) {
                let written = &self.chars[self.start..self.at];
                self.part.unclear |= !simple(written, self.shell);
                self.part.words.push(word);
            }
        }
    }

    fn piped(&self) -> bool {
        self.after_pipe || self.groups.last() == Some(&true) || self.blocks.last() == Some(&true)
    }

    fn end_part(&mut self, op: Option<Op>) {
        self.end_word();
        self.target = false;
        let piped = self.piped();
        let mut part = std::mem::take(&mut self.part);
        if part.words.is_empty() {
            if let (Some(last), Some(op)) = (self.parts.last_mut(), op)
                && op != Op::Seq
            {
                last.next = Some(op);
                self.after_pipe = op == Op::Pipe;
            }
            return;
        }
        part.next = op;
        part.piped |= piped;
        part.substituted_pipe |= self.substituted_pipe;
        self.after_pipe = op == Some(Op::Pipe);
        let keyword = part
            .words
            .iter()
            .find(|w| !matches!(w.as_str(), "do" | "then" | "else" | "!"));
        match keyword.map(String::as_str) {
            Some("for" | "while" | "until" | "if" | "case") => self.blocks.push(part.piped),
            Some("done" | "fi" | "esac") => {
                self.blocks.pop();
            }
            _ => {}
        }
        self.parts.push(part);
    }
}

/// Whether `chars[i]` is a `|` that is not half of `||`.
fn lone_pipe(chars: &[char], i: usize) -> bool {
    chars[i] == '|'
        && chars.get(i + 1) != Some(&'|')
        && i.checked_sub(1).is_none_or(|p| chars[p] != '|')
}

fn split(command: &str, shell: Shell) -> Vec<Part> {
    let chars: Vec<char> = command.chars().collect();
    let at = |i: usize| chars.get(i).copied();
    let escape = if shell == Shell::Posix { '\\' } else { '`' };
    let mut s = Splitter {
        chars: &chars,
        shell,
        at: 0,
        start: 0,
        parts: Vec::new(),
        part: Part::default(),
        word: String::new(),
        in_word: false,
        target: false,
        after_pipe: false,
        substituted_pipe: false,
        groups: Vec::new(),
        blocks: Vec::new(),
    };
    let mut heredocs: Vec<(String, usize)> = Vec::new();
    let mut depth = 0u32;
    let mut i = 0;
    while let Some(c) = at(i) {
        s.at = i;
        i += 1;
        if c == escape {
            match at(i) {
                Some('\r') if at(i + 1) == Some('\n') => i += 2,
                Some('\n') => i += 1,
                Some(next) => {
                    s.push(next);
                    i += 1;
                }
                None => {}
            }
            continue;
        }
        if shell == Shell::PowerShell && c == '@' && matches!(at(i), Some('\'' | '"')) {
            let quote = at(i).unwrap_or('\'');
            i += 1;
            while i < chars.len() && !(chars[i] == '\n' && at(i + 1) == Some(quote)) {
                s.push(chars[i]);
                i += 1;
            }
            i += 3;
            continue;
        }
        if shell == Shell::PowerShell && c == '<' && at(i) == Some('#') && !s.in_word && depth == 0
        {
            i += 1;
            while i < chars.len() && !(chars[i] == '#' && at(i + 1) == Some('>')) {
                i += 1;
            }
            i += 2;
            continue;
        }
        match c {
            '\'' | '"' => {
                s.begin_word();
                // Double quotes run the substitutions in them.
                let mut substitutes = false;
                while let Some(q) = at(i) {
                    i += 1;
                    if q == c {
                        break;
                    }
                    if c == '"' {
                        substitutes |=
                            (q == '$' && at(i) == Some('(')) || (q == '`' && shell == Shell::Posix);
                        s.substituted_pipe |= substitutes && lone_pipe(&chars, i - 1);
                    }
                    if q == escape && c == '"' && matches!(at(i), Some('"' | '\\' | '$' | '`')) {
                        s.push(chars[i]);
                        i += 1;
                    } else {
                        s.push(q);
                    }
                }
            }
            '$' if at(i) == Some('(') => {
                depth += 1;
                s.push('$');
                s.push('(');
                i += 1;
            }
            ')' if depth > 0 => {
                depth -= 1;
                s.push(c);
            }
            _ if depth > 0 => {
                s.substituted_pipe |= lone_pipe(&chars, i - 1);
                s.push(c);
            }
            '$' if shell == Shell::PowerShell && at(i) == Some('{') => {
                s.push(c);
                while let Some(q) = at(i) {
                    i += 1;
                    s.push(q);
                    if q == '}' {
                        break;
                    }
                }
            }
            '{' | '}'
                if shell == Shell::PowerShell
                    || !s.in_word && at(i).is_none_or(|n| " \t\r\n;&|<>)".contains(n)) =>
            {
                // `% {` after a pipe: the block is fed as its command is.
                let piped = s.piped();
                // The block cuts the command short of the words after it.
                let posix = shell == Shell::Posix;
                s.part.unclear |= (c == '{' || posix) && (s.in_word || !s.part.words.is_empty());
                s.end_part(Some(Op::Seq));
                if c == '{' {
                    s.groups.push(piped);
                } else {
                    s.groups.pop();
                }
            }
            '#' if !s.in_word => {
                while at(i).is_some_and(|c| c != '\n') {
                    i += 1;
                }
            }
            ' ' | '\t' | '\r' => s.end_word(),
            '(' => {
                s.end_word();
                s.part.unclear = true;
                s.groups.push(s.piped());
            }
            ')' => {
                s.end_word();
                s.part.unclear = true;
                s.part.piped |= s.piped();
                s.groups.pop();
            }
            '\n' => {
                s.end_part(Some(Op::Seq));
                for (end, owner) in heredocs.drain(..) {
                    while i < chars.len() {
                        let stop = chars[i..]
                            .iter()
                            .position(|c| *c == '\n')
                            .map_or(chars.len(), |n| i + n);
                        let line: String = chars[i..stop].iter().collect();
                        i = stop + 1;
                        if line.trim() == end {
                            break;
                        }
                        if let Some(part) = s.parts.get_mut(owner) {
                            part.heredoc.push_str(&line);
                            part.heredoc.push('\n');
                        }
                    }
                }
            }
            ';' => s.end_part(Some(Op::Seq)),
            '|' => {
                let op = match at(i) {
                    Some('|') => {
                        i += 1;
                        Op::Or
                    }
                    Some('&') => {
                        i += 1;
                        s.part.merged = true;
                        Op::Pipe
                    }
                    _ => Op::Pipe,
                };
                s.end_part(Some(op));
            }
            '&' if at(i) == Some('&') => {
                i += 1;
                s.end_part(Some(Op::And));
            }
            '&' if at(i) == Some('>') => s.part.stderr_lost = true,
            '&' if shell == Shell::PowerShell && s.part.words.is_empty() && !s.in_word => {}
            '&' => s.end_part(Some(Op::Background)),
            '<' if at(i) == Some('<') && at(i + 1) != Some('<') && shell == Shell::Posix => {
                s.end_word();
                i += 1;
                while matches!(at(i), Some('-' | ' ' | '\t')) {
                    i += 1;
                }
                let mut end = String::new();
                while let Some(c) = at(i).filter(|c| !" \t\r\n;|&<>".contains(*c)) {
                    if !matches!(c, '\'' | '"' | '\\') {
                        end.push(c);
                    }
                    i += 1;
                }
                if !end.is_empty() {
                    heredocs.push((end, s.parts.len()));
                }
            }
            '<' => {
                s.end_word();
                while at(i) == Some('<') {
                    i += 1;
                }
                s.target = true;
            }
            '>' => {
                let fd = (s.in_word && s.word.chars().all(|c| c.is_ascii_digit()))
                    .then(|| std::mem::take(&mut s.word));
                if fd.is_some() {
                    s.in_word = false;
                }
                s.end_word();
                if at(i) == Some('>') {
                    i += 1;
                }
                if at(i) == Some('&') {
                    i += 1;
                    let to_stderr = at(i) == Some('2') && fd.as_deref() != Some("2");
                    while at(i).is_some_and(|c| c.is_ascii_digit() || c == '-') {
                        i += 1;
                    }
                    s.part.redirected |= to_stderr;
                    s.part.merged |= fd.as_deref() == Some("2");
                } else {
                    // `>|` writes over a file; it is not a pipe.
                    if at(i) == Some('|') {
                        i += 1;
                    }
                    s.part.redirected |= fd.as_deref().is_none_or(|fd| fd == "1");
                    s.part.stderr_lost |= fd.as_deref() == Some("2");
                    s.target = true;
                }
            }
            c => s.push(c),
        }
    }
    s.at = chars.len();
    s.end_part(None);
    s.parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(command: &str) -> Vec<(String, Option<Op>)> {
        parts(command, Shell::Posix)
            .into_iter()
            .map(|p| (p.words.join(" "), p.next))
            .collect()
    }

    fn one(text: &str, op: Option<Op>) -> (String, Option<Op>) {
        (text.to_owned(), op)
    }

    #[test]
    fn operators_quotes_and_redirects() {
        assert_eq!(
            show("cd 'a b' && cargo test 2>&1 | tail -5 || echo \"x;y\""),
            [
                one("cd a b", Some(Op::And)),
                one("cargo test", Some(Op::Pipe)),
                one("tail -5", Some(Op::Or)),
                one("echo x;y", None),
            ]
        );
        assert_eq!(
            show("cargo test \\\n  -p core; x &> log &"),
            [
                one("cargo test -p core", Some(Op::Seq)),
                one("x", Some(Op::Background)),
            ]
        );
        let p = parts("cargo test > log.txt 2>&1", Shell::Posix);
        assert!(p[0].redirected);
        assert_eq!(p[0].words, ["cargo", "test"]);
        assert!(!parts("cargo test 2>/dev/null", Shell::Posix)[0].redirected);
    }

    #[test]
    fn heredoc_bodies_and_comments_are_skipped() {
        assert_eq!(
            show("cat > n <<'EOF'\ncargo test\nEOF\necho hi # && cargo test"),
            [one("cat", Some(Op::Seq)), one("echo hi", None)]
        );
        assert_eq!(
            show("git commit -m \"$(cat <<'EOF'\ncargo test && x\nEOF\n)\"").len(),
            1
        );
        let ps = parts("git commit -m @'\ncargo test\n'@", Shell::PowerShell);
        assert_eq!(ps.len(), 1);
        let block = parts("<#\ncargo test\n#>\necho hi", Shell::PowerShell);
        assert_eq!(block.len(), 1);
        assert_eq!(block[0].words, ["echo", "hi"]);
    }

    #[test]
    fn wrappers_and_inner_scripts() {
        assert_eq!(
            show("A=1 sudo timeout 60 rtk proxy cargo test"),
            [one("cargo test", None)]
        );
        assert_eq!(
            show("bash -c 'cargo build && cargo test' | cat"),
            [
                one("cargo build", Some(Op::And)),
                one("cargo test", Some(Op::Pipe)),
                one("cat", None),
            ]
        );
        assert_eq!(show("pwsh -c \"cargo test\""), [one("cargo test", None)]);
        assert_eq!(show("cmd /c cargo test"), [one("cargo test", None)]);
    }
}
