//! Unified patch parser and row model for the diff view (7.2): hunks with old and new line
//! numbers, unchanged context collapsed into expandable gaps, binary files, renames and the
//! "no newline at end of file" marker. Pure text in, rows out; the view only paints rows.

use std::collections::HashSet;

/// Unchanged lines kept on each side of a collapsed gap.
pub const KEEP_CONTEXT: usize = 3;
/// A gap hides at least this many lines (a one-line gap is not worth a button).
pub const MIN_HIDDEN: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Added,
    Removed,
    /// `\ No newline at end of file`, attached to the line before it.
    NoNewline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchLine {
    pub kind: LineKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    /// The line without its `+`/`-`/space marker and line ending.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    /// The `@@ ... @@ section` line.
    pub header: String,
    pub old_start: u32,
    pub new_start: u32,
    pub lines: Vec<PatchLine>,
}

/// One file's patch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilePatch {
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub renamed: bool,
    pub added_file: bool,
    pub deleted_file: bool,
    /// `Binary files ... differ`: there are no hunks.
    pub binary: bool,
    pub hunks: Vec<Hunk>,
}

impl FilePatch {
    /// Added and removed line counts.
    pub fn counts(&self) -> (usize, usize) {
        let mut add = 0;
        let mut del = 0;
        for l in self.hunks.iter().flat_map(|h| &h.lines) {
            match l.kind {
                LineKind::Added => add += 1,
                LineKind::Removed => del += 1,
                _ => {}
            }
        }
        (add, del)
    }
}

fn parse_range(text: &str) -> Option<(u32, u32)> {
    let text = text.trim_start_matches(['-', '+']);
    let (start, len) = match text.split_once(',') {
        Some((s, l)) => (s, l),
        None => (text, "1"),
    };
    Some((start.parse().ok()?, len.parse().ok()?))
}

/// `@@ -a,b +c,d @@ section` to `(a, b, c, d)`.
fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let rest = line.strip_prefix("@@ ")?;
    let (ranges, _) = rest.split_once(" @@")?;
    let (old, new) = ranges.split_once(' ')?;
    let (os, ol) = parse_range(old)?;
    let (ns, nl) = parse_range(new)?;
    Some((os, ol, ns, nl))
}

fn strip_ab(path: &str) -> Option<String> {
    let path = path.trim();
    if path == "/dev/null" {
        return None;
    }
    let path = path.trim_matches('"');
    Some(
        path.strip_prefix("a/")
            .or_else(|| path.strip_prefix("b/"))
            .unwrap_or(path)
            .to_owned(),
    )
}

