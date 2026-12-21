//! Findings and failures as cards: one Decision card per finding (`accept` / `dismiss`), an Info
//! card for "no findings", "no valid findings" and failed runs.

use serde_json::{Value, json};

use super::schema::{Finding, Findings};
use super::store::Started;
use crate::cards::{Card, CardKind, CardOption};
use crate::session::SessionId;

/// `meta.type` of finding cards.
pub const FINDING_META: &str = "review_finding";
/// `meta.type` of the Info cards a review raises.
pub const INFO_META: &str = "review_info";

pub fn is_finding(card: &Card) -> bool {
    card.meta.get("type").and_then(Value::as_str) == Some(FINDING_META)
}

fn base(kind: CardKind, title: String, run: &Started) -> Card {
    let mut card = Card::new(kind, title, run.workspace.clone());
    card.session = run
        .session
        .as_deref()
        .and_then(|s| SessionId::parse(s).ok());
    card.ticket = run.ticket.clone();
    card
}

fn options(pairs: &[(&str, &str)]) -> Vec<CardOption> {
    pairs
        .iter()
        .map(|(k, l)| CardOption {
            key: (*k).into(),
            label: (*l).into(),
        })
        .collect()
}

fn location(f: &Finding) -> String {
    match f.line {
        Some(l) => format!("{}:{l}", f.file),
        None => f.file.clone(),
    }
}

/// The Decision card of one finding.
pub fn finding_card(run: &Started, f: &Finding) -> Card {
    let mut card = base(
        CardKind::Decision,
        format!("[{}] {}", f.severity.as_str(), f.title),
        run,
    );
    let mut body = format!("{}\n\n`{}`", f.detail.trim(), location(f));
    if let Some(s) = &f.suggestion {
        body.push_str(&format!("\n\n**Suggestion:** {}", s.trim()));
    }
    card.body_md = body;
    card.options = options(&[("accept", "Accept"), ("dismiss", "Dismiss")]);
    card.meta = json!({
        "type": FINDING_META,
        "review": run.id,
        "finding": f.id,
        "severity": f.severity.as_str(),
        "file": f.file,
        "line": f.line,
        "title": f.title,
        "detail": f.detail,
        "suggestion": f.suggestion,
        "reviewer": run.reviewer,
    });
    card
}

/// True when an open finding card with the same (ticket, file, title) exists already.
fn duplicate(open: &[Card], run: &Started, f: &Finding) -> bool {
    open.iter()
        .filter(|c| c.is_open() && is_finding(c))
        .any(|c| {
            let text = |k: &str| c.meta.get(k).and_then(Value::as_str).unwrap_or("");
            c.ticket.as_deref().map(str::to_lowercase)
                == run.ticket.as_deref().map(str::to_lowercase)
                && text("file") == f.file
                && text("title").eq_ignore_ascii_case(&f.title)
        })
}

/// The cards for a review's findings, skipping those that duplicate an open card (`open` is the
/// card log's cards) or each other. Zero findings give one Info card with the summary.
pub fn cards_for(run: &Started, findings: &Findings, open: &[Card]) -> Vec<Card> {
    if findings.findings.is_empty() {
        let mut card = base(CardKind::Info, "Review: no findings".into(), run);
        card.body_md = findings.summary.clone();
        card.options = options(&[("dismiss", "Dismiss")]);
        card.meta = json!({"type": INFO_META, "review": run.id, "outcome": "no_findings"});
        return vec![card];
    }
    let mut out: Vec<Card> = Vec::new();
    for f in &findings.findings {
        if duplicate(open, run, f) || duplicate(&out, run, f) {
            continue;
        }
        out.push(finding_card(run, f));
    }
    out
}

/// "Review produced no valid findings", with the end of the raw output.
pub fn invalid_card(run: &Started, reason: &str, raw_tail: &str) -> Card {
    let mut card = base(
        CardKind::Info,
        "Review produced no valid findings".into(),
        run,
    );
    card.body_md = format!(
        "The {} reviewer's output could not be read as findings ({reason}).\n\nEnd of its output:\n\n```\n{}\n```\n\nThe full output is in `{}`.",
        run.reviewer,
        raw_tail.replace("```", "'''"),
        run.dir
    );
    card.options = options(&[("dismiss", "Dismiss")]);
    card.meta = json!({"type": INFO_META, "review": run.id, "outcome": "invalid", "dir": run.dir});
    card
}

