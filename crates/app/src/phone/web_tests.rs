//! The phone's page (64.1) in a headless browser against a stand-in for Kiln. It serves the
//! real files with the real content policy. Skipped, with a message, when there is no browser.
//! `KILN_PHONE_SHOTS=<folder>` also writes pictures of the views, 390 px wide.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kiln_core::browser::{self, Browser};
use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};

use crate::phone::events::BEAT_EVENT;
use crate::phone::server::{APP_PAGE, PAIR_PAGE, PAIR_SCRIPT, POLICY, asset};

const MARKUP: &str = "<img src=x onerror=\"window.pwned=1\"><b>bold</b>";
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

#[derive(Default)]
struct Fake {
    /// Kiln cannot be reached.
    down: bool,
    /// All event streams are taken.
    full: bool,
    /// Streams open and say nothing.
    silent: bool,
    /// How many event streams were opened.
    streams: usize,
    /// The decision card was answered and is no longer listed.
    answered: bool,
    /// Every `POST`, as path and body.
    posts: Vec<(String, Value)>,
}

fn option(key: &str, label: &str, confirm: bool) -> Value {
    json!({ "key": key, "label": label, "gives": null, "gets": null, "effect": null,
            "recommended": false, "confirm": confirm })
}

fn card(id: &str, label: &str, title: &str, options: Vec<Value>, more: Value) -> Value {
    let mut card = json!({
        "id": id, "kind": "decision", "label": label, "title": title, "body": "", "answer": null,
        "urgent": false, "ticket": "TIX-4", "session": "0123456789abcdef", "put_aside": false,
        "created": "2026-01-01T10:00:00Z", "options": options, "free_answer": false,
        "evidence": { "files": [], "diff": null, "image": false, "script": null }, "pr": null,
    });
    for (key, value) in more.as_object().unwrap() {
        card[key] = value.clone();
    }
    card
}

fn sections() -> Vec<(&'static str, Value)> {
    let decision = card(
        "c1",
        "decision",
        &format!("Which store? {MARKUP}"),
        vec![
            option("a", "SQLite", false),
            option("b", "Plain files", false),
        ],
        json!({ "urgent": true, "free_answer": true, "answer": MARKUP, "body": MARKUP }),
    );
    let pr = card(
        "c2",
        "pr",
        "Show the build time",
        vec![
            option("merge", "Merge", true),
            option("discard", "Discard", true),
        ],
        json!({ "answer": "The status bar shows how long the build took.", "body": "Why.", "pr": {
            "repo": "example/repo", "number": 7, "head": "abc", "base": "main", "added": 40,
            "removed": 3, "files": 2, "checks": { "passed": 3, "failed": 0, "pending": 0 },
            "note": null, "merge_blocked": null, "before": false, "after": false,
        } }),
    );
    vec![
        ("cards", json!([decision, pr])),
        (
            "ghosts",
            json!([{ "ticket": "TIX-9", "title": MARKUP, "stage": "testing", "label": "Testing",
                     "running": true, "stopped": false, "failed": false, "tokens": 120_000,
                     "cards": [], "pr": null }]),
        ),
        (
            "sessions",
            json!([{ "session": "s1", "label": "TIX-4", "asks": MARKUP }]),
        ),
        (
            "todos",
            json!([{ "text": "Try it on the phone", "nth": 0, "band": "High" },
                   { "text": MARKUP, "nth": 0, "band": "Low" }]),
        ),
        (
            "usage",
            json!([{ "account": null, "five_hour": { "used": 42, "resets_at": 1_800_000_000 },
                     "seven_day": { "used": 71, "resets_at": null }, "spend": null }]),
        ),
    ]
}

fn respond(mut to: &TcpStream, status: &str, kind: &str, extra: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{extra}\
         Content-Security-Policy: {POLICY}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len(),
    );
    let _ = to.write_all(head.as_bytes());
    let _ = to.write_all(body);
}

