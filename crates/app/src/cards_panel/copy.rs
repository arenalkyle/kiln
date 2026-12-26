//! What **Copy** puts on the clipboard: the text of a card as it is drawn, top to bottom. Buttons
//! and pictures are left out.

use kiln_core::cards::CardKind;
use kiln_core::md::Doc;
use kiln_core::result_record::Picture;

use super::evidence::short_file;
use super::pr::label_of;
use super::result::{box_label, state_of};
use crate::cards_model::{CardView, Part, PrLines, ProposalView, ScriptView, pr_says};
use crate::markdown::drawn_text;
use crate::result_view::{BoxKind, ResultView, changed_lines, number_lines};

/// The text of `view`. For a body behind "Show full", the caller puts the whole body in it.
pub(super) fn card_text(view: &CardView) -> String {
    if let Some(r) = &view.result {
        return result_text(view, r);
    }
    let mut out = vec![head(view), view.title.clone()];
    out.extend(view.answer.clone());
    out.push(markdown(&view.body.text));
    if let Some(script) = &view.script {
        push_script(&mut out, script);
    }
    if let Some(p) = &view.proposal {
        push_proposal(&mut out, p);
    }
    out.extend(view.facts.clone());
    for row in &view.rows {
        let mut lines = row.label.clone();
        if let Some(tag) = row.tag() {
            lines.push_str(&format!(" ({tag})"));
        }
        let gives = row.gives.as_ref().map(|g| format!("Gives up {g}"));
        let gets = row.gets.as_ref().map(|g| format!("Gets {g}"));
        for line in [gives, gets].into_iter().flatten() {
            lines.push('\n');
            lines.push_str(&line);
        }
        out.push(lines);
    }
    push_evidence(&mut out, view);
    if let Some(done) = &view.resolved {
        let said = if view.kind == CardKind::Decision {
            "Answered"
        } else {
            "Resolved"
        };
        out.push(format!("{said}: {done}"));
    }
    out.extend(view.delivery.as_ref().map(|d| d.label.clone()));
    if let Some(pr) = &view.pr {
        push_pr(&mut out, view, pr);
    } else if !view.rows.is_empty() {
        let chosen = view
            .rows
            .iter()
            .find(|r| view.chosen.as_deref() == Some(r.key.as_str()));
        match chosen {
            Some(r) => out.extend(r.effect.clone()),
            None => out.push("Nothing is chosen yet.".to_owned()),
        }
    }
    out.retain(|p| !p.is_empty());
    out.join("\n\n")
}

fn result_text(view: &CardView, r: &ResultView) -> String {
    let top = [
        Some(label_of(view.label).0),
        r.ticket.as_deref(),
        r.outcome,
        Some(view.age.as_str()),
    ];
    let top: Vec<&str> = top.into_iter().flatten().collect();
    let mut out = vec![top.join(" \u{b7} "), r.headline.clone()];
    out.extend(r.message.clone());
    for kind in &r.boxes {
        let lines: Vec<String> = match kind {
            BoxKind::Pictures => captions(&r.pictures),
            BoxKind::Changed => marked(&r.changed),
            BoxKind::Numbers => numbered(&r.numbers),
            BoxKind::Notes => r.notes.clone(),
            BoxKind::Parts => part_lines(view, r),
            BoxKind::Cost => paired(&r.cost_lines),
            BoxKind::Checks => paired(&r.check_lines),
        };
        if !lines.is_empty() {
            out.push(format!("{}\n{}", box_label(*kind), lines.join("\n")));
        }
    }
    out.extend(r.quiet_facts.clone());
    out.extend(
        view.resolved
            .as_ref()
            .map(|done| format!("Resolved: {done}")),
    );
    out.retain(|p| !p.is_empty());
    out.join("\n\n")
}

fn captions(pictures: &[Picture]) -> Vec<String> {
    let captions = pictures.iter().map(|p| match p {
        Picture::One { caption, .. } | Picture::Pair { caption, .. } => caption.clone(),
    });
    captions.filter(|c| !c.is_empty()).collect()
}

fn marked(lines: &[(char, String)]) -> Vec<String> {
    let lines = lines.iter();
    lines.map(|(mark, line)| format!("{mark} {line}")).collect()
}

fn numbered(lines: &[(String, String)]) -> Vec<String> {
    let lines = lines.iter();
    lines
        .map(|(label, value)| format!("{label}: {value}"))
        .collect()
}

fn paired(lines: &[(String, String)]) -> Vec<String> {
    let lines = lines.iter();
    lines
        .map(|(name, value)| format!("{name} {value}"))
        .collect()
}

