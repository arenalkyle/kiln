//! File paths written in text: found under a character of a line (terminal output, a markdown
//! link) and resolved to a file that exists. Finding is pure; [`resolve`] and [`resolve_link`]
//! read the filesystem, so call them off the UI thread.

use std::path::{Path, PathBuf};

/// A longer "path" is not looked up.
const MAX_PATH_CHARS: usize = 1024;

/// One reading of the text under the pointer as a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathRef {
    pub path: String,
    /// 1-based.
    pub line: Option<u32>,
    /// 1-based.
    pub column: Option<u32>,
    /// Characters of the line it spans, position suffix included; `end` is exclusive.
    pub start: usize,
    pub end: usize,
}

/// The ways to read a path around character `index` of `line`, most specific first.
///
/// At `for (open, close) in quoted(&chars)`: Quoted: may hold spaces.
///
/// At `let word = |stop: &dyn Fn(char) -> bool|`: The word, then the narrower piece of it between
/// brackets, `=` and the like.
///
/// At `if r.line.is_none()`: `file.ts(12,5)` when the word stopped at the bracket.
pub fn candidates_at(line: &str, index: usize) -> Vec<PathRef> {
    let chars: Vec<char> = line.chars().collect();
    let mut out: Vec<PathRef> = Vec::new();
    if index >= chars.len() {
        return out;
    }
    let mut push = |r: Option<PathRef>| {
        if let Some(r) = r
            && r.start <= index
            && index < r.end
            && !out.iter().any(|o| o.path == r.path && o.line == r.line)
        {
            out.push(r);
        }
    };
    for (open, close) in quoted(&chars) {
        if open < index && index <= close {
            let mut r = reference(&chars, open + 1, close);
            if let Some(r) = r.as_mut()
                && r.line.is_none()
                && let Some((l, c, end)) = trailing_position(&chars, close + 1)
            {
                (r.line, r.column, r.end) = (Some(l), c, end);
            }
            push(r);
        }
    }
    let word = |stop: &dyn Fn(char) -> bool| {
        if stop(chars[index]) {
            return None;
        }
        let start = chars[..index].iter().rposition(|&c| stop(c));
        let end = chars[index..].iter().position(|&c| stop(c));
        Some((
            start.map_or(0, |i| i + 1),
            end.map_or(chars.len(), |i| index + i),
        ))
    };
    let space = |c: char| c.is_whitespace();
    let part = |c: char| c.is_whitespace() || "()[]<>{}=,;|\"'`".contains(c);
    for stop in [&space as &dyn Fn(char) -> bool, &part] {
        if let Some((start, end)) = word(stop) {
            let r = reference(&chars, start, end).map(|mut r| {
                if r.line.is_none()
                    && let Some((l, c, end)) = trailing_position(&chars, r.end)
                {
                    (r.line, r.column, r.end) = (Some(l), c, end);
                }
                r
            });
            push(r);
        }
    }
    out
}

/// Index pairs of matching quotes. An apostrophe inside a word does not open one.
fn quoted(chars: &[char]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    for q in ['"', '\'', '`'] {
        let mut open = None;
        for (i, &c) in chars.iter().enumerate() {
            if c != q {
                continue;
            }
            match open {
                Some(o) => {
                    pairs.push((o, i));
                    open = None;
                }
                None if q == '\'' && i > 0 && chars[i - 1].is_alphanumeric() => {}
                None => open = Some(i),
            }
        }
    }
    pairs
}

fn number(chars: &[char], mut at: usize) -> Option<(u32, usize)> {
    let from = at;
    let mut n: u32 = 0;
    while let Some(d) = chars.get(at).and_then(|c| c.to_digit(10)) {
        n = n.saturating_mul(10).saturating_add(d);
        at += 1;
    }
    (at > from).then_some((n, at))
}

