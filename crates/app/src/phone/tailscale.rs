//! The user's own Tailscale (ADR-0023): what `tailscale serve` already does, and the one command
//! that adds Kiln to it. A setting that is there is never overwritten, and Funnel is never used.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

/// The HTTPS ports Kiln takes, the first one free.
const HTTPS_PORTS: [u16; 3] = [443, 8443, 10000];
/// `serve` waits for ever while HTTPS is not enabled for the tailnet.
const TIME_LIMIT: Duration = Duration::from_secs(20);
const OUTPUT_LIMIT: u64 = 256 * 1024;

/// Runs the `tailscale` command line; tests put a fake here.
pub trait Tailscale: Send + Sync {
    /// The standard output, or what went wrong.
    fn run(&self, args: &[&str]) -> Result<String, String>;
}

pub struct Cli;

fn program() -> &'static str {
    let bundled = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";
    if cfg!(target_os = "macos") && std::path::Path::new(bundled).exists() {
        bundled
    } else {
        "tailscale"
    }
}

fn drain(from: Option<impl Read + Send + 'static>) -> flume::Receiver<String> {
    let (send, receive) = flume::bounded(1);
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(from) = from {
            let mut from = from.take(OUTPUT_LIMIT);
            let mut chunk = [0u8; 4096];
            while let Ok(n @ 1..) = from.read(&mut chunk) {
                bytes.extend_from_slice(&chunk[..n]);
            }
        }
        let _ = send.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    receive
}

impl Tailscale for Cli {
    fn run(&self, args: &[&str]) -> Result<String, String> {
        let mut command = Command::new(program());
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        let mut child = command
            .spawn()
            .map_err(|e| format!("Tailscale could not be started: {e}"))?;
        let out = drain(child.stdout.take());
        let err = drain(child.stderr.take());
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if start.elapsed() < TIME_LIMIT => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        let wait = Duration::from_secs(1);
        let out = out.recv_timeout(wait).unwrap_or_default();
        if status.is_some_and(|s| s.success()) {
            return Ok(out);
        }
        let said = format!("{out}{}", err.recv_timeout(wait).unwrap_or_default());
        let why = if status.is_none() {
            "Tailscale did not finish."
        } else {
            "Tailscale failed."
        };
        Err(format!("{why} {}", said.trim()))
    }
}

/// Where the phone's requests come in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    /// `https://name.tailnet.ts.net`, with `:port` unless it is 443.
    pub address: String,
    pub https_port: u16,
    /// `tailscale serve` already leads to Kiln.
    pub served: bool,
    /// Funnel is on for an entry that leads to Kiln, which puts it on the public internet:
    /// the command that turns it off.
    pub funnel: Option<String>,
}

/// The arguments that add Kiln to `tailscale serve`.
pub fn serve_args(https_port: u16, port: u16) -> [String; 4] {
    [
        "serve".into(),
        "--bg".into(),
        format!("--https={https_port}"),
        format!("http://127.0.0.1:{port}"),
    ]
}

/// The command as the user would type it.
pub fn serve_command(https_port: u16, port: u16) -> String {
    format!("tailscale {}", serve_args(https_port, port).join(" "))
}

fn json(text: &str) -> Result<Value, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    serde_json::from_str(text).map_err(|_| "Tailscale's answer could not be read.".into())
}

/// The whole setting and those of `tailscale serve` runs in a terminal.
fn configs(serve: &Value) -> Vec<&Value> {
    let foreground = serve.get("Foreground").and_then(Value::as_object);
    std::iter::once(serve)
        .chain(foreground.into_iter().flat_map(|f| f.values()))
        .collect()
}

fn entries<'a>(config: &'a Value, key: &str) -> impl Iterator<Item = (&'a String, &'a Value)> {
    config
        .get(key)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
}

fn port_of(key: &str) -> Option<u16> {
    key.rsplit(':').next()?.parse().ok()
}

fn taken(serve: &Value, port: u16) -> bool {
    configs(serve).iter().any(|c| {
        entries(c, "TCP")
            .chain(entries(c, "Web"))
            .any(|(key, _)| port_of(key) == Some(port))
    })
}

