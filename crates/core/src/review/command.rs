//! The reviewer command: a template per reviewer (code defaults, overridable in Settings) with
//! `{placeholders}`, split into program and arguments before the paths go in, so a path with
//! spaces stays one argument.
//!
//! Flags come from the CLIs' own documentation (`docs/FORMATS.md`, "Reviewer commands"). If one
//! turns out wrong, set Settings `reviewer_command` instead of changing code.

use std::path::Path;

use crate::error::{Error, Result};
use crate::session::split_command;
use crate::settings::{ReviewerCli, Settings};

/// Codex CLI: `codex exec` reads the prompt from stdin (`-`), runs in a read-only sandbox, takes
/// the schema, prints JSONL events and also writes the final message to a file.
pub const CODEX_TEMPLATE: &str = "codex exec --sandbox read-only --skip-git-repo-check --ephemeral --color never --json --output-schema \"{schema_file}\" --output-last-message \"{output_file}\" -C \"{cwd}\" -";

/// Copilot CLI: `-p` takes a short instruction that points at the prompt file (the real prompt can
/// be far longer than a command line allows). `-s` prints only the answer; tools: read only, no
/// writes, no shell, no URLs. The prompt folder is allowed for reading with `--add-dir`.
pub const COPILOT_TEMPLATE: &str = "copilot -p \"Read the file {prompt_file} and follow the instructions in it exactly. Reply with only the JSON object it asks for.\" -s --no-ask-user --no-color --stream=off --add-dir \"{prompt_dir}\" --allow-tool=read --deny-tool=write --deny-tool=shell --deny-tool=url --deny-tool=memory";

pub fn default_template(reviewer: ReviewerCli) -> Option<&'static str> {
    match reviewer {
        ReviewerCli::Codex => Some(CODEX_TEMPLATE),
        ReviewerCli::Copilot => Some(COPILOT_TEMPLATE),
        ReviewerCli::None => None,
    }
}

/// The template in effect: the Settings override when not blank, else the reviewer's default.
/// `None` when no reviewer is chosen.
pub fn effective_template(settings: &Settings) -> Option<String> {
    let default = default_template(settings.reviewer_cli)?;
    Some(
        settings
            .reviewer_command
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .unwrap_or(default)
            .to_owned(),
    )
}

/// Values for the placeholders.
#[derive(Debug, Clone, Copy)]
pub struct Placeholders<'a> {
    pub prompt_file: &'a Path,
    pub schema_file: &'a Path,
    pub output_file: &'a Path,
    pub cwd: &'a Path,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub program: String,
    pub args: Vec<String>,
}

