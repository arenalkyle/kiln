//! Looking after Kiln from a phone (ADR-0023). The server runs while `[phone] on` is set, for as
//! long as Kiln runs, whether or not a window is open. Calls to Tailscale stay off the UI thread.

pub mod pair;
pub mod server;
pub mod tailscale;

use std::net::{Ipv4Addr, TcpListener};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use gpui::{App, BorrowAppContext, Global};
use kiln_core::{Dirs, Settings};

use pair::{Device, Pairing};
use server::{Limits, Server};
use tailscale::{Route, Tailscale};

/// How often Tailscale is asked again what it serves.
const LOOK_EVERY: Duration = Duration::from_secs(60);

/// What Tailscale last said.
#[derive(Default)]
pub struct Link {
    /// Requests are taken only for this address.
    pub route: Option<Route>,
    pub problem: Option<String>,
    pub busy: bool,
}

/// What the server, the watcher of Tailscale and the Settings page share.
pub struct Hub {
    pairing: Mutex<Pairing>,
    link: Mutex<Link>,
    changes: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Hub {
    pub fn new(phones: &Path) -> Self {
        Self {
            pairing: Mutex::new(Pairing::load(phones)),
            link: Mutex::default(),
            changes: AtomicU64::new(0),
        }
    }

    pub fn pairing(&self) -> MutexGuard<'_, Pairing> {
        lock(&self.pairing)
    }

    pub fn link(&self) -> MutexGuard<'_, Link> {
        lock(&self.link)
    }

    pub fn changed(&self) {
        self.changes.fetch_add(1, Ordering::SeqCst);
    }
}

enum Ask {
    Look,
    Share(u16),
}

/// Ends when the sender is dropped.
fn watch_tailscale(
    hub: Arc<Hub>,
    tailscale: Arc<dyn Tailscale>,
    port: u16,
    asks: flume::Receiver<Ask>,
) {
    let mut ask = Ask::Look;
    let mut failed = None;
    loop {
        if let Ask::Share(https_port) = ask {
            failed = tailscale::share(tailscale.as_ref(), https_port, port).err();
        }
        let found = tailscale::route(tailscale.as_ref(), port);
        {
            let mut link = hub.link();
            link.busy = false;
            match found {
                Ok(route) => {
                    if route.served {
                        failed = None;
                    }
                    link.route = Some(route);
                    link.problem = failed.clone();
                }
                Err(problem) => {
                    link.route = None;
                    link.problem = Some(problem);
                }
            }
        }
        hub.changed();
        ask = match asks.recv_timeout(LOOK_EVERY) {
            Ok(ask) => ask,
            Err(flume::RecvTimeoutError::Timeout) => Ask::Look,
            Err(flume::RecvTimeoutError::Disconnected) => return,
        };
    }
}

struct Running {
    server: Server,
    hub: Arc<Hub>,
    asks: flume::Sender<Ask>,
}

/// The phone server of this Kiln.
#[derive(Default)]
struct Phone {
    running: Option<Running>,
    error: Option<String>,
}

impl Global for Phone {}

/// What the Settings page shows.
pub struct Status {
    pub port: u16,
    pub route: Option<Route>,
    pub problem: Option<String>,
    pub busy: bool,
    pub code: Option<String>,
    pub phones: Vec<Device>,
}

/// The user's `tailscale`; in test builds a fake, so that no test ever reaches it.
fn tailscale_program() -> Arc<dyn Tailscale> {
    let program: Arc<dyn Tailscale> = Arc::new(tailscale::Cli);
    #[cfg(test)]
    let program: Arc<dyn Tailscale> = {
        drop(program);
        Arc::new(tailscale::fake::Fake::new("{}"))
    };
    program
}

/// A free port of this computer, to keep from now on.
fn free_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port())
}

