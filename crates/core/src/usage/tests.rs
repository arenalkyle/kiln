use super::*;
use crate::events::KilnEvent;
use std::io::Write;

fn t(text: &str) -> OffsetDateTime {
    OffsetDateTime::parse(text, &Rfc3339).unwrap()
}

/// A Claude Code transcript line of an assistant message.
fn assistant(ts: &str, id: &str, req: &str, usage: &str) -> String {
    format!(
        r#"{{"parentUuid":"u1","isSidechain":false,"type":"assistant","timestamp":"{ts}","requestId":"{req}","message":{{"id":"{id}","type":"message","role":"assistant","model":"claude-sonnet-5-5","content":[{{"type":"text","text":"hi"}}],"usage":{{{usage}}}}}}}"#
    )
}

const FULL: &str = r#""input_tokens":10,"cache_creation_input_tokens":200,"cache_read_input_tokens":3000,"output_tokens":40,"service_tier":"standard""#;

fn write(path: &Path, lines: &[String]) {
    fs::write(path, lines.join("\n") + "\n").unwrap();
}

#[test]
fn a_line_is_parsed_with_missing_fields_as_zero() {
    let line = assistant("2026-12-21T10:00:00.000Z", "msg_1", "req_1", FULL);
    let UsageLine {
        ts,
        tokens,
        key,
        model,
    } = parse_transcript_line(&line).unwrap();
    assert_eq!(model.as_deref(), Some("claude-sonnet-5-5"));
    assert_eq!(ts, t("2026-12-21T10:00:00Z").unix_timestamp());
    assert_eq!(
        tokens,
        Tokens {
            input: 10,
            output: 40,
            cache_creation: 200,
            cache_read: 3000
        }
    );
    assert_eq!(tokens.total(), 3250);
    assert_eq!(key.as_deref(), Some("msg_1|req_1"));

    let sparse = assistant("2026-12-21T10:00:00Z", "msg_2", "r", r#""output_tokens":7"#);
    let tokens = parse_transcript_line(&sparse).unwrap().tokens;
    assert_eq!(tokens.total(), 7);
}

/// At `r#"{"type":"assistant","timestamp":"2026-12-21T10: …`: An assistant line without usage or
/// without a time cannot be placed.
///
/// At `let bare = …`: The key is optional.
#[test]
fn other_lines_are_not_usage() {
    for line in [
        "not json",
        r#"{"type":"user","timestamp":"2026-12-21T10:00:00Z","message":{"role":"user","content":"hi"}}"#,
        r#"{"type":"summary","summary":"x"}"#,
        r#"{"type":"assistant","timestamp":"2026-12-21T10:00:00Z","message":{"id":"m","role":"assistant"}}"#,
        r#"{"type":"assistant","message":{"id":"m","role":"assistant","usage":{"output_tokens":5}}}"#,
        r#"{"type":"assistant","timestamp":"yesterday","message":{"role":"assistant","usage":{"output_tokens":5}}}"#,
        "",
    ] {
        assert!(parse_transcript_line(line).is_none(), "{line}");
    }
    let bare = r#"{"type":"assistant","timestamp":"2026-12-21T10:00:00Z","message":{"role":"assistant","usage":{"output_tokens":5}}}"#;
    let bare = parse_transcript_line(bare).unwrap();
    assert_eq!((bare.key, bare.model), (None, None));
}

/// At `let a2 = assistant`: The same message streamed again, with a larger output count.
///
/// At `assert_eq!(report.total.week.total(), 3265 + 3);`: msg_1 once with its largest counts (10 +
/// 55 + 200 + 3000), msg_2 once (3).
#[test]
fn streamed_duplicates_count_once_and_malformed_lines_are_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.jsonl");
    let a = assistant("2026-12-21T10:00:00Z", "msg_1", "req_1", FULL);
    let a2 = assistant(
        "2026-12-21T10:00:01Z",
        "msg_1",
        "req_1",
        r#""input_tokens":10,"cache_creation_input_tokens":200,"cache_read_input_tokens":3000,"output_tokens":55"#,
    );
    let b = assistant(
        "2026-12-21T10:01:00Z",
        "msg_2",
        "req_2",
        r#""input_tokens":1,"output_tokens":2"#,
    );
    write(&file, &[a.clone(), "{broken".into(), a, a2, b]);
    let mut store = UsageStore::default();
    assert!(store.refresh("s1", &file).unwrap());
    let report = store.report(t("2026-12-21T12:00:00Z"));
    assert_eq!(report.total.week.total(), 3265 + 3);
    assert_eq!(report.total.week.output, 57);
}