fn part_lines(view: &CardView, r: &ResultView) -> Vec<String> {
    let mut out: Vec<String> = r.tree.clone().into_iter().collect();
    for part in &r.parts {
        let (word, _) = state_of(part.state);
        let content = &part.content;
        out.push(format!("{word} {} {}", part.name, content.headline));
        if view.part_open == Some(part.at) {
            out.extend(captions(&content.pictures));
            out.extend(marked(&changed_lines(content)));
            out.extend(numbered(&number_lines(content)));
            out.extend(content.notes.clone());
            out.extend(part.facts.clone());
        }
    }
    out
}

/// The line above the title.
fn head(view: &CardView) -> String {
    let parts = [
        Some(label_of(view.label).0),
        view.chatting.then_some("In conversation"),
        view.ticket.as_deref(),
        Some(view.who.as_str()).filter(|w| !w.is_empty()),
        view.urgent.then_some("Urgent"),
        Some(view.age.as_str()),
    ];
    parts
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

fn markdown(text: &str) -> String {
    drawn_text(&Doc::parse(text))
}

fn code(text: &str) -> String {
    text.replace('\t', "    ")
}

fn push_script(out: &mut Vec<String>, script: &ScriptView) {
    match script {
        ScriptView::Loading => out.push("Reading the command\u{2026}".to_owned()),
        ScriptView::Unavailable(e) => out.push(format!("Cannot show it: {e}")),
        ScriptView::Ready(steps) => {
            for (n, step) in steps.iter().enumerate() {
                let of = steps.len();
                out.push(format!("Step {} of {of} \u{b7} {}", n + 1, step.tool));
                out.push(code(&step.text));
            }
        }
    }
}

fn push_proposal(out: &mut Vec<String>, p: &ProposalView) {
    out.extend(p.sightings.iter().cloned());
    out.extend(p.saved.iter().map(|path| format!("Saved: {path}")));
    if p.undone {
        out.push("Taken back.".to_owned());
    }
    if !p.open {
        return;
    }
    let Some(preview) = &p.preview else {
        out.push("Reading the draft\u{2026}".to_owned());
        return;
    };
    out.extend(preview.parts.iter().map(|part| match part {
        Part::Note(line) => line.clone(),
        Part::Text(body) => code(body),
        Part::Command(command) => format!("Runs by itself\n{}", code(command)),
    }));
    if !preview.save.is_empty() && !p.seen {
        out.push("Scroll to the end to save.".to_owned());
    }
    if preview.rename {
        out.push("Save it under another name:".to_owned());
    }
}

/// The evidence, while it is folded out.
fn push_evidence(out: &mut Vec<String>, view: &CardView) {
    let Some(e) = view.evidence.as_ref().filter(|_| view.unfolded) else {
        return;
    };
    out.push(markdown(&e.detail));
    let mut files: Vec<String> = e
        .files
        .iter()
        .map(|f| short_file(&f.path, f.line))
        .collect();
    if e.diff && view.terminal.is_none() {
        files.push("Diff: the Session is not open".to_owned());
    }
    out.push(files.join("\n"));
    out.extend(e.mock.as_ref().map(|m| m.title.clone()));
}

fn push_pr(out: &mut Vec<String>, view: &CardView, pr: &PrLines) {
    out.push(pr.facts.clone());
    out.extend(
        pr.blocked
            .as_ref()
            .map(|why| format!("Merge is off: {why}")),
    );
    out.extend(pr.note.clone());
    out.extend(pr.trouble.clone());
    out.extend(pr_says(pr, &view.options, view.chosen.as_deref()));
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use kiln_core::cards::{Card, CardOption, Resolution};
    use kiln_core::result_record::{Content, ResultRecord};
    use kiln_core::scripts::card::Step;
    use kiln_core::time::OffsetDateTime;

    use super::*;
    use crate::cards_model::{DeliveryView, Preview, card_view};

    fn at(secs: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000 + secs).unwrap()
    }

    fn card(kind: CardKind, body: &str) -> Card {
        let mut c = Card::new(kind, "Title".to_owned(), "/w");
        c.created = at(0);
        c.body_md = body.to_owned();
        c
    }

    fn option(key: &str, label: &str) -> CardOption {
        CardOption {
            key: key.into(),
            label: label.into(),
            gives: Some("speed".into()),
            gets: Some("safety".into()),
            effect: Some("Adds a check.".into()),
            recommended: true,
        }
    }

    fn view(c: &Card) -> CardView {
        let mut v = card_view(c, false, at(1));
        v.who = "Session 3".into();
        v.age = "now".into();
        v
    }

    #[test]
    fn a_result_card_copies_its_headline_boxes_and_facts() {
        let mut c = card(CardKind::Info, "Retries back off\n\nThe wait grows.");
        c.ticket = Some("KLN-7".to_owned());
        c.result = Some(ResultRecord {
            content: Content {
                headline: "Retries back off".to_owned(),
                notes: vec!["Ran it twice.".to_owned()],
                ..Content::default()
            },
            ..ResultRecord::default()
        });
        assert_eq!(
            card_text(&view(&c)),
            "Result \u{b7} KLN-7 \u{b7} now\n\nRetries back off\n\nNotes\nRan it twice."
        );
    }

    #[test]
    fn markdown_is_copied_as_it_is_drawn() {
        let md = "# Head\n\nRead [the **notes**](https://example.com/x).\n\n\
                  3. one\n4. two\n\n- [x] done\n\n> `quoted`\n\n```\na *b*\n```\n\n\
                  | a | b |\n|---|---|\n| 1 | 2 |";
        assert_eq!(
            markdown(md),
            "Head\n\nRead the notes.\n\n3. one\n4. two\n\n[x] done\n\nquoted\n\na *b*\n\n\
             a\tb\n1\t2"
        );
    }

    #[test]
    fn an_open_decision_copies_its_rows_and_the_effect_line() {
        let mut c = card(CardKind::Decision, "Body.");
        c.options = vec![option("a", "Do it")];
        let mut v = view(&c);
        let label = label_of(v.label).0;
        let shown = format!(
            "{label} \u{b7} Session 3 \u{b7} now\n\nTitle\n\nBody.\n\n\
             Do it (default)\nGives up speed\nGets safety"
        );
        assert_eq!(card_text(&v), format!("{shown}\n\nNothing is chosen yet."));
        v.chosen = Some("a".into());
        assert_eq!(card_text(&v), format!("{shown}\n\nAdds a check."));
    }

    #[test]
    fn a_resolved_decision_copies_only_what_is_left_of_it() {
        let mut c = card(CardKind::Decision, "Hidden body.");
        c.answer = Some("Hidden answer.".into());
        c.options = vec![option("a", "Do it")];
        c.resolved = Some(Resolution {
            option_key: "a".into(),
            text: None,
            at: at(1),
        });
        let mut v = view(&c);
        v.delivery = Some(DeliveryView {
            sent: true,
            label: "Sent to the agent".into(),
            can_send_now: false,
            send_label: "Send now",
            can_cancel: false,
        });
        let label = label_of(v.label).0;
        assert_eq!(
            card_text(&v),
            format!(
                "{label} \u{b7} Session 3 \u{b7} now\n\nTitle\n\nAnswered: Do it\n\n\
                 Sent to the agent"
            )
        );
    }

    #[test]
    fn a_pull_request_card_copies_its_lines() {
        let mut v = view(&card(CardKind::Decision, "Sentence."));
        v.options = vec![option("merge", "Merge")];
        v.pr = Some(PrLines {
            facts: "2 checks passed".into(),
            blocked: Some("a conflict".into()),
            note: Some("Not merged.".into()),
            trouble: Some("GitHub is away.".into()),
            ..PrLines::default()
        });
        assert!(card_text(&v).ends_with(
            "Title\n\nSentence.\n\n2 checks passed\n\nMerge is off: a conflict\n\n\
             Not merged.\n\nGitHub is away."
        ));
    }

    #[test]
    fn a_proposal_card_copies_the_draft_it_shows() {
        let mut v = view(&card(CardKind::Info, "Why."));
        v.proposal = Some(ProposalView {
            open: true,
            sightings: vec!["Seen once".into(), "Session 3: twice by hand".into()],
            preview: Some(Preview {
                parts: vec![
                    Part::Note("This project: writes a/b".into()),
                    Part::Text("\tstep".into()),
                    Part::Command("run".into()),
                ],
                save: vec!["project".into()],
                ..Preview::default()
            }),
            ..ProposalView::default()
        });
        v.options = vec![option("project", "Save here")];
        assert!(card_text(&v).ends_with(
            "Title\n\nWhy.\n\nSeen once\n\nSession 3: twice by hand\n\n\
             This project: writes a/b\n\n    step\n\nRuns by itself\nrun\n\n\
             Scroll to the end to save."
        ));
    }

    #[test]
    fn a_script_card_copies_its_steps() {
        let mut v = view(&card(CardKind::Info, ""));
        v.script = Some(ScriptView::Ready(vec![Step {
            tool: "Bash".into(),
            text: "ls".into(),
        }]));
        v.facts = Some("3 files changed".into());
        assert!(
            card_text(&v).ends_with("Title\n\nStep 1 of 1 \u{b7} Bash\n\nls\n\n3 files changed")
        );
    }

    #[test]
    fn folded_evidence_is_not_copied() {
        let mut c = card(CardKind::Decision, "The **detail**.");
        c.answer = Some("Yes.".into());
        let mut v = view(&c);
        assert!(!card_text(&v).contains("detail"));
        v.unfolded = true;
        assert!(card_text(&v).contains("Yes.\n\nThe detail."));
    }
}
