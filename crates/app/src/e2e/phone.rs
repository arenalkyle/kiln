//! What a paired phone reads and does, over a real connection to the running app (ADR-0023):
//! each action against what the app itself does, the second press, both sides at once, and what
//! is not there at all.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kiln_core::cards::{Card, CardStore, FileRef};
use kiln_core::ghost;
use kiln_core::ghost::director::{Director, Runner, load_state_of, request_stop, stop_requests};
use kiln_core::ghost::run::{Outcome, Step, StepResult};
use kiln_core::github::Checks;
use kiln_core::pr_card::{self, PrFacts};
use kiln_core::session::{SessionId, workspace_key_of};
use kiln_core::settings::{Repo, Settings};
use kiln_core::ticket::{
    AGENT_READY_LABEL, AGENT_READY_YES, Ticket, allow_agent_ready, create_ticket, is_agent_ready,
    revoke_agent_ready,
};
use kiln_core::todo;
use kiln_core::windows::MAIN_WINDOW;
use serde_json::{Value, json};

use super::Harness;
use super::cards::{FakeGitHub, agent_card, raise, stored};
use super::sessions::area;
use crate::phone::TestServer;
use crate::terminal_area::PrLinks;

struct Paired {
    server: TestServer,
    cookie: String,
}

/// Sends `raw` from another thread and runs the app until the answer is whole.
fn send(h: &mut Harness, to: SocketAddr, raw: String) -> String {
    let call = start(to, raw);
    h.wait_for("the answer", |_| call.is_finished());
    call.join().expect("the call")
}

/// Sends `raw` from another thread and does not run the app.
fn start(to: SocketAddr, raw: String) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut stream = TcpStream::connect(to).expect("the server");
        stream.write_all(raw.as_bytes()).expect("a request");
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        String::from_utf8_lossy(&answer).into_owned()
    })
}

fn request(method: &str, path: &str, headers: &str, body: &str) -> String {
    format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: https://{host}\r\n{headers}\
         Content-Length: {}\r\n\r\n{body}",
        body.len(),
        host = TestServer::HOST,
    )
}

fn pair(h: &mut Harness) -> Paired {
    let dir = h.root.join("phone");
    std::fs::create_dir_all(&dir).expect("folder");
    let (server, code) = h.cx.update(|cx| TestServer::start(&dir, cx));
    let cookie = join(h, server.address(), &code, "Pixel");
    Paired { server, cookie }
}

/// Pairs a phone called `name` with `code` and returns its cookie.
fn join(h: &mut Harness, to: SocketAddr, code: &str, name: &str) -> String {
    let body = json!({ "code": code, "name": name }).to_string();
    let headers = "Content-Type: application/json\r\n\
                   Tailscale-User-Login: someone@example.com\r\n";
    let answer = send(h, to, request("POST", "/pair", headers, &body));
    answer
        .lines()
        .find_map(|l| l.strip_prefix("Set-Cookie: "))
        .and_then(|c| c.split(';').next())
        .unwrap_or_else(|| panic!("{answer}"))
        .to_owned()
}

impl Paired {
    /// The status and the JSON (or text) of the answer.
    fn call(&self, h: &mut Harness, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let mut headers = format!("Cookie: {}\r\n", self.cookie);
        let body = if body.is_null() {
            String::new()
        } else {
            headers.push_str("Content-Type: application/json\r\n");
            body.to_string()
        };
        let answer = send(
            h,
            self.server.address(),
            request(method, path, &headers, &body),
        );
        let status = answer.split(' ').nth(1).and_then(|s| s.parse().ok());
        let text = answer.split_once("\r\n\r\n").map_or("", |(_, b)| b);
        (
            status.unwrap_or_else(|| panic!("{answer}")),
            serde_json::from_str(text).unwrap_or_else(|_| text.into()),
        )
    }

    fn get(&self, h: &mut Harness, path: &str) -> (u16, Value) {
        self.call(h, "GET", path, &Value::Null)
    }

    fn post(&self, h: &mut Harness, path: &str, body: Value) -> (u16, Value) {
        self.call(h, "POST", path, &body)
    }

    /// An open event stream and what has arrived on it; the thread ends with the stream.
    fn events(&self) -> (std::thread::JoinHandle<()>, Arc<Mutex<String>>) {
        let mut stream = TcpStream::connect(self.server.address()).expect("the server");
        let headers = format!("Cookie: {}\r\n", self.cookie);
        stream
            .write_all(request("GET", "/api/events", &headers, "").as_bytes())
            .expect("a request");
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .expect("a time out");
        let got = Arc::new(Mutex::new(String::new()));
        let into = got.clone();
        let reading = std::thread::spawn(move || {
            let mut chunk = [0; 4096];
            while let Ok(n @ 1..) = stream.read(&mut chunk) {
                let text = String::from_utf8_lossy(&chunk[..n]);
                into.lock().expect("lock").push_str(&text);
            }
        });
        (reading, got)
    }
}