/// Parses the patch of one file (what `git diff -- <path>` prints). Anything after a second
/// `diff --git` header is ignored.
pub fn parse(text: &str) -> FilePatch {
    let mut patch = FilePatch::default();
    let mut lines = text.lines().peekable();
    let mut seen_header = false;
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if seen_header {
                break;
            }
            seen_header = true;
            // `a/old b/new`: both halves are repeated by the `---`/`+++` lines when they matter.
            if let Some((a, b)) = rest.split_once(" b/") {
                patch.old_path = strip_ab(a);
                patch.new_path = Some(b.to_owned());
            }
        } else if let Some(p) = line.strip_prefix("rename from ") {
            patch.renamed = true;
            patch.old_path = Some(p.to_owned());
        } else if let Some(p) = line.strip_prefix("rename to ") {
            patch.renamed = true;
            patch.new_path = Some(p.to_owned());
        } else if line.starts_with("new file mode") {
            patch.added_file = true;
        } else if line.starts_with("deleted file mode") {
            patch.deleted_file = true;
        } else if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
            patch.binary = true;
        } else if let Some(p) = line.strip_prefix("--- ") {
            patch.old_path = strip_ab(p);
        } else if let Some(p) = line.strip_prefix("+++ ") {
            if let Some(n) = strip_ab(p) {
                patch.new_path = Some(n);
            }
        } else if let Some((os, ol, ns, nl)) = parse_hunk_header(line) {
            let mut hunk = Hunk {
                header: line.to_owned(),
                old_start: os,
                new_start: ns,
                lines: Vec::new(),
            };
            let (mut old_no, mut new_no) = (os, ns);
            let (mut old_left, mut new_left) = (ol, nl);
            while let Some(next) = lines.peek() {
                let marker = next.chars().next();
                let kind = match marker {
                    Some('\\') => LineKind::NoNewline,
                    _ if old_left == 0 && new_left == 0 => break,
                    Some(' ') | None => LineKind::Context,
                    Some('+') => LineKind::Added,
                    Some('-') => LineKind::Removed,
                    Some(_) => break,
                };
                let raw = lines.next().unwrap_or_default();
                let body = raw.get(1..).unwrap_or("");
                let text = body.trim_end_matches('\r').to_owned();
                let (o, n) = match kind {
                    LineKind::Context => {
                        let r = (Some(old_no), Some(new_no));
                        old_no += 1;
                        new_no += 1;
                        old_left = old_left.saturating_sub(1);
                        new_left = new_left.saturating_sub(1);
                        r
                    }
                    LineKind::Added => {
                        let r = (None, Some(new_no));
                        new_no += 1;
                        new_left = new_left.saturating_sub(1);
                        r
                    }
                    LineKind::Removed => {
                        let r = (Some(old_no), None);
                        old_no += 1;
                        old_left = old_left.saturating_sub(1);
                        r
                    }
                    LineKind::NoNewline => (None, None),
                };
                hunk.lines.push(PatchLine {
                    kind,
                    old_no: o,
                    new_no: n,
                    text,
                });
            }
            patch.hunks.push(hunk);
        }
    }
    patch
}

/// What one painted row of the diff view is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// The `@@` line of hunk `hunk`.
    Hunk { hunk: usize },
    /// Line `line` of hunk `hunk`.
    Line { hunk: usize, line: usize },
    /// `hidden` unchanged lines starting at `line` of `hunk`, behind an "expand" button.
    Gap {
        hunk: usize,
        line: usize,
        hidden: usize,
    },
}

/// Identifies a gap so it can be expanded: `(hunk, first hidden line)`.
pub type GapId = (usize, usize);

/// The rows to paint: hunk headers, changed lines with their context, and a [`Row::Gap`] for each
/// run of unchanged lines longer than the context kept on either side, unless it is in `expanded`.
pub fn rows(patch: &FilePatch, expanded: &HashSet<GapId>) -> Vec<Row> {
    let mut out = Vec::new();
    for (h, hunk) in patch.hunks.iter().enumerate() {
        out.push(Row::Hunk { hunk: h });
        let lines = &hunk.lines;
        let mut i = 0;
        while i < lines.len() {
            if lines[i].kind != LineKind::Context {
                out.push(Row::Line { hunk: h, line: i });
                i += 1;
                continue;
            }
            let start = i;
            while i < lines.len() && lines[i].kind == LineKind::Context {
                i += 1;
            }
            let end = i;
            let lead = start == 0;
            let trail = end == lines.len();
            // Lines kept next to a change on the way in and out of the run.
            let keep_head = if lead { 0 } else { KEEP_CONTEXT };
            let keep_tail = if trail { 0 } else { KEEP_CONTEXT };
            let len = end - start;
            let hidden = len.saturating_sub(keep_head + keep_tail);
            if hidden >= MIN_HIDDEN && !expanded.contains(&(h, start + keep_head)) {
                out.extend((start..start + keep_head).map(|line| Row::Line { hunk: h, line }));
                out.push(Row::Gap {
                    hunk: h,
                    line: start + keep_head,
                    hidden,
                });
                out.extend((end - keep_tail..end).map(|line| Row::Line { hunk: h, line }));
            } else {
                out.extend((start..end).map(|line| Row::Line { hunk: h, line }));
            }
        }
    }
    out
}

