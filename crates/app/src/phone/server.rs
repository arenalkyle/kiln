//! The phone's web server: one request per connection on `127.0.0.1` only, with limits on size,
//! number and time. No path of a request ever names a file.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use crate::phone::events::{self, Place};
use crate::phone::pair::{Device, Refused};
use crate::phone::{Hub, api};

/// What one client may take.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Head and body of a request together.
    pub request: usize,
    pub connections: usize,
    /// For the whole of a request to arrive, and for the answer to be taken.
    pub time: Duration,
    /// For its head alone, so that an idle connection does not hold a slot for long.
    pub head: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            request: 64 * 1024,
            connections: 8,
            time: Duration::from_secs(10),
            head: Duration::from_secs(3),
        }
    }
}

/// The token's cookie. `__Host-` makes the browser insist on `Secure` and no `Domain`.
const COOKIE: &str = "__Host-kiln";
const HEADERS: usize = 64;

/// What the browser may load and run for any answer: Kiln's own files and nothing else.
pub(crate) const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
     img-src 'self'; connect-src 'self'; manifest-src 'self'; base-uri 'none'; \
     form-action 'none'; frame-ancestors 'none'";

/// The page of a paired phone (64.1); its files are built into the binary.
pub(crate) const APP_PAGE: &str = include_str!("web/index.html");

/// A file of the app: its content type, whether only a paired phone gets it, and its bytes.
/// Those that a browser fetches without the cookie, or that the pairing page needs, hold
/// nothing of the user's and are open.
pub(crate) fn asset(path: &str) -> Option<(&'static str, bool, &'static [u8])> {
    Some(match path {
        "/app.js" => (
            "text/javascript; charset=utf-8",
            true,
            include_bytes!("web/app.js"),
        ),
        // The service worker: it shows notifications and holds nothing of the user's.
        "/sw.js" => (
            "text/javascript; charset=utf-8",
            false,
            include_bytes!("web/sw.js"),
        ),
        "/app.css" => (
            "text/css; charset=utf-8",
            false,
            include_bytes!("web/app.css"),
        ),
        "/manifest.webmanifest" => (
            "application/manifest+json",
            false,
            include_bytes!("web/manifest.webmanifest"),
        ),
        "/icon-256.png" => (
            "image/png",
            false,
            include_bytes!("../../../../assets/icons/hicolor/256x256/apps/kiln.png"),
        ),
        "/icon-512.png" => (
            "image/png",
            false,
            include_bytes!("../../../../assets/icons/hicolor/512x512/apps/kiln.png"),
        ),
        _ => return None,
    })
}

pub(crate) const PAIR_PAGE: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Pair with Kiln</title>
<link rel="manifest" href="/manifest.webmanifest">
<link rel="apple-touch-icon" href="/icon-256.png">
<link rel="stylesheet" href="/app.css">
</head><body class="pair"><h1>Pair with Kiln</h1>
<form id="pair">
<label for="code">Code from Kiln's Settings</label>
<input id="code" autocomplete="off" autocapitalize="characters" spellcheck="false" required>
<label for="name">Name of this phone</label>
<input id="name" maxlength="40" required>
<button class="primary">Pair</button>
</form>
<p id="said" role="status"></p>
<script src="/pair.js"></script>
</body></html>"#;

pub(crate) const PAIR_SCRIPT: &str = r#"const code = document.getElementById("code");
const name = document.getElementById("name");
const said = document.getElementById("said");
code.value = location.hash.slice(1);
history.replaceState(null, "", location.pathname);
const agent = navigator.userAgent;
name.value = /iPhone/.test(agent) ? "iPhone" : /iPad/.test(agent) ? "iPad"
  : /Android/.test(agent) ? "Android phone" : "Phone";
