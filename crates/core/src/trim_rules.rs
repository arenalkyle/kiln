//! 55.1's rules for shortening output, shared with `kiln-hook`, which compiles this file too
//! (it has no dependencies, so only `std` may be used here).

/// Longest line kept whole, in characters.
pub(crate) const LINE_CAP: usize = 500;
/// Characters reserved for one mark.
pub(crate) const MARK: usize = 40;
/// Lines kept from the start and from the end.
const EDGE: usize = 40;
/// Lines from the end that are kept before anything else.
const LAST: usize = 10;

/// `line` cut to `max` characters, with a mark when something is left out.
pub(crate) fn cut_line(line: &str, max: usize) -> String {
    match line.char_indices().nth(max) {
        None => line.to_owned(),
        Some((at, _)) => format!(
            "{}[Kiln: {} characters left out of this line]",
            &line[..at],
            line[at..].chars().count()
        ),
    }
}

/// How strongly a line looks like a failure: 2 where a tool reports one, 1 where a word of it
/// appears, 0 otherwise. Lines of passed tests are 0 whatever the test is called.
pub(crate) fn failure(line: &str) -> u8 {
    let start = line.trim_start();
    if start.starts_with("PASS ") || (start.starts_with("test ") && start.ends_with("... ok")) {
        return 0;
    }
    if ["FAIL", "error", "Error", "ERROR", "fatal:", "panic"]
        .iter()
        .any(|p| start.starts_with(p))
        || line.contains("panicked at")
    {
        return 2;
    }
    let bytes = line.as_bytes();
    let words: [&[u8]; 5] = [b"error", b"fail", b"panic", b"exception", b"fatal"];
    let found = (0..bytes.len()).any(|i| {
        matches!(bytes[i] | 0x20, b'e' | b'f' | b'p')
            && words.iter().any(|w| {
                bytes
                    .get(i..i + w.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(w))
            })
    });
    u8::from(found)
}

/// Which lines stay, within a budget of characters.
struct Pick {
    costs: Vec<usize>,
    keep: Vec<bool>,
    used: usize,
    budget: usize,
}

impl Pick {
    /// Keeps line `i` when it fits, counting the marks it adds or removes.
    fn add(&mut self, i: usize) {
        if self.keep.get(i) != Some(&false) {
            return;
        }
        let before = i > 0 && !self.keep[i - 1];
        let after = self.keep.get(i + 1) == Some(&false);
        let mut used = self.used + self.costs[i];
        if before && after {
            used += MARK;
        } else if !before && !after {
            used = used.saturating_sub(MARK);
        }
        if used <= self.budget {
            self.used = used;
            self.keep[i] = true;
        }
    }
}

/// The first and last lines and every failure with 2 lines around it, with a mark at every gap.
/// When not all of that fits: the last few lines, then failures, then the end, the start and the
/// lines around failures.
pub(crate) fn failures_and_edges(text: &str, budget: usize, path: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    let cap = LINE_CAP.min(budget / 4);
    let marks: Vec<u8> = lines.iter().map(|l| failure(l)).collect();
    let mut pick = Pick {
        costs: lines
            .iter()
            .map(|l| match l.char_indices().nth(cap) {
                None => l.chars().count() + 1,
                Some(_) => cap + MARK + 10,
            })
            .collect(),
        keep: vec![false; total],
        used: MARK,
        budget: budget.saturating_sub(path.chars().count() + 3 * MARK),
    };
    (total.saturating_sub(LAST)..total)
        .rev()
        .for_each(|i| pick.add(i));
    for level in [2, 1] {
        (0..total)
            .filter(|&i| marks[i] == level)
            .for_each(|i| pick.add(i));
    }
    (total.saturating_sub(EDGE)..total)
        .rev()
        .for_each(|i| pick.add(i));
    (0..EDGE.min(total)).for_each(|i| pick.add(i));
    for distance in [1, 2] {
        for i in (0..total).filter(|&i| marks[i] > 0) {
            if let Some(above) = i.checked_sub(distance) {
                pick.add(above);
            }
            pick.add(i + distance);
        }
    }
    let mut out = String::new();
    let (mut gap, mut shown, mut missed) = (0, 0, 0);
    for (i, line) in lines.iter().enumerate() {
        if pick.keep[i] {
            if gap > 0 {
                out.push_str(&format!("[Kiln: {gap} lines left out]\n"));
                gap = 0;
            }
            out.push_str(&cut_line(line, cap));
            out.push('\n');
            shown += 1;
        } else {
            gap += 1;
            missed += usize::from(marks[i] > 0);
        }
    }
    if gap > 0 {
        out.push_str(&format!("[Kiln: {gap} lines left out]\n"));
    }
    let failures = match missed {
        0 => String::new(),
        n => format!(" {n} lines that look like failures did not fit."),
    };
    out.push_str(&format!(
        "[Kiln: {shown} of {total} lines shown.{failures} All of it: {path}]"
    ));
    out
}