/// `:12`, `:12:5`, `(12)`, `(12,5)` or `, line 12` starting at `at`.
///
/// At `let word: String = …`: Python tracebacks.
fn trailing_position(chars: &[char], at: usize) -> Option<(u32, Option<u32>, usize)> {
    match chars.get(at)? {
        ':' => {
            let (line, end) = number(chars, at + 1)?;
            match chars.get(end) {
                Some(':') => match number(chars, end + 1) {
                    Some((col, e)) => Some((line, Some(col), e)),
                    None => Some((line, None, end)),
                },
                _ => Some((line, None, end)),
            }
        }
        '(' => {
            let (line, end) = number(chars, at + 1)?;
            match chars.get(end)? {
                ')' => Some((line, None, end + 1)),
                ',' => {
                    let (col, e) = number(chars, end + 1)?;
                    (chars.get(e) == Some(&')')).then_some((line, Some(col), e + 1))
                }
                _ => None,
            }
        }
        ',' => {
            let word: String = chars[at..].iter().take(7).collect();
            let (line, end) = (word == ", line ")
                .then(|| number(chars, at + 7))
                .flatten()?;
            Some((line, None, end))
        }
        _ => None,
    }
}

/// Reads `chars[start..end]` as a path, with punctuation trimmed and a position split off.
///
/// At `let mut path_end = end;`: A position: the first `:digits` (not a drive letter's colon) or a
/// closing `(l,c)`.
///
/// At `while position.is_none()`: Unbalanced closing bracket, as in `(see a.rs)`.
///
/// At `let whole: String = …`: A URL's scheme is cut off at its colon, so look at the whole word
/// too.
fn reference(chars: &[char], mut start: usize, mut end: usize) -> Option<PathRef> {
    while start < end && "([{<\"'`".contains(chars[start]) {
        start += 1;
    }
    let trim = |chars: &[char], start: usize, end: &mut usize| {
        while *end > start && ".,;:!?\"'`>]}".contains(chars[*end - 1]) {
            *end -= 1;
        }
    };
    trim(chars, start, &mut end);
    let mut path_end = end;
    let mut position = None;
    for at in start + 2..end {
        if chars[at] == ':' {
            path_end = at;
            position = trailing_position(&chars[..end], at);
            break;
        }
        if chars[at] == '(' {
            let found = trailing_position(&chars[..end], at);
            if found.is_some_and(|f| f.2 == end) {
                path_end = at;
                position = found;
                break;
            }
        }
    }
    while position.is_none()
        && path_end > start
        && chars[path_end - 1] == ')'
        && !chars[start..path_end].contains(&'(')
    {
        path_end -= 1;
        end = path_end;
    }
    if path_end <= start || path_end - start > MAX_PATH_CHARS {
        return None;
    }
    let path: String = chars[start..path_end].iter().collect();
    let url = path.contains("://") || path.starts_with("mailto:");
    let whole: String = chars[start..end].iter().collect();
    if url || whole.contains("://") || matches!(path.trim(), "" | "." | "..") {
        return None;
    }
    let (line, column, end) = match position {
        Some((l, c, e)) => (Some(l), c, e),
        None => (None, None, path_end),
    };
    Some(PathRef {
        path,
        line,
        column,
        start,
        end,
    })
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// `path` as the OS writes it: `~`, and on Windows the `/c/dir` form of Unix-like shells.
fn expand(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\"))
        && let Some(home) = home()
    {
        return home.join(rest);
    }
    if cfg!(windows) {
        let b = path.as_bytes();
        if b.len() > 2 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b'/' {
            return PathBuf::from(format!("{}:{}", b[1] as char, &path[2..]));
        }
    }
    PathBuf::from(path)
}

/// The existing file `path` names, relative ones tried against each of `bases` in turn.
pub fn resolve(path: &str, bases: &[PathBuf]) -> Option<PathBuf> {
    let path = expand(path);
    let tidy = |p: PathBuf| p.components().collect::<PathBuf>();
    if path.is_absolute() || path.has_root() {
        return path.is_file().then(|| tidy(path));
    }
    bases
        .iter()
        .map(|b| tidy(b.join(&path)))
        .find(|p| p.is_file())
}

/// `bases`, then the root of each one's repository (tools often print paths from there). A
/// `.git` file counts, as in a worktree.
fn with_repo_roots(bases: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = bases.to_vec();
    for base in bases {
        if let Some(root) = base.ancestors().find(|a| a.join(".git").exists())
            && !out.iter().any(|b| b == root)
        {
            out.push(root.to_path_buf());
        }
    }
    out
}

/// The first reading of the text at `index` that names an existing file. A relative one is
/// tried against each of `bases`, then against their repository roots.
pub fn find(line: &str, index: usize, bases: &[PathBuf]) -> Option<(PathRef, PathBuf)> {
    let candidates = candidates_at(line, index);
    if candidates.is_empty() {
        return None;
    }
    let bases = with_repo_roots(bases);
    candidates
        .into_iter()
        .find_map(|r| resolve(&r.path, &bases).map(|p| (r, p)))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A markdown link that points at a file: `notes.md`, `src/a.rs#L12`, `a.rs:12`, `file:///x`.
/// `base` is the folder of the document. `None` for web links and missing files.
///
/// At `Some(rest) if cfg!(windows) => …`: `file:///C:/x` keeps no leading slash; `file:///x` keeps
/// it.
pub fn resolve_link(url: &str, base: &Path) -> Option<(PathBuf, Option<u32>)> {
    let url = url.trim();
    let url = match url.strip_prefix("file://") {
        Some(rest) if cfg!(windows) => rest.trim_start_matches('/'),
        Some(rest) => rest,
        None => url,
    };
    let (path, fragment) = url.split_once('#').unwrap_or((url, ""));
    let decoded = percent_decode(path);
    let bases = [base.to_path_buf()];
    let from_fragment = fragment
        .strip_prefix('L')
        .and_then(|f| f.split(['-', 'C']).next())
        .and_then(|f| f.parse().ok());
    if let Some(found) = resolve(&decoded, &bases) {
        return Some((found, from_fragment));
    }
    let chars: Vec<char> = decoded.chars().collect();
    let r = reference(&chars, 0, chars.len())?;
    if decoded.contains("://") {
        return None;
    }
    resolve(&r.path, &bases).map(|p| (p, r.line.or(from_fragment)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The first candidate at the character where `under` starts in `line`.
    fn first(line: &str, under: &str) -> Option<(String, Option<u32>, Option<u32>)> {
        let index = line[..line.find(under).unwrap()].chars().count();
        candidates_at(line, index)
            .into_iter()
            .next()
            .map(|r| (r.path, r.line, r.column))
    }

    fn all(line: &str, under: &str) -> Vec<String> {
        let index = line[..line.find(under).unwrap()].chars().count();
        candidates_at(line, index)
            .into_iter()
            .map(|r| r.path)
            .collect()
    }

    #[test]
    fn unix_and_windows_paths_with_positions() {
        for (line, under, want) in [
            ("  --> src/main.rs:12:5", "main", ("src/main.rs", 12, 5)),
            (r"C:\Dev\a.rs:3: oops", "Dev", (r"C:\Dev\a.rs", 3, 0)),
            ("/usr/lib/x.py:40:let y", "usr", ("/usr/lib/x.py", 40, 0)),
            ("src/app.ts(7,9): error", "app", ("src/app.ts", 7, 9)),
            (r"..\x\y.cs(7): warning", "y.cs", (r"..\x\y.cs", 7, 0)),
            (r#"File "a b.py", line 9, in f"#, "b.py", ("a b.py", 9, 0)),
        ] {
            let (path, l, c) = first(line, under).unwrap();
            assert_eq!(
                (path.as_str(), l.unwrap_or(0), c.unwrap_or(0)),
                want,
                "{line}"
            );
        }
    }

    #[test]
    fn punctuation_around_a_path_is_not_part_of_it() {
        for line in [
            "see src/a.rs.",
            "(src/a.rs)",
            "[src/a.rs]:",
            "'src/a.rs',",
            "open `src/a.rs`",
            "[link](src/a.rs)",
            "--file=src/a.rs",
        ] {
            assert!(all(line, "a.rs").contains(&"src/a.rs".to_owned()), "{line}");
        }
    }

    /// At `assert_eq!(first("it's in a.rs isn't it", …`: An apostrophe is not a quote.
    #[test]
    fn quoted_paths_keep_spaces() {
        let line = r#"Saved "C:\My Files\a note.txt":4 ok"#;
        assert_eq!(
            first(line, "note"),
            Some((r"C:\My Files\a note.txt".to_owned(), Some(4), None))
        );
        assert_eq!(first("it's in a.rs isn't it", "a.rs").unwrap().0, "a.rs");
    }

    #[test]
    fn urls_blank_space_and_dots_are_not_paths() {
        assert!(all("go to https://x.org/a.rs now", "x.org").is_empty());
        assert!(candidates_at("a  b", 1).is_empty());
        assert!(candidates_at("cd ..", 3).is_empty());
        assert!(candidates_at("short", 99).is_empty());
    }

    /// At `assert!(candidates_at("é src/a.rs:12:5: x", …`: Pointing at the trailing colon is
    /// pointing at nothing.
    #[test]
    fn the_span_covers_the_path_and_its_position() {
        let r = &candidates_at("é src/a.rs:12:5: x", 4)[0];
        assert_eq!((r.start, r.end), (2, 15));
        assert!(candidates_at("é src/a.rs:12:5: x", 15).is_empty());
    }

    /// At `let abs = format!("{}:7", …`: Absolute, with no base at all.
    #[test]
    fn only_existing_files_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("sub dir"), dir.path().join("src"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("x.txt"), "").unwrap();
        std::fs::write(b.join("y.rs"), "").unwrap();
        let bases = [dir.path().to_path_buf()];
        let (r, p) = find("at ./src/y.rs:2 now", 8, &bases).unwrap();
        assert_eq!((p, r.line), (b.join("y.rs"), Some(2)));
        let (_, p) = find(r#"in "sub dir/x.txt""#, 9, &bases).unwrap();
        assert_eq!(p, a.join("x.txt"));
        let abs = format!("{}:7", b.join("y.rs").display());
        let quoted = format!("\"{abs}\"");
        assert!(find(&quoted, 3, &[]).is_some());
        assert!(find("src/missing.rs", 2, &bases).is_none());
        assert!(find("src", 1, &bases).is_none(), "folders are not files");
    }

    /// At `let near = …`: The current folder wins over the root.
    #[test]
    fn repo_root_relative_paths_are_found_from_a_subfolder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let sub = root.join("crates").join("core");
        std::fs::create_dir_all(sub.join("src")).unwrap();
        std::fs::write(root.join(".git"), "gitdir: elsewhere").unwrap();
        std::fs::write(sub.join("src").join("x.rs"), "").unwrap();
        let line = "--> crates/core/src/x.rs:12";
        let (r, p) = find(line, 5, std::slice::from_ref(&sub)).unwrap();
        assert_eq!((p, r.line), (sub.join("src").join("x.rs"), Some(12)));
        let near = sub.join("crates").join("core").join("src");
        std::fs::create_dir_all(&near).unwrap();
        std::fs::write(near.join("x.rs"), "").unwrap();
        let (_, p) = find(line, 5, &[sub]).unwrap();
        assert_eq!(p, near.join("x.rs"));
    }

    #[test]
    fn markdown_links_resolve_beside_the_document() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a b.md"), "").unwrap();
        std::fs::write(dir.path().join("c.rs"), "").unwrap();
        let at = |url: &str| resolve_link(url, dir.path());
        assert_eq!(at("a%20b.md"), Some((dir.path().join("a b.md"), None)));
        assert_eq!(
            at("c.rs#L12-L14"),
            Some((dir.path().join("c.rs"), Some(12)))
        );
        assert_eq!(at("c.rs:3"), Some((dir.path().join("c.rs"), Some(3))));
        assert_eq!(at("https://example.org/c.rs"), None);
        assert_eq!(at("nope.md"), None);
    }
}