fn wait_for_text(h: &mut Harness, got: &Arc<Mutex<String>>, text: &str) {
    h.wait_for(text, |_| got.lock().expect("lock").contains(text));
}

/// What the app and a phone write, less what differs between any two answers.
fn outcome(card: &Card) -> (Option<String>, Option<String>, bool) {
    let resolved = card.resolved.as_ref();
    (
        resolved.map(|r| r.option_key.clone()),
        resolved.and_then(|r| r.text.clone()),
        card.is_open(),
    )
}

#[test]
fn a_phone_answers_puts_aside_and_writes_todos_as_the_app_does() {
    let mut h = Harness::new("phone-actions");
    let ws = h.open_workspace();
    let cards = [
        agent_card(&ws, "card-app", "Add the backoff now?", 9),
        agent_card(&ws, "card-phone", "Log each failed attempt?", 4),
    ];
    raise(&mut h, &cards);
    let area = area(&mut h);
    let phone = pair(&mut h);

    let (status, state) = phone.get(&mut h, "/api/state");
    assert_eq!(status, 200, "{state}");
    assert_eq!(state["cards"].as_array().map(Vec::len), Some(2));
    assert_eq!(state["usage"][0]["account"], Value::Null);
    for part in ["ghosts", "sessions", "todos"] {
        assert!(state[part].is_array(), "{part}: {state}");
    }

    let text = Some("after the release".to_owned());
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            drop(a.answer_card_option("card-app", "2", text, cx));
        });
    });
    h.wait_for("the app's answer", |h| !stored(h, "card-app").is_open());
    let body = json!({ "option": "2", "text": "after the release" });
    let (status, said) = phone.post(&mut h, "/api/cards/card-phone/answer", body);
    assert_eq!(status, 200, "{said}");
    let (by_app, by_phone) = (stored(&h, "card-app"), stored(&h, "card-phone"));
    assert_eq!(outcome(&by_app), outcome(&by_phone));
    assert_eq!(by_phone.meta["answered_from"], "Pixel");
    assert!(by_app.meta["answered_from"].is_null());

    // The other side is told who answered what.
    let body = json!({ "option": "1" });
    let (status, said) = phone.post(&mut h, "/api/cards/card-app/answer", body.clone());
    assert_eq!(status, 409, "{said}");
    assert_eq!(said["answered"]["by"], "Kiln on the computer");
    assert_eq!(said["answered"]["option"], "Add the backoff now");
    let (_, said) = phone.post(&mut h, "/api/cards/card-phone/answer", body);
    assert_eq!(said["answered"]["by"], "Pixel");
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            drop(a.answer_card_option("card-phone", "1", None, cx));
        });
    });
    h.settle();
    assert_eq!(outcome(&stored(&h, "card-phone")), outcome(&by_phone));

    let third = agent_card(&ws, "card-aside", "Rename the module?", 1);
    CardStore::new(h.dirs.cards_file())
        .append_created(&third)
        .expect("card");
    for on in [true, false] {
        let (status, said) = phone.post(&mut h, "/api/cards/card-aside/aside", json!({ "on": on }));
        assert_eq!(status, 200, "{said}");
        assert_eq!(stored(&h, "card-aside").put_aside, on);
    }

    let (status, said) = phone.post(&mut h, "/api/todos", json!({ "text": "  buy a cable " }));
    assert_eq!(status, 200, "{said}");
    let doc = todo::load(&ws).expect("todos");
    let item = doc.open()[0].key.clone();
    assert_eq!(item.text, "buy a cable");
    let body = json!({ "text": item.text, "nth": item.nth });
    let (status, said) = phone.post(&mut h, "/api/todos/tick", body);
    assert_eq!(status, 200, "{said}");
    assert!(todo::load(&ws).expect("todos").open().is_empty());

    let log = std::fs::read_to_string(h.dirs.data_dir().join("phone.jsonl")).expect("event log");
    for what in ["answer", "put aside", "add todo", "tick todo"] {
        assert!(
            log.contains(&format!("\"what\":\"{what}\"")),
            "{what}: {log}"
        );
    }
    assert!(log.contains("\"phone\":\"Pixel\""), "{log}");

    let (status, _) = phone.post(&mut h, "/api/ghosts/stop", json!({ "ticket": "nope" }));
    assert_eq!(status, 404);
    drop(phone);
    h.finish();
}

