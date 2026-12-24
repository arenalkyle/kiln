//! Findings and failures as cards: one Decision card per finding (`accept` / `dismiss`), an Info
//! card for "no findings", "no valid findings" and failed runs.

use std::path::{Component, Path};

use serde_json::{Value, json};

use super::schema::{Finding, Findings, Severity};
use super::store::Started;
use crate::cards::{Card, CardKind, CardOption, FileRef};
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
            ..Default::default()
        })
        .collect()
}

fn location(f: &Finding) -> String {
    match f.line {
        Some(l) => format!("{}:{l}", f.file),
        None => f.file.clone(),
    }
}

/// The finding's file, to open from the card. Only a plain path inside the repository: the
/// reviewer wrote it.
fn evidence_file(run: &Started, f: &Finding) -> Option<FileRef> {
    let plain = Path::new(&f.file)
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    (plain && !run.repo.is_empty()).then(|| FileRef {
        path: Path::new(&run.repo)
            .join(&f.file)
            .to_string_lossy()
            .into_owned(),
        line: f.line,
    })
}

/// The Decision card of one finding.
pub fn finding_card(run: &Started, f: &Finding) -> Card {
    let mut card = base(
        CardKind::Decision,
        format!("Fix this {} finding in {}?", f.severity.as_str(), f.file),
        run,
    );
    card.answer = Some(f.title.clone());
    let mut body = format!("{}\n\n`{}`", f.detail.trim(), location(f));
    if let Some(s) = &f.suggestion {
        body.push_str(&format!("\n\n**Suggestion:** {}", s.trim()));
    }
    card.body_md = body;
    card.options = vec![
        CardOption {
            key: "accept".into(),
            label: "Fix it".into(),
            gives: Some("some of the agent's time".into()),
            gets: Some("the finding sent to the agent".into()),
            effect: Some("Queues the finding; it is sent when the agent is idle.".into()),
            recommended: true,
        },
        CardOption {
            key: "dismiss".into(),
            label: "Dismiss".into(),
            gives: Some("the fix".into()),
            gets: Some("the agent left to carry on".into()),
            effect: Some("Drops it; a later review asks again only if it is more severe.".into()),
            recommended: false,
        },
    ];
    card.evidence.files = evidence_file(run, f).into_iter().collect();
    card.meta = json!({
        "type": FINDING_META,
        "review": run.id,
        "repo": run.repo,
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

/// True when `cards` already hold this finding: an open finding card with the same (Ticket, file,
/// title), or one the user dismissed, unless the new finding is more severe than the dismissed one
/// (then it counts as new). Without a Ticket the Session stands in for it. An accepted finding does
/// not count: it was handed to the agent, and a later review that still finds it should say so.
/// Titles compare case-insensitively.
///
/// At `(None, None) if c.session.is_none() && …`: With neither a Ticket nor a Session, the
/// repository tells findings apart.
fn duplicate(cards: &[Card], run: &Started, f: &Finding) -> bool {
    cards.iter().filter(|c| is_finding(c)).any(|c| {
        let text = |k: &str| c.meta.get(k).and_then(Value::as_str).unwrap_or("");
        let same_scope = match (&c.ticket, &run.ticket) {
            (None, None) if c.session.is_none() && run.session.is_none() => {
                text("repo") == run.repo
            }
            (None, None) => c.session.as_ref().map(SessionId::as_str) == run.session.as_deref(),
            (a, b) => a.as_deref().map(str::to_lowercase) == b.as_deref().map(str::to_lowercase),
        };
        if !(same_scope && text("file") == f.file && text("title").eq_ignore_ascii_case(&f.title)) {
            return false;
        }
        match &c.resolved {
            None => true,
            Some(r) if r.option_key == "dismiss" => {
                let before = Severity::parse(text("severity")).map_or(0, Severity::rank);
                f.severity.rank() <= before
            }
            Some(_) => false,
        }
    })
}

/// The cards for a review's findings, skipping those that duplicate a card (`open` is the whole
/// card log, see [`duplicate`] for what counts) or each other. Zero findings give one Info card with the summary.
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
        assert_eq!(c.title, "Fix this high finding in a.rs?");
        assert_eq!(c.answer.as_deref(), Some("Bug"));
        assert!(c.options[0].recommended && !c.options[1].recommended);
        assert_eq!(c.evidence.files[0].line, Some(7));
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
    fn a_path_out_of_the_repository_is_not_evidence() {
        let r = run(None);
        for file in ["../secret", "/etc/passwd"] {
            let c = finding_card(&r, &finding("f", file, "Bug"));
            assert!(c.evidence.files.is_empty(), "{file}");
        }
    }

    /// At `let f = findings(vec![finding("h", "a.rs", …`: Another Ticket is another finding.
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
        let titles: Vec<&str> = again.iter().filter_map(|c| c.answer.as_deref()).collect();
        assert_eq!(titles, ["Other", "Bug"]);
        let f = findings(vec![finding("h", "a.rs", "Bug")]);
        assert_eq!(cards_for(&run(Some("kiln-4")), &f, &first).len(), 1);
    }

    fn resolve(cards: &[Card], option: &str) -> Vec<Card> {
        let mut out = cards.to_vec();
        for c in &mut out {
            c.resolved = Some(crate::cards::Resolution {
                option_key: option.into(),
                at: OffsetDateTime::now_utc(),
                text: None,
            });
        }
        out
    }

    /// At `let mut same = finding("g1", "a.rs", "BUG");`: Same finding again (title case differs,
    /// severity same or lower): not raised.
    ///
    /// At `let worse = finding("g3", "a.rs", "Bug");`: It got worse: new. Another file or Ticket:
    /// new.
    ///
    /// At `let worse = finding("g3", "a.rs", "Bug");`: high
    #[test]
    fn a_dismissed_finding_stays_gone_unless_it_is_more_severe() {
        let r = run(Some("kiln-3"));
        let mut low = finding("f1", "a.rs", "Bug");
        low.severity = Severity::Medium;
        let first = cards_for(&r, &findings(vec![low]), &[]);
        let dismissed = resolve(&first, "dismiss");
        let mut same = finding("g1", "a.rs", "BUG");
        same.severity = Severity::Medium;
        let mut lower = finding("g2", "a.rs", "Bug");
        lower.severity = Severity::Low;
        assert!(cards_for(&r, &findings(vec![same, lower]), &dismissed).is_empty());
        let worse = finding("g3", "a.rs", "Bug");
        assert_eq!(cards_for(&r, &findings(vec![worse]), &dismissed).len(), 1);
        let other_file = finding("g4", "b.rs", "Bug");
        assert_eq!(
            cards_for(&r, &findings(vec![other_file]), &dismissed).len(),
            1
        );
        let mut again = finding("g5", "a.rs", "Bug");
        again.severity = Severity::Medium;
        assert_eq!(
            cards_for(&run(Some("kiln-4")), &findings(vec![again]), &dismissed).len(),
            1
        );
    }

    #[test]
    fn an_accepted_finding_is_reported_again_when_it_is_still_there() {
        let r = run(Some("kiln-3"));
        let first = cards_for(&r, &findings(vec![finding("f1", "a.rs", "Bug")]), &[]);
        let accepted = resolve(&first, "accept");
        let again = cards_for(&r, &findings(vec![finding("g1", "a.rs", "Bug")]), &accepted);
        assert_eq!(again.len(), 1);
    }

    #[test]
    fn without_a_ticket_the_session_scopes_the_duplicate_check() {
        let mut a = run(None);
        a.session = Some("0000aaaaaaaa00000001".into());
        let mut b = run(None);
        b.session = Some("0000aaaaaaaa00000002".into());
        let f = findings(vec![finding("f1", "a.rs", "Bug")]);
        let first = cards_for(&a, &f, &[]);
        assert!(cards_for(&a, &f, &first).is_empty());
        assert_eq!(cards_for(&b, &f, &first).len(), 1);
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
