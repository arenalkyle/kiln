//! Counting and raising, with records and event logs written by hand and a fake `claude`.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};

use super::patterns::{self, Pattern};
use super::raise::{self, DONE, PER_DAY};
use super::score::{Finding, Kind};
use super::score_tests::fake_claude;
use super::store::{self, RetroRecord, Spent};
use super::{CommandFacts, Facts, normal_form};
use crate::Dirs;
use crate::cards::{Card, CardStore};
use crate::events::format_ts;
use crate::session::{Binding, SessionRecord, SessionState, workspace_key_of};
use crate::settings::Settings;
use crate::workspace::Workspace;

const A: &str = "0000aaaaaaaa00000001";
const B: &str = "0000bbbbbbbb00000002";
const C: &str = "0000cccccccc00000003";

fn day(n: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap() + Duration::days(n)
}

struct World {
    tmp: tempfile::TempDir,
    ws: Workspace,
    dirs: Dirs,
    settings: Settings,
    sessions: Vec<SessionRecord>,
}

impl World {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        fs::create_dir_all(dirs.events_dir()).unwrap();
        let mut settings = Settings {
            agent_command: format!("\"{}\"", fake_claude(tmp.path()).display()),
            ..Settings::default()
        };
        settings.retro.on = true;
        Self {
            tmp,
            ws,
            dirs,
            settings,
            sessions: Vec::new(),
        }
    }

    /// An ended Session in the folder `project`, which ran `commands`.
    fn session(&mut self, id: &str, when: OffsetDateTime, project: &str, commands: &[&str]) {
        let cwd = self.tmp.path().join(project);
        fs::create_dir_all(&cwd).unwrap();
        let log: String = commands
            .iter()
            .map(|command| {
                let payload = json!({
                    "hook_event_name": "PostToolUse", "tool_name": "Bash",
                    "tool_input": {"command": command},
                });
                format!(
                    "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{id}\",\"payload\":{payload}}}\n",
                    format_ts(when)
                )
            })
            .collect();
        fs::write(self.dirs.events_dir().join(format!("{id}.jsonl")), log).unwrap();
        self.sessions.retain(|s| s.id != id);
        self.sessions.push(SessionRecord {
            id: id.to_owned(),
            state: SessionState::Ended,
            binding: Binding::Ticket("kiln-1".to_owned()),
            workspace: workspace_key_of(&self.ws),
            cwd: cwd.to_string_lossy().into_owned(),
            agent: "claude".into(),
            branch: None,
            terminal: None,
            pid: None,
            started_at: when,
            last_event_at: None,
            ended_at: Some(when),
            end_reason: None,
            exit_code: None,
            agent_session: None,
            events: 0,
            subagent_events: 0,
            prompts: 0,
            tools: 0,
            skipped_lines: 0,
            account: None,
        });
    }

    /// The record of a Session: `(form, runs, output characters)` and what the model found.
    fn record(&self, id: &str, commands: &[(&str, u64, u64)], findings: &[(Kind, &str)]) {
        let record = RetroRecord {
            v: store::RECORD_VERSION,
            session: id.to_owned(),
            ticket: None,
            ghost: false,
            read: format_ts(day(0)),
            used: 1,
            difficulty: None,
            summary: None,
            findings: findings
                .iter()
                .map(|(kind, pattern)| Finding {
                    kind: *kind,
                    pattern: (*pattern).to_owned(),
                    action: "Do it once.".into(),
                    extra: serde_json::Map::new(),
                })
                .collect(),
            facts: Facts {
                commands: commands
                    .iter()
                    .map(|&(form, runs, output_chars)| CommandFacts {
                        form: form.to_owned(),
                        runs,
                        failed: 0,
                        output_chars,
                    })
                    .collect(),
                ..Facts::default()
            },
            spent: Spent::default(),
            extra: serde_json::Map::new(),
        };
        let folder = self.ws.root().join(".kiln").join("retro");
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join(format!("{id}.json")),
            serde_json::to_string(&record).unwrap(),
        )
        .unwrap();
    }

    /// Two Sessions that show `form` three times, named as `kind`.
    fn repeated(&mut self, form: &str, kind: Kind, chars: u64) {
        for (id, runs) in [(A, 2), (B, 1)] {
            if !self.sessions.iter().any(|s| s.id == id) {
                self.session(id, day(0), "proj", &[]);
            }
            let mut record = store::record(&self.ws, id).map_or_else(
                || (Vec::new(), Vec::new()),
                |r| {
                    let commands: Vec<_> = r
                        .facts
                        .commands
                        .into_iter()
                        .map(|c| (c.form, c.runs, c.output_chars))
                        .collect();
                    let findings: Vec<_> = r
                        .findings
                        .into_iter()
                        .map(|f| (f.kind, f.pattern))
                        .collect();
                    (commands, findings)
                },
            );
            record.0.push((form.to_owned(), runs, chars));
            record.1.push((kind, form.to_owned()));
            let commands: Vec<_> = record
                .0
                .iter()
                .map(|(f, r, c)| (f.as_str(), *r, *c))
                .collect();
            let findings: Vec<_> = record.1.iter().map(|(k, p)| (*k, p.as_str())).collect();
            self.record(id, &commands, &findings);
        }
    }

    fn patterns(&self) -> Vec<Pattern> {
        patterns::count(&store::records(&self.ws), &self.sessions)
    }

    fn raise(&self, now: OffsetDateTime) -> Vec<Card> {
        raise::raise(&self.ws, &self.dirs, &self.settings, &self.sessions, now).unwrap()
    }

    fn store(&self) -> CardStore {
        CardStore::new(self.dirs.cards_file())
    }

    fn card(&self, id: &str) -> Card {
        self.store().load().unwrap().find(id).unwrap().clone()
    }

    fn answer(&self, card: &Card, option: &str, at: OffsetDateTime) {
        self.store().append_resolved(&card.id, option, at).unwrap();
    }

    fn model_says(&self, text: &str) {
        let reply = json!({
            "result": text, "total_cost_usd": 0.001,
            "usage": {"input_tokens": 10, "output_tokens": 20},
        });
        fs::write(self.tmp.path().join("reply.json"), reply.to_string()).unwrap();
    }

    fn calls(&self) -> usize {
        fs::read_to_string(self.tmp.path().join("args.txt")).map_or(0, |t| t.lines().count())
    }

    fn drafts(&self) -> PathBuf {
        self.dirs.data_dir().join("retro-drafts")
    }
}