fn pull_request(h: &mut Harness, ws: &kiln_core::Workspace, id: &str) {
    let facts = PrFacts {
        repo: "owner/sample".to_owned(),
        number: 7,
        title: "Add a backoff to the retry loop".to_owned(),
        base: "main".to_owned(),
        head: "abc123".to_owned(),
        checks: Checks {
            passed: 3,
            failed: 0,
            pending: 0,
        },
        ..PrFacts::default()
    };
    let mut card = pr_card::new_card(workspace_key_of(ws), &facts);
    card.id = id.to_owned();
    CardStore::new(h.dirs.cards_file())
        .append_created(&card)
        .expect("card");
}

#[test]
fn a_phone_merges_and_discards_only_on_a_second_request() {
    let mut h = Harness::new("phone-merge");
    let ws = h.open_workspace();
    let github = Arc::new(FakeGitHub::default());
    h.cx.update(|cx| {
        cx.default_global::<PrLinks>().github = Some(github.clone());
    });
    pull_request(&mut h, &ws, "card-pr");
    let mut phone = pair(&mut h);
    let merged = || github.merged.lock().expect("lock").clone();
    let path = "/api/cards/card-pr/answer";

    let merge = json!({ "option": "merge", "head": "abc123", "base": "main" });
    let (status, first) = phone.post(&mut h, path, merge.clone());
    assert_eq!(status, 200, "{first}");
    assert_eq!(first["within"], 30);
    assert!(merged().is_empty() && stored(&h, "card-pr").is_open());

    let with = |mut body: Value, value: &Value| {
        body["confirm"] = value.clone();
        body
    };
    let (status, _) = phone.post(&mut h, path, with(merge.clone(), &json!("guess")));
    assert_eq!(status, 403);
    // The value of one choice allows no other.
    let discard = json!({ "option": "discard", "head": "abc123", "base": "main" });
    let (status, _) = phone.post(&mut h, path, with(discard.clone(), &first["confirm"]));
    assert_eq!(status, 403);
    assert!(merged().is_empty());

    // Nor does it allow the same choice to another phone.
    let code = phone.server.code();
    let other = join(&mut h, phone.server.address(), &code, "Tablet");
    let pixel = std::mem::replace(&mut phone.cookie, other);
    let (status, said) = phone.post(&mut h, path, with(merge.clone(), &first["confirm"]));
    assert_eq!(status, 403, "{said}");
    assert!(merged().is_empty() && stored(&h, "card-pr").is_open());
    phone.cookie = pixel;

    let (status, said) = phone.post(&mut h, path, with(merge.clone(), &first["confirm"]));
    assert_eq!(status, 200, "{said}");
    assert_eq!(said["resolved"], true);
    assert_eq!(merged(), ["abc123"]);
    assert_eq!(stored(&h, "card-pr").meta["answered_from"], "Pixel");
    let (status, said) = phone.post(&mut h, path, with(merge, &first["confirm"]));
    assert_eq!(status, 409, "{said}");
    assert_eq!(merged().len(), 1);

    github.merged.lock().expect("lock").clear();
    pull_request(&mut h, &ws, "card-drop");
    let path = "/api/cards/card-drop/answer";
    let (_, first) = phone.post(&mut h, path, discard.clone());
    assert!(!github.closed.load(std::sync::atomic::Ordering::SeqCst));
    let (status, said) = phone.post(&mut h, path, with(discard, &first["confirm"]));
    assert_eq!(status, 200, "{said}");
    assert!(github.closed.load(std::sync::atomic::Ordering::SeqCst));
    assert!(!stored(&h, "card-drop").is_open());
    drop(phone);
    h.finish();
}

#[test]
fn a_phone_reaches_nothing_else_and_its_stream_ends_with_its_right_to_it() {
    let mut h = Harness::new("phone-limits");
    let ws = h.open_workspace();
    let mut card = agent_card(&ws, "card-first", "Add the backoff now?", 9);
    let secret = h.root.join("secret.png");
    std::fs::write(&secret, "token = 1").expect("file");
    card.evidence.image = Some(secret.to_string_lossy().into_owned());
    raise(&mut h, &[card]);
    let phone = pair(&mut h);

    for path in [
        "/api/terminals",
        "/api/sessions/sample-session-1/prompt",
        "/api/files",
        "/api/settings",
        "/api/skills",
        "/api/hooks",
        "/api/cards/card-first/picture/image",
        "/api/cards/card-first/picture/..%2Fsecret.png",
        "/api/cards/card-fir/picture/image",
    ] {
        assert_eq!(phone.get(&mut h, path).0, 404, "{path}");
        assert_eq!(phone.post(&mut h, path, json!({})).0, 404, "{path}");
    }
    let stranger = Paired {
        cookie: "a=b".to_owned(),
        ..pair(&mut h)
    };
    assert_eq!(stranger.get(&mut h, "/api/state").0, 401);
    assert_eq!(stranger.get(&mut h, "/api/events").0, 401);
    let body = json!({ "option": "1" });
    let (status, _) = stranger.post(&mut h, "/api/cards/card-first/answer", body);
    assert_eq!(status, 401);
    assert!(stored(&h, "card-first").is_open());
    drop(stranger);

    let (reading, got) = phone.events();
    for part in ["cards", "ghosts", "sessions", "todos", "usage"] {
        wait_for_text(&mut h, &got, &format!("event: {part}\ndata: "));
    }
    let next = agent_card(&ws, "card-next", "Log each failed attempt?", 4);
    CardStore::new(h.dirs.cards_file())
        .append_created(&next)
        .expect("card");
    wait_for_text(&mut h, &got, "card-next");
    phone.server.funnel();
    h.wait_for("the stream's end", |_| reading.is_finished());
    drop(phone);

    let phone = pair(&mut h);
    let (reading, got) = phone.events();
    wait_for_text(&mut h, &got, "event: cards");
    phone.server.unpair();
    h.wait_for("the stream's end", |_| reading.is_finished());
    drop(phone);
    h.finish();
}