/// The width in characters needed for the line numbers of `patch`.
pub fn number_width(patch: &FilePatch) -> usize {
    let max = patch
        .hunks
        .iter()
        .flat_map(|h| &h.lines)
        .filter_map(|l| l.old_no.max(l.new_no))
        .max()
        .unwrap_or(0);
    max.to_string().len().max(3)
}

/// "1.5 KB" style size for the binary-file note.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    #[allow(clippy::cast_precision_loss)]
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

/// The note shown for a binary file: `binary file changed (size a → b)`.
pub fn binary_note(old: Option<u64>, new: Option<u64>) -> String {
    let size = |s: Option<u64>| s.map_or_else(|| "none".to_owned(), human_size);
    format!(
        "binary file changed (size {} \u{2192} {})",
        size(old),
        size(new)
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const EDIT: &str = "diff --git a/b.txt b/b.txt\nindex 1..2 100644\n--- a/b.txt\n+++ b/b.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n";

    #[test]
    fn parses_one_hunk_with_numbers() {
        let p = parse(EDIT);
        assert_eq!(p.old_path.as_deref(), Some("b.txt"));
        assert_eq!(p.new_path.as_deref(), Some("b.txt"));
        assert_eq!(p.hunks.len(), 1);
        let h = &p.hunks[0];
        assert_eq!(h.header, "@@ -1,3 +1,3 @@");
        let got: Vec<(LineKind, Option<u32>, Option<u32>, &str)> = h
            .lines
            .iter()
            .map(|l| (l.kind, l.old_no, l.new_no, l.text.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (LineKind::Context, Some(1), Some(1), "one"),
                (LineKind::Removed, Some(2), None, "two"),
                (LineKind::Added, None, Some(2), "TWO"),
                (LineKind::Context, Some(3), Some(3), "three"),
            ]
        );
        assert_eq!(p.counts(), (1, 1));
    }

    #[test]
    fn several_hunks_and_content_that_looks_like_headers() {
        let text = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@ fn a\n-- not a header\n+++ also content\n@@ -40 +40 @@\n-old\n+new\n";
        let p = parse(text);
        assert_eq!(p.hunks.len(), 2);
        assert_eq!(p.hunks[0].lines[0].text, "- not a header");
        assert_eq!(p.hunks[0].lines[1].text, "++ also content");
        assert_eq!(p.hunks[1].old_start, 40);
        assert_eq!(p.hunks[1].lines.len(), 2);
    }

    #[test]
    fn binary_new_and_deleted_files() {
        let bin = parse(
            "diff --git a/i.png b/i.png\nindex 1..2 100644\nBinary files a/i.png and b/i.png differ\n",
        );
        assert!(bin.binary);
        assert!(bin.hunks.is_empty());
        let new = parse(
            "diff --git a/n b/n\nnew file mode 100644\nindex 0..1\n--- /dev/null\n+++ b/n\n@@ -0,0 +1,2 @@\n+a\n+b\n",
        );
        assert!(new.added_file);
        assert_eq!(new.old_path, None);
        assert_eq!(new.new_path.as_deref(), Some("n"));
        assert_eq!(new.hunks[0].lines[1].new_no, Some(2));
        let gone = parse(
            "diff --git a/g b/g\ndeleted file mode 100644\n--- a/g\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n",
        );
        assert!(gone.deleted_file);
        assert_eq!(gone.new_path.as_deref(), Some("g"));
    }

    #[test]
    fn rename_with_and_without_edits() {
        let pure = parse(
            "diff --git a/old.txt b/new.txt\nsimilarity index 100%\nrename from old.txt\nrename to new.txt\n",
        );
        assert!(pure.renamed);
        assert_eq!(pure.old_path.as_deref(), Some("old.txt"));
        assert_eq!(pure.new_path.as_deref(), Some("new.txt"));
        assert!(pure.hunks.is_empty() && !pure.binary);
        let edited = parse(
            "diff --git a/o b/n\nsimilarity index 90%\nrename from o\nrename to n\n--- a/o\n+++ b/n\n@@ -1 +1 @@\n-x\n+y\n",
        );
        assert!(edited.renamed);
        assert_eq!(edited.hunks.len(), 1);
    }

    #[test]
    fn no_newline_marker_is_kept_without_numbers() {
        let p = parse(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n",
        );
        let kinds: Vec<LineKind> = p.hunks[0].lines.iter().map(|l| l.kind).collect();
        assert_eq!(
            kinds,
            [
                LineKind::Removed,
                LineKind::NoNewline,
                LineKind::Added,
                LineKind::NoNewline
            ]
        );
        assert_eq!(p.hunks[0].lines[1].new_no, None);
        assert_eq!(p.counts(), (1, 1));
    }

    #[test]
    fn crlf_is_trimmed() {
        let p = parse("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\r\n+b\r\n");
        assert_eq!(p.hunks[0].lines[0].text, "a");
    }

    fn big(context_before: usize, context_after: usize) -> FilePatch {
        let mut t = format!(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,{} +1,{} @@\n",
            context_before + 1 + context_after,
            context_before + 1 + context_after
        );
        for i in 0..context_before {
            t.push_str(&format!(" c{i}\n"));
        }
        t.push_str("-old\n+new\n");
        for i in 0..context_after {
            t.push_str(&format!(" d{i}\n"));
        }
        // The counts above include the changed line once per side.
        parse(&t)
    }

    #[test]
    fn long_context_collapses_and_expands() {
        let p = big(20, 20);
        let collapsed = rows(&p, &HashSet::new());
        let gaps: Vec<&Row> = collapsed
            .iter()
            .filter(|r| matches!(r, Row::Gap { .. }))
            .collect();
        assert_eq!(gaps.len(), 2);
        // header + gap + 3 + change(2) + 3 + gap
        assert_eq!(collapsed.len(), 1 + 1 + 3 + 2 + 3 + 1);
        assert_eq!(
            collapsed[1],
            Row::Gap {
                hunk: 0,
                line: 0,
                hidden: 17
            }
        );
        let mut open = HashSet::new();
        open.insert((0, 0));
        let one = rows(&p, &open);
        assert_eq!(one.len(), collapsed.len() - 1 + 17);
        open.insert((0, 20 + 2 + 3));
        let all = rows(&p, &open);
        assert_eq!(all.len(), 1 + p.hunks[0].lines.len());
    }

    #[test]
    fn short_context_is_never_collapsed() {
        let p = big(5, 5);
        // Leading 5 lines keep 3 and hide 2 (< MIN_HIDDEN): shown whole.
        assert!(
            !rows(&p, &HashSet::new())
                .iter()
                .any(|r| matches!(r, Row::Gap { .. }))
        );
    }

    #[test]
    fn middle_run_keeps_context_on_both_sides() {
        let mut t =
            String::from("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,14 +1,14 @@\n-a\n+A\n");
        for i in 0..10 {
            t.push_str(&format!(" m{i}\n"));
        }
        t.push_str("-z\n+Z\n");
        let p = parse(&t);
        let r = rows(&p, &HashSet::new());
        assert!(r.contains(&Row::Gap {
            hunk: 0,
            line: 5,
            hidden: 4
        }));
    }

    #[test]
    fn binary_note_and_sizes() {
        assert_eq!(human_size(10), "10 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(
            binary_note(Some(10), Some(2048)),
            "binary file changed (size 10 B \u{2192} 2.0 KB)"
        );
        assert_eq!(
            binary_note(None, Some(1)),
            "binary file changed (size none \u{2192} 1 B)"
        );
    }

    #[test]
    fn ten_thousand_line_patches_build_rows_fast() {
        let mut t = String::from("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,20000 +1,20000 @@\n");
        for i in 0..10_000 {
            t.push_str(&format!("-old {i}\n+new {i}\n"));
        }
        let started = std::time::Instant::now();
        let p = parse(&t);
        let r = rows(&p, &HashSet::new());
        assert_eq!(r.len(), 1 + 20_000);
        assert!(started.elapsed().as_millis() < 1000);
    }
}
