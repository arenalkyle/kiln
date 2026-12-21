//! Frontmatter values: YAML reads through `Reader`, inline rendering of typed values.

use std::path::Path;

use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};
use yaml_rust2::{Yaml, YamlLoader, yaml::Hash};

use super::TicketId;
use crate::error::{Error, Result};

const RESERVED: [&str; 8] = ["true", "false", "null", "yes", "no", "on", "off", "~"];

fn scalar(value: &Yaml) -> Option<String> {
    match value {
        Yaml::String(s) | Yaml::Real(s) => Some(s.clone()),
        Yaml::Integer(i) => Some(i.to_string()),
        Yaml::Boolean(b) => Some(b.to_string()),
        _ => None,
    }
}

/// Typed access to a parsed frontmatter mapping. Null values count as absent.
pub(super) struct Reader<'a> {
    hash: Hash,
    path: &'a Path,
}

impl<'a> Reader<'a> {
    pub(super) fn load(text: &str, path: &'a Path) -> Result<Self> {
        let err = |message: String| Error::Parse {
            path: path.to_path_buf(),
            message,
        };
        let docs =
            YamlLoader::load_from_str(text).map_err(|e| err(format!("frontmatter YAML: {e}")))?;
        let hash = match docs.into_iter().next() {
            None | Some(Yaml::Null) => Hash::new(),
            Some(Yaml::Hash(hash)) => hash,
            Some(_) => {
                return Err(err(
                    "frontmatter must be a mapping of keys to values".to_owned()
                ));
            }
        };
        Ok(Self { hash, path })
    }

    pub(super) fn error(&self, key: &str, message: &str) -> Error {
        Error::Parse {
            path: self.path.to_path_buf(),
            message: format!("`{key}`: {message}"),
        }
    }

    fn value(&self, key: &str) -> Option<&Yaml> {
        self.hash
            .get(&Yaml::String(key.to_owned()))
            .filter(|v| !matches!(v, Yaml::Null))
    }

    pub(super) fn has(&self, key: &str) -> bool {
        self.value(key).is_some()
    }

    pub(super) fn text(&self, key: &str) -> Result<Option<String>> {
        self.value(key)
            .map(|v| scalar(v).ok_or_else(|| self.error(key, "expected a string")))
            .transpose()
    }

    pub(super) fn required_text(&self, key: &str) -> Result<String> {
        self.text(key)?
            .ok_or_else(|| self.error(key, "is required"))
    }

    pub(super) fn texts(&self, key: &str) -> Result<Vec<String>> {
        match self.value(key) {
            None => Ok(Vec::new()),
            Some(Yaml::Array(items)) => items
                .iter()
                .map(|v| scalar(v).ok_or_else(|| self.error(key, "list items must be scalars")))
                .collect(),
            Some(_) => Err(self.error(key, "expected a list")),
        }
    }

    pub(super) fn ids(&self, key: &str) -> Result<Vec<TicketId>> {
        self.texts(key)?
            .iter()
            .map(|s| TicketId::parse(s))
            .collect()
    }

    pub(super) fn id(&self, key: &str) -> Result<Option<TicketId>> {
        self.text(key)?.map(|s| TicketId::parse(&s)).transpose()
    }

    pub(super) fn time(&self, key: &str) -> Result<Option<OffsetDateTime>> {
        self.text(key)?
            .map(|s| {
                OffsetDateTime::parse(&s, &Rfc3339)
                    .map(|t| t.to_offset(UtcOffset::UTC))
                    .map_err(|_| self.error(key, "expected an RFC 3339 timestamp"))
            })
            .transpose()
    }
}

/// True when `value` can be written as a YAML plain scalar and reads back as the same string.
fn plain_safe(value: &str) -> bool {
    value
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && !value.ends_with(' ')
        && value.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '/' | '-' | '(' | ')')
        })
        && !RESERVED.iter().any(|r| value.eq_ignore_ascii_case(r))
}

/// Renders a string as a YAML scalar: plain when safe, otherwise single-quoted.
pub(super) fn render_scalar(value: &str) -> Result<String> {
    if value.contains(['\n', '\r']) {
        return Err(Error::Serialize {
            what: "ticket value",
            message: format!("{value:?} must be a single line"),
        });
    }
    if plain_safe(value) {
        Ok(value.to_owned())
    } else {
        Ok(format!("'{}'", value.replace('\'', "''")))
    }
}

/// Renders a flow-style list: `[a, b]`.
pub(super) fn render_list(items: &[String]) -> Result<String> {
    let rendered = items
        .iter()
        .map(|item| render_scalar(item))
        .collect::<Result<Vec<_>>>()?;
    Ok(format!("[{}]", rendered.join(", ")))
}

/// Renders a timestamp as RFC 3339 in UTC.
pub(super) fn render_time(at: OffsetDateTime) -> Result<String> {
    at.to_offset(UtcOffset::UTC)
        .format(&Rfc3339)
        .map_err(|e| Error::Serialize {
            what: "timestamp",
            message: e.to_string(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalars_quote_only_when_needed() {
        assert_eq!(render_scalar("Not Started").unwrap(), "Not Started");
        assert_eq!(render_scalar("kiln-12.1").unwrap(), "kiln-12.1");
        assert_eq!(render_scalar("Don't").unwrap(), "'Don''t'");
        assert_eq!(render_scalar("a: b").unwrap(), "'a: b'");
        assert_eq!(render_scalar("true").unwrap(), "'true'");
        assert_eq!(render_scalar("2026").unwrap(), "'2026'");
        assert_eq!(render_scalar("").unwrap(), "''");
        assert!(render_scalar("two\nlines").is_err());
    }

    #[test]
    fn lists_render_flow_style() {
        assert_eq!(render_list(&[]).unwrap(), "[]");
        assert_eq!(
            render_list(&["ui".into(), "a,b".into()]).unwrap(),
            "[ui, 'a,b']"
        );
    }

    #[test]
    fn reader_treats_null_as_absent() {
        let path = Path::new("t.md");
        let r = Reader::load("parent:\nlabels: [a]\n", path).unwrap();
        assert_eq!(r.id("parent").unwrap(), None);
        assert_eq!(r.texts("labels").unwrap(), ["a"]);
        assert!(!r.has("parent"));
    }
}