#[test]
fn allowing_a_refused_command_takes_a_second_request() {
    let mut h = Harness::new("phone-allow");
    let ws = h.open_workspace();
    let mut card = agent_card(&ws, "card-refused", "Run the refused command?", 3);
    card.meta = json!({
        "type": ghost::PERMISSION_META,
        "asked": ["Bash(cargo publish)"],
        "allow": ["Bash(cargo publish)"],
    });
    card.options[0].key = ghost::YES.to_owned();
    card.options[1].key = ghost::NO.to_owned();
    raise(&mut h, &[card]);
    let phone = pair(&mut h);
    let path = "/api/cards/card-refused/answer";
    let body = json!({ "option": ghost::YES });

    let (status, first) = phone.post(&mut h, path, body.clone());
    assert_eq!(status, 200, "{first}");
    assert!(first["confirm"].is_string(), "{first}");
    assert!(stored(&h, "card-refused").is_open());
    let mut again = body;
    again["confirm"] = first["confirm"].clone();
    let (status, said) = phone.post(&mut h, path, again);
    assert_eq!(status, 200, "{said}");
    let answered = stored(&h, "card-refused");
    assert_eq!(outcome(&answered).0.as_deref(), Some(ghost::YES));
    assert_eq!(answered.meta["answered_from"], "Pixel");
    drop(phone);
    h.finish();
}

#[test]
fn a_card_answered_on_both_sides_at_once_counts_once() {
    let mut h = Harness::new("phone-overlap");
    let ws = h.open_workspace();
    let cards = [
        agent_card(&ws, "card-app-first", "Add the backoff now?", 9),
        agent_card(&ws, "card-phone-first", "Log each failed attempt?", 4),
    ];
    raise(&mut h, &cards);
    let area = area(&mut h);
    let phone = pair(&mut h);

    for (id, app_first) in [("card-app-first", true), ("card-phone-first", false)] {
        // The phone's work is held back, so that the app answers between its look at the card
        // and its write.
        let (send, held) = flume::unbounded();
        let door = phone.server.door();
        let real = door.lock().expect("lock").replace(send);
        let headers = format!(
            "Cookie: {}\r\nContent-Type: application/json\r\n",
            phone.cookie
        );
        let path = format!("/api/cards/{id}/answer");
        let body = json!({ "option": "1" }).to_string();
        let call = start(
            phone.server.address(),
            request("POST", &path, &headers, &body),
        );
        h.wait_for("the look", |_| !held.is_empty());
        let look = held.recv().expect("the look");
        h.cx.update(|cx| area.update(cx, |a, cx| look(a, cx)));
        h.wait_for("the write", |_| !held.is_empty());
        let write = held.recv().expect("the write");
        h.cx.update(|cx| {
            area.update(cx, |a, cx| {
                if app_first {
                    drop(a.answer_card_option(id, "2", None, cx));
                    write(a, cx);
                } else {
                    write(a, cx);
                    drop(a.answer_card_option(id, "2", None, cx));
                }
            });
        });
        *door.lock().expect("lock") = real;
        h.wait_for("the answer", |_| call.is_finished());
        let said = call.join().expect("the call");
        h.settle();
        let card = stored(&h, id);
        if app_first {
            assert!(said.starts_with("HTTP/1.1 409"), "{said}");
            assert!(said.contains("Kiln on the computer"), "{said}");
            assert_eq!(outcome(&card).0.as_deref(), Some("2"));
            assert!(card.meta["answered_from"].is_null());
        } else {
            assert!(said.starts_with("HTTP/1.1 200"), "{said}");
            assert_eq!(outcome(&card).0.as_deref(), Some("1"));
            assert_eq!(card.meta["answered_from"], "Pixel");
        }
    }
    drop(phone);
    h.finish();
}

