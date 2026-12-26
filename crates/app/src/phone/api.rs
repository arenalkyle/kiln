//! What a paired phone can read and do (ADR-0023). Only reached with a phone's token. Every
//! action goes to the app's own function on the UI thread, through its write queue. There is no
//! route to a terminal, a prompt, a file, a setting or the saving of a Skill, hook or Script, and
//! no path is ever taken from a request.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui::{App, Context, Entity};
use kiln_core::Dirs;
use kiln_core::cards::{
    ANSWER_TEXT_CHARS, ANSWERED_FROM, Card, CardOption, CardStore, DECISION_META, DECLINE, OTHER,
    counts, visible_cards,
};
use kiln_core::events::{append_line, format_ts};
use kiln_core::ghost::director::{load_runs, request_stop};
use kiln_core::ghost::{self, is_permission_request};
use kiln_core::pr_card::{self, PrFacts, Seen};
use kiln_core::result_record::{Content, Picture, ResultRecord};
use kiln_core::ticket::{
    AGENT_READY_YES, Ticket, ghost_state, is_agent_ready, is_agent_ready_request,
    request_agent_ready,
};
use kiln_core::time::OffsetDateTime;
use kiln_core::todo::{self, Band, ItemRef, Op};
use kiln_core::usage::Limit;
use kiln_core::workspace::KILN_DIR;
use serde_json::{Value, json};

use crate::cards_model::is_save;
use crate::phone::Hub;
use crate::phone::pair::{Device, hex, random};
use crate::phone::push::{Subscription, Vapid};
use crate::phone::redact::Roots;
use crate::result_view::result_view;
use crate::terminal_area::{Done, PhoneView, TerminalArea};

/// Work for the UI thread.
pub type Job = Box<dyn FnOnce(&mut TerminalArea, &mut Context<TerminalArea>) + Send>;

/// Where [`Job`]s go; one for every server of this Kiln.
pub type Door = Arc<Mutex<Option<flume::Sender<Job>>>>;

/// How long a second press is waited for.
const CONFIRM_FOR: Duration = Duration::from_secs(30);
/// How many second presses may be waited for at once.
const CONFIRMS: usize = 32;
const ACCEPTED: &str = "202 Accepted";
const LOOK_AGAIN: Duration = Duration::from_millis(100);
/// How long the app may take to say what it shows, or to write.
const APP_TIME: Duration = Duration::from_secs(10);
/// How long Merge and Discard may take, which ask GitHub several times.
const GITHUB_TIME: Duration = Duration::from_secs(90);
/// Longest new todo, in characters.
const TODO_CHARS: usize = ANSWER_TEXT_CHARS;
/// The largest picture that is sent.
const PICTURE_BYTES: u64 = 4 * 1024 * 1024;
const RESULT_PICTURE_BYTES: u64 = 5 * 1024 * 1024;