/// The run failed or timed out.
pub fn failed_card(run: &Started, outcome: &str, why: &str, raw_tail: &str) -> Card {
    let mut card = base(CardKind::Info, format!("Review {outcome}"), run);
    let mut body = format!("The {} reviewer did not finish: {why}.", run.reviewer);
    if !raw_tail.is_empty() {
        body.push_str(&format!(
            "\n\nEnd of its output:\n\n```\n{}\n```",
            raw_tail.replace("```", "'''")
        ));
    }
    body.push_str(&format!("\n\nThe run's files are in `{}`.", run.dir));
    card.body_md = body;
    card.options = options(&[("dismiss", "Dismiss")]);
    card.meta = json!({"type": INFO_META, "review": run.id, "outcome": outcome, "dir": run.dir});
    card
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::schema::Severity;
    use super::super::store::Scope;
    use super::*;
    use time::OffsetDateTime;

    fn run(ticket: Option<&str>) -> Started {
        Started {
            id: "r1".into(),
            reviewer: "codex".into(),
            prompt_version: "v1".into(),
            scope: Scope::Ticket,
            ticket: ticket.map(str::to_owned),
            session: None,
            workspace: "/w".into(),
            repo: "/r".into(),
            from: "a".into(),
            to: "b".into(),
            files: 1,
            omitted: 0,
            pid: 1,
            terminal: None,
            dir: "/d".into(),
            at: OffsetDateTime::now_utc(),
        }
    }

    fn finding(id: &str, file: &str, title: &str) -> Finding {
        Finding {
            id: id.into(),
            severity: Severity::High,
            file: file.into(),
            line: Some(7),
            title: title.into(),
            detail: "Detail text".into(),
            suggestion: Some("Fix it".into()),
        }
    }

    fn findings(list: Vec<Finding>) -> Findings {
        Findings {
            summary: "All good".into(),
            findings: list,
            dropped: 0,
        }
    }

    #[test]
    fn a_finding_becomes_one_decision_card_with_accept_and_dismiss() {
        let r = run(Some("kiln-3"));
        let cards = cards_for(&r, &findings(vec![finding("f1", "a.rs", "Bug")]), &[]);
        assert_eq!(cards.len(), 1);
        let c = &cards[0];
        assert_eq!(c.kind, CardKind::Decision);
        assert_eq!(c.title, "[high] Bug");
        assert!(c.body_md.contains("Detail text"));
        assert!(c.body_md.contains("`a.rs:7`"));
        assert!(c.body_md.contains("**Suggestion:** Fix it"));
        let keys: Vec<&str> = c.options.iter().map(|o| o.key.as_str()).collect();
        assert_eq!(keys, ["accept", "dismiss"]);
        assert_eq!(c.ticket.as_deref(), Some("kiln-3"));
        assert_eq!(c.meta["review"], "r1");
        assert_eq!(c.meta["finding"], "f1");
        assert!(is_finding(c));
    }

    #[test]
    fn duplicates_of_open_cards_and_within_a_review_are_skipped() {
        let r = run(Some("kiln-3"));
        let first = cards_for(&r, &findings(vec![finding("f1", "a.rs", "Bug")]), &[]);
        let again = cards_for(
            &r,
            &findings(vec![
                finding("g1", "a.rs", "bug"),
                finding("g2", "a.rs", "Other"),
                finding("g3", "a.rs", "Other"),
                finding("g4", "b.rs", "Bug"),
            ]),
            &first,
        );
        let titles: Vec<&str> = again.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["[high] Other", "[high] Bug"]);
        // A resolved card does not block a new one; another Ticket does not either.
        let mut resolved = first.clone();
        resolved[0].resolved = Some(crate::cards::Resolution {
            option_key: "dismiss".into(),
            at: OffsetDateTime::now_utc(),
        });
        let f = findings(vec![finding("h", "a.rs", "Bug")]);
        assert_eq!(cards_for(&r, &f, &resolved).len(), 1);
        assert_eq!(cards_for(&run(Some("kiln-4")), &f, &first).len(), 1);
    }

    #[test]
    fn zero_findings_give_an_info_card_with_the_summary() {
        let cards = cards_for(&run(None), &findings(vec![]), &[]);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].kind, CardKind::Info);
        assert_eq!(cards[0].title, "Review: no findings");
        assert_eq!(cards[0].body_md, "All good");
    }

    #[test]
    fn invalid_and_failed_cards_carry_the_raw_tail() {
        let r = run(Some("kiln-3"));
        let c = invalid_card(&r, "no JSON object found", "oops ``` tail");
        assert_eq!(c.title, "Review produced no valid findings");
        assert!(c.body_md.contains("oops ''' tail"));
        let c = failed_card(&r, "timed out", "timed out after 5 s", "");
        assert_eq!(c.title, "Review timed out");
        assert!(!c.body_md.contains("End of its output"));
    }
}
