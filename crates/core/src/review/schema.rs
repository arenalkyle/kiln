//! Findings schema v1: the JSON the reviewer must return, and hand-written validation of it.
//! The same schema, as a JSON Schema file, is written next to the prompt and handed to the CLI
//! where it has an option for one (`docs/FORMATS.md`, "Findings schema v1").

use serde_json::Value;

pub const SCHEMA_VERSION: u64 = 1;
/// More findings than this are dropped (the first ones stay).
pub const MAX_FINDINGS: usize = 10;
/// Longer titles are cut to this many characters.
pub const MAX_TITLE_CHARS: usize = 100;

/// The JSON Schema file. It sticks to the subset OpenAI structured outputs accept (every
/// property required, `additionalProperties: false`, no length or count limits); the limits are
/// stated in the prompt and enforced by [`validate`].
pub const SCHEMA_JSON: &str = r#"{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "title": "Kiln review findings v1",
  "type": "object",
  "additionalProperties": false,
  "required": ["version", "summary", "findings"],
  "properties": {
    "version": { "type": "integer", "enum": [1] },
    "summary": { "type": "string" },
    "findings": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": ["id", "severity", "file", "line", "title", "detail", "suggestion"],
        "properties": {
          "id": { "type": "string" },
          "severity": { "type": "string", "enum": ["high", "medium", "low"] },
          "file": { "type": "string" },
          "line": { "type": ["integer", "null"] },
          "title": { "type": "string" },
          "detail": { "type": "string" },
          "suggestion": { "type": ["string", "null"] }
        }
      }
    }
  }
}
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    High,
    Medium,
    Low,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }

    /// Higher is worse.
    pub fn rank(self) -> u8 {
        match self {
            Self::High => 3,
            Self::Medium => 2,
            Self::Low => 1,
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "high" => Some(Self::High),
            "medium" => Some(Self::Medium),
            "low" => Some(Self::Low),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub id: String,
    pub severity: Severity,
    pub file: String,
    pub line: Option<u32>,
    pub title: String,
    pub detail: String,
    pub suggestion: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Findings {
    pub summary: String,
    pub findings: Vec<Finding>,
    /// Findings beyond [`MAX_FINDINGS`] that were dropped.
    pub dropped: usize,
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn text_of(v: &Value, key: &str, at: &str) -> Result<String, String> {
    match v.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(format!("{at}.{key} must be a string")),
        None => Err(format!("{at}.{key} is missing")),
    }
}

/// `null` and a missing key both mean none; anything else must be a string.
fn opt_text(v: &Value, key: &str, at: &str) -> Result<Option<String>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone()).filter(|s| !s.trim().is_empty())),
        Some(_) => Err(format!("{at}.{key} must be a string or null")),
    }
}

fn finding(v: &Value, at: &str) -> Result<Finding, String> {
    if !v.is_object() {
        return Err(format!("{at} must be an object"));
    }
    let id = text_of(v, "id", at)?;
    let severity = text_of(v, "severity", at)?;
    let severity = Severity::parse(&severity)
        .ok_or_else(|| format!("{at}.severity must be high, medium or low, not {severity:?}"))?;
    let file = text_of(v, "file", at)?;
    let line = match v.get("line") {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) => match n.as_u64().and_then(|n| u32::try_from(n).ok()) {
            Some(0) => None,
            Some(n) => Some(n),
            None => return Err(format!("{at}.line must be a positive integer or null")),
        },
        Some(_) => return Err(format!("{at}.line must be an integer or null")),
    };
    let title = text_of(v, "title", at)?;
    if title.trim().is_empty() {
        return Err(format!("{at}.title is empty"));
    }
    let detail = text_of(v, "detail", at)?;
    Ok(Finding {
        id,
        severity,
        file,
        line,
        title: cut(title.trim(), MAX_TITLE_CHARS),
        detail,
        suggestion: opt_text(v, "suggestion", at)?,
    })
}