#[test]
fn a_card_needs_the_times_the_sessions_and_the_days() {
    let mut world = World::new();
    let limits = world.settings.retro.clone();
    world.session(A, day(0), "proj", &[]);
    world.session(B, day(0), "proj", &[]);
    let finding = [(Kind::Workflow, "cargo test")];

    world.record(A, &[("cargo test", 3, 4)], &finding);
    assert!(
        !world.patterns()[0].enough(&limits, day(0), None),
        "one Session"
    );

    world.record(A, &[("cargo test", 1, 4)], &finding);
    world.record(B, &[("cargo test", 1, 4)], &[]);
    assert!(!world.patterns()[0].enough(&limits, day(0), None), "twice");

    world.record(B, &[("cargo test", 2, 4)], &[]);
    let pattern = world.patterns().remove(0);
    assert!(pattern.enough(&limits, day(0), None));
    assert!(pattern.enough(&limits, day(30), None), "the 30th day");
    assert!(!pattern.enough(&limits, day(31), None));
    assert_eq!(pattern.total().times, 3);
    assert_eq!(pattern.projects().len(), 1);
}

#[test]
fn nothing_is_raised_while_the_retro_is_off() {
    let mut world = World::new();
    world.repeated("cargo test", Kind::Workflow, 4);
    world.settings.retro.on = false;
    assert!(world.raise(day(0)).is_empty());
}

#[test]
fn three_new_cards_a_day_the_most_expensive_first() {
    let mut world = World::new();
    for (form, chars) in [("a one", 40_000), ("b two", 400_000), ("c three", 4_000)] {
        world.repeated(form, Kind::Workflow, chars);
    }
    world.repeated("d four", Kind::Tool, 80_000);
    let first = world.raise(day(0));
    assert_eq!(first.len(), PER_DAY);
    let titles: Vec<&str> = first.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Retro, workflow: b two",
            "Retro, tool: d four",
            "Retro, workflow: a one"
        ]
    );
    assert!(world.raise(day(0)).is_empty(), "the day is full");
    assert_eq!(world.raise(day(1)).len(), 1);
    assert!(world.raise(day(2)).is_empty(), "each is open already");
}

#[test]
fn no_silences_and_later_waits_for_three_more() {
    let mut world = World::new();
    world.repeated("a one", Kind::Workflow, 4);
    world.repeated("b two", Kind::Workflow, 4);
    let cards = world.raise(day(0));
    let (no, later) = (&cards[0], &cards[1]);
    world.answer(no, "dismiss", day(0));
    world.store().put_aside(&later.id, true).unwrap();

    let form = later.meta["pattern"]
        .as_str()
        .unwrap()
        .strip_prefix("workflow:")
        .unwrap()
        .to_owned();
    world.session(C, day(1), "proj", &[]);
    world.record(C, &[(&form, 2, 4), ("a one", 9, 4), ("b two", 2, 4)], &[]);
    assert!(world.raise(day(1)).is_empty());
    assert!(world.card(&later.id).put_aside, "two more are not enough");

    world.record(C, &[("a one", 9, 4), ("b two", 3, 4)], &[]);
    assert!(world.raise(day(40)).is_empty());
    assert!(!world.card(&later.id).put_aside);
}