document.getElementById("pair").addEventListener("submit", async (event) => {
  event.preventDefault();
  try {
    const answer = await fetch("/pair", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ code: code.value, name: name.value }),
    });
    if (answer.ok) location.replace("/");
    else said.textContent = "Not paired. Get a new code in Kiln and try again.";
  } catch {
    said.textContent = "Kiln did not answer.";
  }
});
"#;

struct Request {
    method: String,
    path: String,
    /// Names in lower case.
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The header's value when it is there exactly once.
    fn one<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        let mut all = self.all(name);
        all.next().filter(|_| all.next().is_none())
    }

    fn token(&self) -> Option<&str> {
        self.all("cookie")
            .flat_map(|line| line.split(';'))
            .find_map(|part| part.trim().strip_prefix(COOKIE)?.strip_prefix('='))
    }
}

struct Response {
    status: &'static str,
    content_type: &'static str,
    cookie: Option<String>,
    body: Vec<u8>,
    /// In place of the body, a stream of events for the phone with this token.
    events: Option<(Place, String)>,
}

impl Response {
    fn new(status: &'static str, body: impl Into<String>) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8",
            cookie: None,
            body: body.into().into_bytes(),
            events: None,
        }
    }

    fn of(mut self, content_type: &'static str) -> Self {
        self.content_type = content_type;
        self
    }

    fn write(&self, to: &mut impl Write) -> io::Result<()> {
        let cookie = self
            .cookie
            .as_ref()
            .map(|c| format!("Set-Cookie: {c}\r\n"))
            .unwrap_or_default();
        write!(
            to,
            "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{cookie}\
             Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
             Referrer-Policy: no-referrer\r\n\
             Content-Security-Policy: {POLICY}\r\n\
             Connection: close\r\n\r\n",
            self.status,
            self.content_type,
            self.body.len(),
        )?;
        to.write_all(&self.body)?;
        to.flush()
    }
}

/// Whether `Host` and `Origin` are those of the address the phone uses. `Origin` may be left out
/// only where the request changes nothing.
fn from_address(request: &Request, address: &str) -> bool {
    let Some(host) = address.strip_prefix("https://") else {
        return false;
    };
    let host_matches = request
        .one("host")
        .is_some_and(|h| h.eq_ignore_ascii_case(host));
    let origin_matches = match request.all("origin").next() {
        None => request.method == "GET",
        Some(_) => request
            .one("origin")
            .is_some_and(|o| o.eq_ignore_ascii_case(address)),
    };
    host_matches && origin_matches
}

fn answer(request: &Request, hub: &Hub) -> Response {
    // Set by Tailscale on what comes in over Funnel, from the public internet.
    if request.all("tailscale-funnel-request").next().is_some() {
        hub.pairing().cancel();
        hub.changed();
        return Response::new("403 Forbidden", "Not over Funnel.");
    }
    // Nothing is served unless `tailscale serve` leads here and Funnel does not.
    if !hub.address().is_some_and(|a| from_address(request, &a)) {
        return Response::new("403 Forbidden", "Not from Kiln's address.");
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/pair") => Response::new("200 OK", PAIR_PAGE).of("text/html; charset=utf-8"),
        ("GET", "/pair.js") => {
            Response::new("200 OK", PAIR_SCRIPT).of("text/javascript; charset=utf-8")
        }
        ("POST", "/pair") => pair(request, hub),
        (method, path) => {
            let file = asset(path).filter(|_| method == "GET");
            if let Some((content_type, false, bytes)) = file {
                return file_response(content_type, bytes);
            }
            let phone = request
                .token()
                .and_then(|t| hub.pairing().authorise(t, SystemTime::now()));
            match phone {
                Some(phone) => paired(request, hub, &phone),
                // An app on the home screen may have no cookie yet: it can pair where it is.
                None if method == "GET" && path == "/" => {
                    Response::new("401 Unauthorized", PAIR_PAGE).of("text/html; charset=utf-8")
                }
                None => Response::new("401 Unauthorized", "This phone is not paired."),
            }
        }
    }
}