/// At `let mut f = …`: Half a line is left for later.
///
/// At `let mut again = UsageStore::default();`: A re-read of the same bytes (offset lost) does not
/// double count.
///
/// At `write(&file, &[a]);`: A shorter file starts over.
///
/// At `assert!(!store.refresh("s1", …`: A missing transcript is not an error.
#[test]
fn reading_resumes_at_the_byte_offset_and_waits_for_whole_lines() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.jsonl");
    let a = assistant(
        "2026-12-21T10:00:00Z",
        "msg_1",
        "r1",
        r#""output_tokens":10"#,
    );
    let b = assistant(
        "2026-12-21T10:05:00Z",
        "msg_2",
        "r2",
        r#""output_tokens":20"#,
    );
    write(&file, std::slice::from_ref(&a));
    let mut store = UsageStore::default();
    assert!(store.refresh("s1", &file).unwrap());
    assert!(!store.refresh("s1", &file).unwrap(), "nothing new");
    let mut f = fs::OpenOptions::new().append(true).open(&file).unwrap();
    f.write_all(&b.as_bytes()[..30]).unwrap();
    assert!(!store.refresh("s1", &file).unwrap());
    f.write_all(&b.as_bytes()[30..]).unwrap();
    f.write_all(b"\n").unwrap();
    assert!(store.refresh("s1", &file).unwrap());
    let now = t("2026-12-21T11:00:00Z");
    assert_eq!(store.report(now).total.week.total(), 30);
    let mut again = UsageStore::default();
    again.refresh("s1", &file).unwrap();
    assert_eq!(again.report(now).total.week.total(), 30);
    write(&file, &[a]);
    assert!(store.refresh("s1", &file).unwrap());
    assert_eq!(store.report(now).total.week.total(), 10);
    assert!(!store.refresh("s1", &dir.path().join("none.jsonl")).unwrap());
}

fn store_with(samples: &[(&str, u64)]) -> UsageStore {
    let mut tr = Transcript {
        session: "s1".into(),
        ..Transcript::default()
    };
    for (ts, out) in samples {
        tr.samples.push(Sample {
            ts: t(ts).unix_timestamp(),
            tokens: Tokens {
                output: *out,
                ..Tokens::default()
            },
            key: None,
            model: None,
        });
    }
    let mut store = UsageStore::default();
    store.transcripts.insert("/t.jsonl".into(), tr);
    store
}

/// At `("2026-12-21T01:00:00Z", 1)`: window A: 01:00 to 06:00
///
/// At `("2026-12-21T06:30:00Z", 4)`: window B: 06:30 to 11:30
///
/// At `let r = store.report(t("2026-12-21T05:00:00Z"));`: Before window B began, window A was
/// current.
///
/// At `let r = store.report(t("2026-12-21T12:00:00Z"));`: After the window ended and nothing came:
/// no window.
///
/// At `let edge = store_with(&[("2026-12-21T01:00:00Z", …`: A message exactly five hours after the
/// first opens a new window.
#[test]
fn the_five_hour_window_starts_at_its_first_message() {
    let store = store_with(&[
        ("2026-12-21T01:00:00Z", 1),
        ("2026-12-21T05:59:00Z", 2),
        ("2026-12-21T06:30:00Z", 4),
        ("2026-12-21T09:00:00Z", 8),
    ]);
    let r = store.report(t("2026-12-21T10:00:00Z"));
    assert_eq!(
        r.window,
        Some((t("2026-12-21T06:30:00Z"), t("2026-12-21T11:30:00Z")))
    );
    assert_eq!(r.total.window.total(), 12);
    assert_eq!(r.total.today.total(), 15);
    let r = store.report(t("2026-12-21T05:00:00Z"));
    assert_eq!(
        r.window,
        Some((t("2026-12-21T01:00:00Z"), t("2026-12-21T06:00:00Z")))
    );
    assert_eq!(r.total.window.total(), 1);
    let r = store.report(t("2026-12-21T12:00:00Z"));
    assert_eq!(r.window, None);
    assert_eq!(r.total.window.total(), 0);
    assert_eq!(r.total.week.total(), 15);
    let edge = store_with(&[("2026-12-21T01:00:00Z", 1), ("2026-12-21T06:00:00Z", 2)]);
    let r = edge.report(t("2026-12-21T06:30:00Z"));
    assert_eq!(r.window.map(|w| w.0), Some(t("2026-12-21T06:00:00Z")));
    assert_eq!(r.total.window.total(), 2);
}