#[test]
fn the_same_option_on_both_sides_names_who_was_first() {
    let mut h = Harness::new("phone-same-option");
    let ws = h.open_workspace();
    let id = "card-same";
    raise(&mut h, &[agent_card(&ws, id, "Add the backoff now?", 9)]);
    let area = area(&mut h);
    let phone = pair(&mut h);

    let (send, held) = flume::unbounded();
    let door = phone.server.door();
    let real = door.lock().expect("lock").replace(send);
    let headers = format!(
        "Cookie: {}\r\nContent-Type: application/json\r\n",
        phone.cookie
    );
    let path = format!("/api/cards/{id}/answer");
    let body = json!({ "option": "1" }).to_string();
    let call = start(
        phone.server.address(),
        request("POST", &path, &headers, &body),
    );
    h.wait_for("the look", |_| !held.is_empty());
    let look = held.recv().expect("the look");
    h.cx.update(|cx| area.update(cx, |a, cx| look(a, cx)));
    h.wait_for("the write", |_| !held.is_empty());
    let write = held.recv().expect("the write");
    *door.lock().expect("lock") = real;
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            drop(a.answer_card_option(id, "1", None, cx));
            write(a, cx);
        });
    });
    h.wait_for("the answer", |_| call.is_finished());
    let said = call.join().expect("the call");
    h.settle();
    let card = stored(&h, id);
    assert!(said.starts_with("HTTP/1.1 409"), "{said}");
    let told = said.split_once("\r\n\r\n").map_or("", |(_, b)| b);
    let told: Value = serde_json::from_str(told).expect("JSON");
    assert_eq!(told["error"], "This card is already answered.", "{said}");
    assert_eq!(told["answered"]["by"], "Kiln on the computer");
    assert_eq!(outcome(&card).0.as_deref(), Some("1"));
    assert!(card.meta["answered_from"].is_null());
    drop(phone);
    h.finish();
}

#[test]
fn a_phone_allows_a_ghosts_ticket_on_the_second_press() {
    let mut h = Harness::absolute("phone-allow-ghost");
    let ws = h.open_workspace();
    let repo = tempfile::tempdir().expect("folder");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["commit", "-qm", "start", "--allow-empty"]);
    let mut settings = Settings::load_from(&h.dirs).expect("settings");
    settings.repos = vec![Repo {
        name: "app".into(),
        path: repo.path().to_owned(),
        ..Repo::default()
    }];
    settings.tickets_enabled = true;
    settings.save_to(&h.dirs).expect("settings");
    let area = area(&mut h);
    area.update(&mut h.cx, |a, _| {
        a.set_context(ws.clone(), settings.clone())
    });
    let id = create_ticket(&ws, "One", None).expect("Ticket").id;
    let path = ws.tickets_dir().join(format!("{id}.md"));
    let mut ticket = Ticket::read(&path).expect("Ticket");
    ticket.repo = Some("app".into());
    ticket.labels = vec![AGENT_READY_LABEL.into()];
    ticket.save(&path).expect("Ticket");
    allow_agent_ready(&h.dirs, &ws, &ticket).expect("allowed");
    let id = id.to_string();

    settings.ghosts.on = true;
    let mut director =
        Director::new(ws.clone(), h.dirs.clone(), Arc::new(Hangs)).expect("director");
    director.tick(&settings).expect("a tick");
    assert!(director.busy(), "{:#?}", director.state());
    request_stop(&h.dirs, None, &id).expect("stopped");
    h.wait_for("the Ghost's stop", |_| {
        director.tick(&settings).expect("a tick");
        !director.busy()
    });
    drop(director);
    revoke_agent_ready(&h.dirs, &ws, &id).expect("revoked");
    let allowed = |h: &Harness| is_agent_ready(&h.dirs, &ws, &Ticket::read(&path).expect("Ticket"));

    let phone = pair(&mut h);
    let (status, state) = phone.get(&mut h, "/api/state");
    assert_eq!(status, 200, "{state}");
    assert_eq!(state["ghosts"][0]["ticket"], id.as_str());
    assert_eq!(state["ghosts"][0]["allowed"], false);

    let (status, _) = phone.post(&mut h, "/api/ghosts/allow", json!({ "ticket": "nope" }));
    assert_eq!(status, 404);

    settings.tickets_enabled = false;
    area.update(&mut h.cx, |a, _| {
        a.set_context(ws.clone(), settings.clone())
    });
    let store = CardStore::new(h.dirs.cards_file());
    let cards = || store.load().expect("cards").cards.len();
    let before = cards();
    let (status, said) = phone.post(&mut h, "/api/ghosts/allow", json!({ "ticket": id }));
    assert_eq!(
        (status, &said["error"]),
        (409, &json!("Turn on Tickets in Settings first.")),
        "{said}"
    );
    assert_eq!(cards(), before);
    assert!(!h.dirs.data_dir().join("phone.jsonl").exists());
    settings.tickets_enabled = true;
    area.update(&mut h.cx, |a, _| {
        a.set_context(ws.clone(), settings.clone())
    });

    let (status, said) = phone.post(&mut h, "/api/ghosts/allow", json!({ "ticket": id }));
    assert_eq!(status, 200, "{said}");
    let card = said["card"].as_str().expect("a card").to_owned();
    let (_, state) = phone.get(&mut h, "/api/state");
    let listed = state["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .find(|c| c["id"] == card.as_str())
        .unwrap_or_else(|| panic!("{state}"))
        .clone();
    let body = listed["body"].as_str().expect("a body");
    let folder = repo.path().file_name().expect("a name").to_string_lossy();
    assert!(body.contains("- Repository: app\n"), "{body}");
    assert!(body.contains(&format!("- Folder: {folder}\n")), "{body}");
    let log = std::fs::read_to_string(h.dirs.data_dir().join("phone.jsonl")).expect("a log");
    assert!(log.contains("ask to allow"), "{log}");

    let answer = format!("/api/cards/{card}/answer");
    let (status, said) = phone.post(&mut h, &answer, json!({ "option": AGENT_READY_YES }));
    assert_eq!((status, &said["within"]), (200, &json!(30)), "{said}");
    assert!(!allowed(&h));
    let confirm = said["confirm"].clone();
    let (status, said) = phone.post(
        &mut h,
        &answer,
        json!({ "option": AGENT_READY_YES, "confirm": confirm }),
    );
    assert_eq!(status, 200, "{said}");
    assert!(allowed(&h));
    drop(phone);
    h.finish();
}