fn serve(stream: TcpStream, fake: &Mutex<Fake>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let (mut length, mut cookie) = (0, false);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        let line = line.to_ascii_lowercase();
        if let Some(value) = line.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
        cookie |= line.starts_with("cookie:") && line.contains("t=1");
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let mut words = first.split(' ');
    let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let json_type = "application/json";
    let html = "text/html; charset=utf-8";
    let (down, full) = {
        let fake = fake.lock().unwrap();
        (fake.down, fake.full)
    };
    if down {
        return Ok(());
    }
    if method == "POST" {
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        let answer = if path.ends_with("/c2/answer") && body.get("confirm").is_none() {
            json!({ "confirm": "again", "within": 30 })
        } else if path == "/api/ghosts/allow" {
            json!({ "card": "c1" })
        } else {
            json!({ "resolved": true, "note": null })
        };
        {
            let mut fake = fake.lock().unwrap();
            fake.posts.push((path.to_owned(), body));
            fake.answered |= path.ends_with("/c1/answer");
        }
        if path.ends_with("/c1/answer") {
            // The stream drops the card before the answer to the press arrives.
            std::thread::sleep(Duration::from_millis(500));
        }
        let set = if path == "/pair" {
            "Set-Cookie: t=1; Path=/\r\n"
        } else {
            ""
        };
        respond(
            &stream,
            "200 OK",
            json_type,
            set,
            answer.to_string().as_bytes(),
        );
        return Ok(());
    }
    match path {
        "/pair" => respond(&stream, "200 OK", html, "", PAIR_PAGE.as_bytes()),
        "/pair.js" => respond(
            &stream,
            "200 OK",
            "text/javascript",
            "",
            PAIR_SCRIPT.as_bytes(),
        ),
        "/" if !cookie => respond(&stream, "401 Unauthorized", html, "", PAIR_PAGE.as_bytes()),
        "/" => respond(&stream, "200 OK", html, "", APP_PAGE.as_bytes()),
        "/api/state" => {
            let state: serde_json::Map<String, Value> = sections()
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect();
            let state = Value::Object(state).to_string();
            respond(&stream, "200 OK", json_type, "", state.as_bytes());
        }
        "/api/events" if full => respond(&stream, "503 Service Unavailable", "text/plain", "", b""),
        path if path.ends_with("/picture/image") => {
            respond(&stream, "200 OK", "image/png", "", &from_base64(PIXEL))
        }
        "/api/events" => {
            fake.lock().unwrap().streams += 1;
            let mut to = &stream;
            write!(
                to,
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                 retry: 200\n\n"
            )?;
            let mut told = None;
            loop {
                let (down, silent, answered) = {
                    let fake = fake.lock().unwrap();
                    (fake.down, fake.silent, fake.answered)
                };
                if down {
                    break;
                }
                if !silent {
                    if told != Some(answered) {
                        for (name, mut value) in sections() {
                            if answered && name == "cards" {
                                value.as_array_mut().unwrap().remove(0);
                            }
                            write!(to, "event: {name}\ndata: {value}\n\n")?;
                        }
                        told = Some(answered);
                    }
                    to.write_all(BEAT_EVENT.as_bytes())?;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        path => match asset(path) {
            Some((kind, _, bytes)) => respond(&stream, "200 OK", kind, "", bytes),
            None => respond(&stream, "404 Not Found", "text/plain", "", b""),
        },
    }
    Ok(())
}

/// One page of the browser, driven over DevTools.
struct Page {
    socket: WebSocket<TcpStream>,
    session: Option<String>,
    last: u64,
}

impl Page {
    fn open(browser: &Browser) -> Self {
        let endpoint = browser.cdp_endpoint();
        let stream = TcpStream::connect(("127.0.0.1", endpoint.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let url = format!("ws://127.0.0.1:{}{}", endpoint.port, endpoint.path);
        let (socket, _) = tungstenite::client(url, stream).unwrap();
        let mut page = Self {
            socket,
            session: None,
            last: 0,
        };
        let target = page.send("Target.createTarget", json!({ "url": "about:blank" }));
        let attached = page.send(
            "Target.attachToTarget",
            json!({ "targetId": target["targetId"], "flatten": true }),
        );
        page.session = attached["sessionId"].as_str().map(str::to_owned);
        page
    }

    fn send(&mut self, method: &str, params: Value) -> Value {
        self.last += 1;
        let mut command = json!({ "id": self.last, "method": method, "params": params });
        if let Some(session) = &self.session {
            command["sessionId"] = json!(session);
        }
        self.socket
            .send(Message::text(command.to_string()))
            .unwrap();
        loop {
            let message = self.socket.read().unwrap();
            let Ok(text) = message.to_text() else {
                continue;
            };
            let mut value: Value = serde_json::from_str(text).unwrap_or_default();
            if value["id"] == self.last {
                return value["result"].take();
            }
        }
    }

    fn eval(&mut self, expression: &str) -> Value {
        let result = self.send(
            "Runtime.evaluate",
            json!({ "expression": expression, "returnByValue": true }),
        );
        result["result"]["value"].clone()
    }

    fn wait(&mut self, condition: &str) {
        let start = Instant::now();
        while self.eval(&format!("Boolean({condition})")) != true {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "never true: {condition}\n{}",
                self.eval("document.body.innerText")
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Presses the first button that reads `label` and is on, once there is one.
    fn press(&mut self, label: &str) {
        let find = format!(
            "[...document.querySelectorAll('button')].find(b => !b.disabled && \
             b.checkVisibility() && b.textContent.trim().startsWith({}))",
            json!(label)
        );
        self.wait(&find);
        self.eval(&format!("{find}.click()"));
    }

    /// The views fit 390 px, and what can be pressed is large enough for a thumb.
    fn fits(&mut self) {
        let wide = self.eval("document.documentElement.scrollWidth");
        assert!(wide.as_u64().unwrap() <= 390, "{wide} px wide");
        let small = self.eval(
            "[...document.querySelectorAll('button, summary, .option, input:not([type=radio])')]\
             .filter(e => e.checkVisibility() && e.getBoundingClientRect().height < 44)\
             .map(e => e.outerHTML).join()",
        );
        assert_eq!(small, "", "under 44 px");
    }

    fn shot(&mut self, name: &str) {
        let Some(folder) = std::env::var_os("KILN_PHONE_SHOTS") else {
            return;
        };
        let taken = self.send(
            "Page.captureScreenshot",
            json!({ "captureBeyondViewport": false }),
        );
        let bytes = from_base64(taken["data"].as_str().unwrap());
        let folder = std::path::PathBuf::from(folder);
        std::fs::write(folder.join(format!("phone-{name}.png")), bytes).unwrap();
    }

    fn colours(&mut self, scheme: &str) {
        self.send(
            "Emulation.setEmulatedMedia",
            json!({ "features": [{ "name": "prefers-color-scheme", "value": scheme }] }),
        );
    }
}

fn from_base64(text: &str) -> Vec<u8> {
    let (mut bits, mut held, mut bytes) = (0u32, 0, Vec::new());
    for c in text.bytes().take_while(|&c| c != b'=') {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            _ => 63,
        };
        bits = (bits << 6) | u32::from(six);
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push((bits >> held) as u8);
        }
    }
    bytes
}

fn markup_is_text(page: &mut Page, view: &str) {
    let inside = format!("document.getElementById({})", json!(view));
    page.wait(&format!("{inside}.textContent.includes({})", json!(MARKUP)));
    assert_eq!(
        page.eval(&format!("{inside}.querySelectorAll('img, b').length")),
        0
    );
    assert_eq!(page.eval("window.pwned === undefined"), true);
}

type Paired = (Arc<Browser>, Page, Arc<Mutex<Fake>>, tempfile::TempDir);

fn paired_page() -> Option<Paired> {
    let Some(exe) = browser::find_browser() else {
        eprintln!(
            "skipped: no Chrome, Edge or Chromium (set {})",
            browser::ENV_BROWSER
        );
        return None;
    };
    let fake = Arc::new(Mutex::new(Fake::default()));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let served = fake.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let fake = served.clone();
            std::thread::spawn(move || serve(stream, &fake));
        }
    });
    let tmp = tempfile::tempdir().unwrap();
    let browser = Browser::launch(&exe, &tmp.path().join("browser"), false).unwrap();
    let mut page = Page::open(&browser);
    page.send(
        "Emulation.setDeviceMetricsOverride",
        json!({ "width": 390, "height": 844, "deviceScaleFactor": 1, "mobile": true }),
    );
    page.colours("light");

    // Pairing: the code comes with the address.
    page.send(
        "Page.navigate",
        json!({ "url": format!("{address}/pair#ABCD2345") }),
    );
    page.wait("document.getElementById('code')?.value === 'ABCD2345'");
    page.shot("pair");
    page.press("Pair");
    page.wait("location.pathname === '/' && !document.body.classList.contains('stale')");
    Some((browser, page, fake, tmp))
}

#[test]
fn an_urgent_card_never_moves_what_is_typed_in() {
    let Some((browser, mut page, _fake, _tmp)) = paired_page() else {
        return;
    };
    page.wait("document.querySelectorAll('#needs article').length === 3");
    page.eval("state.cards[0].urgent = false; render()");
    page.eval("document.querySelector('[data-key=card-c1] textarea').focus()");
    // The box scrolls itself to the middle a moment after it takes the keyboard.
    std::thread::sleep(Duration::from_millis(600));
    page.eval(
        "window.typed = document.activeElement; typed.value = 'abc'; \
         typed.dispatchEvent(new Event('input')); typed.setSelectionRange(1, 1)",
    );
    let top = "typed.getBoundingClientRect().top";
    let before = page.eval(top).as_f64().unwrap();
    page.eval(
        "state.cards.push({ ...state.cards[0], id: 'c3', created: '2026-01-02T10:00:00Z', \
         urgent: true }); render()",
    );
    let keys = page
        .eval("[...document.querySelectorAll('#needs article')].map(a => a.dataset.key).join()");
    assert!(keys.as_str().unwrap().starts_with("card-c3"), "{keys}");
    let after = page.eval(top).as_f64().unwrap();
    assert!(
        (after - before).abs() < 1.0,
        "moved from {before} to {after}"
    );
    assert_eq!(page.eval("document.activeElement === typed"), true);
    assert_eq!(page.eval("typed.value"), "abc");
    assert_eq!(page.eval("typed.selectionStart"), 1);
    assert_eq!(
        page.eval("document.getElementById('said').textContent"),
        "New urgent card above."
    );
    browser.kill();
}

#[test]
fn an_urgent_card_never_moves_a_box_scrolled_to() {
    let Some((browser, mut page, fake, _tmp)) = paired_page() else {
        return;
    };
    page.wait("document.querySelectorAll('#needs article').length === 3");
    fake.lock().unwrap().silent = true;
    std::thread::sleep(Duration::from_millis(300));
    page.eval(
        "state.cards[0].urgent = false; \
         state.cards.push({ ...state.cards[0], id: 'c0', put_aside: true }); render(); \
         document.getElementById('aside').open = true",
    );
    for (typed_in, arrives) in [("c0", "c3"), ("c1", "c4")] {
        page.eval(&format!(
            "document.querySelector('[data-key=card-{typed_in}] textarea').focus()"
        ));
        std::thread::sleep(Duration::from_millis(600));
        assert!(page.eval("scrollY").as_f64().unwrap() > 0.0, "{typed_in}");
        let top = "document.activeElement.getBoundingClientRect().top";
        let before = page.eval(top).as_f64().unwrap();
        page.eval(&format!(
            "window.typed = document.activeElement; \
             state.cards.push({{ ...state.cards[0], id: '{arrives}', urgent: true }}); render()"
        ));
        assert_eq!(page.eval("document.activeElement === typed"), true);
        let after = page.eval(top).as_f64().unwrap();
        assert!(
            (after - before).abs() < 1.0,
            "{typed_in} moved from {before} to {after}"
        );
    }
    browser.kill();
}

#[test]
fn the_urgent_note_goes_with_its_card() {
    let Some((browser, mut page, fake, _tmp)) = paired_page() else {
        return;
    };
    page.wait("document.querySelectorAll('#needs article').length === 3");
    fake.lock().unwrap().silent = true;
    std::thread::sleep(Duration::from_millis(300));
    page.eval(
        "state.cards[0].urgent = false; render(); \
         document.querySelector('[data-key=card-c1] textarea').focus(); \
         state.cards.push({ ...state.cards[0], id: 'c3', urgent: true }); render()",
    );
    let said = "document.getElementById('said').textContent";
    page.eval("render()");
    assert_eq!(page.eval(said), "New urgent card above.");
    page.eval("state.cards = state.cards.filter(c => c.id !== 'c3'); render()");
    assert_eq!(page.eval(said), "");
    browser.kill();
}

#[test]
fn an_urgent_card_is_announced_from_a_box_put_aside() {
    let Some((browser, mut page, fake, _tmp)) = paired_page() else {
        return;
    };
    page.wait("document.querySelectorAll('#needs article').length === 3");
    fake.lock().unwrap().silent = true;
    std::thread::sleep(Duration::from_millis(300));
    page.eval(
        "state.cards.push({ ...state.cards[0], id: 'c0', put_aside: true }); render(); \
         document.getElementById('aside').open = true; \
         document.querySelector('[data-key=card-c0] textarea').focus(); \
         state.cards.push({ ...state.cards[0], id: 'c3', urgent: true }); render()",
    );
    assert_eq!(
        page.eval("document.getElementById('said').textContent"),
        "New urgent card above."
    );
    browser.kill();
}

#[test]
fn a_card_built_anew_under_the_keyboard_does_not_scroll_the_page() {
    let Some((browser, mut page, fake, _tmp)) = paired_page() else {
        return;
    };
    page.wait("document.querySelectorAll('#needs article').length === 3");
    fake.lock().unwrap().silent = true;
    std::thread::sleep(Duration::from_millis(300));
    page.eval("document.querySelector('[data-key=card-c1] textarea').focus()");
    std::thread::sleep(Duration::from_millis(600));
    page.eval("window.was = document.activeElement; scrollBy(0, was.getBoundingClientRect().top)");
    let before = page.eval("scrollY").as_f64().unwrap();
    assert!(before > 0.0);
    page.eval("state.cards[0].session = 'fedcba9876543210'; render()");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(page.eval("document.activeElement !== was"), true);
    assert_eq!(page.eval("document.activeElement.tagName"), "TEXTAREA");
    assert_eq!(page.eval("scrollY").as_f64().unwrap(), before);
    browser.kill();
}

#[test]
fn the_details_of_a_result_do_not_repeat_its_text() {
    let Some((browser, mut page, fake, _tmp)) = paired_page() else {
        return;
    };
    page.wait("document.querySelectorAll('#needs article').length === 3");
    fake.lock().unwrap().silent = true;
    std::thread::sleep(Duration::from_millis(300));
    page.eval(
        "Object.assign(state.cards[0], { free_answer: false, body: 'Told twice', \
         evidence: { files: ['src/a.rs'], diff: null, image: false, script: null }, \
         result: { outcome: 'done', headline: 'Done', boxes: [], message: 'Told twice', \
                   quiet_facts: null } }); render()",
    );
    let text = page.eval("document.querySelector('[data-key=card-c1]').textContent");
    let text = text.as_str().unwrap();
    assert_eq!(text.matches("Told twice").count(), 1, "{text}");
    assert!(text.contains("src/a.rs"), "{text}");
    page.eval("state.cards[0].evidence.files = []; render()");
    assert_eq!(
        page.eval("document.querySelector('[data-key=card-c1] [data-keep=evidence]')"),
        Value::Null
    );
    browser.kill();
}

#[test]
fn a_large_picture_stays_clear_of_the_safe_areas() {
    let Some((browser, mut page, _fake, _tmp)) = paired_page() else {
        return;
    };
    page.wait("document.querySelectorAll('#needs article').length === 3");
    let height = "(() => { const i = document.querySelector('.viewer img'); \
                  i.style.height = '5000px'; return i.getBoundingClientRect().height })()";
    page.eval(
        "enlarge(document.body.appendChild(document.createElement('button'))\
         .appendChild(document.createElement('img')))",
    );
    let plain = page.eval(height).as_f64().unwrap();
    page.send(
        "Emulation.setSafeAreaInsetsOverride",
        json!({ "insets": { "top": 50, "bottom": 34 } }),
    );
    let inset = page.eval(height).as_f64().unwrap();
    assert!((plain - inset - 84.0).abs() < 1.0, "{plain} then {inset}");
    browser.kill();
}

#[test]
fn a_refused_allow_says_why_and_stays_on_the_ghosts() {
    let Some((browser, mut page, fake, _tmp)) = paired_page() else {
        return;
    };
    page.wait("document.querySelectorAll('#needs article').length === 3");
    fake.lock().unwrap().silent = true;
    std::thread::sleep(Duration::from_millis(300));
    page.press("Ghosts");
    page.eval(
        "window.fetch = () => Promise.resolve(new Response( \
             JSON.stringify({ error: 'Turn on Tickets in Settings first.' }), { status: 409 })); \
         state.ghosts = [{ ticket: 'TIX-9', title: 'One', stage: 'testing', label: 'Testing', \
         running: false, stopped: true, failed: false, tokens: 0, cards: [], pr: null, \
         allowed: false }]; render()",
    );
    page.press("Allow");
    page.wait(
        "document.getElementById('said').textContent === 'Turn on Tickets in Settings first.'",
    );
    assert_eq!(
        page.eval("document.getElementById('ghosts').checkVisibility()"),
        true
    );
    browser.kill();
}

#[test]
fn an_answered_card_falls_below_the_urgent_ones() {
    let Some((browser, mut page, fake, _tmp)) = paired_page() else {
        return;
    };
    page.wait("document.querySelectorAll('#needs article').length === 3");
    // A silent stream sends the fake's own urgencies no more.
    fake.lock().unwrap().silent = true;
    std::thread::sleep(Duration::from_millis(300));
    page.eval("state.cards[0].urgent = false; state.cards[1].urgent = true; render()");
    page.eval("document.querySelector('[data-key=card-c1] input[type=radio]').click()");
    page.press("SQLite");
    page.wait("document.querySelector('[data-key=done-c1]')");
    assert_eq!(
        page.eval(
            "[...document.querySelectorAll('#needs article')].map(a => a.dataset.key).join()"
        ),
        "card-c2,session-s1,done-c1"
    );
    browser.kill();
}

#[test]
fn busy_streams_never_grey_the_page() {
    let Some((browser, mut page, fake, _tmp)) = paired_page() else {
        return;
    };
    page.wait("document.querySelectorAll('#needs article').length === 3");
    page.eval(
        "window.greyed = false; new MutationObserver(() => { \
         if (document.body.classList.contains('stale')) greyed = true; }) \
         .observe(document.body, { attributes: true, attributeFilter: ['class'] })",
    );
    fake.lock().unwrap().full = true;
    page.eval("connect()");
    page.wait("document.getElementById('status').textContent.includes('Live updates are busy')");
    assert_eq!(page.eval("greyed"), false);
    browser.kill();
}

#[test]
fn a_picture_opens_large_and_closes_by_keyboard() {
    let Some((browser, mut page, _fake, _tmp)) = paired_page() else {
        return;
    };
    page.wait("document.querySelectorAll('#needs article').length === 3");
    page.eval("state.cards[1].evidence.image = true; render()");
    page.eval("document.querySelector('[data-key=card-c2] details').open = true");
    let control = "document.querySelector('[data-key=card-c2] figure button')";
    page.wait(control);
    assert_eq!(
        page.eval(&format!("{control}.getAttribute('aria-label')")),
        "Enlarge Picture of: Show the build time"
    );
    page.wait(&format!(
        "{control}.querySelector('img').naturalWidth === 1"
    ));
    page.fits();
    page.eval(&format!("{control}.click()"));
    page.wait("document.querySelector('dialog[open].viewer img')");
    assert_eq!(
        page.eval(&format!(
            "document.querySelector('dialog[open].viewer img').getAttribute('src') === \
             {control}.querySelector('img').getAttribute('src')"
        )),
        true
    );
    page.fits();
    page.shot("picture");
    let size = "document.querySelector('.viewer .size')";
    page.eval(&format!("{size}.click()"));
    assert_eq!(
        page.eval(&format!("{size}.getAttribute('aria-pressed')")),
        "true"
    );
    for kind in ["keyDown", "keyUp"] {
        page.send(
            "Input.dispatchKeyEvent",
            json!({ "type": kind, "key": "Escape", "code": "Escape",
                    "windowsVirtualKeyCode": 27 }),
        );
    }
    page.wait("!document.querySelector('dialog[open]')");
    page.wait(&format!("document.activeElement === {control}"));
    page.eval(&format!("{control}.click()"));
    page.eval("document.querySelector('.viewer .frame').click()");
    page.wait("!document.querySelector('dialog[open]')");
    browser.kill();
}

#[test]
fn the_page_in_a_browser() {
    let Some((browser, mut page, fake, _tmp)) = paired_page() else {
        return;
    };
    let posts = || fake.lock().unwrap().posts.clone();
    assert_eq!(posts()[0].0, "/pair");
    assert_eq!(posts()[0].1["code"], "ABCD2345");

    // Needs you: urgent first, then what waits on the computer.
    page.wait("document.querySelectorAll('#needs article').length === 3");
    markup_is_text(&mut page, "needs");
    assert_eq!(
        page.eval("document.querySelector('#needs article').dataset.key"),
        "card-c1"
    );
    assert_eq!(
        page.eval("document.getElementById('count').textContent"),
        "3"
    );
    page.fits();
    page.shot("needs");
    page.colours("dark");
    page.shot("needs-dark");
    page.colours("light");
    assert_eq!(posts().len(), 1, "nothing is sent by itself");
    page.eval("document.querySelector('[data-key=card-c2]').scrollIntoView()");
    page.shot("pull-request");
    page.eval("window.scrollTo(0, 0)");

    // Merge asks once more in the same place, with what was opened still open.
    let place = "JSON.stringify([...document.querySelectorAll('[data-key=card-c2] \
                 button[data-confirm]')].map(b => { const r = b.getBoundingClientRect(); \
                 return [r.x, r.y, r.width, r.height]; }))";
    page.eval("document.querySelector('[data-key=card-c2] details').open = true");
    let before = page.eval(place);
    page.press("Merge");
    page.wait("document.querySelector('button.armed')?.textContent === 'Confirm: Merge'");
    assert_eq!(
        posts()[1].1,
        json!({ "option": "merge", "head": "abc", "base": "main" })
    );
    assert_eq!(page.eval(place), before, "no button moved");
    assert_eq!(
        page.eval("document.querySelector('[data-key=card-c2] details').open"),
        true
    );
    page.wait("Date.now() >= armed.from");
    page.press("Confirm: Merge");
    page.wait("document.getElementById('needs').textContent.includes('Answered: Merge')");
    assert_eq!(posts()[2].1["confirm"], "again");

    // A decision: a row is chosen, then sent with the typed note.
    page.eval(
        "const box = document.querySelector('textarea'); box.value = 'Keep it small'; \
         box.dispatchEvent(new Event('input')); \
         document.querySelector('input[type=radio]').click()",
    );
    page.press("SQLite");
    page.wait("document.getElementById('needs').textContent.includes('Answered: SQLite')");
    assert_eq!(posts()[3].0, "/api/cards/c1/answer");
    assert_eq!(
        posts()[3].1,
        json!({ "option": "a", "text": "Keep it small" })
    );
    assert_eq!(
        page.eval("document.body.textContent.includes('elsewhere')"),
        false,
        "the note sent with the answer is not lost"
    );

    page.press("Ghosts");
    markup_is_text(&mut page, "ghosts");
    page.fits();
    page.shot("ghosts");
    page.press("Stop");
    page.wait("!document.querySelector('[data-busy]')");
    assert_eq!(
        posts()[4],
        ("/api/ghosts/stop".into(), json!({ "ticket": "TIX-9" }))
    );

    page.press("Todo");
    markup_is_text(&mut page, "todos");
    page.fits();
    page.shot("todo");
    page.eval("document.getElementById('todo').value = 'Water the plants'");
    page.press("Add");
    page.wait("document.getElementById('todo').value === ''");
    assert_eq!(
        posts()[5],
        ("/api/todos".into(), json!({ "text": "Water the plants" }))
    );

    page.press("Usage");
    page.wait("document.getElementById('usage').textContent.includes('42% used')");
    page.fits();
    page.shot("usage");

    // A stream that goes silent greys the page, and one that only opens keeps it grey.
    page.eval("quietAfter = 600");
    page.wait("!document.body.classList.contains('stale')");
    std::thread::sleep(Duration::from_millis(300));
    let opened = {
        let mut fake = fake.lock().unwrap();
        fake.silent = true;
        fake.streams
    };
    page.wait("document.body.classList.contains('stale')");
    let start = Instant::now();
    while fake.lock().unwrap().streams < opened + 2 {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "not opened again"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(page.eval("document.body.classList.contains('stale')"), true);
    page.eval("quietAfter = 35000");
    fake.lock().unwrap().silent = false;
    page.wait("!document.body.classList.contains('stale')");

    // Kiln goes away: the last state stays, greyed, with its time, and nothing can be sent.
    page.press("Todo");
    fake.lock().unwrap().down = true;
    page.wait("document.body.classList.contains('stale')");
    page.wait(
        "/Not connected. Last state from \\d/.test(document.getElementById('status').textContent)",
    );
    // The time is that of the last data, not of when the page noticed.
    assert_eq!(
        page.eval(
            "live = true; seen = Date.now() - 3600000; disconnected(); \
             document.getElementById('status').textContent.includes(clock(seen)) \
             && Date.now() - seen >= 3600000"
        ),
        true
    );
    assert_eq!(
        page.eval("[...document.querySelectorAll('[data-act]')].every(b => b.disabled)"),
        true
    );
    page.wait("document.getElementById('todos').textContent.includes('Try it')");
    page.eval(
        "document.getElementById('todo').value = 'Not now'; \
         document.getElementById('add').requestSubmit()",
    );
    page.shot("not-connected");

    // Back, but with every stream taken: the state is asked for instead.
    {
        let mut fake = fake.lock().unwrap();
        fake.full = true;
        fake.down = false;
    }
    page.eval("window.dispatchEvent(new Event('online'))");
    page.wait("document.getElementById('status').textContent.includes('Live updates are busy')");
    page.wait("!document.body.classList.contains('stale')");
    assert_eq!(posts().len(), 6, "nothing was kept to send later");
    browser.kill();
}

fn result_card(body: &str, mock: Value, result: Value) -> Value {
    let evidence =
        json!({ "files": [], "diff": true, "image": false, "script": null, "mock": mock });
    let more = json!({ "kind": "info", "body": body, "evidence": evidence, "result": result });
    card("c9", "result", "Result", Vec::new(), more)
}

fn result(headline: &str, more: Value) -> Value {
    let mut result = json!({
        "headline": headline, "outcome": "done", "boxes": [], "added": [], "removed": [],
        "changed": [], "numbers": [], "notes": [], "pictures": [], "quiet_facts": null,
        "ticket": null, "message": null, "cost_lines": [], "check_lines": [], "tree": null,
        "parts": [],
    });
    for (key, value) in more.as_object().unwrap() {
        result[key] = value.clone();
    }
    result
}

fn only_card(page: &mut Page, card: &Value) {
    page.wait("document.querySelectorAll('#needs article').length === 3");
    page.eval(&format!(
        "state.sessions = []; state.cards = [{card}]; render()"
    ));
    page.wait("document.querySelector('#needs article').getAttribute('aria-label') === 'Result'");
}

fn part(at: usize, label: &str, state: &str) -> Value {
    json!({ "at": at, "ticket": null, "label": label, "state": state,
            "headline": format!("{label} done"), "outcome": "done", "added": [], "removed": [],
            "changed": [], "numbers": [], "notes": [], "pictures": [] })
}

#[test]
fn an_unfolded_part_stays_unfolded_when_it_moves() {
    let Some((browser, mut page, _fake, _tmp)) = paired_page() else {
        return;
    };
    let told = result(
        "Result",
        json!({ "boxes": ["parts"],
                "parts": [part(0, "One", "done"), part(1, "Two", "done")] }),
    );
    only_card(&mut page, &result_card("", json!(null), told));
    let of = |name: &str| {
        format!(
            "[...document.querySelectorAll('#needs details[name]')]\
             .find(d => d.querySelector('summary').textContent.includes('{name}'))"
        )
    };
    let (one, two) = (of("One"), of("Two"));
    page.eval(&format!(
        "{two}.querySelector('summary').focus(); {two}.querySelector('summary').click()"
    ));
    page.wait(&format!("{two}.open"));
    page.eval(
        "{ const [a, b] = state.cards[0].result.parts; \
         state.cards[0].result.parts = [{ ...b, state: 'failed' }, a]; render() }",
    );
    page.wait("document.querySelector('#needs details[name] summary').textContent.includes('Two')");
    assert_eq!(page.eval(&format!("{two}.open")), true);
    assert_eq!(page.eval(&format!("{one}.open")), false);
    assert_eq!(
        page.eval(&format!(
            "document.activeElement === {two}.querySelector('summary')"
        )),
        true
    );
    browser.kill();
}

#[test]
fn a_replaced_picture_is_asked_for_again() {
    let Some((browser, mut page, _fake, _tmp)) = paired_page() else {
        return;
    };
    let told = result(
        "Result",
        json!({ "boxes": ["pictures"], "pictures": [
            { "caption": "Bar", "slot": "r-0-0-one", "number": 1 },
            { "caption": "", "before": "r-0-1-before", "after": "r-0-1-after", "numbers": [2, 3] },
        ] }),
    );
    only_card(&mut page, &result_card("", json!(null), told));
    let sources = "[...document.querySelectorAll('#needs img')]\
                   .map(i => i.getAttribute('src').split('/').pop()).join()";
    page.wait(&format!(
        "{sources} === 'r-0-0-one?v=1,r-0-1-before?v=2,r-0-1-after?v=3'"
    ));
    page.eval(
        "state.cards[0].result.pictures[0].number = 4; \
         state.cards[0].result.pictures[1].numbers = [2, 5]; render()",
    );
    page.wait(&format!(
        "{sources} === 'r-0-0-one?v=4,r-0-1-before?v=2,r-0-1-after?v=5'"
    ));
    browser.kill();
}

#[test]
fn a_result_card_reads_as_text_and_opens_one_part_at_a_time() {
    let Some((browser, mut page, _fake, _tmp)) = paired_page() else {
        return;
    };
    let told = result(
        MARKUP,
        json!({ "outcome": "partial", "boxes": ["notes", "parts"], "notes": [MARKUP],
                "parts": [part(0, "One", "failed"), part(1, "Two", "done")] }),
    );
    only_card(&mut page, &result_card(MARKUP, json!("New bar"), told));
    markup_is_text(&mut page, "needs");
    let text = "document.querySelector('#needs article').innerText";
    page.wait(&format!("{text}.includes('Partial')"));
    let part = |i: usize| format!("document.querySelector('[data-keep=\"part-{i}\"]')");
    let open = |i: usize| format!("{}.querySelector('summary').click()", part(i));
    page.eval(&open(0));
    page.wait(&format!("{}.open", part(0)));
    page.eval(&open(1));
    page.wait(&format!("{}.open && !{}.open", part(1), part(0)));
    let details = "document.querySelector('[data-keep=\"evidence\"]')";
    page.eval(&format!("{details}.querySelector('summary').click()"));
    page.wait(&format!(
        "{details}.innerText.includes('The diff is on the computer')"
    ));
    page.wait(&format!(
        "{details}.innerText.includes('New bar') && \
         {details}.innerText.includes('open it on the computer')"
    ));
    assert_eq!(
        page.eval(&format!("{details}.textContent.includes('true')")),
        false
    );
    page.fits();
    page.shot("result");
    browser.kill();
}

#[test]
fn an_empty_result_shows_its_last_message_and_facts() {
    let Some((browser, mut page, _fake, _tmp)) = paired_page() else {
        return;
    };
    let told = result(
        "Result",
        json!({ "boxes": [], "message": "Done.", "quiet_facts": "3 min" }),
    );
    only_card(&mut page, &result_card("Done.", json!(null), told));
    page.wait(
        "[...document.querySelectorAll('#needs article > p')].map(p => p.textContent).join('|') \
         === 'Done.|3 min'",
    );
    assert_eq!(
        page.eval("document.querySelectorAll('#needs h3, #needs ul').length"),
        0
    );
    browser.kill();
}

#[test]
fn a_ghost_not_allowed_offers_allow_not_start() {
    let Some((browser, mut page, fake, _tmp)) = paired_page() else {
        return;
    };
    page.wait("document.querySelectorAll('#needs article').length === 3");
    page.press("Ghosts");
    page.eval(
        "state.ghosts = [{ ticket: 'TIX-9', title: 'One', stage: 'testing', label: 'Testing', \
         running: false, stopped: true, failed: false, tokens: 0, cards: [], pr: null, \
         allowed: false }]; render()",
    );
    let buttons = "[...document.querySelectorAll('#ghosts article button')]\
                   .map(b => b.textContent).join()";
    assert_eq!(page.eval(buttons), "Allow…");
    assert_eq!(
        page.eval("document.querySelector('#ghosts article button').getAttribute('aria-label')"),
        "Allow TIX-9"
    );
    page.press("Allow…");
    page.wait("document.querySelector('[data-key=card-c1]').checkVisibility()");
    let posts = fake.lock().unwrap().posts.clone();
    assert_eq!(
        posts.last().unwrap(),
        &("/api/ghosts/allow".to_owned(), json!({ "ticket": "TIX-9" }))
    );
    browser.kill();
}