/// At `("2026-12-13T23:59:00Z", 1)`: 8 days before the 21st at 00:30: out
///
/// At `("2026-12-14T01:00:00Z", 2)`: within 7 days
///
/// At `("2026-12-20T23:00:00Z", 4)`: yesterday
///
/// At `("2026-12-21T00:10:00Z", 8)`: today
///
/// At `let mut store = store;`: Pruning drops what the week no longer covers.
#[test]
fn today_and_seven_days() {
    let store = store_with(&[
        ("2026-12-13T23:59:00Z", 1),
        ("2026-12-14T01:00:00Z", 2),
        ("2026-12-20T23:00:00Z", 4),
        ("2026-12-21T00:10:00Z", 8),
    ]);
    let r = store.report(t("2026-12-21T00:30:00Z"));
    assert_eq!(r.total.week.total(), 2 + 4 + 8);
    assert_eq!(r.total.today.total(), 8);
    assert_eq!(r.window.map(|w| w.0), Some(t("2026-12-20T23:00:00Z")));
    assert_eq!(r.total.window.total(), 12);
    let mut store = store;
    store.prune(t("2026-12-21T00:30:00Z"));
    assert_eq!(store.transcripts["/t.jsonl"].samples.len(), 3);
}

#[test]
fn sessions_are_summed_separately_in_the_shared_window() {
    let mut store = store_with(&[("2026-12-21T09:00:00Z", 5)]);
    store.transcripts.insert(
        "/u.jsonl".into(),
        Transcript {
            session: "s2".into(),
            offset: 0,
            samples: vec![Sample {
                ts: t("2026-12-21T09:30:00Z").unix_timestamp(),
                tokens: Tokens {
                    input: 7,
                    ..Tokens::default()
                },
                key: None,
                model: None,
            }],
        },
    );
    let r = store.report(t("2026-12-21T10:00:00Z"));
    assert_eq!(r.total.window.total(), 12);
    let got: Vec<(&str, u64)> = r
        .sessions
        .iter()
        .map(|s| (s.session.as_str(), s.periods.window.total()))
        .collect();
    assert_eq!(got, [("s1", 5), ("s2", 7)]);
    assert_eq!(r.compact(), "today 12 \u{b7} 7d 12");
}

#[test]
fn token_counts_format_compactly() {
    for (n, want) in [
        (0, "0"),
        (999, "999"),
        (1000, "1k"),
        (1500, "1.5k"),
        (9_949, "9.9k"),
        (12_300, "12k"),
        (999_400, "999k"),
        (999_600, "1M"),
        (1_260_000, "1.3M"),
        (12_000_000, "12M"),
        (450_000_000, "450M"),
        (2_500_000_000, "2.5G"),
    ] {
        assert_eq!(format_tokens(n), want, "{n}");
    }
}