/// An agent whose step goes on until it is stopped.
struct Hangs;

impl Runner for Hangs {
    fn step(&self, _: &Settings, step: &Step, stop: &AtomicBool) -> kiln_core::Result<StepResult> {
        while !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(StepResult {
            session: step.id.clone().unwrap_or_else(SessionId::generate),
            conversation: String::new(),
            ran: true,
            outcome: Outcome::Stopped,
            first_request_tokens: None,
            output_tokens: None,
        })
    }

    fn checks(&self, _: &Path, _: &[String], _: &AtomicBool) -> kiln_core::Result<Option<String>> {
        Ok(None)
    }
}

fn git(dir: &Path, args: &[&str]) {
    let done = std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.test"])
        .args(args)
        .current_dir(dir)
        .status()
        .expect("git");
    assert!(done.success(), "git {args:?}");
}

#[test]
fn a_phone_stops_a_running_ghost() {
    let mut h = Harness::absolute("phone-stop");
    let ws = h.open_workspace();
    let repo = tempfile::tempdir().expect("folder");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["commit", "-qm", "start", "--allow-empty"]);
    let mut settings = Settings::load_from(&h.dirs).expect("settings");
    settings.repos = vec![Repo {
        name: "app".into(),
        path: repo.path().to_owned(),
        ..Repo::default()
    }];
    settings.ghosts.on = true;
    settings.save_to(&h.dirs).expect("settings");
    let id = create_ticket(&ws, "One", None).expect("Ticket").id;
    let path = ws.tickets_dir().join(format!("{id}.md"));
    let mut ticket = Ticket::read(&path).expect("Ticket");
    ticket.repo = Some("app".into());
    ticket.labels = vec![AGENT_READY_LABEL.into()];
    ticket.save(&path).expect("Ticket");
    allow_agent_ready(&h.dirs, &ws, &ticket).expect("allowed");
    let id = id.to_string();

    let mut director =
        Director::new(ws.clone(), h.dirs.clone(), Arc::new(Hangs)).expect("director");
    director.tick(&settings).expect("a tick");
    assert!(director.busy(), "{:#?}", director.state());

    let phone = pair(&mut h);
    let (status, said) = phone.post(&mut h, "/api/ghosts/stop", json!({ "ticket": id }));
    assert_eq!(status, 200, "{said}");
    h.wait_for("the Ghost's stop", |_| {
        director.tick(&settings).expect("a tick");
        !director.busy()
    });
    assert!(director.state().runs[&id].stopped);
    drop(director);
    drop(phone);
    h.finish();
}