/// Checks `v` against schema v1. `line` and `suggestion` may be missing (read as null): the CLIs
/// that cannot enforce a schema sometimes leave them out. Everything else is required, with its
/// type. Findings past [`MAX_FINDINGS`] are dropped, titles past [`MAX_TITLE_CHARS`] cut.
pub fn validate(v: &Value) -> Result<Findings, String> {
    if !v.is_object() {
        return Err("the output is not a JSON object".into());
    }
    match v.get("version") {
        Some(n) if n.as_u64() == Some(SCHEMA_VERSION) => {}
        Some(other) => return Err(format!("unsupported version {other}")),
        None => return Err("version is missing".into()),
    }
    let summary = text_of(v, "summary", "$")?;
    let list = match v.get("findings") {
        Some(Value::Array(a)) => a,
        Some(_) => return Err("$.findings must be an array".into()),
        None => return Err("$.findings is missing".into()),
    };
    let mut findings = Vec::new();
    for (i, f) in list.iter().take(MAX_FINDINGS).enumerate() {
        findings.push(finding(f, &format!("$.findings[{i}]"))?);
    }
    Ok(Findings {
        summary: summary.trim().to_owned(),
        findings,
        dropped: list.len().saturating_sub(MAX_FINDINGS),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn one() -> Value {
        json!({"id":"f1","severity":"high","file":"src/a.rs","line":12,"title":"Panics on empty input",
            "detail":"unwrap on None","suggestion":"return an error"})
    }

    fn doc(findings: Vec<Value>) -> Value {
        json!({"version":1,"summary":"s","findings":findings})
    }

    #[test]
    fn schema_file_is_valid_json_with_the_documented_shape() {
        let v: Value = serde_json::from_str(SCHEMA_JSON).unwrap();
        assert_eq!(v["required"], json!(["version", "summary", "findings"]));
        assert_eq!(
            v["properties"]["findings"]["items"]["properties"]["severity"]["enum"],
            json!(["high", "medium", "low"])
        );
    }

    #[test]
    fn a_valid_document_parses() {
        let f = validate(&doc(vec![one()])).unwrap();
        assert_eq!(f.findings.len(), 1);
        assert_eq!(f.findings[0].line, Some(12));
        assert_eq!(f.findings[0].severity, Severity::High);
        assert_eq!(f.findings[0].suggestion.as_deref(), Some("return an error"));
    }

    #[test]
    fn missing_or_wrong_typed_fields_are_rejected() {
        assert!(validate(&json!([1])).is_err());
        assert!(validate(&json!({"summary":"s","findings":[]})).is_err());
        assert!(validate(&json!({"version":2,"summary":"s","findings":[]})).is_err());
        assert!(validate(&json!({"version":1,"findings":[]})).is_err());
        assert!(validate(&json!({"version":1,"summary":"s"})).is_err());
        assert!(validate(&json!({"version":1,"summary":"s","findings":{}})).is_err());
        for key in ["id", "severity", "file", "title", "detail"] {
            let mut f = one();
            f.as_object_mut().unwrap().remove(key);
            let err = validate(&doc(vec![f])).unwrap_err();
            assert!(err.contains(key), "{err}");
        }
        let mut f = one();
        f["severity"] = json!("critical");
        assert!(validate(&doc(vec![f])).is_err());
        let mut f = one();
        f["line"] = json!("12");
        assert!(validate(&doc(vec![f])).is_err());
        let mut f = one();
        f["line"] = json!(-3);
        assert!(validate(&doc(vec![f])).is_err());
        let mut f = one();
        f["detail"] = json!(5);
        assert!(validate(&doc(vec![f])).is_err());
        assert!(validate(&doc(vec![json!("x")])).is_err());
    }

    #[test]
    fn line_and_suggestion_may_be_null_or_missing() {
        let mut f = one();
        f["line"] = Value::Null;
        f["suggestion"] = Value::Null;
        let a = validate(&doc(vec![f])).unwrap();
        assert_eq!(a.findings[0].line, None);
        assert_eq!(a.findings[0].suggestion, None);
        let mut f = one();
        f.as_object_mut().unwrap().remove("line");
        f.as_object_mut().unwrap().remove("suggestion");
        let b = validate(&doc(vec![f])).unwrap();
        assert_eq!(b.findings[0].line, None);
    }

    #[test]
    fn more_than_ten_findings_are_truncated_and_long_titles_cut() {
        let list: Vec<Value> = (0..13)
            .map(|i| {
                let mut f = one();
                f["id"] = json!(format!("f{i}"));
                f
            })
            .collect();
        let a = validate(&doc(list)).unwrap();
        assert_eq!(a.findings.len(), MAX_FINDINGS);
        assert_eq!(a.dropped, 3);
        assert_eq!(a.findings[9].id, "f9");
        let mut f = one();
        f["title"] = json!("é".repeat(150));
        let b = validate(&doc(vec![f])).unwrap();
        assert_eq!(b.findings[0].title.chars().count(), MAX_TITLE_CHARS);
        assert!(b.findings[0].title.ends_with('…'));
    }

    #[test]
    fn severity_is_case_insensitive_and_zero_findings_is_fine() {
        let mut f = one();
        f["severity"] = json!(" HIGH ");
        assert_eq!(
            validate(&doc(vec![f])).unwrap().findings[0].severity,
            Severity::High
        );
        assert!(validate(&doc(vec![])).unwrap().findings.is_empty());
    }
}
