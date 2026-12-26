use std::path::{Path, PathBuf};

use kiln_core::cards::Card;
use kiln_core::result::format_duration;
use kiln_core::result_record::{
    Content, Outcome, Part, PartState, Picture, ResultFacts, ResultRecord, TreeState, picture_path,
};
use kiln_core::time::OffsetDateTime;
use kiln_core::usage::format_cost;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxKind {
    Pictures,
    Changed,
    Numbers,
    Notes,
    Parts,
    Cost,
    Checks,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResultView {
    pub boxes: Vec<BoxKind>,
    pub quiet_facts: Option<String>,
    pub ticket: Option<String>,
    pub headline: String,
    pub outcome: Option<&'static str>,
    pub message: Option<String>,
    pub changed: Vec<(char, String)>,
    pub numbers: Vec<(String, String)>,
    pub notes: Vec<String>,
    pub pictures: Vec<Picture>,
    pub parts: Vec<PartRow>,
    pub tree: Option<String>,
    pub cost_lines: Vec<(String, String)>,
    pub check_lines: Vec<(String, String)>,
    pub diff: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartRow {
    pub name: String,
    pub state: PartState,
    pub content: Content,
    pub facts: Option<String>,
    pub at: usize,
}

pub fn result_view(card: &Card, _now: OffsetDateTime) -> ResultView {
    let record = card.result.clone().unwrap_or_default();
    let ResultRecord {
        content,
        parts,
        facts,
        tree,
    } = record;
    let workspace = Path::new(&card.workspace);
    let failed_check = |f: &ResultFacts| f.checks.is_some_and(|(_, failed)| failed > 0);
    let cost_box = facts.cost_micros.is_some()
        && parts
            .iter()
            .filter(|p| p.facts.cost_micros.is_some())
            .count()
            >= 2;
    let checks_box = failed_check(&facts) || parts.iter().any(|p| failed_check(&p.facts));
    let mut parts: Vec<PartRow> = parts
        .into_iter()
        .enumerate()
        .map(|(at, p)| PartRow {
            name: p.ticket.or(p.label).unwrap_or_default(),
            state: p.state,
            content: located(workspace, p.content),
            facts: facts_line(&p.facts, true, true),
            at,
        })
        .collect();
    let total = |value: Option<String>| value.map(|v| ("Total".to_owned(), v));
    let record_parts = card.result.iter().flat_map(|r| &r.parts);
    let line = |p: &Part, value: String| {
        let name = p.ticket.as_ref().or(p.label.as_ref());
        (name.cloned().unwrap_or_default(), value)
    };
    let mut cost_lines = Vec::new();
    if cost_box {
        cost_lines.extend(
            record_parts
                .clone()
                .filter_map(|p| Some(line(p, format_cost(p.facts.cost_micros?)))),
        );
        cost_lines.extend(total(facts.cost_micros.map(format_cost)));
    }
    let mut check_lines = Vec::new();
    if checks_box {
        check_lines
            .extend(record_parts.filter_map(|p| Some(line(p, checks_text(p.facts.checks?)?))));
        check_lines.extend(total(facts.checks.and_then(checks_text)));
    }
    parts.sort_by_key(|p| p.state);
    let content = located(workspace, content);
    let alone = content.changed.is_empty()
        && content.added.is_empty()
        && content.removed.is_empty()
        && content.numbers.is_empty()
        && content.notes.is_empty()
        && content.pictures.is_empty()
        && parts.is_empty();
    let body = card.body_md.trim();
    let tree = tree.map(|t| tree_text(&t));
    let quiet_facts = facts_line(&facts, !cost_box, !checks_box);
    let changed = changed_lines(&content);
    let numbers = number_lines(&content);
    let boxes = [
        (BoxKind::Pictures, !content.pictures.is_empty()),
        (BoxKind::Changed, !changed.is_empty()),
        (BoxKind::Numbers, !numbers.is_empty()),
        (BoxKind::Notes, !content.notes.is_empty()),
        (BoxKind::Parts, !parts.is_empty() || tree.is_some()),
        (BoxKind::Cost, cost_box),
        (BoxKind::Checks, checks_box),
    ]
    .into_iter()
    .filter_map(|(kind, drawn)| drawn.then_some(kind))
    .collect();
    let headline = match content.headline.is_empty() {
        true => card.title.clone(),
        false => content.headline,
    };
    let (first, rest) = body.split_once('\n').unwrap_or((body, ""));
    let unsaid = match first.trim() == headline {
        true => rest.trim_start_matches(['\r', '\n']),
        false => body,
    };
    let message = (alone && !unsaid.is_empty()).then(|| unsaid.to_owned());
    ResultView {
        boxes,
        quiet_facts,
        ticket: card.ticket.clone(),
        headline,
        outcome: match content.outcome {
            Outcome::Done => None,
            Outcome::Partial => Some("Partial"),
            Outcome::Failed => Some("Failed"),
        },
        message,
        changed,
        numbers,
        notes: content.notes,
        pictures: content.pictures,
        parts,
        tree,
        cost_lines,
        check_lines,
        diff: card.session.is_some() && facts.files.is_some_and(|(files, _, _)| files > 0),
    }
}

pub fn changed_lines(content: &Content) -> Vec<(char, String)> {
    let lists = [
        ('+', &content.added),
        ('-', &content.removed),
        ('~', &content.changed),
    ];
    let lines = lists.into_iter();
    lines
        .flat_map(|(mark, items)| items.iter().map(move |item| (mark, item.clone())))
        .collect()
}

pub fn number_lines(content: &Content) -> Vec<(String, String)> {
    let numbers = content.numbers.iter();
    numbers
        .map(|n| match &n.before {
            Some(before) => (n.label.clone(), format!("{before} \u{2192} {}", n.after)),
            None => (n.label.clone(), n.after.clone()),
        })
        .collect()
}

fn located(workspace: &Path, mut content: Content) -> Content {
    let find = |file: &mut String| {
        let found = picture_path(workspace, file);
        let found = found.or_else(|| Path::new(file).file_name().map(PathBuf::from));
        *file = found.unwrap_or_default().to_string_lossy().into_owned();
    };
    for picture in &mut content.pictures {
        match picture {
            Picture::One { file, .. } => find(file),
            Picture::Pair { before, after, .. } => {
                find(before);
                find(after);
            }
        }
    }
    content
}

fn checks_text((passed, failed): (u64, u64)) -> Option<String> {
    let all = passed + failed;
    let noun = |n: u64| if n == 1 { "check" } else { "checks" };
    match (all, failed) {
        (0, _) => None,
        (_, 0) => Some(format!("{passed} {} passed", noun(passed))),
        _ => Some(format!("{passed} of {all} {} passed", noun(all))),
    }
}

fn facts_line(facts: &ResultFacts, cost: bool, checks: bool) -> Option<String> {
    let cost = cost
        .then(|| {
            let shared = facts.shared.then(|| "cost shared".to_owned());
            facts.cost_micros.map(format_cost).or(shared)
        })
        .flatten();
    let files = facts.files.map(|(files, added, removed)| match files {
        0 => "no code changes".to_owned(),
        1 => format!("1 file +{added} -{removed}"),
        _ => format!("{files} files +{added} -{removed}"),
    });
    let checks = checks.then(|| facts.checks.and_then(checks_text)).flatten();
    let known: Vec<String> = [cost, facts.secs.map(format_duration), files, checks]
        .into_iter()
        .flatten()
        .collect();
    (!known.is_empty()).then(|| known.join(" \u{b7} "))
}

fn tree_text(tree: &TreeState) -> String {
    let mut text = format!("{} of {}", tree.finished, tree.total);
    if tree.failed > 0 {
        text.push_str(&format!(" \u{b7} {} failed", tree.failed));
    }
    if tree.stopped {
        text.push_str(" \u{b7} stopped");
    }
    text
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use kiln_core::cards::CardKind;

    use super::*;

    fn at() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap()
    }

    fn view(body: &str, record: ResultRecord) -> ResultView {
        let mut c = Card::new(CardKind::Info, "Title", "/w");
        c.body_md = body.to_owned();
        c.result = Some(record);
        result_view(&c, at())
    }

    #[test]
    fn a_card_without_a_session_offers_no_diff() {
        let record = ResultRecord {
            facts: ResultFacts {
                files: Some((3, 4, 5)),
                ..ResultFacts::default()
            },
            ..ResultRecord::default()
        };
        assert!(!view("", record.clone()).diff);
        let mut c = Card::new(CardKind::Info, "Title", "/w");
        c.session = kiln_core::session::SessionId::parse("01a297f1437c943970f2").ok();
        c.result = Some(record);
        assert!(result_view(&c, at()).diff);
    }

    fn picture() -> Picture {
        Picture::One {
            file: "card/1.png".into(),
            caption: String::new(),
        }
    }

    fn part(name: &str, state: PartState, cost: Option<u64>) -> Part {
        Part {
            ticket: None,
            label: Some(name.to_owned()),
            state,
            content: Content::default(),
            facts: ResultFacts {
                cost_micros: cost,
                ..ResultFacts::default()
            },
        }
    }

    fn headlined(body: &str, headline: &str) -> Option<String> {
        let content = Content {
            headline: headline.to_owned(),
            ..Content::default()
        };
        let record = ResultRecord {
            content,
            ..ResultRecord::default()
        };
        view(body, record).message
    }

    #[test]
    fn a_message_does_not_say_the_headline_again() {
        assert_eq!(headlined("Retries back off", "Retries back off"), None);
        assert_eq!(
            headlined("Retries back off\n\nThe wait grows.", "Retries back off").as_deref(),
            Some("The wait grows.")
        );
        assert_eq!(
            headlined("Retries back off, and more.", "Retries back off").as_deref(),
            Some("Retries back off, and more.")
        );
    }

    #[test]
    fn a_part_keeps_its_place_in_the_record_when_another_fails() {
        let place = |parts: Vec<Part>| {
            let record = ResultRecord {
                parts,
                ..ResultRecord::default()
            };
            let v = view("", record);
            v.parts.iter().find(|p| p.name == "b").map(|p| p.at)
        };
        let before = vec![
            part("a", PartState::Done, None),
            part("b", PartState::Open, None),
        ];
        let mut after = before.clone();
        after.push(part("c", PartState::Failed, None));
        assert_eq!(place(before), place(after));
    }

    #[test]
    fn pictures_only_is_one_box() {
        let v = view(
            "Done.",
            ResultRecord {
                content: Content {
                    pictures: vec![picture()],
                    ..Content::default()
                },
                ..ResultRecord::default()
            },
        );
        assert_eq!(v.boxes, [BoxKind::Pictures]);
        assert_eq!(v.quiet_facts, None);
        assert_eq!(v.message, None);
    }

    #[test]
    fn an_empty_result_is_the_last_message_and_one_facts_line() {
        let v = view(
            "Done.",
            ResultRecord {
                facts: ResultFacts {
                    cost_micros: Some(1_240_000),
                    secs: Some(303),
                    files: Some((3, 40, 5)),
                    checks: Some((4, 0)),
                    ..ResultFacts::default()
                },
                ..ResultRecord::default()
            },
        );
        assert_eq!(v.boxes, []);
        assert_eq!(v.message.as_deref(), Some("Done."));
        assert_eq!(
            v.quiet_facts.as_deref(),
            Some("~$1.24 \u{b7} 5m 03s \u{b7} 3 files +40 -5 \u{b7} 4 checks passed")
        );
    }

    #[test]
    fn everything_is_seven_boxes() {
        let v = view(
            "Done.",
            ResultRecord {
                content: Content {
                    added: vec!["a".into()],
                    numbers: vec![kiln_core::result_record::Measure {
                        label: "n".into(),
                        before: None,
                        after: "1".into(),
                    }],
                    notes: vec!["note".into()],
                    pictures: vec![picture()],
                    ..Content::default()
                },
                parts: vec![
                    part("a", PartState::Done, Some(1_000_000)),
                    part("b", PartState::Done, Some(2_000_000)),
                ],
                facts: ResultFacts {
                    cost_micros: Some(3_000_000),
                    secs: Some(303),
                    files: Some((3, 40, 5)),
                    checks: Some((4, 1)),
                    ..ResultFacts::default()
                },
                tree: None,
            },
        );
        use BoxKind::{Changed, Checks, Cost, Notes, Numbers, Parts, Pictures};
        assert_eq!(
            v.boxes,
            [Pictures, Changed, Numbers, Notes, Parts, Cost, Checks]
        );
        assert_eq!(
            v.quiet_facts.as_deref(),
            Some("5m 03s \u{b7} 3 files +40 -5")
        );
    }

    #[test]
    fn a_missing_figure_is_left_out() {
        let v = view(
            "Done.",
            ResultRecord {
                facts: ResultFacts {
                    secs: Some(42),
                    files: Some((0, 0, 0)),
                    ..ResultFacts::default()
                },
                ..ResultRecord::default()
            },
        );
        assert_eq!(v.quiet_facts.as_deref(), Some("42s \u{b7} no code changes"));
    }

    #[test]
    fn parts_come_failed_then_open_then_done() {
        let v = view(
            "",
            ResultRecord {
                parts: vec![
                    part("a", PartState::Done, None),
                    part("b", PartState::Open, None),
                    part("c", PartState::Failed, None),
                    part("d", PartState::Done, None),
                ],
                ..ResultRecord::default()
            },
        );
        let names: Vec<&str> = v.parts.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["c", "b", "a", "d"]);
    }

    #[test]
    fn a_tree_says_how_far_it_is() {
        let v = view(
            "",
            ResultRecord {
                tree: Some(TreeState {
                    total: 12,
                    finished: 5,
                    failed: 1,
                    ..TreeState::default()
                }),
                ..ResultRecord::default()
            },
        );
        assert_eq!(v.tree.as_deref(), Some("5 of 12 \u{b7} 1 failed"));
    }
}