fn file_response(content_type: &'static str, bytes: &[u8]) -> Response {
    Response {
        body: bytes.to_vec(),
        ..Response::new("200 OK", "").of(content_type)
    }
}

/// Everything a paired phone can ask for; only reached with its token.
fn paired(request: &Request, hub: &Hub, phone: &Device) -> Response {
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/api/events") => match (Place::take(&hub.streams, &phone.id), request.token()) {
            (Some(place), Some(token)) => {
                let mut response = Response::new("200 OK", "");
                response.events = Some((place, token.to_string()));
                response
            }
            _ => Response::new("503 Service Unavailable", "Too many streams."),
        },
        (method, path) if path.starts_with("/api/") => {
            let json = request
                .one("content-type")
                .is_some_and(|t| t.starts_with("application/json"));
            let path = &path["/api/".len()..];
            let reply = api::handle(hub, phone, method, path, json, &request.body);
            Response {
                content_type: reply.content_type,
                body: reply.body,
                ..Response::new(reply.status, "")
            }
        }
        ("GET", "/") => Response::new("200 OK", APP_PAGE).of("text/html; charset=utf-8"),
        (method, path) => match asset(path).filter(|_| method == "GET") {
            Some((content_type, _, bytes)) => file_response(content_type, bytes),
            None => Response::new("404 Not Found", "Nothing here."),
        },
    }
}

fn pair(request: &Request, hub: &Hub) -> Response {
    let json = request
        .one("content-type")
        .is_some_and(|t| t.starts_with("application/json"));
    let body = json
        .then(|| serde_json::from_slice::<serde_json::Value>(&request.body).ok())
        .flatten();
    let Some(body) = body else {
        return Response::new("400 Bad Request", "Not a pairing request.");
    };
    let text = |key: &str| body.get(key).and_then(|v| v.as_str()).unwrap_or_default();
    let user = request
        .one("tailscale-user-login")
        .map(crate::phone::pair::clean_name);
    let redeemed = hub.pairing().redeem(
        text("code"),
        text("name"),
        user,
        Instant::now(),
        SystemTime::now(),
    );
    hub.changed();
    match redeemed {
        Ok(token) => {
            let mut response = Response::new("200 OK", "Paired.");
            response.cookie = Some(format!(
                "{COOKIE}={token}; Path=/; Max-Age=31536000; HttpOnly; Secure; SameSite=Strict"
            ));
            response
        }
        Err(Refused::Code) => Response::new("403 Forbidden", "That code does not work."),
        Err(Refused::Store) => Response::new(
            "500 Internal Server Error",
            "Kiln could not save the phone.",
        ),
    }
}

/// Time left until `deadline`, as a socket time limit.
fn left(deadline: Instant) -> io::Result<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(left)
}

fn read_more(stream: &mut TcpStream, buffer: &mut Vec<u8>, deadline: Instant) -> io::Result<()> {
    stream.set_read_timeout(Some(left(deadline)?))?;
    let mut chunk = [0u8; 4096];
    match stream.read(&mut chunk)? {
        0 => Err(io::ErrorKind::UnexpectedEof.into()),
        n => {
            buffer.extend_from_slice(&chunk[..n]);
            Ok(())
        }
    }
}

fn bad() -> Response {
    Response::new("400 Bad Request", "Bad request.")
}

fn too_large() -> Response {
    Response::new("413 Content Too Large", "Too large.")
}