/// Serves the phone from `area`, the app's terminals and their cards.
pub fn attach(area: &Entity<TerminalArea>, cx: &mut App) {
    let (send, receive) = flume::unbounded::<Job>();
    let door = crate::phone::door(cx);
    *door.lock().unwrap_or_else(PoisonError::into_inner) = Some(send);
    let area = area.downgrade();
    cx.spawn(async move |cx| {
        while let Ok(job) = receive.recv_async().await {
            if area.update(cx, |a, cx| job(a, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
}

/// What to answer with.
pub struct Reply {
    pub status: &'static str,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

fn reply(status: &'static str, body: &Value) -> Reply {
    Reply {
        status,
        content_type: "application/json",
        body: body.to_string().into_bytes(),
    }
}

fn ok(body: &Value) -> Reply {
    reply("200 OK", body)
}

fn refuse(status: &'static str, why: impl Into<String>) -> Reply {
    reply(status, &json!({ "error": why.into() }))
}

fn missing() -> Reply {
    refuse("404 Not Found", "Nothing here.")
}

fn unavailable() -> Reply {
    refuse("503 Service Unavailable", "Kiln is not ready.")
}

fn still_working() -> Reply {
    refuse(ACCEPTED, "Kiln is still working on it.")
}

fn busy() -> Reply {
    refuse("409 Conflict", "This is being done already.")
}

fn send(hub: &Hub, job: Job) -> Result<(), Reply> {
    let door = hub.door.lock().unwrap_or_else(PoisonError::into_inner);
    let sent = door.as_ref().is_some_and(|d| d.send(job).is_ok());
    sent.then_some(()).ok_or_else(unavailable)
}

/// What the app shows now.
pub fn view(hub: &Hub) -> Result<PhoneView, Reply> {
    let (tell, told) = flume::bounded(1);
    send(
        hub,
        Box::new(move |a, _| {
            let _ = tell.send(a.phone_view());
        }),
    )?;
    told.recv_timeout(APP_TIME)
        .ok()
        .flatten()
        .ok_or_else(unavailable)
}

/// Runs one of the app's writes and waits for how it went.
fn act<T: Send + 'static>(
    hub: &Hub,
    wait: Duration,
    write: impl FnOnce(&mut TerminalArea, Done<T>, &mut Context<TerminalArea>) + Send + 'static,
) -> Result<T, Reply> {
    let (tell, told) = flume::bounded::<Result<T, String>>(1);
    send(
        hub,
        Box::new(move |a, cx| {
            let done: Done<T> = Box::new(move |result| {
                let _ = tell.send(result);
            });
            a.awake.seen(std::time::Instant::now());
            write(a, done, cx);
        }),
    )?;
    match told.recv_timeout(wait) {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(why)) => Err(refuse("409 Conflict", why)),
        // The app's queue turns away a repeat of what it is doing.
        Err(flume::RecvTimeoutError::Disconnected) => Err(busy()),
        Err(flume::RecvTimeoutError::Timeout) => Err(still_working()),
    }
}

fn logged<T>(
    dirs: &Dirs,
    phone: &Device,
    what: &str,
    target: &str,
    more: Value,
    done: Result<T, Reply>,
) -> Result<T, Reply> {
    match &done {
        Ok(_) => record(dirs, phone, what, target, more),
        Err(refusal) if refusal.status == ACCEPTED => {
            let mut more = more;
            more["pending"] = Value::from(true);
            record(dirs, phone, what, target, more);
        }
        Err(_) => {}
    }
    done
}

/// Puts what a phone did into the event log: `phone.jsonl` in local app data.
fn record(dirs: &Dirs, phone: &Device, what: &str, target: &str, more: Value) {
    let mut line = json!({
        "v": 1,
        "ts": format_ts(OffsetDateTime::now_utc()),
        "phone": phone.name,
        "what": what,
        "target": target,
    });
    if let (Some(line), Some(more)) = (line.as_object_mut(), more.as_object()) {
        line.extend(more.clone());
    }
    // What was done stands whether or not it can be noted.
    let _ = append_line(&dirs.data_dir().join("phone.jsonl"), &format!("{line}\n"));
}

struct Confirm {
    value: String,
    /// The phone and everything it asked for.
    asked: String,
    until: Instant,
}

/// Second presses being waited for.
#[derive(Default)]
pub struct Confirms(Mutex<Vec<Confirm>>);

impl Confirms {
    /// A value that allows `asked` once, within [`CONFIRM_FOR`] of `now`.
    fn ask(&self, asked: String, now: Instant) -> std::io::Result<String> {
        let value = hex(&random::<16>()?);
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|c| now < c.until);
        if all.len() >= CONFIRMS {
            all.remove(0);
        }
        all.push(Confirm {
            value: value.clone(),
            asked,
            until: now + CONFIRM_FOR,
        });
        Ok(value)
    }

    fn take(&self, value: &str, asked: &str, now: Instant) -> bool {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = all
            .iter()
            .position(|c| c.value == value && c.asked == asked && now < c.until);
        found.map(|i| all.remove(i)).is_some()
    }
}

/// The card `id` of the open Workspace; the whole ID, not a prefix.
fn card_of(view: &PhoneView, id: &str) -> Result<Card, Reply> {
    let log = CardStore::new(view.dirs.cards_file())
        .load()
        .map_err(|_| unavailable())?;
    log.cards
        .into_iter()
        .find(|c| c.id == id && c.workspace == view.workspace)
        .filter(|c| !visible_cards(vec![c.clone()], view.tickets).is_empty())
        .ok_or_else(missing)
}

/// The options of `card` a phone may choose. Merge and Discard are all it does with a pull
/// request, and it saves no Skill, hook or Script.
fn offered(card: &Card) -> Vec<&CardOption> {
    let saves =
        kiln_core::proposals::is_proposal(card) || kiln_core::scripts::card::is_script(card);
    card.options
        .iter()
        .filter(|o| !pr_card::is_pr(card) || [pr_card::MERGE, pr_card::DISCARD].contains(&&*o.key))
        .filter(|o| !(saves && is_save(&o.key)))
        .collect()
}

fn needs_second(card: &Card, option: &str) -> bool {
    pr_card::is_pr(card) && [pr_card::MERGE, pr_card::DISCARD].contains(&option)
        || is_permission_request(card) && option == ghost::YES
        || is_agent_ready_request(card) && option == AGENT_READY_YES
}

/// Who answered the resolved `card`, and what.
fn answered(card: &Card) -> Reply {
    let resolution = card.resolved.as_ref();
    let key = resolution
        .map(|r| r.option_key.as_str())
        .unwrap_or_default();
    let label = card.options.iter().find(|o| o.key == key);
    reply(
        "409 Conflict",
        &json!({
            "error": "This card is already answered.",
            "answered": {
                "by": card.meta[ANSWERED_FROM].as_str().unwrap_or("Kiln on the computer"),
                "option": label.map_or(key, |o| o.label.as_str()),
                "text": resolution.and_then(|r| r.text.as_deref()),
            },
        }),
    )
}

fn answer(hub: &Hub, phone: &Device, id: &str, body: &Value) -> Result<Reply, Reply> {
    let view = view(hub)?;
    let card = card_of(&view, id)?;
    if !card.is_open() {
        return Err(answered(&card));
    }
    let field = |k: &str| body.get(k).and_then(Value::as_str);
    let Some(option) = field("option").map(str::to_owned) else {
        return Err(refuse("400 Bad Request", "No option."));
    };
    let decision = card.meta["type"] == DECISION_META;
    let own = decision && (option == OTHER || option == DECLINE);
    if !own && !offered(&card).iter().any(|o| o.key == option) {
        return Err(refuse("403 Forbidden", "That cannot be done from a phone."));
    }
    let text = field("text").filter(|t| !t.trim().is_empty());
    if text.is_some() && !decision {
        return Err(refuse("400 Bad Request", "This card takes no text."));
    }
    let seen = Seen {
        head: field("head").unwrap_or_default().to_owned(),
        base: field("base").unwrap_or_default().to_owned(),
    };
    if needs_second(&card, &option) {
        let asked = json!([phone.id, card.id, option, text, seen.head, seen.base]).to_string();
        let now = Instant::now();
        match field("confirm") {
            None => {
                let value = hub.confirms.ask(asked, now).map_err(|_| unavailable())?;
                return Ok(ok(&json!({
                    "confirm": value,
                    "within": CONFIRM_FOR.as_secs(),
                })));
            }
            Some(value) if !hub.confirms.take(value, &asked, now) => {
                return Err(refuse("403 Forbidden", "Too late. Press again."));
            }
            Some(_) => {}
        }
    }
    let text = text.map(str::to_owned);
    let (card_id, key, from) = (card.id.clone(), option.clone(), phone.name.clone());
    let done = if pr_card::is_pr(&card) {
        act(hub, GITHUB_TIME, move |a, done, cx| {
            a.answer_pr_telling(&card_id, &key, seen, Some(from), done, cx);
        })
    } else {
        act(hub, APP_TIME, move |a, done, cx| {
            a.answer_card_telling(&card_id, &key, text, Some(from), done, cx);
        })
    };
    let session = card.session.as_ref().map(|s| s.as_str());
    let more = json!({ "option": option, "session": session });
    let done = match logged(&view.dirs, phone, "answer", &card.id, more, done) {
        Ok(done) => done,
        // Someone else may have been first.
        Err(refusal) => {
            let until = Instant::now() + APP_TIME;
            let dropped = refusal.body == busy().body;
            loop {
                match card_of(&view, id) {
                    Ok(now) if !now.is_open() => return Err(answered(&now)),
                    _ if dropped && Instant::now() < until => std::thread::sleep(LOOK_AGAIN),
                    _ => return Err(refusal),
                }
            }
        }
    };
    // A pull request card can stay open, with a note.
    let note = PrFacts::of(&done)
        .filter(|_| done.is_open())
        .and_then(|f| f.note);
    Ok(ok(&json!({ "resolved": !done.is_open(), "note": note })))
}

fn put_aside(hub: &Hub, phone: &Device, id: &str, body: &Value) -> Result<Reply, Reply> {
    let Some(on) = body.get("on").and_then(Value::as_bool) else {
        return Err(refuse("400 Bad Request", "No `on`."));
    };
    let view = view(hub)?;
    let card = card_of(&view, id)?;
    if !card.is_open() {
        return Err(answered(&card));
    }
    let card_id = card.id.clone();
    let done = act(hub, APP_TIME, move |a, done, cx| {
        a.put_card_aside_telling(&card_id, on, done, cx);
    });
    let more = json!({ "on": on });
    logged(&view.dirs, phone, "put aside", &card.id, more, done)?;
    Ok(ok(&json!({})))
}

fn stop_ghost(hub: &Hub, phone: &Device, body: &Value) -> Result<Reply, Reply> {
    let view = view(hub)?;
    let ticket = body
        .get("ticket")
        .and_then(Value::as_str)
        .unwrap_or_default();
    has_run(&view, ticket)?;
    request_stop(&view.dirs, Some(&view.ws), ticket).map_err(|_| unavailable())?;
    record(&view.dirs, phone, "stop ghost", ticket, json!({}));
    Ok(ok(&json!({})))
}

fn has_run(view: &PhoneView, ticket: &str) -> Result<(), Reply> {
    let runs = load_runs(&view.dirs).map_err(|_| unavailable())?;
    runs.iter()
        .any(|r| r.ticket == ticket && of_workspace(&r.workspace, &view.workspace))
        .then_some(())
        .ok_or_else(missing)
}

fn allow_ghost(hub: &Hub, phone: &Device, body: &Value) -> Result<Reply, Reply> {
    let view = view(hub)?;
    let ticket = body
        .get("ticket")
        .and_then(Value::as_str)
        .unwrap_or_default();
    has_run(&view, ticket)?;
    let file = view.ws.tickets_dir().join(format!("{ticket}.md"));
    if !file.is_file() {
        return Err(missing());
    }
    if !view.tickets {
        return Err(refuse("409 Conflict", "Turn on Tickets in Settings first."));
    }
    let read = Ticket::read(&file).map_err(|_| unavailable())?;
    let card = request_agent_ready(&view.dirs, &view.ws, &read, None).map_err(|_| unavailable())?;
    record(&view.dirs, phone, "ask to allow", ticket, json!({}));
    Ok(ok(&json!({ "card": card.id })))
}

/// What the panel's start does, with no second request, like it. The Ticket must still be
/// allowed for a Ghost to work on it.
fn start_ghost(hub: &Hub, phone: &Device, body: &Value) -> Result<Reply, Reply> {
    let view = view(hub)?;
    let ticket = body
        .get("ticket")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let file = view.ws.tickets_dir().join(format!("{ticket}.md"));
    if ticket.contains(['/', '\\']) || !file.is_file() {
        return Err(missing());
    }
    // Starting one that is not allowed would turn a stop of all into stops of each run.
    let read = Ticket::read(&file).map_err(|_| unavailable())?;
    if !is_agent_ready(&view.dirs, &view.ws, &read) {
        return Err(refuse(
            "409 Conflict",
            "This Ticket is not allowed for Ghosts.",
        ));
    }
    let id = ticket.clone();
    let started = act(hub, APP_TIME, move |a, done, _| done(a.start_ghost(&id)));
    // The director may be in the middle of a step's start, which fetches.
    let started = started.and_then(|started| match started.recv_timeout(GITHUB_TIME) {
        Ok(done) => done.map_err(|why| refuse("409 Conflict", why)),
        Err(flume::RecvTimeoutError::Disconnected) => {
            Err(refuse("409 Conflict", "Ghosts are not being directed"))
        }
        Err(flume::RecvTimeoutError::Timeout) => Err(still_working()),
    });
    logged(
        &view.dirs,
        phone,
        "start ghost",
        &ticket,
        json!({}),
        started,
    )?;
    Ok(ok(&json!({})))
}

fn todo_write(hub: &Hub, phone: &Device, what: &str, text: &str, op: Op) -> Result<Reply, Reply> {
    let view = view(hub)?;
    let done = act(hub, APP_TIME, move |a, done, cx| {
        a.change_todo(op, done, cx)
    });
    logged(&view.dirs, phone, what, text, json!({}), done)?;
    Ok(ok(&json!({})))
}

fn add_todo(hub: &Hub, phone: &Device, body: &Value) -> Result<Reply, Reply> {
    let given = body.get("text").and_then(Value::as_str).unwrap_or_default();
    let text = todo::clean_text(given);
    if text.is_empty() || text.chars().count() > TODO_CHARS {
        return Err(refuse("400 Bad Request", "No text, or too much."));
    }
    let op = Op::Add {
        text: text.clone(),
        band: Band::Medium,
    };
    todo_write(hub, phone, "add todo", &text, op)
}

fn tick_todo(hub: &Hub, phone: &Device, body: &Value) -> Result<Reply, Reply> {
    let text = body.get("text").and_then(Value::as_str);
    let nth = body.get("nth").and_then(Value::as_u64);
    let (Some(text), Some(nth)) = (text, nth.and_then(|n| usize::try_from(n).ok())) else {
        return Err(refuse("400 Bad Request", "Not a todo."));
    };
    let item = ItemRef {
        text: text.to_owned(),
        done: false,
        nth,
    };
    let op = Op::SetDone { item, done: true };
    todo_write(hub, phone, "tick todo", text, op)
}

/// `path` as a phone is told it: from the root of its repository, else its name alone.
fn short_path(path: &str) -> String {
    let full = Path::new(path);
    if !full.is_absolute() {
        return path.to_owned();
    }
    let root = full.ancestors().skip(1).find(|a| a.join(".git").exists());
    let short = match root.and_then(|r| full.strip_prefix(r).ok()) {
        Some(below) => Some(below),
        None => full.file_name().map(Path::new),
    };
    short.map_or_else(String::new, |s| s.to_string_lossy().replace('\\', "/"))
}

/// `text` with the folders and files that `card` itself is about shortened the same way.
fn without_paths(card: &Card, text: &str) -> String {
    ["draft", "path", "repo"]
        .iter()
        .filter_map(|key| card.meta[*key].as_str())
        .filter(|path| Path::new(path).is_absolute())
        .fold(text.to_owned(), |text, path| {
            text.replace(path, &short_path(path))
        })
}

fn card_json(card: &Card, roots: &Roots) -> Value {
    // The commands a permission card asks about are approved as they are written.
    let asked: Vec<&str> = card.meta["asked"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let told = |text: &str| roots.scrub(&without_paths(card, text), &asked);
    let options: Vec<Value> = offered(card)
        .into_iter()
        .map(|o| {
            json!({
                "key": o.key,
                "label": told(&o.label),
                "gives": o.gives.as_deref().map(told),
                "gets": o.gets.as_deref().map(told),
                "effect": o.effect.as_deref().map(told),
                "recommended": o.recommended,
                "confirm": needs_second(card, &o.key),
            })
        })
        .collect();
    let files: Vec<String> = card
        .evidence
        .files
        .iter()
        .map(|f| match f.line {
            Some(line) => told(&format!("{}:{line}", short_path(&f.path))),
            None => told(&short_path(&f.path)),
        })
        .collect();
    let pr = PrFacts::of(card).map(|f| {
        json!({
            "repo": f.repo,
            "number": f.number,
            "head": f.head,
            "base": f.base,
            "added": f.added,
            "removed": f.removed,
            "files": f.files,
            "checks": {
                "passed": f.checks.passed,
                "failed": f.checks.failed,
                "pending": f.checks.pending,
            },
            "note": f.note.as_deref().map(told),
            "merge_blocked": f.merge_blocked(),
            "before": f.before.is_some(),
            "after": f.after.is_some(),
        })
    });
    let script = card.meta["draft"].as_str().map(|p| told(&short_path(p)));
    let mock = card.evidence.mock.as_ref().map(|m| told(&m.title));
    let result = card.result.as_ref().map(|r| result_json(card, r, &told));
    json!({
        "id": card.id,
        "kind": card.kind.as_str(),
        "label": card.label().as_str(),
        "title": told(&card.title),
        "body": told(&card.body_md),
        "answer": card.answer.as_deref().map(told),
        "urgent": card.urgent,
        "ticket": card.ticket,
        "session": card.session.as_ref().map(|s| s.as_str()),
        "put_aside": card.put_aside,
        "created": format_ts(card.created),
        "options": options,
        // Whether the user's own answer and "decline" are taken too.
        "free_answer": card.meta["type"] == DECISION_META,
        "evidence": {
            "files": files,
            "diff": card.evidence.diff,
            "image": card.evidence.image.is_some(),
            "script": script,
            "mock": mock,
        },
        "pr": pr,
        "result": result,
    })
}

fn result_json(card: &Card, record: &ResultRecord, told: &dyn Fn(&str) -> String) -> Value {
    let view = result_view(card, OffsetDateTime::now_utc());
    let boxes: Vec<String> = view
        .boxes
        .iter()
        .map(|kind| format!("{kind:?}").to_lowercase())
        .collect();
    let pairs = |lines: &[(String, String)]| -> Vec<[String; 2]> {
        lines.iter().map(|(a, b)| [told(a), told(b)]).collect()
    };
    let parts: Vec<Value> = view
        .parts
        .iter()
        .filter_map(|row| {
            let part = record.parts.get(row.at)?;
            let mut out = content_json(&part.content, row.at + 1, told);
            out["ticket"] = json!(part.ticket.as_deref().map(told));
            out["label"] = json!(part.label.as_deref().map(told));
            out["state"] = json!(part.state);
            out["at"] = json!(row.at);
            Some(out)
        })
        .collect();
    let mut out = content_json(&record.content, 0, told);
    out["headline"] = json!(told(&view.headline));
    out["boxes"] = json!(boxes);
    out["ticket"] = json!(view.ticket.as_deref().map(told));
    out["message"] = json!(view.message.as_deref().map(told));
    out["quiet_facts"] = json!(view.quiet_facts.as_deref().map(told));
    out["cost_lines"] = json!(pairs(&view.cost_lines));
    out["check_lines"] = json!(pairs(&view.check_lines));
    out["tree"] = json!(record.tree);
    out["parts"] = json!(parts);
    out
}

fn content_json(content: &Content, p: usize, told: &dyn Fn(&str) -> String) -> Value {
    let lines = |lines: &[String]| -> Vec<String> { lines.iter().map(|l| told(l)).collect() };
    let numbers: Vec<Value> = content
        .numbers
        .iter()
        .map(|n| {
            json!({
                "label": told(&n.label),
                "before": n.before.as_deref().map(told),
                "after": told(&n.after),
            })
        })
        .collect();
    let number =
        |file: &str| -> Option<u64> { Path::new(file).file_stem()?.to_str()?.parse().ok() };
    let pictures: Vec<Value> = content
        .pictures
        .iter()
        .enumerate()
        .map(|(n, picture)| match picture {
            Picture::One { file, caption } => json!({
                "caption": told(caption),
                "slot": format!("r-{p}-{n}-one"),
                "number": number(file),
            }),
            Picture::Pair {
                before,
                after,
                caption,
            } => json!({
                "caption": told(caption),
                "before": format!("r-{p}-{n}-before"),
                "after": format!("r-{p}-{n}-after"),
                "numbers": [number(before), number(after)],
            }),
        })
        .collect();
    json!({
        "headline": told(&content.headline),
        "outcome": content.outcome,
        "added": lines(&content.added),
        "removed": lines(&content.removed),
        "changed": lines(&content.changed),
        "numbers": numbers,
        "notes": lines(&content.notes),
        "pictures": pictures,
    })
}

fn limit_json(limit: Option<Limit>) -> Value {
    limit.map_or(
        Value::Null,
        |l| json!({ "used": l.used_percentage, "resets_at": l.resets_at }),
    )
}

/// Everything a phone reads, by section. A section that cannot be read is left out.
pub fn sections(view: &PhoneView) -> Vec<(&'static str, Value)> {
    let mut all = Vec::new();
    let roots = Roots::of(view);
    if let Ok(log) = CardStore::new(view.dirs.cards_file()).load() {
        let open = log
            .cards
            .into_iter()
            .filter(|c| counts(c) && c.workspace == view.workspace)
            .collect();
        let cards: Vec<Value> = visible_cards(open, view.tickets)
            .iter()
            .map(|c| card_json(c, &roots))
            .collect();
        all.push(("cards", Value::from(cards)));
    }
    if let Ok(runs) = load_runs(&view.dirs) {
        let ghosts: Vec<Value> = runs
            .iter()
            .filter(|r| of_workspace(&r.workspace, &view.workspace))
            .map(|r| {
                let pr = r.pr.as_deref().map(|pr| {
                    if pr.starts_with("https://") {
                        pr.to_owned()
                    } else {
                        roots.scrub(pr, &[])
                    }
                });
                let file = view.ws.tickets_dir().join(format!("{}.md", r.ticket));
                let allowed = Ticket::read(&file)
                    .is_ok_and(|t| ghost_state(&view.dirs, &view.ws, &t).allowed);
                json!({
                    "allowed": allowed,
                    "ticket": r.ticket,
                    "title": roots.scrub(&r.title, &[]),
                    "stage": r.stage().name(),
                    "label": r.stage().label(),
                    "running": r.running,
                    "stopped": r.stopped,
                    "failed": r.failed,
                    "tokens": r.tokens.values().sum::<u64>(),
                    "cards": r.cards,
                    "pr": pr,
                })
            })
            .collect();
        all.push(("ghosts", Value::from(ghosts)));
    }
    let waiting: Vec<Value> = view
        .waiting
        .iter()
        .map(|w| {
            let asks = roots.scrub(&w.message, &[]);
            let label = roots.scrub(&w.label, &[]);
            json!({ "session": w.session, "label": label, "asks": asks })
        })
        .collect();
    all.push(("sessions", Value::from(waiting)));
    if let Ok(doc) = todo::load(&view.ws) {
        let todos: Vec<Value> = doc
            .open()
            .iter()
            .map(|i| json!({ "text": i.key.text, "nth": i.key.nth, "band": i.band.title() }))
            .collect();
        all.push(("todos", Value::from(todos)));
    }
    let usage: Vec<Value> = view
        .limits
        .iter()
        .map(|(account, limits)| {
            json!({
                "account": account.as_deref().map(|name| roots.scrub(name, &[])),
                "five_hour": limit_json(limits.five_hour),
                "seven_day": limit_json(limits.seven_day),
                "spend": limit_json(limits.spend),
            })
        })
        .collect();
    all.push(("usage", Value::from(usage)));
    all
}

/// Whether a Ghost run of the Workspace `run` is one of the `open` one. A run from before runs
/// named their Workspace counts as one of it.
fn of_workspace(run: &str, open: &str) -> bool {
    run.is_empty() || run == open
}

/// Whether reading `path` would ask another computer or a device: a share or a pipe, but not a
/// drive written with Windows' long path prefix.
fn is_network_path(path: &str) -> bool {
    if path.starts_with(r"\??\UNC\") {
        return true;
    }
    let mut chars = path.chars();
    let separator = |c: Option<char>| matches!(c, Some('/' | '\\'));
    if !(separator(chars.next()) && separator(chars.next())) {
        return false;
    }
    !matches!(
        chars.as_str().as_bytes(),
        [b'?', b'/' | b'\\', letter, b':', ..] if letter.is_ascii_alphabetic()
    )
}

/// The content type of a picture, by how it begins.
fn picture_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

/// The file at `path` when it is a picture of a size to send. An agent names these paths, so
/// nothing but a picture ever leaves.
fn read_picture(path: &Path, limit: u64) -> Option<Reply> {
    if reaches_network(path) {
        return None;
    }
    if !path.is_absolute() || !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut body = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(limit + 1).read_to_end(&mut body).ok()?;
    if body.len() as u64 > limit {
        return None;
    }
    Some(Reply {
        status: "200 OK",
        content_type: picture_type(&body)?,
        body,
    })
}

fn reaches_network(path: &Path) -> bool {
    let network = |p: &Path| is_network_path(&p.to_string_lossy());
    network(path) || std::fs::read_link(path).is_ok_and(|to| network(&to))
}

fn result_picture(folder: &Path, record: &ResultRecord, slot: &str) -> Option<PathBuf> {
    let mut words = slot.strip_prefix("r-")?.split('-');
    let p: usize = words.next()?.parse().ok()?;
    let n: usize = words.next()?.parse().ok()?;
    let side = words.next()?;
    if words.next().is_some() {
        return None;
    }
    let content = match p.checked_sub(1) {
        None => &record.content,
        Some(i) => &record.parts.get(i)?.content,
    };
    let file = match (content.pictures.get(n)?, side) {
        (Picture::One { file, .. }, "one") => file,
        (Picture::Pair { before, .. }, "before") => before,
        (Picture::Pair { after, .. }, "after") => after,
        _ => return None,
    };
    let named: Vec<Component> = Path::new(file).components().collect();
    let [Component::Normal(card), Component::Normal(name)] = named[..] else {
        return None;
    };
    let card = folder.join(card);
    let path = card.join(name);
    if reaches_network(&card) || reaches_network(&path) {
        return None;
    }
    let found = path.canonicalize().ok()?;
    found
        .starts_with(folder.canonicalize().ok()?)
        .then_some(found)
}

/// A picture of a card, named by the card and its place on it, never by a path.
fn picture(hub: &Hub, id: &str, slot: &str) -> Result<Reply, Reply> {
    slot_picture(&view(hub)?, id, slot)
}

fn slot_picture(view: &PhoneView, id: &str, slot: &str) -> Result<Reply, Reply> {
    let card = card_of(view, id)?;
    let path = match slot {
        "image" => card.evidence.image.clone(),
        "before" => PrFacts::of(&card).and_then(|f| f.before),
        "after" => PrFacts::of(&card).and_then(|f| f.after),
        _ => {
            let folder = view.ws.root().join(KILN_DIR).join("cards");
            let record = card.result.as_ref();
            return record
                .and_then(|r| result_picture(&folder, r, slot))
                .and_then(|p| read_picture(&p, RESULT_PICTURE_BYTES))
                .ok_or_else(missing);
        }
    };
    path.and_then(|p| read_picture(Path::new(&p), PICTURE_BYTES))
        .ok_or_else(missing)
}

/// Notifies this phone at the address its browser was given.
fn subscribe(hub: &Hub, phone: &Device, body: &Value) -> Result<Reply, Reply> {
    let Some(to) = Subscription::from_browser(body) else {
        return Err(refuse("400 Bad Request", "Not a push address."));
    };
    hub.pairing()
        .subscribe(&phone.id, to)
        .map_err(|_| unavailable())?;
    hub.changed();
    Ok(ok(&json!({})))
}

fn get(hub: &Hub, parts: &[&str]) -> Result<Reply, Reply> {
    match parts {
        ["state"] => {
            let all: serde_json::Map<String, Value> = sections(&view(hub)?)
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect();
            Ok(ok(&Value::Object(all)))
        }
        ["cards", id, "picture", slot] => picture(hub, id, slot),
        ["push"] => {
            let path = hub.pairing().vapid_path();
            let vapid = Vapid::load(&path).map_err(|_| unavailable())?;
            Ok(ok(&json!({ "key": vapid.public() })))
        }
        _ => Err(missing()),
    }
}

fn post(hub: &Hub, phone: &Device, parts: &[&str], body: &Value) -> Result<Reply, Reply> {
    match parts {
        ["cards", id, "answer"] => answer(hub, phone, id, body),
        ["cards", id, "aside"] => put_aside(hub, phone, id, body),
        ["ghosts", "start"] => start_ghost(hub, phone, body),
        ["ghosts", "stop"] => stop_ghost(hub, phone, body),
        ["ghosts", "allow"] => allow_ghost(hub, phone, body),
        ["todos"] => add_todo(hub, phone, body),
        ["todos", "tick"] => tick_todo(hub, phone, body),
        ["push"] => subscribe(hub, phone, body),
        _ => Err(missing()),
    }
}

/// One request below `/api/`, from the paired `phone`. `json` is whether it says its body is.
pub fn handle(
    hub: &Hub,
    phone: &Device,
    method: &str,
    path: &str,
    json: bool,
    body: &[u8],
) -> Reply {
    let parts: Vec<&str> = path.split('/').collect();
    let done = match method {
        "GET" => get(hub, &parts),
        "POST" => match serde_json::from_slice::<Value>(body) {
            Ok(body) if json && body.is_object() => post(hub, phone, &parts, &body),
            _ => Err(refuse("400 Bad Request", "Not JSON.")),
        },
        _ => Err(missing()),
    };
    let done = done.unwrap_or_else(|refusal| refusal);
    if method == "POST" {
        told_without_folders(hub, done)
    } else {
        done
    }
}

/// `done`, a write's answer, whose errors and notes may name folders of this computer.
fn told_without_folders(hub: &Hub, mut done: Reply) -> Reply {
    // Without the app there was no write, so nothing but this module's own words.
    if let (Ok(view), Ok(mut body)) = (view(hub), serde_json::from_slice::<Value>(&done.body)) {
        Roots::of(&view).scrub_all(&mut body);
        done.body = body.to_string().into_bytes();
    }
    done
}

#[cfg(test)]
mod tests {
    use kiln_core::cards::{CardKind, Mock};
    use kiln_core::pr_card::PrFacts;
    use kiln_core::result_record::{Part, PartState, ResultFacts};
    use kiln_core::workspace::Workspace;
    use serde_json::json;

    use super::*;

    fn card(meta: Option<&str>, keys: &[&str]) -> Card {
        let mut card = pr_card::new_card("ws".to_owned(), &PrFacts::default());
        if let Some(meta) = meta {
            card.meta = json!({ "type": meta });
        }
        card.options = keys
            .iter()
            .map(|key| CardOption {
                key: (*key).to_owned(),
                label: (*key).to_owned(),
                gives: None,
                gets: None,
                effect: None,
                recommended: false,
            })
            .collect();
        card
    }

    fn keys(card: &Card) -> Vec<&str> {
        offered(card).iter().map(|o| o.key.as_str()).collect()
    }

    #[test]
    fn options_waiting_and_titles_are_scrubbed() {
        let roots = Roots::new(Vec::new(), None);
        let mut listed = card(Some(DECISION_META), &["a"]);
        listed.options[0].label = "Delete /srv/acme/old".to_owned();
        listed.options[0].gives = Some(r"C:\Clients\Acme\a".to_owned());
        listed.options[0].effect = Some("/tmp/job/out".to_owned());
        let told = card_json(&listed, &roots);
        assert_eq!(told["options"][0]["key"], "a");
        assert_eq!(told["options"][0]["label"], "Delete old");
        assert_eq!(told["options"][0]["gives"], "a");
        assert_eq!(told["options"][0]["effect"], "out");

        let command = "rm /home/bo/x";
        let mut asks = card(None, &[]);
        asks.meta = json!({ "type": "permission", "asked": [command] });
        asks.title = format!("Run {command}");
        asks.body_md = format!("`{command}`");
        let told = card_json(&asks, &roots);
        assert_eq!(told["title"], asks.title);
        assert_eq!(told["body"], asks.body_md);
    }

    #[test]
    fn a_network_picture_is_not_read() {
        for path in [
            r"\\nas\share\a.png",
            "//nas/share/a.png",
            r"\\?\UNC\nas\share\a.png",
            r"\\.\pipe\x",
        ] {
            assert!(is_network_path(path), "{path}");
        }
        for path in [r"\\?\C:\a.png", r"C:\a.png", "/home/a.png"] {
            assert!(!is_network_path(path), "{path}");
        }
    }

    #[test]
    fn only_the_open_workspaces_ghosts_are_the_phones() {
        assert!(of_workspace("a", "a"));
        assert!(of_workspace("", "a"));
        assert!(!of_workspace("b", "a"));
    }

    #[test]
    fn a_phone_saves_nothing_and_opens_no_chat() {
        use kiln_core::{proposals, scripts::card as script};

        let pr = card(None, &[pr_card::MERGE, pr_card::CHAT, pr_card::DISCARD]);
        assert_eq!(keys(&pr), [pr_card::MERGE, pr_card::DISCARD]);
        let skill = card(
            Some(proposals::META_TYPE),
            &[
                proposals::SAVE_PROJECT,
                proposals::SAVE_ALL,
                proposals::DISMISS,
            ],
        );
        assert_eq!(keys(&skill), [proposals::DISMISS]);
        let steps = card(Some(script::META_TYPE), &[script::SAVE, script::DISMISS]);
        assert_eq!(keys(&steps), [script::DISMISS]);
    }

    #[test]
    fn merging_discarding_and_allowing_take_a_second_press() {
        let pr = card(None, &[]);
        assert!(needs_second(&pr, pr_card::MERGE) && needs_second(&pr, pr_card::DISCARD));
        let refused = card(Some(ghost::PERMISSION_META), &[]);
        assert!(needs_second(&refused, ghost::YES) && !needs_second(&refused, ghost::NO));
        assert!(!needs_second(&card(Some(DECISION_META), &[]), "1"));
    }

    #[test]
    fn a_second_press_counts_once_for_what_it_was_asked_for_and_in_time() {
        let confirms = Confirms::default();
        let now = Instant::now();
        let value = confirms.ask("merge one".into(), now).unwrap();
        assert!(!confirms.take(&value, "merge another", now));
        assert!(!confirms.take("guess", "merge one", now));
        assert!(!confirms.take(&value, "merge one", now + CONFIRM_FOR));
        assert!(confirms.take(&value, "merge one", now));
        assert!(!confirms.take(&value, "merge one", now));

        let first = confirms.ask("first".into(), now).unwrap();
        for n in 0..CONFIRMS {
            confirms.ask(n.to_string(), now).unwrap();
        }
        assert!(!confirms.take(&first, "first", now));
    }

    fn result_card(record: ResultRecord) -> Card {
        let mut card = Card::new(CardKind::Info, "Title", "ws");
        card.result = Some(record);
        card
    }

    fn pictured(file: &str) -> ResultRecord {
        ResultRecord {
            content: Content {
                pictures: vec![Picture::One {
                    file: file.to_owned(),
                    caption: String::new(),
                }],
                ..Content::default()
            },
            ..ResultRecord::default()
        }
    }

    #[test]
    fn a_result_is_told_without_folders_failed_parts_first() {
        let part = |name: &str, state: PartState| Part {
            ticket: None,
            label: Some(name.to_owned()),
            state,
            content: Content::default(),
            facts: ResultFacts::default(),
        };
        let card = result_card(ResultRecord {
            content: Content {
                added: vec!["wrote /srv/acme/a.rs".to_owned()],
                ..Content::default()
            },
            parts: vec![
                part("a", PartState::Done),
                part("b", PartState::Failed),
                part("c", PartState::Open),
            ],
            facts: ResultFacts {
                secs: Some(180),
                ..ResultFacts::default()
            },
            tree: None,
        });
        let told = card_json(&card, &Roots::new(Vec::new(), None));
        let states: Vec<&Value> = told["result"]["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| &p["state"])
            .collect();
        assert_eq!(states, ["failed", "open", "done"]);
        let at: Vec<&Value> = told["result"]["parts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| &p["at"])
            .collect();
        assert_eq!(at, [1, 2, 0]);
        assert_eq!(told["result"]["added"], json!(["wrote a.rs"]));
        let view = result_view(&card, OffsetDateTime::now_utc());
        assert!(view.quiet_facts.is_some());
        assert_eq!(told["result"]["quiet_facts"], json!(view.quiet_facts));
    }

    #[test]
    fn only_pictures_named_by_the_card_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("cards");
        std::fs::create_dir_all(folder.join("card")).unwrap();
        let png = b"\x89PNG\r\n\x1a\nrest";
        std::fs::write(folder.join("card/a.png"), png).unwrap();
        std::fs::write(dir.path().join("a.png"), png).unwrap();
        let record = pictured("card/a.png");
        let found = result_picture(&folder, &record, "r-0-0-one");
        let named = folder.join("card").join("a.png").canonicalize().unwrap();
        assert_eq!(found, Some(named));
        for slot in ["r-0-1-one", "r-1-0-one", "image"] {
            assert_eq!(result_picture(&folder, &record, slot), None, "{slot}");
        }
        for file in ["../a.png", "/x/a.png"] {
            let record = pictured(file);
            assert_eq!(
                result_picture(&folder, &record, "r-0-0-one"),
                None,
                "{file}"
            );
        }
    }

    #[test]
    fn a_replaced_picture_changes_what_is_sent() {
        let sent = |picture: Picture| {
            let card = result_card(ResultRecord {
                content: Content {
                    pictures: vec![picture],
                    ..Content::default()
                },
                ..ResultRecord::default()
            });
            card_json(&card, &Roots::new(Vec::new(), None))["result"]["pictures"][0].clone()
        };
        let one = |file: &str| Picture::One {
            file: file.to_owned(),
            caption: "Bar".to_owned(),
        };
        assert_eq!(
            sent(one("card/1.png")),
            json!({ "caption": "Bar", "slot": "r-0-0-one", "number": 1 })
        );
        assert_eq!(sent(one("card/2.png"))["number"], 2);
        let pair = Picture::Pair {
            before: "card/3.png".to_owned(),
            after: "card/4.jpg".to_owned(),
            caption: String::new(),
        };
        assert_eq!(
            sent(pair),
            json!({ "caption": "", "before": "r-0-0-before", "after": "r-0-0-after",
                    "numbers": [3, 4] })
        );
    }

    #[test]
    fn a_result_picture_up_to_5_mib_is_served_by_its_slot() {
        let dir = tempfile::tempdir().unwrap();
        let view = PhoneView {
            ws: Workspace::init(dir.path().join("ws"), "tix").unwrap(),
            dirs: Dirs::new(dir.path().join("config"), dir.path().join("data")),
            workspace: "ws".to_owned(),
            tickets: false,
            waiting: Vec::new(),
            limits: Vec::new(),
        };
        let mut card = result_card(ResultRecord::default());
        let folder = view.ws.root().join(KILN_DIR).join("cards").join(&card.id);
        std::fs::create_dir_all(&folder).unwrap();
        let mut pictures = Vec::new();
        for (name, size) in [
            ("1.png", 4 * 1024 * 1024 + 1),
            ("2.png", 5 * 1024 * 1024 + 1),
        ] {
            let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
            bytes.resize(size, 0);
            std::fs::write(folder.join(name), bytes).unwrap();
            pictures.push(Picture::One {
                file: format!("{}/{name}", card.id),
                caption: String::new(),
            });
        }
        card.result = Some(ResultRecord {
            content: Content {
                pictures,
                ..Content::default()
            },
            ..ResultRecord::default()
        });
        let store = CardStore::new(view.dirs.cards_file());
        store.append_created(&card).unwrap();
        store.append_result(&card).unwrap();
        let served = |slot: &str| {
            slot_picture(&view, &card.id, slot)
                .ok()
                .map(|reply| (reply.content_type, reply.body.len()))
        };
        assert_eq!(
            served("r-0-0-one"),
            Some(("image/png", 4 * 1024 * 1024 + 1))
        );
        assert_eq!(served("r-0-1-one"), None);
    }

    #[test]
    fn the_mock_and_diff_are_named_not_sent() {
        let mut card = Card::new(CardKind::Info, "Title", "ws");
        card.evidence.mock = Some(Mock {
            path: "/tmp/x/m.html".to_owned(),
            title: "New bar".to_owned(),
        });
        card.evidence.diff = true;
        let told = card_json(&card, &Roots::new(Vec::new(), None));
        assert_eq!(told["evidence"]["mock"], "New bar");
        assert_eq!(told["evidence"]["diff"], true);
        assert!(!told.to_string().contains("m.html"));
    }

    #[test]
    fn only_a_picture_of_a_size_to_send_leaves() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let png = put("a.png", b"\x89PNG\r\n\x1a\nrest");
        let read = |path: &Path| read_picture(path, PICTURE_BYTES);
        assert_eq!(read(&png).unwrap().content_type, "image/png");
        assert!(read(&put("secret.png", b"token = 1")).is_none());
        assert!(read(&put("mock.svg", b"<svg/>")).is_none());
        let mut big = b"\x89PNG\r\n\x1a\n".to_vec();
        big.resize(PICTURE_BYTES as usize + 1, 0);
        assert!(read(&put("big.png", &big)).is_none());
        assert!(read(Path::new("a.png")).is_none());
        assert!(read(dir.path()).is_none());
    }

    #[test]
    fn a_202_is_logged_as_pending() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::new(dir.path().join("config"), dir.path().join("data"));
        let phone: Device = serde_json::from_value(json!({
            "id": "d1", "name": "Pixel", "token_hash": "", "paired_at": 0, "last_seen": 0,
        }))
        .unwrap();
        let log = |done: Result<(), Reply>| {
            let file = dirs.data_dir().join("phone.jsonl");
            let _ = std::fs::remove_file(&file);
            let _ = logged(&dirs, &phone, "start ghost", "TIX-1", json!({}), done);
            std::fs::read_to_string(&file)
                .unwrap_or_default()
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .collect::<Vec<_>>()
        };

        let lines = log(Err(refuse("202 Accepted", "Kiln is still working on it.")));
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["what"], "start ghost");
        assert_eq!(lines[0]["target"], "TIX-1");
        assert_eq!(lines[0]["pending"], true);

        let lines = log(Ok(()));
        assert_eq!(lines.len(), 1);
        assert!(lines[0].get("pending").is_none());

        assert!(log(Err(refuse("409 Conflict", "Ghosts are off"))).is_empty());
    }
}