#[test]
fn a_phone_starts_a_stopped_ghost_only_with_ghosts_on() {
    let mut h = Harness::absolute("phone-start");
    let ws = h.open_workspace();
    let repo = tempfile::tempdir().expect("folder");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["commit", "-qm", "start", "--allow-empty"]);
    let mut settings = Settings::load_from(&h.dirs).expect("settings");
    settings.repos = vec![Repo {
        name: "app".into(),
        path: repo.path().to_owned(),
        ..Repo::default()
    }];
    settings.save_to(&h.dirs).expect("settings");
    let ids = ["One", "Two"].map(|title| {
        let id = create_ticket(&ws, title, None).expect("Ticket").id;
        let path = ws.tickets_dir().join(format!("{id}.md"));
        let mut ticket = Ticket::read(&path).expect("Ticket");
        ticket.repo = Some("app".into());
        ticket.labels = vec![AGENT_READY_LABEL.into()];
        ticket.save(&path).expect("Ticket");
        allow_agent_ready(&h.dirs, &ws, &ticket).expect("allowed");
        id.to_string()
    });
    let [one, two] = &ids;
    let other = create_ticket(&ws, "Not allowed", None)
        .expect("Ticket")
        .id
        .to_string();
    let phone = pair(&mut h);
    let body = json!({ "ticket": one });
    let noted = h.dirs.data_dir().join("phone.jsonl");
    let started = || {
        let log = std::fs::read_to_string(&noted).unwrap_or_default();
        log.contains("start ghost")
    };

    let (status, _) = phone.post(&mut h, "/api/ghosts/start", json!({ "ticket": "nope" }));
    assert_eq!(status, 404);
    let (status, said) = phone.post(&mut h, "/api/ghosts/start", body.clone());
    assert_eq!((status, &said["error"]), (409, &json!("Ghosts are off")));

    let area = area(&mut h);
    area.update(&mut h.cx, |a, _| {
        a.set_context(ws.clone(), settings.clone())
    });
    area.update(&mut h.cx, |a, _| a.direct_ghosts_with(Arc::new(Hangs)));
    // Another director holds the lock, as `kiln ghost` does.
    let held = Director::new(ws.clone(), h.dirs.clone(), Arc::new(Hangs)).expect("director");
    settings.ghosts.on = true;
    settings.save_to(&h.dirs).expect("settings");
    area.update(&mut h.cx, |a, _| {
        a.set_context(ws.clone(), settings.clone())
    });
    let (status, said) = phone.post(&mut h, "/api/ghosts/start", body.clone());
    assert_eq!(
        (status, &said["error"]),
        (
            409,
            &json!("session error: Ghosts are already being directed")
        )
    );
    assert!(!started());
    drop(held);

    let runs = |h: &Harness| load_state_of(&h.dirs, &ws).expect("state").0.runs;
    let running = |h: &Harness, id: &str| runs(h).get(id).is_some_and(|r| r.running);
    // With no known limit only one Ghost runs at a time.
    h.wait_for("the first Ghost", |h| running(h, one));
    request_stop(&h.dirs, None, one).expect("stopped");
    h.wait_for("the second Ghost", |h| running(h, two));
    request_stop(&h.dirs, None, "*").expect("stopped");
    h.wait_for("the stop of all", |h| {
        runs(h).values().all(|r| r.stopped && !r.running)
    });

    let (status, said) = phone.post(&mut h, "/api/ghosts/start", json!({ "ticket": other }));
    assert_eq!(status, 409, "{said}");
    assert!(stop_requests(&h.dirs, &ws).contains("*"));

    let (status, said) = phone.post(&mut h, "/api/ghosts/start", body);
    assert_eq!(status, 200, "{said}");
    assert!(started());
    h.wait_for("the Ghost again", |h| runs(h)[one].running);
    let stops = stop_requests(&h.dirs, &ws);
    assert!(
        stops.contains(two) && !stops.contains(one) && !stops.contains("*"),
        "{stops:?}"
    );
    let still = &runs(&h)[two];
    assert!(still.stopped && !still.running, "{still:?}");
    area.update(&mut h.cx, |a, _| a.end_ghosts());
    drop(phone);
    h.finish();
}