/// Splits `template` into words, then replaces placeholders inside each word.
pub fn render(template: &str, ph: &Placeholders<'_>) -> Result<Rendered> {
    let words = split_command(template);
    let Some((program, args)) = words.split_first() else {
        return Err(Error::Review("the reviewer command is empty".into()));
    };
    let prompt_dir = ph.prompt_file.parent().unwrap_or_else(|| Path::new("."));
    let sub = |word: &str| {
        word.replace("{prompt_file}", &ph.prompt_file.to_string_lossy())
            .replace("{schema_file}", &ph.schema_file.to_string_lossy())
            .replace("{output_file}", &ph.output_file.to_string_lossy())
            .replace("{cwd}", &ph.cwd.to_string_lossy())
            .replace("{prompt_dir}", &prompt_dir.to_string_lossy())
    };
    Ok(Rendered {
        program: sub(program),
        args: args.iter().map(|a| sub(a)).collect(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn ph<'a>(dir: &'a Path, cwd: &'a Path, paths: &'a [PathBuf; 3]) -> Placeholders<'a> {
        let _ = dir;
        Placeholders {
            prompt_file: &paths[0],
            schema_file: &paths[1],
            output_file: &paths[2],
            cwd,
        }
    }

    fn paths(base: &str) -> [PathBuf; 3] {
        [
            PathBuf::from(format!("{base}/prompt.md")),
            PathBuf::from(format!("{base}/schema.json")),
            PathBuf::from(format!("{base}/output.txt")),
        ]
    }

    fn arg_after<'a>(r: &'a Rendered, flag: &str) -> &'a str {
        let i = r.args.iter().position(|a| a == flag).unwrap();
        &r.args[i + 1]
    }

    #[test]
    fn codex_default_is_read_only_with_schema_and_output_file() {
        let p = paths("C:/Users/A B/Kiln Data/reviews/r1");
        let cwd = PathBuf::from("D:/My Repo/src");
        let r = render(CODEX_TEMPLATE, &ph(Path::new("."), &cwd, &p)).unwrap();
        assert_eq!(r.program, "codex");
        assert_eq!(r.args[0], "exec");
        assert_eq!(arg_after(&r, "--sandbox"), "read-only");
        assert_eq!(
            arg_after(&r, "--output-schema"),
            "C:/Users/A B/Kiln Data/reviews/r1/schema.json"
        );
        assert_eq!(
            arg_after(&r, "--output-last-message"),
            "C:/Users/A B/Kiln Data/reviews/r1/output.txt"
        );
        assert_eq!(arg_after(&r, "-C"), "D:/My Repo/src");
        assert_eq!(r.args.last().map(String::as_str), Some("-"));
        assert!(r.args.iter().any(|a| a == "--json"));
    }

    #[test]
    fn copilot_default_points_at_the_prompt_file_and_denies_writes() {
        let p = paths("/tmp/a b/r1");
        let cwd = PathBuf::from("/repo");
        let r = render(COPILOT_TEMPLATE, &ph(Path::new("."), &cwd, &p)).unwrap();
        assert_eq!(r.program, "copilot");
        let prompt = arg_after(&r, "-p");
        assert!(prompt.contains("/tmp/a b/r1/prompt.md"), "{prompt}");
        assert_eq!(arg_after(&r, "--add-dir"), "/tmp/a b/r1");
        assert!(r.args.iter().any(|a| a == "-s"));
        assert!(r.args.iter().any(|a| a == "--deny-tool=write"));
        assert!(r.args.iter().any(|a| a == "--deny-tool=shell"));
        assert!(r.args.iter().any(|a| a == "--deny-tool=url"));
        assert!(r.args.iter().any(|a| a == "--allow-tool=read"));
        assert!(r.args.iter().any(|a| a == "--stream=off"));
    }

    #[test]
    fn an_override_uses_all_placeholders_and_quoted_programs() {
        let p = paths("C:\\Program Files\\Data\\r");
        let cwd = PathBuf::from("C:\\repo with space");
        let r = render(
            "\"C:\\Tools\\My Reviewer\\rev.exe\" --in {prompt_file} --schema={schema_file} --out {output_file} --cwd {cwd}",
            &ph(Path::new("."), &cwd, &p),
        )
        .unwrap();
        assert_eq!(r.program, "C:\\Tools\\My Reviewer\\rev.exe");
        assert_eq!(r.args.len(), 7);
        assert_eq!(r.args[1], "C:\\Program Files\\Data\\r/prompt.md");
        assert_eq!(r.args[2], "--schema=C:\\Program Files\\Data\\r/schema.json");
        assert_eq!(r.args[6], "C:\\repo with space");
    }

    #[test]
    fn blank_override_falls_back_and_none_has_no_template() {
        let mut s = Settings {
            reviewer_cli: ReviewerCli::Codex,
            reviewer_command: Some("   ".into()),
            ..Settings::default()
        };
        assert_eq!(effective_template(&s).as_deref(), Some(CODEX_TEMPLATE));
        s.reviewer_command = Some(" mine {cwd} ".into());
        assert_eq!(effective_template(&s).as_deref(), Some("mine {cwd}"));
        s.reviewer_cli = ReviewerCli::None;
        assert_eq!(effective_template(&s), None);
        let p = paths("/x");
        let cwd = PathBuf::from("/c");
        assert!(render("   ", &ph(Path::new("."), &cwd, &p)).is_err());
    }
}