#[test]
fn a_pattern_that_returns_after_its_fix_is_raised_once_more() {
    let mut world = World::new();
    world.repeated("a one", Kind::Workflow, 4);
    let card = world.raise(day(0)).remove(0);
    world.answer(&card, DONE, day(1));
    assert!(world.raise(day(2)).is_empty(), "seen only before the fix");

    world.session(A, day(3), "proj", &[]);
    world.session(B, day(3), "proj", &[]);
    let again = world.raise(day(3)).remove(0);
    assert!(again.answer.unwrap().starts_with("This came back"));
    world.answer(&world.card(&again.id), DONE, day(4));
    world.session(A, day(5), "proj", &[]);
    world.session(B, day(5), "proj", &[]);
    assert!(world.raise(day(5)).is_empty());
}

#[test]
fn two_spellings_of_a_command_make_one_script_card() {
    let mut world = World::new();
    let (one, two) = ("head -n 20 log.txt", "cd sub && head  -n 50 log.txt");
    let form = normal_form(one, false);
    assert_eq!(normal_form(two, false), form);
    world.session(A, day(0), "proj", &[one, one]);
    world.session(B, day(1), "proj", &[two]);
    world.record(A, &[(&form, 2, 400)], &[(Kind::Script, &form)]);
    world.record(B, &[(&form, 1, 400)], &[(Kind::Script, &form)]);
    assert_eq!(world.patterns().len(), 1);
    assert_eq!(world.patterns()[0].total().times, 3);

    let cards = world.raise(day(1));
    assert_eq!(cards.len(), 1);
    let steps = crate::scripts::card::steps_of(&world.dirs, &cards[0]).unwrap();
    assert_eq!(steps[0].text, two);
    assert_eq!(cards[0].meta["evidence"].as_array().unwrap().len(), 2);
    assert_eq!(cards[0].ticket.as_deref(), Some("kiln-1"));
    assert_eq!(world.calls(), 0);
}

#[test]
fn a_command_a_script_card_covers_is_not_offered_twice() {
    let mut world = World::new();
    let command = "cargo test -p core";
    let form = normal_form(command, false);
    world.session(A, day(0), "proj", &[command, command]);
    world.session(B, day(0), "proj", &[command]);
    world.record(A, &[(&form, 2, 4)], &[(Kind::Script, &form)]);
    world.record(B, &[(&form, 1, 4)], &[]);
    let first = world.raise(day(0)).remove(0);
    // As Phase 11 would have left it: a Script card of no pattern.
    let mut meta = first.meta.clone();
    meta.as_object_mut().unwrap().remove("pattern");
    world
        .store()
        .append_updated(&first.id, &first.title, &meta)
        .unwrap();
    world.answer(&first, "dismiss", day(0));
    assert!(world.raise(day(1)).is_empty());
}

#[test]
fn a_skill_is_drafted_once_and_offered_for_all_projects_when_seen_in_several() {
    let mut world = World::new();
    world.session(A, day(0), "one", &[]);
    world.session(B, day(0), "two", &[]);
    world.record(A, &[("cargo test", 2, 4)], &[(Kind::Skill, "cargo test")]);
    world.record(B, &[("cargo test", 1, 4)], &[]);
    world.model_says(
        "```md\n---\nname: run-tests\ndescription: Run the tests.\n---\nRun them.\n```",
    );
    let card = world.raise(day(0)).remove(0);
    assert_eq!(card.meta["name"], "run-tests");
    assert_eq!(card.meta["repo"], Value::Null);
    let options: Vec<&str> = card.options.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(options, ["save_all", "dismiss"]);
    assert_eq!(world.card(&card.id).meta["pattern"], "skill:cargo test");
    assert_eq!(world.calls(), 1);
    let spent: u64 = store::records(&world.ws)
        .iter()
        .map(|r| r.spent.calls)
        .sum();
    assert_eq!(spent, 1);
    assert!(world.raise(day(1)).is_empty());
    assert_eq!(world.calls(), 1);
    assert_eq!(fs::read_dir(world.drafts()).unwrap().count(), 1);
}

#[test]
fn a_draft_that_is_refused_is_not_paid_for_again() {
    let mut world = World::new();
    world.repeated("cargo test", Kind::Hook, 4);
    world.model_says("not a hook");
    assert!(world.raise(day(0)).is_empty());
    assert!(world.raise(day(1)).is_empty());
    assert_eq!(world.calls(), 1);
}

#[test]
fn a_rule_card_carries_the_drafted_rule() {
    let mut world = World::new();
    world.repeated("cargo test", Kind::Rule, 4);
    world.model_says("Run one crate's tests first.");
    let card = world.raise(day(0)).remove(0);
    assert!(card.body_md.contains("Run one crate's tests first."));
    assert_eq!(card.meta["type"], raise::META_TYPE);
}