/// The request, or the answer that turns it down.
fn read_request(stream: &mut TcpStream, limits: Limits) -> io::Result<Result<Request, Response>> {
    let start = Instant::now();
    let deadline = start + limits.time;
    let head_deadline = start + limits.head.min(limits.time);
    let mut buffer = Vec::new();
    let (mut request, head) = loop {
        read_more(stream, &mut buffer, head_deadline)?;
        let mut headers = [httparse::EMPTY_HEADER; HEADERS];
        let mut parsed = httparse::Request::new(&mut headers);
        match parsed.parse(&buffer) {
            Ok(httparse::Status::Complete(head)) => {
                let target = parsed.path.unwrap_or_default();
                let request = Request {
                    method: parsed.method.unwrap_or_default().to_string(),
                    path: target.split('?').next().unwrap_or_default().to_string(),
                    headers: parsed
                        .headers
                        .iter()
                        .map(|h| {
                            (
                                h.name.to_ascii_lowercase(),
                                String::from_utf8_lossy(h.value).into_owned(),
                            )
                        })
                        .collect(),
                    body: Vec::new(),
                };
                break (request, head);
            }
            Ok(httparse::Status::Partial) if buffer.len() < limits.request => {}
            Ok(httparse::Status::Partial) | Err(httparse::Error::TooManyHeaders) => {
                return Ok(Err(too_large()));
            }
            Err(_) => return Ok(Err(bad())),
        }
    };
    if request.all("transfer-encoding").next().is_some() {
        return Ok(Err(bad()));
    }
    let length = match request.all("content-length").next() {
        None => 0,
        Some(_) => match request
            .one("content-length")
            .filter(|v| v.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|v| v.parse::<usize>().ok())
        {
            Some(length) => length,
            None => return Ok(Err(bad())),
        },
    };
    if head.saturating_add(length) > limits.request {
        return Ok(Err(too_large()));
    }
    while buffer.len() < head + length {
        read_more(stream, &mut buffer, deadline)?;
    }
    request.body = buffer[head..head + length].to_vec();
    Ok(Ok(request))
}

fn connection(mut stream: TcpStream, hub: &Hub, limits: Limits, stop: &AtomicBool) {
    let response = match read_request(&mut stream, limits) {
        Ok(Ok(request)) if !stop.load(Ordering::SeqCst) => answer(&request, hub),
        Ok(Err(refusal)) => refusal,
        _ => return,
    };
    if let Some((_place, token)) = &response.events {
        let _ = events::run(stream, hub, token, stop, limits.time);
        return;
    }
    let _ = stream.set_write_timeout(Some(limits.time));
    if response.write(&mut stream).is_err() {
        return;
    }
    // Closing with bytes unread resets the connection, and the answer is lost with it.
    let _ = stream.shutdown(Shutdown::Write);
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut unread = Vec::new();
    while unread.len() < 4 * limits.request && read_more(&mut stream, &mut unread, deadline).is_ok()
    {
    }
}

