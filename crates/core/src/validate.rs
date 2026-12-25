//! Pure validators for Settings fields and Workspace creation, shared by every front end.

use std::collections::HashSet;

use crate::settings::{ExternalPrefix, Settings, TERMINAL_FONT_SIZE_RANGE};
use crate::workspace::validate_prefix;

/// Most folders the no-code-comments rule can name (see `no_comment_repos`).
pub const MAX_NO_COMMENT_REPOS: usize = 10;

/// A validation failure tied to a named field (so a UI can show it inline).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    pub field: &'static str,
    pub message: String,
}

impl FieldError {
    fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self {
            field,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for FieldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

/// Parse "done retention days": a positive whole number.
pub fn parse_retention_days(text: &str) -> Result<u32, FieldError> {
    let field = "done_retention_days";
    let n: u32 = text
        .trim()
        .parse()
        .map_err(|_| FieldError::new(field, "enter a whole number of days"))?;
    if n == 0 {
        return Err(FieldError::new(field, "must be at least 1 day"));
    }
    Ok(n)
}

/// An ID prefix (own or External), with the same rule as `validate_prefix`.
pub fn check_id_prefix(field: &'static str, prefix: &str) -> Result<(), FieldError> {
    validate_prefix(prefix).map_err(|_| {
        FieldError::new(
            field,
            "use ASCII letters and digits, starting with a letter",
        )
    })
}

/// A URL template must be non-empty and contain `{id}`.
pub fn check_url_template(template: &str) -> Result<(), FieldError> {
    let field = "url_template";
    if template.trim().is_empty() {
        return Err(FieldError::new(field, "enter a URL template"));
    }
    if !template.contains("{id}") {
        return Err(FieldError::new(field, "template must contain {id}"));
    }
    Ok(())
}

/// Validate External prefix rows: each prefix and template, and no duplicate prefixes
/// (compared case-insensitively). Returns one error per bad row index.
pub fn check_external_prefixes(rows: &[ExternalPrefix]) -> Vec<(usize, FieldError)> {
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    for (i, row) in rows.iter().enumerate() {
        if let Err(e) = check_id_prefix("external_prefix", &row.prefix) {
            errors.push((i, e));
        } else if !seen.insert(row.prefix.to_ascii_lowercase()) {
            errors.push((i, FieldError::new("external_prefix", "duplicate prefix")));
        }
        if let Err(e) = check_url_template(&row.url_template) {
            errors.push((i, e));
        }
    }
    errors
}

/// Validate every field of `settings`; empty means valid.
pub fn validate_settings(settings: &Settings) -> Vec<FieldError> {
    let mut errors = Vec::new();
    if let Err(e) = check_id_prefix("id_prefix", &settings.id_prefix) {
        errors.push(e);
    }
    if settings.agent_command.trim().is_empty() {
        errors.push(FieldError::new("agent_command", "enter a command"));
    }
    if settings.done_retention_days == 0 {
        errors.push(FieldError::new(
            "done_retention_days",
            "must be at least 1 day",
        ));
    }
    if !TERMINAL_FONT_SIZE_RANGE.contains(&settings.terminal_font_size) {
        errors.push(FieldError::new(
            "terminal_font_size",
            "enter a whole number from 9 to 28",
        ));
    }
    errors.extend(
        check_external_prefixes(&settings.external_prefixes)
            .into_iter()
            .map(|(_, e)| e),
    );
    if settings.no_comment_repos.len() > MAX_NO_COMMENT_REPOS {
        errors.push(FieldError::new(
            "no_comment_repos",
            format!("at most {MAX_NO_COMMENT_REPOS} folders"),
        ));
    }
    if settings.no_comment_repos.iter().any(|p| !p.is_absolute()) {
        errors.push(FieldError::new(
            "no_comment_repos",
            "use absolute folder paths",
        ));
    }
    errors.extend(
        settings
            .unusable_keys()
            .into_iter()
            .map(|key| FieldError::new(key, "not a value Kiln can use; the default applies")),
    );
    errors
}

/// A new Workspace folder name: one path component, no separators, not `.`/`..`.
pub fn check_workspace_name(name: &str) -> Result<(), FieldError> {
    let field = "name";
    let name = name.trim();
    if name.is_empty() {
        return Err(FieldError::new(field, "enter a folder name"));
    }
    if name == "." || name == ".." || name.contains(['/', '\\', ':']) {
        return Err(FieldError::new(
            field,
            "use a plain folder name (no slashes or colons)",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::DEFAULT_ID_PREFIX;

    fn row(p: &str, t: &str) -> ExternalPrefix {
        ExternalPrefix {
            prefix: p.into(),
            url_template: t.into(),
        }
    }

    #[test]
    fn retention_days() {
        assert_eq!(parse_retention_days(" 30 ").unwrap(), 30);
        assert_eq!(parse_retention_days("1").unwrap(), 1);
        for bad in ["", "0", "-3", "1.5", "abc", "99999999999"] {
            assert!(parse_retention_days(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn terminal_font_size_limits() {
        let mut s = Settings::default();
        for ok in [9, 18, 28] {
            s.terminal_font_size = ok;
            assert!(validate_settings(&s).is_empty(), "{ok}");
        }
        for bad in [0, 8, 29] {
            s.terminal_font_size = bad;
            assert_eq!(
                validate_settings(&s)[0].field,
                "terminal_font_size",
                "{bad}"
            );
        }
    }

    #[test]
    fn external_prefix_rules() {
        assert!(check_id_prefix("external_prefix", "UX").is_ok());
        for bad in ["", "1UX", "U-X", "U X"] {
            assert!(check_id_prefix("external_prefix", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn url_template_rules() {
        assert!(check_url_template("https://linear.app/acme/issue/{id}").is_ok());
        assert!(check_url_template("").is_err());
        assert!(check_url_template("   ").is_err());
        assert!(check_url_template("https://example.test/").is_err());
        assert!(check_url_template("https://example.test/{ID}").is_err());
    }

    #[test]
    fn external_rows_flag_bad_and_duplicate() {
        let rows = [
            row("UX", "https://a.test/{id}"),
            row("ux", "https://b.test/{id}"),
            row("9", "https://c.test/{id}"),
            row("OK", "nope"),
        ];
        let errs = check_external_prefixes(&rows);
        let idx: Vec<usize> = errs.iter().map(|(i, _)| *i).collect();
        assert_eq!(idx, vec![1, 2, 3]);
        assert!(check_external_prefixes(&rows[..1]).is_empty());
    }

    #[test]
    fn no_comment_repos_limit_and_absolute_paths() {
        let mut s = Settings {
            no_comment_repos: (0..MAX_NO_COMMENT_REPOS)
                .map(|i| std::env::temp_dir().join(format!("r{i}")))
                .collect(),
            ..Settings::default()
        };
        assert!(validate_settings(&s).is_empty());
        s.no_comment_repos
            .push(std::env::temp_dir().join("one-more"));
        assert_eq!(validate_settings(&s)[0].field, "no_comment_repos");
        s.no_comment_repos = vec![std::path::PathBuf::from("relative/repo")];
        assert_eq!(validate_settings(&s)[0].field, "no_comment_repos");
    }

    #[test]
    fn default_prefix_is_kiln_and_valid() {
        assert_eq!(DEFAULT_ID_PREFIX, "kiln");
        assert_eq!(Settings::default().id_prefix, "kiln");
        assert!(validate_settings(&Settings::default()).is_empty());
    }

    #[test]
    fn settings_validation_collects_errors() {
        let s = Settings {
            id_prefix: "1x".into(),
            agent_command: "  ".into(),
            done_retention_days: 0,
            external_prefixes: vec![row("U", "x")],
            ..Settings::default()
        };
        let fields: Vec<_> = validate_settings(&s).iter().map(|e| e.field).collect();
        assert_eq!(
            fields,
            [
                "id_prefix",
                "agent_command",
                "done_retention_days",
                "url_template"
            ]
        );
    }

    #[test]
    fn workspace_names() {
        assert!(check_workspace_name("notes").is_ok());
        assert!(check_workspace_name("My Notes 2").is_ok());
        for bad in ["", " ", ".", "..", "a/b", "a\\b", "c:x"] {
            assert!(check_workspace_name(bad).is_err(), "{bad}");
        }
    }
}