fn funnel(serve: &Value, port: u16) -> bool {
    configs(serve).iter().any(|c| {
        entries(c, "AllowFunnel")
            .any(|(key, on)| port_of(key) == Some(port) && on.as_bool() == Some(true))
    })
}

/// Whether a proxy or forward target reaches Kiln's server.
fn leads(target: &str, port: u16) -> bool {
    let rest = target.split_once("://").map_or(target, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or_default();
    let (host, at) = authority.rsplit_once(':').unwrap_or(("", authority));
    let host = host.to_ascii_lowercase();
    at.parse() == Ok(port)
        && (matches!(
            host.as_str(),
            "" | "localhost" | "0.0.0.0" | "[::1]" | "[::]"
        ) || host.starts_with("127."))
}

/// The serve ports with a proxy or a TCP forward to Kiln; `true` marks a forward.
fn leading(serve: &Value, port: u16) -> Vec<(u16, bool)> {
    let is_ours = |v: Option<&Value>| v.and_then(Value::as_str).is_some_and(|t| leads(t, port));
    let mut found = Vec::new();
    for config in configs(serve) {
        for (key, web) in entries(config, "Web") {
            if entries(web, "Handlers").any(|(_, h)| is_ours(h.get("Proxy"))) {
                found.extend(port_of(key).map(|p| (p, false)));
            }
        }
        for (key, tcp) in entries(config, "TCP") {
            if is_ours(tcp.get("TCPForward")) {
                found.extend(port_of(key).map(|p| (p, true)));
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// The flag of `tailscale serve` for such a port.
fn flag(forward: bool) -> &'static str {
    if forward { "tcp" } else { "https" }
}

/// The command that turns off a Funnel that leads to Kiln, if there is one.
fn funnel_off(serve: &Value, port: u16) -> Option<String> {
    let (https, forward) = leading(serve, port)
        .into_iter()
        .find(|&(p, _)| funnel(serve, p))?;
    Some(format!("tailscale funnel --{}={https} off", flag(forward)))
}

/// Whether Kiln's proxy is all there is on the HTTPS port, so that `off` takes nothing else.
fn only_ours(serve: &Value, https: u16, port: u16) -> bool {
    let target = format!("http://127.0.0.1:{port}");
    let on_port = |(key, _): &(&String, &Value)| port_of(key) == Some(https);
    let configs = configs(serve);
    let webs = configs.iter().flat_map(|c| entries(c, "Web"));
    let in_terminal = configs.iter().skip(1).any(|c| taken(c, https));
    let plain = entries(serve, "TCP").filter(on_port).all(|(_, tcp)| {
        tcp.get("TCPForward").is_none() && tcp.get("HTTP").and_then(Value::as_bool) != Some(true)
    });
    let kilns = entries(serve, "Web").filter(on_port).any(|(_, web)| {
        let mut handlers = entries(web, "Handlers");
        handlers.next().is_some_and(|(path, h)| {
            path == "/" && h.get("Proxy").and_then(Value::as_str) == Some(target.as_str())
        }) && handlers.next().is_none()
    });
    !in_terminal && plain && kilns && webs.filter(on_port).count() == 1
}

/// The HTTPS port whose only handler is Kiln's.
fn ours(serve: &Value, name: &str, port: u16) -> Option<u16> {
    let target = format!("http://127.0.0.1:{port}");
    entries(serve, "Web").find_map(|(key, web)| {
        let https = key.strip_prefix(name)?.strip_prefix(':')?.parse().ok()?;
        let handlers = web.get("Handlers")?.as_object()?;
        let only = handlers.len() == 1;
        let proxy = handlers.get("/")?.get("Proxy")?.as_str()?;
        (only && proxy == target).then_some(https)
    })
}

/// Reads `status --json` and `serve status --json` for the server on `port`.
pub fn route(tailscale: &dyn Tailscale, port: u16) -> Result<Route, String> {
    let status = json(&tailscale.run(&["status", "--json", "--peers=false"])?)?;
    if status.get("BackendState").and_then(Value::as_str) != Some("Running") {
        return Err("Tailscale is not connected.".into());
    }
    let name = status
        .pointer("/Self/DNSName")
        .and_then(Value::as_str)
        .map(|n| n.trim_end_matches('.').to_ascii_lowercase())
        .filter(|n| !n.is_empty())
        .ok_or("This computer has no Tailscale name; switch on MagicDNS.")?;
    let serve = json(&tailscale.run(&["serve", "status", "--json"])?)?;
    let found = ours(&serve, &name, port);
    let https_port = found
        .or_else(|| {
            HTTPS_PORTS
                .into_iter()
                .find(|&p| !taken(&serve, p) && !funnel(&serve, p))
        })
        .ok_or("The HTTPS ports 443, 8443 and 10000 of `tailscale serve` are all in use.")?;
    let address = match https_port {
        443 => format!("https://{name}"),
        p => format!("https://{name}:{p}"),
    };
    Ok(Route {
        address,
        https_port,
        served: found.is_some(),
        funnel: funnel_off(&serve, port),
    })
}

/// Runs the command shown for `https_port`, after looking again: the port may be taken by now.
pub fn share(tailscale: &dyn Tailscale, https_port: u16, port: u16) -> Result<(), String> {
    let now = route(tailscale, port)?;
    if now.funnel.is_some() {
        return Err("Funnel leads to Kiln; turn it off first.".into());
    }
    if now.served {
        return Ok(());
    }
    if now.https_port != https_port {
        return Err("The `tailscale serve` setting has changed; check the command again.".into());
    }
    let args = serve_args(https_port, port);
    tailscale.run(&args.each_ref().map(String::as_str))?;
    Ok(())
}

/// Takes Kiln's entries out of `tailscale serve` where nothing else is on their port. The error
/// says what is left and how to remove it.
pub fn unshare(tailscale: &dyn Tailscale, port: u16) -> Result<(), String> {
    let serve = tailscale
        .run(&["serve", "status", "--json"])
        .and_then(|said| json(&said))
        .map_err(|why| {
            format!(
                "Kiln could not look at `tailscale serve`: {why} If `tailscale serve status` \
                 still shows port {port}, remove that entry."
            )
        })?;
    let mut left = Vec::new();
    for (https, forward) in leading(&serve, port) {
        let flag = format!("--{}={https}", flag(forward));
        if !forward && only_ours(&serve, https, port) {
            if let Err(why) = tailscale.run(&["serve", &flag, "off"]) {
                left.push(format!("tailscale serve {flag} off ({why})"));
            }
        } else {
            left.push(format!("tailscale serve {flag} off"));
        }
    }
    if left.is_empty() {
        return Ok(());
    }
    Err(format!(
        "`tailscale serve` still leads to Kiln's port and Kiln left it. Remove it with: {}. \
         That removes everything on that port; stop any `tailscale serve` running in a terminal.",
        left.join("; ")
    ))
}

#[cfg(test)]
pub mod fake {
    use std::sync::Mutex;

    use super::Tailscale;

    /// Answers from fixed texts and notes what was run.
    pub struct Fake {
        pub serve: String,
        pub ran: Mutex<Vec<String>>,
    }

    impl Fake {
        pub fn new(serve: &str) -> Self {
            Self {
                serve: serve.into(),
                ran: Default::default(),
            }
        }
    }

    impl Tailscale for Fake {
        fn run(&self, args: &[&str]) -> Result<String, String> {
            self.ran.lock().unwrap().push(args.join(" "));
            Ok(match args {
                ["status", "--json", "--peers=false"] => {
                    r#"{"BackendState":"Running","Self":{"DNSName":"Pc.tail.ts.net."}}"#.into()
                }
                ["serve", "status", "--json"] => self.serve.clone(),
                _ => String::new(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::Fake;
    use super::*;

    const OTHER: &str = r#"{"TCP":{"443":{"HTTPS":true}},"Web":{"pc.tail.ts.net:443":
        {"Handlers":{"/":{"Proxy":"http://127.0.0.1:3000"}}}}}"#;

    #[test]
    fn with_nothing_set_up_kiln_takes_443() {
        let fake = Fake::new("{}");
        let found = route(&fake, 5000).unwrap();
        assert_eq!(found.address, "https://pc.tail.ts.net");
        assert!(!found.served && found.funnel.is_none());
        share(&fake, 443, 5000).unwrap();
        assert_eq!(
            fake.ran.lock().unwrap().last().unwrap(),
            "serve --bg --https=443 http://127.0.0.1:5000"
        );
    }

    #[test]
    fn a_setting_of_the_user_is_never_overwritten() {
        let fake = Fake::new(OTHER);
        let found = route(&fake, 5000).unwrap();
        assert_eq!(found.address, "https://pc.tail.ts.net:8443");
        assert!(share(&fake, 443, 5000).is_err());
        assert!(!fake.ran.lock().unwrap().iter().any(|c| c.contains("--bg")));
        let full = r#"{"TCP":{"443":{},"8443":{}},"Foreground":{"x":{"TCP":{"10000":{}}}}}"#;
        assert!(route(&Fake::new(full), 5000).is_err());
    }

    #[test]
    fn kilns_own_entry_is_found_and_funnel_is_said() {
        let serve = OTHER.replace("3000", "5000");
        let fake = Fake::new(&serve);
        let found = route(&fake, 5000).unwrap();
        assert!(found.served && found.funnel.is_none() && found.https_port == 443);
        share(&fake, 443, 5000).unwrap();
        assert!(!fake.ran.lock().unwrap().iter().any(|c| c.contains("--bg")));
        let public = serve.replacen('{', r#"{"AllowFunnel":{"pc.tail.ts.net:443":true},"#, 1);
        assert!(route(&Fake::new(&public), 5000).unwrap().funnel.is_some());
    }

    #[test]
    fn funnel_on_any_port_that_leads_to_kiln_is_said() {
        let own = OTHER.replace("3000", "5000");
        let own = own.strip_suffix('}').unwrap();
        for (more, off) in [
            (
                r#""Foreground":{"x":{"AllowFunnel":{"pc.tail.ts.net:8443":true},"Web":
                    {"pc.tail.ts.net:8443":{"Handlers":{"/a":{"Proxy":"http://localhost:5000/b"}}}}}}"#,
                "tailscale funnel --https=8443 off",
            ),
            (
                r#""Foreground":{"x":{"AllowFunnel":{"pc.tail.ts.net:10000":true},
                    "TCP":{"10000":{"TCPForward":"127.0.0.1:5000"}}}}"#,
                "tailscale funnel --tcp=10000 off",
            ),
        ] {
            let fake = Fake::new(&format!("{own},{more}}}"));
            let found = route(&fake, 5000).unwrap();
            assert!(found.served);
            assert_eq!(found.funnel.as_deref(), Some(off));
            assert!(share(&fake, 443, 5000).is_err());
        }
        let elsewhere = format!(r#"{own},"AllowFunnel":{{"pc.tail.ts.net:8443":true}}}}"#);
        assert!(
            route(&Fake::new(&elsewhere), 5000)
                .unwrap()
                .funnel
                .is_none()
        );
    }

    #[test]
    fn only_an_entry_that_is_all_kilns_is_removed() {
        let own = OTHER.replace("3000", "5000");
        let fake = Fake::new(&own);
        unshare(&fake, 5000).unwrap();
        assert_eq!(
            fake.ran.lock().unwrap().last().unwrap(),
            "serve --https=443 off"
        );
        for shared in [
            own.replace(r#""/":"#, r#""/x":{"Text":"hi"},"/":"#),
            r#"{"TCP":{"443":{"TCPForward":"localhost:5000"}}}"#.into(),
            own.replacen('{', r#"{"Foreground":{"x":{"TCP":{"443":{}}}},"#, 1),
        ] {
            let fake = Fake::new(&shared);
            let said = unshare(&fake, 5000).unwrap_err();
            assert!(said.contains("=443 off"), "{said}");
            assert_eq!(fake.ran.lock().unwrap().len(), 1, "{shared}");
        }
        let fake = Fake::new(OTHER);
        unshare(&fake, 5000).unwrap();
        assert_eq!(fake.ran.lock().unwrap().len(), 1);
    }

    #[test]
    fn an_unreadable_answer_runs_nothing() {
        let fake = Fake::new("not json");
        assert!(share(&fake, 443, 5000).is_err());
        assert!(!fake.ran.lock().unwrap().iter().any(|c| c.contains("--bg")));
    }
}