/// One of the connections being served; gone when dropped, also after a panic.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The listening server; dropping it frees the port.
pub struct Server {
    pub(super) address: SocketAddr,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(port: u16, hub: Arc<Hub>, limits: Limits) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let address = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let accept = std::thread::Builder::new()
            .name("phone-server".into())
            .spawn(move || {
                let open = Arc::new(AtomicUsize::new(0));
                for stream in listener.incoming() {
                    if stopped.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = stream else {
                        std::thread::sleep(Duration::from_millis(50));
                        continue;
                    };
                    if open.load(Ordering::SeqCst) >= limits.connections {
                        continue;
                    }
                    open.fetch_add(1, Ordering::SeqCst);
                    let slot = Slot(open.clone());
                    let (hub, stopped) = (hub.clone(), stopped.clone());
                    let _ = std::thread::Builder::new()
                        .name("phone-request".into())
                        .spawn(move || {
                            let _slot = slot;
                            connection(stream, &hub, limits, &stopped);
                        });
                }
            })?;
        Ok(Self {
            address,
            stop,
            accept: Some(accept),
        })
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let woken = TcpStream::connect_timeout(&self.address, Duration::from_secs(1)).is_ok();
        if let Some(accept) = self.accept.take()
            && woken
        {
            let _ = accept.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phone::tailscale::Route;

    const HOST: &str = "pc.tail.ts.net";
    const ORIGIN: &str = "https://pc.tail.ts.net";

    struct Phone {
        server: Server,
        hub: Arc<Hub>,
        _dir: tempfile::TempDir,
    }

    fn start(limits: Limits) -> Phone {
        let dir = tempfile::tempdir().unwrap();
        let hub = Arc::new(Hub::new(&dir.path().join("phones.json")));
        hub.link().route = Some(Route {
            address: ORIGIN.into(),
            https_port: 443,
            served: true,
            funnel: None,
        });
        Phone {
            server: Server::start(0, hub.clone(), limits).unwrap(),
            hub,
            _dir: dir,
        }
    }

    impl Phone {
        fn connect(&self) -> TcpStream {
            TcpStream::connect(self.server.address).unwrap()
        }

        fn send(&self, raw: &str) -> String {
            let mut stream = self.connect();
            let _ = stream.write_all(raw.as_bytes());
            let mut answer = String::new();
            let _ = stream.read_to_string(&mut answer);
            answer
        }

        fn request(&self, method: &str, path: &str, headers: &str, body: &str) -> String {
            self.send(&format!(
                "{method} {path} HTTP/1.1\r\n{headers}Content-Length: {}\r\n\r\n{body}",
                body.len()
            ))
        }

        /// A request as the paired phone's browser sends it.
        fn get(&self, path: &str, token: &str) -> String {
            self.request(
                "GET",
                path,
                &format!("Host: {HOST}\r\nCookie: a=b; {COOKIE}={token}\r\n"),
                "",
            )
        }

        fn redeem(&self, code: &str) -> String {
            self.request(
                "POST",
                "/pair",
                &format!(
                    "Host: {HOST}\r\nOrigin: {ORIGIN}\r\nContent-Type: application/json\r\n\
                     Tailscale-User-Login: someone@example.com\r\n"
                ),
                &format!(r#"{{"code":"{code}","name":"<Pixel>"}}"#),
            )
        }

        fn code(&self) -> String {
            let (now, clock) = (Instant::now(), SystemTime::now());
            let mut pairing = self.hub.pairing();
            pairing.begin(now, clock).unwrap();
            pairing.code(now, clock).unwrap().to_string()
        }

        fn pair(&self) -> String {
            let answer = self.redeem(&self.code());
            assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
            let cookie = answer
                .lines()
                .find_map(|l| l.strip_prefix("Set-Cookie: "))
                .unwrap();
            for flag in ["HttpOnly", "Secure", "SameSite=Strict"] {
                assert!(cookie.contains(flag), "{cookie}");
            }
            let value = cookie.split(';').next().unwrap();
            value.split_once('=').unwrap().1.to_string()
        }
    }

    const ROUTES: [(&str, &str); 6] = [
        ("GET", "/"),
        ("GET", "/anything"),
        ("GET", "/../phones.json"),
        ("POST", "/"),
        ("PUT", "/pair"),
        ("DELETE", "/pair.js"),
    ];

    fn status(answer: &str) -> &str {
        answer.get(9..12).unwrap_or_default()
    }

    #[cfg(unix)]
    #[test]
    fn the_push_key_is_read_without_holding_the_phones() {
        let phone = start(Limits::default());
        let token = phone.pair();
        let key = phone._dir.path().join("push.json");
        let made = std::process::Command::new("mkfifo").arg(&key).status();
        assert!(made.unwrap().success());
        let (free, answer) = std::thread::scope(|scope| {
            let asked = scope.spawn(|| phone.get("/api/push", &token));
            let mut file = std::fs::OpenOptions::new().write(true).open(&key).unwrap();
            let free = phone.hub.pairing.try_lock().is_ok();
            let saved = format!(r#"{{"version":1,"key":"{}AQE"}}"#, "AQEB".repeat(10));
            file.write_all(saved.as_bytes()).unwrap();
            drop(file);
            (free, asked.join().unwrap())
        });
        assert_eq!(status(&answer), "200", "{answer}");
        assert!(free, "the phones were held while the key was read");
    }

    #[test]
    fn it_listens_on_loopback_only() {
        assert!(start(Limits::default()).server.address.ip().is_loopback());
    }

    #[test]
    fn every_route_needs_a_token_of_a_paired_phone() {
        let phone = start(Limits::default());
        let token = phone.pair();
        let page = phone.get("/", &token);
        assert!(page.contains(APP_PAGE), "{page}");
        assert!(page.contains(POLICY), "{page}");
        let open = format!("Host: {HOST}\r\n");
        for path in ["/app.css", "/manifest.webmanifest"] {
            assert_eq!(status(&phone.request("GET", path, &open, "")), "200");
        }
        let script = phone.request("GET", "/app.js", &open, "");
        assert_eq!(status(&script), "401");
        let unpaired = phone.request("GET", "/", &open, "");
        assert_eq!(status(&unpaired), "401");
        assert!(unpaired.contains("Pair with Kiln"), "{unpaired}");
        let script = phone.get("/app.js", &token);
        assert!(!script.contains("innerHTML"), "agent text is set as text");
        assert_eq!(status(&phone.get("/anything", &token)), "404");
        let device = phone.hub.pairing().phones()[0].clone();
        assert_eq!(device.user.as_deref(), Some("someone@example.com"));
        let headers = format!("Host: {HOST}\r\nOrigin: {ORIGIN}\r\n");
        let check = |headers: &str| {
            for (method, path) in ROUTES {
                let answer = phone.request(method, path, headers, "");
                assert_eq!(status(&answer), "401", "{method} {path}: {answer}");
            }
        };
        check(&headers);
        check(&format!("{headers}Cookie: {COOKIE}=0123\r\n"));
        phone.hub.pairing().unpair(&device.id).unwrap();
        check(&format!("{headers}Cookie: {COOKIE}={token}\r\n"));
    }

    #[test]
    fn a_foreign_host_or_origin_is_refused_even_with_the_token() {
        let phone = start(Limits::default());
        let token = phone.pair();
        let cookie = format!("Cookie: {COOKIE}={token}\r\n");
        let port = phone.server.port();
        let local = format!("Host: 127.0.0.1:{port}\r\n");
        for headers in [
            String::new(),
            local,
            "Host: evil.example\r\n".into(),
            format!("Host: {HOST}\r\nHost: evil.example\r\n"),
            format!("Host: {HOST}:8443\r\n"),
            format!("Host: {HOST}\r\nOrigin: https://evil.example\r\n"),
            format!("Host: {HOST}\r\nOrigin: null\r\n"),
            format!("Host: {HOST}\r\nOrigin: http://{HOST}\r\n"),
        ] {
            for (method, path) in ROUTES.into_iter().chain([("GET", "/pair")]) {
                let answer = phone.request(method, path, &format!("{headers}{cookie}"), "");
                assert_eq!(status(&answer), "403", "{headers:?} {method} {path}");
            }
        }
        let without_origin = format!("Host: {HOST}\r\n{cookie}");
        assert_eq!(
            status(&phone.request("POST", "/", &without_origin, "")),
            "403"
        );
        phone.hub.link().route = None;
        assert_eq!(status(&phone.get("/", &token)), "403");
    }

    #[test]
    fn the_pair_page_is_open_and_a_code_is_taken_once() {
        let phone = start(Limits::default());
        for path in ["/pair", "/pair.js"] {
            assert_eq!(status(&phone.get(path, "")), "200");
        }
        assert_eq!(status(&phone.redeem("AAAA")), "403");
        let code = phone.code();
        assert_eq!(status(&phone.redeem(&code)), "200");
        assert_eq!(status(&phone.redeem(&code)), "403");
        let form = format!("Host: {HOST}\r\nOrigin: {ORIGIN}\r\nContent-Type: text/plain\r\n");
        assert_eq!(status(&phone.request("POST", "/pair", &form, "{}")), "400");
        assert_eq!(phone.hub.pairing().phones().len(), 1);
    }

    #[test]
    fn an_oversized_request_is_refused() {
        let limits = Limits::default();
        let phone = start(limits);
        let long = "a".repeat(limits.request);
        for raw in [
            format!("GET / HTTP/1.1\r\nHost: {long}\r\n\r\n"),
            format!(
                "POST /pair HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
                limits.request
            ),
            format!("GET / HTTP/1.1\r\n{}\r\n", "a: b\r\n".repeat(HEADERS + 1)),
        ] {
            assert_eq!(status(&phone.send(&raw)), "413");
        }
        for raw in [
            "POST /pair HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
            "POST /pair HTTP/1.1\r\nContent-Length: +1\r\n\r\n",
            "POST /pair HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n",
        ] {
            assert_eq!(status(&phone.send(raw)), "400", "{raw}");
        }
    }

    #[test]
    fn slow_clients_are_dropped_and_no_more_than_eight_are_held() {
        let limits = Limits {
            time: Duration::from_secs(2),
            ..Limits::default()
        };
        let phone = start(limits);
        let start = Instant::now();
        let held: Vec<TcpStream> = (0..limits.connections).map(|_| phone.connect()).collect();
        assert_eq!(phone.get("/pair", ""), "");
        assert!(start.elapsed() < limits.time, "the ninth waited");
        for mut stream in held {
            let mut answer = String::new();
            let _ = stream.read_to_string(&mut answer);
            assert_eq!(answer, "");
        }
        assert!(start.elapsed() >= limits.time);
        let again = Instant::now();
        while status(&phone.get("/pair", "")) != "200" {
            assert!(again.elapsed() < Duration::from_secs(5), "no slot freed");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_head_that_does_not_arrive_is_dropped_early() {
        let phone = start(Limits {
            head: Duration::from_millis(200),
            time: Duration::from_secs(30),
            ..Limits::default()
        });
        let start = Instant::now();
        assert_eq!(phone.send("GET /pair HTTP/1.1\r\n"), "");
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn nothing_is_served_over_funnel_or_without_the_serve_entry() {
        let phone = start(Limits::default());
        let token = phone.pair();
        let route = phone.hub.link().route.clone().unwrap();
        let all = |headers: &str| {
            for (method, path) in ROUTES
                .into_iter()
                .chain([("GET", "/pair"), ("POST", "/pair")])
            {
                let answer = phone.request(method, path, headers, "");
                assert_eq!(status(&answer), "403", "{method} {path}: {answer}");
            }
        };
        let headers = format!("Host: {HOST}\r\nOrigin: {ORIGIN}\r\nCookie: {COOKIE}={token}\r\n");
        phone.code();
        all(&format!("{headers}Tailscale-Funnel-Request: ?1\r\n"));
        let live = |phone: &Phone| {
            let pairing = phone.hub.pairing();
            pairing.code(Instant::now(), SystemTime::now()).is_some()
        };
        assert!(!live(&phone));
        phone.code();
        phone.hub.found(
            Ok(Route {
                funnel: Some("tailscale funnel --https=443 off".into()),
                ..route.clone()
            }),
            None,
        );
        assert!(!live(&phone));
        all(&headers);
        phone.hub.found(
            Ok(Route {
                served: false,
                ..route
            }),
            None,
        );
        all(&headers);
    }

    #[test]
    fn a_taken_port_is_an_error_and_stopping_frees_it() {
        let phone = start(Limits::default());
        let port = phone.server.port();
        assert!(Server::start(port, phone.hub.clone(), Limits::default()).is_err());
        let hub = phone.hub.clone();
        drop(phone);
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
        drop(hub);
    }
}