/// At `assert!(!loaded.refresh("s1", …`: The offset survived: nothing is read twice, and the dedupe
/// key too.
///
/// At `fs::write(&file, …`: Other version, garbage, missing: empty.
#[test]
fn the_cache_round_trips_and_ignores_other_versions() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("usage.json");
    let transcript = dir.path().join("a.jsonl");
    write(
        &transcript,
        &[assistant("2026-12-21T10:00:00Z", "msg_1", "r1", FULL)],
    );
    let mut store = UsageStore::default();
    store.refresh("s1", &transcript).unwrap();
    store.save(&file).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains(r#""v":2"#));
    let mut loaded = UsageStore::load(&file);
    let now = t("2026-12-21T11:00:00Z");
    assert_eq!(loaded.report(now), store.report(now));
    assert!(!loaded.refresh("s1", &transcript).unwrap());
    let mut f = fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .unwrap();
    writeln!(
        f,
        "{}",
        assistant("2026-12-21T10:00:02Z", "msg_1", "r1", FULL)
    )
    .unwrap();
    loaded.refresh("s1", &transcript).unwrap();
    assert_eq!(loaded.report(now).total.week.total(), 3250);

    fs::write(&file, r#"{"v":3,"transcripts":{}}"#).unwrap();
    assert_eq!(UsageStore::load(&file).report(now).total.week.total(), 0);
    fs::write(&file, "nope").unwrap();
    assert_eq!(UsageStore::load(&file).report(now).total.week.total(), 0);
    assert_eq!(
        UsageStore::load(&dir.path().join("gone.json"))
            .report(now)
            .total
            .week
            .total(),
        0
    );
}

/// A statusline snapshot as `kiln-hook statusline` writes it.
fn snapshot(dir: &Path, name: &str, ts: &str, payload: &str) {
    fs::create_dir_all(dir).unwrap();
    let line = format!(r#"{{"v":1,"ts":"{ts}","session":"{name}","payload":{payload}}}"#);
    fs::write(dir.join(format!("{name}.json")), line + "\n").unwrap();
}

/// At `snapshot`: A newer snapshot before its first API response has no limits: the old ones stand.
///
/// At `loaded.refresh_reported(dir.path(), now);`: Session statuses are not saved: the snapshots
/// are read again.
#[test]
fn reported_percentages_come_first_and_stop_at_their_reset() {
    let dir = tempfile::tempdir().unwrap();
    let now = t("2026-12-21T10:00:00Z");
    let five = now.unix_timestamp() + 3600;
    let seven = now.unix_timestamp() + 86_400;
    snapshot(
        dir.path(),
        "s1",
        "2026-12-21T09:00:00.000Z",
        &format!(
            r#"{{"session_id":"c1","rate_limits":{{"five_hour":{{"used_percentage":23.5,"resets_at":{five}}},"seven_day":{{"used_percentage":41,"resets_at":{seven}}}}}}}"#
        ),
    );
    let mut store = UsageStore::default();
    assert!(store.refresh_reported(dir.path(), now));
    assert!(!store.refresh_reported(dir.path(), now), "nothing new");
    assert_eq!(store.report(now).compact(), "5h 24% \u{b7} 7d 41%");
    assert!(store.report(now).has_content());
    snapshot(
        dir.path(),
        "s1",
        "2026-12-21T09:30:00.000Z",
        r#"{"session_id":"c2"}"#,
    );
    store.refresh_reported(dir.path(), now);
    let file = dir.path().join("usage.json");
    store.save(&file).unwrap();
    let mut loaded = UsageStore::load(&file);
    loaded.refresh_reported(dir.path(), now);
    assert_eq!(loaded.report(now), store.report(now));
    let later = t("2026-12-21T11:00:00Z");
    assert_eq!(loaded.report(later).compact(), "7d 41%");
    assert!(!loaded.report(t("2026-12-23T00:00:00Z")).has_content());
}

#[test]
fn a_spend_limit_is_shown_as_its_percentage() {
    let dir = tempfile::tempdir().unwrap();
    snapshot(
        dir.path(),
        "s1",
        "2026-12-21T09:00:00.000Z",
        r#"{"rate_limits":{"spend_limit":{"used_percentage":104.2,"period":"monthly"}}}"#,
    );
    let mut store = UsageStore::default();
    let now = t("2026-12-21T10:00:00Z");
    store.refresh_reported(dir.path(), now);
    assert_eq!(store.report(now).compact(), "spend 104%");
}

/// At `cost("s1", "2026-12-21T09:00:00.000Z", "c1", …`: The same Claude session grows: only the
/// difference is today's.
///
/// At `cost("s1", "2026-12-21T11:00:00.000Z", "c2", 0.5);`: `/clear` starts a new Claude session in
/// the same Kiln Session.
///
/// At `let month = t("2027-01-21T00:00:00Z");`: Old snapshot files are removed; their cost leaves
/// the week.
#[test]
fn without_limits_tokens_and_the_reported_cost_are_shown_as_an_estimate() {
    let dir = tempfile::tempdir().unwrap();
    let cost = |name: &str, ts: &str, session: &str, usd: f64| {
        snapshot(
            dir.path(),
            name,
            ts,
            &format!(r#"{{"session_id":"{session}","cost":{{"total_cost_usd":{usd}}}}}"#),
        );
    };
    let mut store = store_with(&[("2026-12-21T09:00:00Z", 1500)]);
    let now = t("2026-12-21T12:00:00Z");
    cost("s1", "2026-12-20T09:00:00.000Z", "c1", 1.0);
    store.refresh_reported(dir.path(), now);
    cost("s1", "2026-12-21T09:00:00.000Z", "c1", 1.25);
    cost("s2", "2026-12-21T10:00:00.000Z", "c9", 2.0);
    store.refresh_reported(dir.path(), now);
    store.refresh_reported(dir.path(), now);
    let report = store.report(now);
    assert_eq!(
        (report.cost.today, report.cost.week),
        (2_250_000, 3_250_000)
    );
    assert_eq!(
        report.compact(),
        "today 1.5k ~$2.25 \u{b7} 7d 1.5k ~$3.25 est."
    );
    cost("s1", "2026-12-21T11:00:00.000Z", "c2", 0.5);
    store.refresh_reported(dir.path(), now);
    assert_eq!(store.report(now).cost.week, 3_750_000);
    let month = t("2027-01-21T00:00:00Z");
    store.refresh_reported(dir.path(), month);
    store.prune(month);
    assert_eq!(store.report(month).cost, Cost::default());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_session_status_and_the_spend_money_are_read_and_may_be_missing() {
    let dir = tempfile::tempdir().unwrap();
    let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let ts = now.format(&Rfc3339).unwrap();
    let write = |name: &str, payload: &str| {
        let line = format!(r#"{{"v":1,"ts":"{ts}","session":"{name}","payload":{payload}}}"#);
        std::fs::write(dir.path().join(format!("{name}.json")), line).unwrap();
    };
    write(
        "full",
        r#"{"model":{"display_name":"Opus"},"context_window":{"used_percentage":41.6,
            "current_usage":{"input_tokens":2,"cache_creation_input_tokens":3,
                "cache_read_input_tokens":5,"output_tokens":99}},
            "prompt_cache":{"warm":true,"ttl":"1h","expires_at":1800003600},
            "cost":{"total_cost_usd":1.25,"total_lines_added":7,"total_lines_removed":2},
            "rate_limits":{"spend_limit":{"used_percentage":50,"used_usd":5,"limit_usd":10,
                "period":"daily"}}}"#
            .replace('\n', " ")
            .as_str(),
    );
    write("bare", r#"{"context_window":{"used_percentage":null}}"#);
    let mut store = UsageStore::default();
    store.refresh_reported(dir.path(), now);
    let report = store.report(now);
    assert_eq!(
        report.statuses["full"],
        SessionStatus {
            model: Some("Opus".into()),
            model_id: None,
            context_percentage: Some(42),
            context_tokens: Some(10),
            model_arg: None,
            cost_micros: Some(1_250_000),
            lines_added: Some(7),
            lines_removed: Some(2),
            cache: Some(PromptCache {
                expires_at: Some(1_800_003_600),
                hour: true,
            }),
        }
    );
    assert_eq!(report.statuses["bare"], SessionStatus::default());
    assert_eq!(
        report.spend_amount,
        Some(SpendAmount {
            used_micros: 5_000_000,
            limit_micros: 10_000_000,
            period: Some("daily".into()),
        })
    );
}

/// An assistant line of `model` with `out` output tokens.
fn by(model: &str, id: &str, out: u64) -> String {
    assistant(
        "2026-12-21T10:00:00Z",
        id,
        "r",
        &format!(r#""output_tokens":{out}"#),
    )
    .replace("claude-sonnet-5-5", model)
}

const NOON: &str = "2026-12-21T12:00:00Z";

#[test]
fn models_are_counted_apart_and_add_up_to_the_total() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.jsonl");
    let synthetic = by("<synthetic>", "m4", 1);
    let nameless = by("x", "m5", 2).replace(r#""model":"x","#, "");
    write(
        &file,
        &[
            by("opus", "m1", 10),
            by("opus", "m1", 20),
            by("haiku", "m2", 5),
            synthetic,
            nameless,
        ],
    );
    let mut store = UsageStore::default();
    store.refresh("s1", &file).unwrap();
    let r = store.report(t(NOON));
    let out = |m: &BTreeMap<String, Periods>, k: &str| m[k].week.output;
    assert_eq!(out(&r.models, "opus"), 20);
    assert_eq!(out(&r.models, "haiku"), 5);
    assert_eq!(out(&r.models, UNKNOWN_MODEL), 3);
    assert_eq!(r.total.week.output, 28);
    assert_eq!(r.sessions[0].models, r.models);
}

/// At `write`: The parent's message repeated, and one of its own.
#[test]
fn sub_agent_files_count_for_their_session() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.jsonl");
    write(&file, &[by("opus", "m1", 10)]);
    let subagents = dir.path().join("a").join("subagents");
    fs::create_dir_all(&subagents).unwrap();
    write(
        &subagents.join("agent-1.jsonl"),
        &[by("opus", "m1", 10), by("haiku", "m2", 7)],
    );
    fs::write(subagents.join("agent-1.meta.json"), "{}").unwrap();
    let mut store = UsageStore::default();
    assert!(store.refresh("s1", &file).unwrap());
    assert!(!store.refresh("s1", &file).unwrap());
    let r = store.report(t(NOON));
    assert_eq!(r.sessions.len(), 1);
    assert_eq!(r.total.week.output, 17);
    assert_eq!(r.sessions[0].models["haiku"].week.output, 7);
}

/// At `store.save(&cache).unwrap();`: Saved with a 7th element, so it is not read again.
#[test]
fn rows_without_a_model_are_read_again_when_the_transcript_exists() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.jsonl");
    write(&file, &[by("opus", "m1", 10)]);
    let len = fs::metadata(&file).unwrap().len();
    let ts = t("2026-12-21T10:00:00Z").unix_timestamp();
    let cache = dir.path().join("usage.json");
    let doc = json!({"v": 1, "transcripts": {
        file.to_string_lossy(): {"session": "s1", "offset": len,
            "samples": [[ts, 0, 10, 0, 0, "m1|r"]]},
        dir.path().join("gone.jsonl").to_string_lossy(): {"session": "s2", "offset": 9,
            "samples": [[ts, 0, 4, 0, 0, "g|r"]]},
    }});
    fs::write(&cache, doc.to_string()).unwrap();
    let store = UsageStore::load(&cache);
    let r = store.report(t(NOON));
    assert_eq!(r.models["opus"].week.output, 10);
    assert_eq!(r.models[UNKNOWN_MODEL].week.output, 4);
    store.save(&cache).unwrap();
    fs::write(&file, "").unwrap();
    assert_eq!(UsageStore::load(&cache).report(t(NOON)), r);
}

#[test]
fn efficiency_is_the_cache_read_share_of_all_input() {
    assert_eq!(Tokens::default().efficiency(), None);
    let only_output = Tokens {
        output: 5,
        ..Tokens::default()
    };
    assert_eq!(only_output.efficiency(), None);
    let tokens = Tokens {
        input: 10,
        output: 99,
        cache_creation: 15,
        cache_read: 75,
    };
    assert_eq!(tokens.input_all(), 100);
    assert_eq!(tokens.efficiency(), Some(0.75));
}

#[test]
fn a_cost_increase_counts_for_the_model_of_its_reading() {
    let dir = tempfile::tempdir().unwrap();
    let now = t(NOON);
    let mut store = store_with(&[("2026-12-21T09:00:00Z", 1)]);
    for (ts, model, usd) in [
        ("2026-12-20T09:00:00.000Z", "opus[1m]", 1.0),
        ("2026-12-21T09:30:00.000Z", "haiku", 1.5),
        ("2026-12-21T10:00:00.000Z", "opus", 3.5),
    ] {
        let payload = format!(
            r#"{{"session_id":"c","model":{{"id":"{model}"}},"cost":{{"total_cost_usd":{usd}}}}}"#
        );
        snapshot(dir.path(), "s1", ts, &payload);
        store.refresh_reported(dir.path(), now);
    }
    let cache = dir.path().join("cache").join("usage.json");
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    store.save(&cache).unwrap();
    for r in [store.report(now), UsageStore::load(&cache).report(now)] {
        let cost = |today, window, week| ModelCost {
            today,
            window,
            week,
        };
        assert_eq!(r.model_costs["opus"], cost(2_000_000, 2_000_000, 3_000_000));
        assert_eq!(r.model_costs["haiku"], cost(500_000, 500_000, 500_000));
    }
}

#[test]
fn a_dated_model_id_is_the_same_model() {
    let line = by("claude-haiku-4-5-20251001", "m1", 1);
    let model = parse_transcript_line(&line).unwrap().model;
    assert_eq!(model.as_deref(), Some("claude-haiku-4-5"));
    let plain = by("claude-haiku-4-5", "m2", 1);
    assert_eq!(parse_transcript_line(&plain).unwrap().model, model);
}

/// At `let mut store = UsageStore::default();`: Several pairs: the files are walked in no fixed
/// order.
#[test]
fn a_message_in_two_files_is_placed_at_its_earliest_time() {
    let dir = tempfile::tempdir().unwrap();
    let usage = r#""output_tokens":5"#;
    let yesterday = assistant("2026-12-20T23:59:00Z", "m", "r", usage);
    let today = assistant("2026-12-21T00:01:00Z", "m", "r", usage);
    let mut store = UsageStore::default();
    for i in 0..8 {
        let a = dir.path().join(format!("a{i}.jsonl"));
        let b = dir.path().join(format!("b{i}.jsonl"));
        write(&a, std::slice::from_ref(&today));
        write(&b, std::slice::from_ref(&yesterday));
        let session = format!("s{i}");
        store.refresh(&session, &a).unwrap();
        store.refresh(&session, &b).unwrap();
    }
    let report = store.report(t("2026-12-21T12:00:00Z"));
    assert_eq!(report.total.week.output, 40);
    assert_eq!(report.total.today.output, 0);
}

#[test]
fn a_transcript_named_by_two_sessions_counts_once_for_the_newest() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.jsonl");
    write(
        &file,
        &[assistant(
            "2026-12-21T10:00:00Z",
            "msg_1",
            "r1",
            r#""output_tokens":10"#,
        )],
    );
    let now = t("2026-12-21T11:00:00Z");
    for order in [["s1", "s2"], ["s2", "s1"]] {
        let mut store = UsageStore::default();
        for session in order {
            store.refresh(session, &file).unwrap();
        }
        for session in order {
            assert!(!store.refresh(session, &file).unwrap(), "steady");
        }
        let report = store.report(now);
        assert_eq!(report.total.week.total(), 10);
        let names: Vec<&str> = report.sessions.iter().map(|s| s.session.as_str()).collect();
        assert_eq!(names, ["s2"]);
    }
}

/// A Session's log as far as its account goes.
fn session_in(dirs: &Dirs, id: &str, account: Option<&str>) {
    let ts = t("2026-12-21T09:00:00Z");
    let mut text = String::new();
    if let Some(account) = account {
        let account = account.to_owned();
        text = crate::events::kiln_line(id, ts, &KilnEvent::SessionAccount { account }) + "\n";
    }
    fs::create_dir_all(dirs.events_dir()).unwrap();
    fs::write(dirs.events_dir().join(format!("{id}.jsonl")), text).unwrap();
}

fn reading(percent: u32, cost: f64) -> String {
    format!(
        r#"{{"session_id":"claude-{percent}","rate_limits":{{"five_hour":{{"used_percentage":{percent},"resets_at":1924992000}}}},"cost":{{"total_cost_usd":{cost}}}}}"#
    )
}

#[test]
fn a_reading_changes_only_its_own_account() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    session_in(&dirs, "own", None);
    session_in(&dirs, "work", Some("acct-1"));
    let now = t("2026-12-21T12:00:00Z");
    let snapshots = dirs.statusline_dir();
    let five = |r: &UsageReport, a: Option<&str>| r.of(a).limits.five_hour.unwrap().used_percentage;
    let mut store = UsageStore::open(&dirs);
    for (minute, own, work) in [(1, 10, 70), (2, 11, 71), (3, 12, 72)] {
        let ts = format!("2026-12-21T10:0{minute}:00Z");
        snapshot(&snapshots, "own", &ts, &reading(own, 1.0));
        store.refresh_reported(&snapshots, now);
        let ts = format!("2026-12-21T10:0{minute}:30Z");
        snapshot(&snapshots, "work", &ts, &reading(work, 2.0));
        store.refresh_reported(&snapshots, now);
        let r = store.report(now);
        assert_eq!((five(&r, None), five(&r, Some("acct-1"))), (own, work));
        assert_eq!(r.limits.five_hour.unwrap().used_percentage, own);
    }
    let transcript = tmp.path().join("work.jsonl");
    write(
        &transcript,
        &[assistant("2026-12-21T10:00:00Z", "msg_1", "r1", FULL)],
    );
    store.refresh("work", &transcript).unwrap();
    store.save(&dirs.usage_file()).unwrap();

    fs::remove_dir_all(dirs.events_dir()).unwrap();
    let r = UsageStore::open(&dirs).report(now);
    assert_eq!((five(&r, None), five(&r, Some("acct-1"))), (12, 72));
    assert_eq!(r.of(None).total.week.total(), 0);
    assert_eq!(r.of(Some("acct-1")).total.week, r.total.week);
    assert!(r.total.week.total() > 0);
    assert_eq!(r.of(Some("acct-1")).sessions.len(), 1);
    assert_eq!(
        r.cost.week,
        r.of(None).cost.week + r.of(Some("acct-1")).cost.week
    );
    assert_eq!(r.of(Some("gone")).limits, Limits::default());
}

#[test]
fn unchanged_data_read_later_is_the_same_report() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    session_in(&dirs, "own", None);
    session_in(&dirs, "work", Some("acct-1"));
    let snapshots = dirs.statusline_dir();
    snapshot(&snapshots, "own", "2026-12-21T10:01:00Z", &reading(10, 1.0));
    snapshot(
        &snapshots,
        "work",
        "2026-12-21T10:01:30Z",
        &reading(70, 2.0),
    );
    let mut store = UsageStore::open(&dirs);
    store.refresh_reported(&snapshots, t("2026-12-21T12:00:00Z"));
    let first = store.report(t("2026-12-21T12:00:00Z"));
    let later = store.report(t("2026-12-21T12:00:30Z"));
    assert_eq!(first.accounts.len(), 2);
    assert_ne!(first.accounts[&None].now, later.accounts[&None].now);
    assert_ne!(first, later);
    assert!(first.same_data(&later));
}