fn start(dirs: &Dirs, port: u16) -> Result<Running, String> {
    let hub = Arc::new(Hub::new(&dirs.data_dir().join("phones.json")));
    let server = Server::start(port, hub.clone(), Limits::default())
        .map_err(|e| format!("Port {port} cannot be used: {e}"))?;
    let (asks, receive) = flume::unbounded();
    let (watched, tailscale) = (hub.clone(), tailscale_program());
    std::thread::Builder::new()
        .name("phone-tailscale".into())
        .spawn(move || watch_tailscale(watched, tailscale, port, receive))
        .map_err(|e| e.to_string())?;
    Ok(Running { server, hub, asks })
}

/// Starts or stops the server to match the settings, picking and saving a port the first time.
pub fn sync(dirs: &Dirs, settings: &mut Settings, cx: &mut App) {
    if !settings.phone.on {
        if cx.has_global::<Phone>() {
            cx.set_global(Phone::default());
        }
        return;
    }
    let mut error = None;
    if settings.phone.port == 0 {
        match free_port() {
            Ok(port) => {
                settings.phone.port = port;
                if let Err(e) = settings.save_to(dirs) {
                    error = Some(format!("Could not save the phone's port: {e}"));
                }
            }
            Err(e) => error = Some(format!("No free port: {e}")),
        }
    }
    let port = settings.phone.port;
    cx.default_global::<Phone>();
    cx.update_global(|phone: &mut Phone, _| {
        if phone
            .running
            .as_ref()
            .is_some_and(|r| r.server.port() == port)
        {
            return;
        }
        phone.running = None;
        phone.error = error;
        if port == 0 {
            return;
        }
        match start(dirs, port) {
            Ok(running) => phone.running = Some(running),
            Err(e) => phone.error = Some(e),
        }
    });
}

fn running(cx: &App) -> Option<&Running> {
    cx.try_global::<Phone>()?.running.as_ref()
}

/// Why the server is not running although it should.
pub fn error(cx: &App) -> Option<String> {
    cx.try_global::<Phone>()?.error.clone()
}

pub fn status(cx: &App) -> Option<Status> {
    let running = running(cx)?;
    let (route, problem, busy) = {
        let link = running.hub.link();
        (link.route.clone(), link.problem.clone(), link.busy)
    };
    let pairing = running.hub.pairing();
    Some(Status {
        port: running.server.port(),
        route,
        problem,
        busy,
        code: pairing
            .code(Instant::now(), SystemTime::now())
            .map(str::to_string),
        phones: pairing.phones().to_vec(),
    })
}

/// A number and the code's presence: the Settings page draws again when either changes.
pub fn version(cx: &App) -> Option<(u64, bool)> {
    let running = running(cx)?;
    let live = running
        .hub
        .pairing()
        .code(Instant::now(), SystemTime::now())
        .is_some();
    Some((running.hub.changes.load(Ordering::SeqCst), live))
}

fn ask(ask: Ask, cx: &App) {
    if let Some(running) = running(cx) {
        running.hub.link().busy = true;
        running.hub.changed();
        let _ = running.asks.send(ask);
    }
}

/// Asks Tailscale again.
pub fn look(cx: &App) {
    ask(Ask::Look, cx);
}

/// Runs the shown `tailscale serve` command.
pub fn share(https_port: u16, cx: &App) {
    ask(Ask::Share(https_port), cx);
}

/// Shows a new code, or takes it away.
pub fn pairing(on: bool, cx: &App) {
    let Some(running) = running(cx) else { return };
    if on {
        if let Err(e) = running
            .hub
            .pairing()
            .begin(Instant::now(), SystemTime::now())
        {
            running.hub.link().problem = Some(format!("Could not make a code: {e}"));
        }
    } else {
        running.hub.pairing().cancel();
    }
    running.hub.changed();
}

/// Ends a phone's access at once.
pub fn unpair(id: &str, cx: &App) {
    let Some(running) = running(cx) else { return };
    let failed = running.hub.pairing().unpair(id).err();
    if let Some(e) = failed {
        running.hub.link().problem = Some(format!(
            "The phone is unpaired until Kiln closes; saving that failed: {e}"
        ));
    }
    running.hub.changed();
}
