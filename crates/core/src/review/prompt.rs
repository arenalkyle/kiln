//! The fixed review prompt (`REVIEW_PROMPT_V1`) and its builder.

use super::schema::{MAX_FINDINGS, MAX_TITLE_CHARS, SCHEMA_JSON};

/// Recorded in the review log, so a changed prompt is told apart from an old one.
pub const PROMPT_VERSION: &str = "v1";
/// The diff in the prompt is capped at this many bytes; files beyond it are listed, not shown.
pub const MAX_DIFF_BYTES: usize = 200_000;
/// How much of the Ticket body goes in as intent.
pub const MAX_TICKET_BODY_CHARS: usize = 2_000;

/// Markers: `{{SCOPE}}`, `{{TICKET}}`, `{{SCHEMA}}`, `{{DIFF}}` (filled in one pass, so text that
/// looks like a marker inside the diff or the Ticket is left alone).
pub const REVIEW_PROMPT_V1: &str = "\
You are a code reviewer. You review a change somebody else made and report only real problems.
You have read-only access to the repository in the current directory; do not edit anything and do not run anything that changes files.

# What to look for

Find real bugs and risks in the changed code: correctness errors, security problems, data loss, concurrency problems and broken or missing tests for changed behaviour.
Do not report style, naming, formatting, documentation or personal preferences. If you are not sure something is a problem, leave it out.
Report at most {{MAX_FINDINGS}} findings, most serious first. Zero findings is a good answer when the change is sound.

# Intent of the change

{{SCOPE}}
{{TICKET}}

# The change

{{DIFF}}

# Output

Reply with only one JSON object and nothing else: no prose before or after it, no code fence. It must match this JSON Schema (version 1):

{{SCHEMA}}

Rules for the fields: `version` is 1. `summary` is one or two sentences about the change as a whole. `id` is a short unique string such as \"f1\". `file` is the path as it appears in the diff. `line` is the line number in the new file, or null when no single line applies. `title` is at most {{MAX_TITLE}} characters. `detail` explains what goes wrong and when. `suggestion` is a short fix, or null.
";

/// One changed file with its unified patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffFile {
    pub path: String,
    pub patch: String,
}

pub struct PromptInput<'a> {
    /// "Session 01ab..." or "Ticket kiln-3, all Sessions".
    pub scope: &'a str,
    /// Title and body of the Ticket, when the review has one.
    pub ticket: Option<(&'a str, &'a str)>,
    pub files: &'a [DiffFile],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltPrompt {
    pub text: String,
    pub included: usize,
    /// Files whose patch did not fit under [`MAX_DIFF_BYTES`].
    pub omitted: Vec<String>,
}

fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find("}}") {
            Some(end) => {
                let name = &after[..end];
                match values.iter().find(|(k, _)| *k == name) {
                    Some((_, v)) => out.push_str(v),
                    None => {
                        out.push_str("{{");
                        out.push_str(name);
                        out.push_str("}}");
                    }
                }
                rest = &after[end + 2..];
            }
            None => {
                out.push_str("{{");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn cut_chars(text: &str, max: usize) -> (String, bool) {
    match text.char_indices().nth(max) {
        Some((i, _)) => (text[..i].to_owned(), true),
        None => (text.to_owned(), false),
    }
}

fn ticket_section(ticket: Option<(&str, &str)>) -> String {
    let Some((title, body)) = ticket else {
        return "There is no Ticket for this change.".into();
    };
    let (body, cut) = cut_chars(body.trim(), MAX_TICKET_BODY_CHARS);
    let mut out = format!("Ticket title: {title}\n");
    if !body.is_empty() {
        out.push_str("Ticket description:\n");
        out.push_str(&body);
        if cut {
            out.push_str("\n[description cut]");
        }
        out.push('\n');
    }
    out
}

/// The diff section: patches in order while they fit, then a note listing what did not.
fn diff_section(files: &[DiffFile]) -> (String, usize, Vec<String>) {
    let mut out = String::new();
    let mut used = 0usize;
    let mut included = 0usize;
    let mut omitted = Vec::new();
    for f in files {
        let block = format!("## {}\n```diff\n{}\n```\n\n", f.path, f.patch.trim_end());
        if used + block.len() <= MAX_DIFF_BYTES {
            used += block.len();
            included += 1;
            out.push_str(&block);
        } else {
            omitted.push(f.path.clone());
        }
    }
    if files.is_empty() {
        out.push_str("The diff is empty.\n");
    }
    if !omitted.is_empty() {
        out.push_str(&format!(
            "NOTE: the diff is capped at {} KB. {} file(s) are not shown: {}. Read them in the working tree if you need them.\n",
            MAX_DIFF_BYTES / 1000,
            omitted.len(),
            omitted.join(", ")
        ));
    }
    (out, included, omitted)
}

pub fn build(input: &PromptInput<'_>) -> BuiltPrompt {
    let (diff, included, omitted) = diff_section(input.files);
    let max_findings = MAX_FINDINGS.to_string();
    let max_title = MAX_TITLE_CHARS.to_string();
    let scope = format!("Scope: {}.", input.scope);
    let ticket = ticket_section(input.ticket);
    let text = fill(
        REVIEW_PROMPT_V1,
        &[
            ("MAX_FINDINGS", &max_findings),
            ("MAX_TITLE", &max_title),
            ("SCOPE", &scope),
            ("TICKET", &ticket),
            ("SCHEMA", SCHEMA_JSON.trim()),
            ("DIFF", &diff),
        ],
    );
    BuiltPrompt {
        text,
        included,
        omitted,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn file(path: &str, size: usize) -> DiffFile {
        DiffFile {
            path: path.into(),
            patch: format!("@@ -1 +1 @@\n+{}", "x".repeat(size)),
        }
    }

    #[test]
    fn the_prompt_has_role_intent_diff_schema_and_limits() {
        let files = [file("src/a.rs", 20)];
        let p = build(&PromptInput {
            scope: "Session 01ab",
            ticket: Some(("Fix the parser", "It panics on empty input.")),
            files: &files,
        });
        assert!(p.text.starts_with("You are a code reviewer"));
        assert!(p.text.contains("Scope: Session 01ab."));
        assert!(p.text.contains("Ticket title: Fix the parser"));
        assert!(p.text.contains("It panics on empty input."));
        assert!(p.text.contains("## src/a.rs\n```diff\n@@ -1 +1 @@"));
        assert!(p.text.contains("\"Kiln review findings v1\""));
        assert!(p.text.contains("at most 10 findings"));
        assert!(p.text.contains("at most 100 characters"));
        assert!(p.text.contains("Do not report style"));
        assert!(!p.text.contains("{{"));
        assert_eq!((p.included, p.omitted.len()), (1, 0));
    }

    #[test]
    fn a_ticket_less_review_says_so_and_long_bodies_are_cut() {
        let p = build(&PromptInput {
            scope: "Session s",
            ticket: None,
            files: &[],
        });
        assert!(p.text.contains("There is no Ticket for this change."));
        assert!(p.text.contains("The diff is empty."));
        let body = "é".repeat(MAX_TICKET_BODY_CHARS + 50);
        let p = build(&PromptInput {
            scope: "s",
            ticket: Some(("T", &body)),
            files: &[],
        });
        assert!(p.text.contains("[description cut]"));
        assert!(!p.text.contains(&"é".repeat(MAX_TICKET_BODY_CHARS + 1)));
    }

    #[test]
    fn the_diff_is_capped_and_omitted_files_are_listed() {
        let files = [
            file("small1.rs", 100),
            file("huge.rs", MAX_DIFF_BYTES),
            file("small2.rs", 100),
        ];
        let p = build(&PromptInput {
            scope: "s",
            ticket: None,
            files: &files,
        });
        assert_eq!(p.included, 2);
        assert_eq!(p.omitted, vec!["huge.rs".to_owned()]);
        assert!(p.text.contains("NOTE: the diff is capped at 200 KB"));
        assert!(p.text.contains("1 file(s) are not shown: huge.rs"));
        assert!(!p.text.contains(&"x".repeat(MAX_DIFF_BYTES)));
        assert!(p.text.contains("## small2.rs"));
    }

    #[test]
    fn markers_inside_the_diff_or_ticket_are_not_filled() {
        let files = [DiffFile {
            path: "a".into(),
            patch: "+{{SCHEMA}} {{TICKET}}".into(),
        }];
        let p = build(&PromptInput {
            scope: "s",
            ticket: Some(("{{DIFF}}", "{{SCOPE}}")),
            files: &files,
        });
        assert!(p.text.contains("+{{SCHEMA}} {{TICKET}}"));
        assert!(p.text.contains("Ticket title: {{DIFF}}"));
    }
}