#[test]
fn an_old_file_is_the_first_accounts() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("usage.json");
    let now = t("2026-12-21T12:00:00Z");
    let doc = r#"{"v":1,"transcripts":{"gone.jsonl":{"session":"s1","offset":9,"samples":[[1797847200,1,2,3,4,null,null]]}},"limits":{"five_hour":[1797847200000,23,1924992000]},"costs":{"c":{"total":5,"at":1797847200000,"samples":[[1797847200,5,null]]}}}"#;
    fs::write(&file, doc).unwrap();
    let r = UsageStore::load(&file).report(now);
    assert_eq!(r.accounts.keys().collect::<Vec<_>>(), [&None]);
    let first = r.of(None);
    assert_eq!(first.total, r.total);
    assert_eq!(first.cost, r.cost);
    assert_eq!(first.limits.five_hour.unwrap().used_percentage, 23);
}

fn ticket_session(id: &str, ticket: &str) -> crate::session::SessionRecord {
    crate::session::SessionRecord {
        id: id.into(),
        state: crate::session::SessionState::Ended,
        binding: crate::session::Binding::Ticket(ticket.into()),
        workspace: String::new(),
        cwd: String::new(),
        agent: "claude".into(),
        branch: None,
        terminal: None,
        pid: None,
        started_at: OffsetDateTime::UNIX_EPOCH,
        last_event_at: None,
        ended_at: None,
        end_reason: None,
        exit_code: None,
        agent_session: None,
        events: 0,
        subagent_events: 0,
        prompts: 0,
        tools: 0,
        skipped_lines: 0,
        account: None,
    }
}