#[test]
fn no_path_of_this_computer_is_told_to_a_phone() {
    let mut h = Harness::new("phone-paths");
    let ws = h.open_workspace();
    let tmp = tempfile::tempdir().expect("folder");
    let repo = tmp.path().join("app");
    std::fs::create_dir_all(repo.join(".git")).expect("folder");
    let text = |p: std::path::PathBuf| p.to_string_lossy().into_owned();
    let folder = text(repo.clone());
    let mut card = agent_card(&ws, "card-paths", "Add the backoff now?", 9);
    card.body_md = format!("- Folder: {folder}");
    card.meta["path"] = json!(folder);
    card.meta["draft"] = json!(text(tmp.path().join("steps.sh")));
    card.evidence.files = vec![
        FileRef {
            path: text(repo.join("src").join("main.rs")),
            line: Some(3),
        },
        FileRef {
            path: text(tmp.path().join("notes.txt")),
            line: None,
        },
    ];
    // What a failed review and a stuck Ghost write: app data, repository and home folder.
    let data = std::path::absolute(h.dirs.data_dir()).expect("data");
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).expect("home");
    let mut review = agent_card(&ws, "card-review", "Review failed", 8);
    review.body_md = format!("The run's files are in `{}`.", text(data.join("run")));
    review.meta["dir"] = json!(text(data.join("run")));
    let mut stuck = agent_card(&ws, "card-stuck", "The Ghost is stuck. Try again?", 7);
    stuck.body_md = format!(
        "git: fatal: '{}' and '{home}/elsewhere' are in use",
        text(data.join("worktrees")).replace('\\', "/"),
    );
    raise(&mut h, &[card, review, stuck]);
    let phone = pair(&mut h);

    let (status, state) = phone.get(&mut h, "/api/state");
    assert_eq!(status, 200, "{state}");
    let told = |id: &str| {
        let cards = state["cards"].as_array().expect("cards");
        let card = cards.iter().find(|c| c["id"] == id);
        card.expect("the card").clone()
    };
    assert_eq!(told("card-review")["body"], "The run's files are in `run`.");
    assert_eq!(
        told("card-stuck")["body"],
        "git: fatal: 'worktrees' and '~/elsewhere' are in use"
    );
    let plain = state.to_string().replace("\\\\", "/").to_lowercase();
    for folder in [text(data), home] {
        let folder = folder.replace('\\', "/").to_lowercase();
        assert!(!plain.contains(&folder), "{plain}");
    }
    let card = told("card-paths");
    assert_eq!(
        card["evidence"]["files"],
        json!(["src/main.rs:3", "notes.txt"])
    );
    assert_eq!(card["evidence"]["script"], "steps.sh");
    assert_eq!(card["body"], "- Folder: app");
    let all = state.to_string();
    let temp_root = tmp.path().file_name().expect("a name").to_string_lossy();
    assert!(!all.contains(temp_root.as_ref()), "{all}");
    let root = std::path::absolute(&h.root).expect("root");
    let root = json!(root.to_string_lossy()).to_string();
    assert!(!all.contains(root.trim_matches('"')), "{all}");
    drop(phone);
    h.finish();
}

#[test]
fn a_new_card_is_sent_to_a_phone_only_once_the_user_is_away() {
    let mut h = Harness::new("phone-push");
    let ws = h.open_workspace();
    let card = |id: &str| agent_card(&ws, id, "Add the backoff now?", 9);
    let fake = crate::phone::push::tests::Fake::new(201);
    h.cx.update(|cx| crate::phone::set_push(fake.clone(), cx));
    raise(&mut h, &[card("card-old")]);
    let area = area(&mut h);
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            let ws = a.workspace().expect("a Workspace").clone();
            let mut settings = a.settings().expect("Settings");
            settings.phone.on = true;
            crate::phone::test_pair(a.dirs(), &mut settings, cx);
            crate::phone::test_subscribe("https://push.example.net/a", cx);
            a.set_context(ws, settings);
            a.set_window_active(MAIN_WINDOW, true);
        });
    });
    let cards = CardStore::new(h.dirs.cards_file());
    let raise_one = |h: &mut Harness, id: &str, count: usize| {
        cards.append_created(&card(id)).expect("card");
        h.wait_for("the card", |h| {
            area.read_with(&h.cx, |a, _| a.cards().len() == count)
        });
    };
    raise_one(&mut h, "card-seen", 2);
    h.cx.update(|cx| area.update(cx, |a, _| a.set_window_active(MAIN_WINDOW, false)));
    raise_one(&mut h, "card-away", 3);
    h.wait_for("the notification", |_| {
        !fake.sent.lock().unwrap().is_empty()
    });
    let sent = fake.sent.lock().unwrap();
    assert_eq!(sent.len(), 1, "only the card raised while away");
    assert_eq!(sent[0].0, "https://push.example.net/a");
}

#[test]
fn a_card_keeps_the_computer_awake_only_with_a_paired_phone() {
    let mut h = Harness::new("phone-awake");
    let ws = h.open_workspace();
    let cards = [agent_card(&ws, "card-awake", "Add the backoff now?", 9)];
    raise(&mut h, &cards);
    let area = area(&mut h);
    let held = |h: &mut Harness| {
        area.update(&mut h.cx, |a, cx| {
            a.check_awake(Instant::now(), cx);
            a.awake.held()
        })
    };
    assert!(!held(&mut h), "no phone is paired");
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            let ws = a.workspace().expect("a Workspace").clone();
            let mut settings = a.settings().expect("Settings");
            settings.phone.on = true;
            crate::phone::test_pair(a.dirs(), &mut settings, cx);
            a.set_context(ws, settings);
        });
    });
    h.wait_for("the card to be held for", |h| {
        area.update(&mut h.cx, |a, cx| {
            a.check_awake(Instant::now(), cx);
            a.awake.held()
        })
    });
}