#[test]
fn six_days_ago_counts_and_eight_does_not() {
    let tmp = tempfile::tempdir().unwrap();
    let now = t("2026-12-21T12:00:00Z");
    let mut store = UsageStore::default();
    for (session, ts) in [
        ("six", "2026-12-15T12:00:00Z"),
        ("eight", "2026-12-13T12:00:00Z"),
    ] {
        let transcript = tmp.path().join(format!("{session}.jsonl"));
        write(&transcript, &[assistant(ts, session, "r1", FULL)]);
        store.refresh(session, &transcript).unwrap();
    }
    let sessions = [
        ticket_session("six", "kiln-1"),
        ticket_session("eight", "kiln-2"),
    ];
    let rows = crate::usage_groups::by_parent_ticket(&store.report(now), &sessions, &[]);
    let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(labels, ["kiln-1 \u{b7} deleted"]);
    assert_eq!(rows[0].today.total(), 0);
    assert_eq!(rows[0].cost_today, None);
}

#[test]
fn a_removed_account_counts_nowhere() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    fs::create_dir_all(tmp.path().join("config")).unwrap();
    let mut settings = crate::Settings::default();
    settings.save(&dirs.settings_file()).unwrap();
    session_in(&dirs, "work", Some("acct-1"));
    let now = t("2026-12-21T12:00:00Z");
    let snapshots = dirs.statusline_dir();
    snapshot(
        &snapshots,
        "work",
        "2026-12-21T10:01:00Z",
        &reading(70, 2.0),
    );
    let transcript = tmp.path().join("work.jsonl");
    write(
        &transcript,
        &[assistant("2026-12-21T10:00:00Z", "msg_1", "r1", FULL)],
    );
    let mut store = UsageStore::open(&dirs);
    store.refresh("work", &transcript).unwrap();
    store.refresh_reported(&snapshots, now);
    let key = Some("acct-1".to_owned());

    let r = store.report(now);
    assert_eq!(r.total.week.total(), 0);
    assert!(!r.accounts.contains_key(&key));
    assert!(r.sessions.is_empty());
    assert!(r.models.is_empty());
    assert!(r.model_costs.is_empty());
    assert_eq!(r.cost, Cost::default());

    settings.accounts.push(crate::settings::Account {
        id: "acct-1".into(),
        ..Default::default()
    });
    settings.save(&dirs.settings_file()).unwrap();
    let r = store.report(now);
    assert_eq!(r.total.week.total(), 3250);
    assert!(r.accounts.contains_key(&key));
    assert_eq!(r.cost.week, 2_000_000);
}

#[test]
fn a_learned_account_survives_prune() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    session_in(&dirs, "idle", Some("acct-1"));
    let mut store = UsageStore::open(&dirs);
    store
        .refresh("idle", &tmp.path().join("missing.jsonl"))
        .unwrap();
    store.prune(t("2026-12-21T12:00:00Z"));
    assert_eq!(store.account("idle"), "acct-1");
}

#[test]
fn only_sessions_with_samples_are_written_to_the_usage_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    session_in(&dirs, "idle", Some("acct-1"));
    session_in(&dirs, "used", Some("acct-1"));
    let file = tmp.path().join("used.jsonl");
    write(
        &file,
        &[assistant(
            "2026-12-21T10:00:00Z",
            "msg_1",
            "r1",
            r#""output_tokens":10"#,
        )],
    );
    let mut store = UsageStore::open(&dirs);
    store
        .refresh("idle", &tmp.path().join("missing.jsonl"))
        .unwrap();
    store.refresh("used", &file).unwrap();
    store.prune(t("2026-12-21T12:00:00Z"));
    store.save(&dirs.usage_file()).unwrap();
    let text = fs::read_to_string(dirs.usage_file()).unwrap();
    let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["sessions"], serde_json::json!({"used": "acct-1"}));
}

#[test]
fn an_accounts_report_has_the_statuses_of_its_own_sessions_only() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    session_in(&dirs, "own", None);
    session_in(&dirs, "work", Some("acct-1"));
    let snapshots = dirs.statusline_dir();
    snapshot(&snapshots, "own", "2026-12-21T10:01:00Z", &reading(10, 1.0));
    snapshot(
        &snapshots,
        "work",
        "2026-12-21T10:02:00Z",
        &reading(70, 2.0),
    );
    let now = t("2026-12-21T11:00:00Z");
    let mut store = UsageStore::open(&dirs);
    store.refresh_reported(&snapshots, now);
    let r = store.report(now);
    let of = |a: Option<&str>| r.of(a).statuses.keys().cloned().collect::<Vec<_>>();
    assert_eq!(of(None), ["own"]);
    assert_eq!(of(Some("acct-1")), ["work"]);
    assert!(of(Some("gone")).is_empty());
    assert_eq!(r.statuses.len(), 2);
}
