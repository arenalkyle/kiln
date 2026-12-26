//! Looking after Kiln from a phone (ADR-0023). The server runs while `[phone] on` is set, for as
//! long as Kiln runs, whether or not a window is open. Calls to Tailscale stay off the UI thread.

pub mod api;
mod events;
pub mod pair;
pub mod push;
mod redact;
pub mod server;
pub mod tailscale;
#[cfg(test)]
mod web_tests;

use std::net::{Ipv4Addr, TcpListener};
#[cfg(test)]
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
fn look_after(phones: bool, code: bool) -> Duration {
    Duration::from_secs(if phones || code { 10 } else { 60 })
}

/// What Tailscale last said.
#[derive(Default)]
pub struct Link {
    /// Requests are taken only for this address.
    pub route: Option<Route>,
    pub problem: Option<String>,
    /// What went wrong other than in asking Tailscale: saving, a code, switching off.
    pub note: Option<String>,
    pub push: Option<String>,
    pub busy: bool,
}

/// What the server, the watcher of Tailscale and the Settings page share.
pub struct Hub {
    pairing: Arc<Mutex<Pairing>>,
    link: Mutex<Link>,
    changes: AtomicU64,
    /// The way to the app on the UI thread.
    door: api::Door,
    confirms: api::Confirms,
    /// Event streams that are open.
    streams: events::Streams,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Hub {
    #[cfg(test)]
    pub fn new(phones: &Path) -> Self {
        Self::with(
            Arc::new(Mutex::new(Pairing::load(phones))),
            api::Door::default(),
        )
    }

    /// The paired phones outlive a server, so that one file has one writer; so does the way to
    /// the app.
    fn with(pairing: Arc<Mutex<Pairing>>, door: api::Door) -> Self {
        Self {
            pairing,
            link: Mutex::default(),
            changes: AtomicU64::new(0),
            door,
            confirms: api::Confirms::default(),
            streams: Arc::default(),
        }
    }

    /// The address requests are taken for: none unless `tailscale serve` leads here and Funnel
    /// does not.
    pub fn address(&self) -> Option<String> {
        self.link()
            .route
            .as_ref()
            .filter(|r| r.served && r.funnel.is_none())
            .map(|r| r.address.clone())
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

    /// Takes what Tailscale said. Funnel ends a code that is live.
    pub fn found(&self, found: Result<Route, String>, failed: Option<String>) {
        if found.as_ref().is_ok_and(|r| r.funnel.is_some()) {
            self.pairing().cancel();
        }
        {
            let mut link = self.link();
            link.busy = false;
            match found {
                Ok(route) => {
                    link.route = Some(route);
                    link.problem = failed;
                }
                Err(problem) => {
                    link.route = None;
                    link.problem = Some(problem);
                }
            }
        }
        self.changed();
    }
}

enum Ask {
    Look,
    Share(u16),
    /// Phone was switched off: stop sharing, then end.
    Off,
}

fn stop_sharing(hub: &Hub, tailscale: &dyn Tailscale, port: u16) {
    let left = tailscale::unshare(tailscale, port).err();
    hub.link().note = left;
    hub.changed();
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
        match ask {
            Ask::Off => return stop_sharing(&hub, tailscale.as_ref(), port),
            Ask::Share(https_port) => {
                failed = tailscale::share(tailscale.as_ref(), https_port, port).err();
            }
            Ask::Look => {}
        }
        let found = tailscale::route(tailscale.as_ref(), port);
        if found.as_ref().is_ok_and(|r| r.served) {
            failed = None;
        }
        hub.found(found, failed.clone());
        let (phones, code) = {
            let pairing = hub.pairing();
            let code = pairing.code(Instant::now(), SystemTime::now());
            (!pairing.phones().is_empty(), code.is_some())
        };
        ask = match asks.recv_timeout(look_after(phones, code)) {
            Ok(ask) => ask,
            Err(flume::RecvTimeoutError::Timeout) => Ask::Look,
            Err(flume::RecvTimeoutError::Disconnected) => return,
        };
    }
}

struct Running {
    server: Server,
    asks: flume::Sender<Ask>,
}

/// The phone server of this Kiln.
#[derive(Default)]
struct Phone {
    /// The port asked for while Phone is on.
    on: Option<u16>,
    /// That of the server that runs, or of the last one.
    hub: Option<Arc<Hub>>,
    running: Option<Running>,
    error: Option<String>,
    tailscale: Option<Arc<dyn Tailscale>>,
    door: api::Door,
    /// The way to the push services, in place of [`push::network`].
    #[cfg(test)]
    push: Option<Arc<dyn push::Transport>>,
}

impl Global for Phone {}

impl Phone {
    fn sync(&mut self, dirs: &Dirs, settings: &mut Settings, tailscale: Arc<dyn Tailscale>) {
        let door = &self.door;
        let hub = self
            .hub
            .get_or_insert_with(|| {
                let pairing = Pairing::load(&dirs.data_dir().join("phones.json"));
                Arc::new(Hub::with(Arc::new(Mutex::new(pairing)), door.clone()))
            })
            .clone();
        self.tailscale = Some(tailscale);
        if !settings.phone.on {
            self.switch_off();
            return;
        }
        let mut unsaved = None;
        if settings.phone.port == 0 {
            // The port that runs stays, should saving it have failed before.
            let known = self.running.as_ref().map(|r| r.server.port());
            match known.map_or_else(free_port, Ok) {
                Ok(port) => {
                    settings.phone.port = port;
                    if let Err(e) = settings.save_to(dirs) {
                        unsaved = Some(format!("Could not save the phone's port: {e}"));
                    }
                }
                Err(e) => unsaved = Some(format!("No free port: {e}")),
            }
        }
        let port = settings.phone.port;
        self.on = Some(port);
        if self
            .running
            .as_ref()
            .is_none_or(|r| r.server.port() != port)
        {
            self.start(port);
        }
        if unsaved.is_some() {
            let hub = self.hub.as_ref().unwrap_or(&hub);
            hub.link().note = unsaved;
            hub.changed();
        }
    }

    fn start(&mut self, port: u16) {
        self.running = None;
        self.error = None;
        let (Some(last), Some(tailscale)) = (&self.hub, &self.tailscale) else {
            return;
        };
        if port == 0 {
            self.error = Some("No free port.".into());
            return;
        }
        let hub = Arc::new(Hub::with(last.pairing.clone(), self.door.clone()));
        match start(hub.clone(), tailscale.clone(), port) {
            Ok(running) => {
                self.running = Some(running);
                self.hub = Some(hub);
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn switch_off(&mut self) {
        let Some(port) = self.on.take() else { return };
        self.error = None;
        let (Some(hub), Some(tailscale)) = (self.hub.clone(), self.tailscale.clone()) else {
            return;
        };
        {
            let mut link = hub.link();
            link.route = None;
            link.problem = None;
            link.note = None;
            link.push = None;
            link.busy = false;
        }
        hub.pairing().cancel();
        hub.changed();
        match self.running.take() {
            // The watcher does it, after whatever it is running now.
            Some(running) => {
                let _ = running.asks.send(Ask::Off);
            }
            None if port != 0 => {
                std::thread::spawn(move || stop_sharing(&hub, tailscale.as_ref(), port));
            }
            None => {}
        }
    }
}

/// What the Settings page shows.
pub struct Status {
    /// The port the server listens on, when it runs.
    pub port: Option<u16>,
    pub route: Option<Route>,
    pub problem: Option<String>,
    pub note: Option<String>,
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

fn start(hub: Arc<Hub>, tailscale: Arc<dyn Tailscale>, port: u16) -> Result<Running, String> {
    let server = Server::start(port, hub.clone(), Limits::default())
        .map_err(|e| format!("Port {port} cannot be used: {e}"))?;
    let (asks, receive) = flume::unbounded();
    std::thread::Builder::new()
        .name("phone-tailscale".into())
        .spawn(move || watch_tailscale(hub, tailscale, port, receive))
        .map_err(|e| e.to_string())?;
    Ok(Running { server, asks })
}

/// Starts or stops the server to match the settings, picking and saving a port the first time.
pub fn sync(dirs: &Dirs, settings: &mut Settings, cx: &mut App) {
    sync_with(dirs, settings, tailscale_program(), cx);
}

fn sync_with(dirs: &Dirs, settings: &mut Settings, tailscale: Arc<dyn Tailscale>, cx: &mut App) {
    cx.default_global::<Phone>();
    cx.update_global(|phone: &mut Phone, _| phone.sync(dirs, settings, tailscale));
}

/// A real server on a free port, for the tests that drive the app.
#[cfg(test)]
pub(crate) struct TestServer {
    server: server::Server,
    hub: Arc<Hub>,
}

#[cfg(test)]
impl TestServer {
    pub const HOST: &str = "pc.tail.ts.net";

    /// A server that keeps its phones in `dir`, and a code to pair one with.
    pub fn start(dir: &Path, cx: &mut App) -> (Self, String) {
        let pairing = Arc::new(Mutex::new(Pairing::load(&dir.join("phones.json"))));
        let hub = Arc::new(Hub::with(pairing, door(cx)));
        hub.link().route = Some(Route {
            address: format!("https://{}", Self::HOST),
            https_port: 443,
            served: true,
            funnel: None,
        });
        let (now, clock) = (std::time::Instant::now(), std::time::SystemTime::now());
        let code = {
            let mut pairing = hub.pairing();
            pairing.begin(now, clock).expect("a code");
            pairing.code(now, clock).expect("a code").to_string()
        };
        let server =
            server::Server::start(0, hub.clone(), server::Limits::default()).expect("a free port");
        (Self { server, hub }, code)
    }

    pub fn address(&self) -> std::net::SocketAddr {
        self.server.address
    }

    /// A code for one more phone.
    pub fn code(&self) -> String {
        let (now, clock) = (std::time::Instant::now(), std::time::SystemTime::now());
        let mut pairing = self.hub.pairing();
        pairing.begin(now, clock).expect("a code");
        pairing.code(now, clock).expect("a code").to_string()
    }

    /// Where the server leaves its work for the app, for a test that hands it on itself.
    pub fn door(&self) -> api::Door {
        self.hub.door.clone()
    }

    /// As when every phone is unpaired on the computer.
    pub fn unpair(&self) {
        let mut pairing = self.hub.pairing();
        let ids: Vec<String> = pairing.phones().iter().map(|p| p.id.clone()).collect();
        for id in ids {
            pairing.unpair(&id).expect("unpair");
        }
    }

    /// As when `tailscale funnel` is switched on.
    pub fn funnel(&self) {
        if let Some(route) = self.hub.link().route.as_mut() {
            route.funnel = Some("on".into());
        }
    }
}

/// The way to the app that every server of this Kiln uses.
fn door(cx: &mut App) -> api::Door {
    cx.default_global::<Phone>().door.clone()
}

fn hub(cx: &App) -> Option<&Arc<Hub>> {
    cx.try_global::<Phone>()?.hub.as_ref()
}

/// Why the server is not running although it should.
pub fn error(cx: &App) -> Option<String> {
    cx.try_global::<Phone>()?.error.clone()
}

/// Tries the port again after [`error`].
pub fn retry(cx: &mut App) {
    if !cx.has_global::<Phone>() {
        return;
    }
    cx.update_global(|phone: &mut Phone, _| {
        if let (Some(port), None) = (phone.on, &phone.running) {
            phone.start(port);
        }
    });
}

/// Whether the phone server runs and a phone is paired with it.
pub fn paired(cx: &App) -> bool {
    cx.try_global::<Phone>()
        .and_then(|p| p.hub.as_ref().filter(|_| p.running.is_some()))
        .is_some_and(|hub| hub.address().is_some() && !hub.pairing().phones().is_empty())
}

/// Sends `items` to the phones that asked for notifications, off the UI thread. `open` is all
/// that still waits. Nothing is sent while the server does not run.
pub fn notify(items: Vec<push::Item>, open: Vec<String>, cx: &App) {
    let Some(phone) = cx.try_global::<Phone>() else {
        return;
    };
    let (Some(hub), Some(_)) = (&phone.hub, &phone.running) else {
        return;
    };
    let vapid_path = {
        let pairing = hub.pairing();
        if pairing.subscriptions().is_empty() {
            return;
        }
        pairing.vapid_path()
    };
    let via = push::network;
    #[cfg(test)]
    let via = {
        let fake = phone.push.clone();
        move || fake.unwrap_or_else(via)
    };
    let hub = hub.clone();
    let send = move || {
        let vapid = match push::Vapid::load(&vapid_path) {
            Ok(vapid) => vapid,
            Err(e) => {
                hub.link().push = Some(format!("No phone is notified: {e}"));
                hub.changed();
                return;
            }
        };
        let failed = push::deliver(&items, &open, &hub.pairing, &vapid, via().as_ref());
        let note = push::failure_note(&failed, &|id| {
            let pairing = hub.pairing();
            let phone = pairing.phones().iter().find(|p| p.id == id);
            phone.map_or_else(|| "a phone".to_owned(), |p| p.name.clone())
        });
        hub.link().push = note;
        hub.changed();
    };
    // Without a thread nothing is sent, which the next thing that waits tries again.
    let _ = std::thread::Builder::new()
        .name("phone-push".into())
        .spawn(send);
}

/// Sends through `via` from now on.
#[cfg(test)]
pub(crate) fn set_push(via: Arc<dyn push::Transport>, cx: &mut App) {
    cx.default_global::<Phone>();
    cx.update_global(|phone: &mut Phone, _| phone.push = Some(via));
}

/// Has the phone [`test_pair`] paired ask for notifications.
#[cfg(test)]
pub(crate) fn test_subscribe(endpoint: &str, cx: &App) {
    let hub = hub(cx).expect("Phone is on");
    let to = push::Subscription::from_browser(&push::tests::browser(endpoint)).expect("address");
    let mut pairing = hub.pairing();
    let id = pairing.phones()[0].id.clone();
    pairing.subscribe(&id, to).expect("saved");
}

/// Switches Phone on and pairs a phone, as a test of the app needs it.
#[cfg(test)]
pub(crate) fn test_pair(dirs: &Dirs, settings: &mut Settings, cx: &mut App) {
    if settings.phone.port == 0 {
        settings.phone.port = free_port().expect("a free port");
    }
    let port = settings.phone.port;
    let serve = format!(
        r#"{{"Web":{{"pc.tail.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{port}"}}}}}}}}}}"#
    );
    let fake = Arc::new(tailscale::fake::Fake::new(&serve));
    sync_with(dirs, settings, fake, cx);
    let hub = hub(cx).expect("Phone is on").clone();
    let (now, clock) = (Instant::now(), SystemTime::now());
    let mut pairing = hub.pairing();
    pairing.begin(now, clock).expect("a code");
    let code = pairing.code(now, clock).expect("a code").to_string();
    pairing
        .redeem(&code, "Pixel", None, now, clock)
        .expect("paired");
}

pub fn status(cx: &App) -> Option<Status> {
    let phone = cx.try_global::<Phone>()?;
    let hub = phone.hub.as_ref()?;
    let (route, problem, note, busy) = {
        let link = hub.link();
        (
            link.route.clone(),
            link.problem.clone(),
            link.note.clone().or_else(|| link.push.clone()),
            link.busy,
        )
    };
    let pairing = hub.pairing();
    Some(Status {
        port: phone.running.as_ref().map(|r| r.server.port()),
        route,
        problem,
        note: note.or_else(|| pairing.problem().map(str::to_string)),
        busy,
        code: pairing
            .code(Instant::now(), SystemTime::now())
            .map(str::to_string),
        phones: pairing.phones().to_vec(),
    })
}

/// Which server, a number and the code's presence: the Settings page draws again when one changes.
pub fn version(cx: &App) -> Option<(usize, u64, bool)> {
    let hub = hub(cx)?;
    let live = hub
        .pairing()
        .code(Instant::now(), SystemTime::now())
        .is_some();
    let which = Arc::as_ptr(hub) as usize;
    Some((which, hub.changes.load(Ordering::SeqCst), live))
}

fn ask(ask: Ask, cx: &App) {
    let Some(phone) = cx.try_global::<Phone>() else {
        return;
    };
    if let (Some(running), Some(hub)) = (&phone.running, &phone.hub) {
        hub.link().busy = true;
        hub.changed();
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

/// Shows a new code, or takes it away. A code is made only while the server is shared and
/// Funnel does not lead to it.
pub fn pairing(on: bool, cx: &App) {
    let Some(hub) = hub(cx) else { return };
    let shared = hub
        .link()
        .route
        .as_ref()
        .is_some_and(|r| r.served && r.funnel.is_none());
    let making = on && shared;
    let failed = if making {
        hub.pairing()
            .begin(Instant::now(), SystemTime::now())
            .err()
            .map(|e| format!("Could not make a code: {e}"))
    } else {
        hub.pairing().cancel();
        None
    };
    let made = making && failed.is_none();
    hub.link().note = failed;
    hub.changed();
    if made {
        ask(Ask::Look, cx);
    }
}

/// Ends a phone's access at once.
pub fn unpair(id: &str, cx: &App) {
    let Some(hub) = hub(cx) else { return };
    let failed = hub.pairing().unpair(id).err();
    hub.link().note =
        failed.map(|e| format!("The phone is unpaired until Kiln closes; saving that failed: {e}"));
    hub.changed();
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::tailscale::fake::Fake;
    use super::*;

    /// Waits for the thread that talks to Tailscale.
    fn until(cx: &mut TestAppContext, done: impl Fn(&App) -> bool) {
        let start = Instant::now();
        while !cx.update(|cx| done(cx)) {
            assert!(start.elapsed() < Duration::from_secs(10), "did not happen");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn sync_on(on: bool, dirs: &Dirs, s: &mut Settings, t: &Arc<Fake>, cx: &mut TestAppContext) {
        s.phone.on = on;
        cx.update(|cx| sync_with(dirs, s, t.clone(), cx));
    }

    #[gpui::test]
    fn switching_on_and_off_shares_no_more_than_kiln_put_there(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::new(dir.path().join("config"), dir.path().join("data"));
        let mut settings = Settings::default();
        let port = free_port().unwrap();
        settings.phone.port = port;
        let fake = Arc::new(Fake::new(&format!(
            r#"{{"Web":{{"pc.tail.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{port}"}}}}}}}}}}"#
        )));
        let off = |fake: &Fake| fake.ran.lock().unwrap().iter().any(|c| c.ends_with(" off"));
        sync_on(false, &dirs, &mut settings, &fake, cx);
        assert!(fake.ran.lock().unwrap().is_empty());
        sync_on(true, &dirs, &mut settings, &fake, cx);
        until(cx, |cx| status(cx).unwrap().route.is_some());
        cx.update(|cx| pairing(true, cx));
        assert!(cx.update(|cx| status(cx).unwrap().code.is_some()));
        sync_on(false, &dirs, &mut settings, &fake, cx);
        until(cx, |_| off(&fake));
        let status = cx.update(|cx| status(cx).unwrap());
        assert!(status.port.is_none() && status.code.is_none() && status.note.is_none());
        assert!(TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok());
    }

    #[gpui::test]
    fn a_taken_port_can_be_tried_again_and_phones_stay_listed(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let dirs = Dirs::new(dir.path().join("config"), data.clone());
        let phones = data.join("phones.json");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(
            &phones,
            r#"{"version":1,"phones":[{"id":"a","name":"p","token_hash":"h","paired_at":1,"last_seen":1}]}"#,
        )
        .unwrap();
        let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut settings = Settings::default();
        settings.phone.port = taken.local_addr().unwrap().port();
        let fake = Arc::new(Fake::new("{}"));
        sync_on(true, &dirs, &mut settings, &fake, cx);
        assert!(cx.update(|cx| error(cx).is_some()));
        assert_eq!(cx.update(|cx| status(cx).unwrap().phones.len()), 1);
        drop(taken);
        cx.update(retry);
        assert!(cx.update(|cx| error(cx).is_none() && status(cx).unwrap().port.is_some()));
        sync_on(false, &dirs, &mut settings, &fake, cx);
        cx.update(|cx| unpair("a", cx));
        assert!(cx.update(|cx| status(cx).unwrap().phones.is_empty()));
        assert!(Pairing::load(&phones).phones().is_empty());
    }

    #[gpui::test]
    fn a_phone_is_reachable_only_while_tailscale_leads_here(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let dirs = Dirs::new(dir.path().join("config"), data.clone());
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(
            data.join("phones.json"),
            r#"{"version":1,"phones":[{"id":"a","name":"p","token_hash":"h","paired_at":1,"last_seen":1}]}"#,
        )
        .unwrap();
        let mut settings = Settings::default();
        let port = free_port().unwrap();
        settings.phone.port = port;
        let fake = Arc::new(Fake::new(&format!(
            r#"{{"Web":{{"pc.tail.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{port}"}}}}}}}}}}"#
        )));
        sync_on(true, &dirs, &mut settings, &fake, cx);
        until(cx, |cx| status(cx).unwrap().route.is_some());
        assert!(cx.update(|cx| paired(cx)));
        let served = cx.update(|cx| hub(cx).unwrap().clone());
        let route = served.link().route.clone().unwrap();
        let funnel = Route {
            funnel: Some("on".into()),
            ..route.clone()
        };
        served.found(Ok(funnel), None);
        assert!(!cx.update(|cx| paired(cx)));
        let unserved = Route {
            served: false,
            ..route
        };
        served.found(Ok(unserved), None);
        assert!(!cx.update(|cx| paired(cx)));
        sync_on(false, &dirs, &mut settings, &fake, cx);
    }

    #[gpui::test]
    fn the_key_is_read_by_the_sender_and_a_damaged_one_is_said(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let dirs = Dirs::new(dir.path().join("config"), data.clone());
        let mut settings = Settings::default();
        settings.phone.on = true;
        cx.update(|cx| test_pair(&dirs, &mut settings, cx));
        cx.update(|cx| test_subscribe("https://push.example.net/a", cx));
        let key = data.join("push.json");
        std::fs::write(&key, "x").unwrap();
        cx.update(|cx| notify(vec![push::Item::of_ghost("TIX-9")], Vec::new(), cx));
        until(cx, |cx| {
            let note = status(cx).unwrap().note;
            note.is_some_and(|n| n.contains("push.json cannot be read"))
        });
        assert_eq!(std::fs::read_to_string(&key).unwrap(), "x");
    }

    #[gpui::test]
    fn a_code_made_has_tailscale_looked_at_without_waiting(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::new(dir.path().join("config"), dir.path().join("data"));
        let mut settings = Settings::default();
        let port = free_port().unwrap();
        settings.phone.port = port;
        let fake = Arc::new(Fake::new(&format!(
            r#"{{"Web":{{"pc.tail.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:{port}"}}}}}}}}}}"#
        )));
        sync_on(true, &dirs, &mut settings, &fake, cx);
        until(cx, |cx| status(cx).unwrap().route.is_some());
        let before = fake.ran.lock().unwrap().len();
        cx.update(|cx| pairing(true, cx));
        until(cx, |_| fake.ran.lock().unwrap().len() > before);
        sync_on(false, &dirs, &mut settings, &fake, cx);
    }

    #[gpui::test]
    fn a_key_that_reads_again_clears_what_was_said_about_it(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let dirs = Dirs::new(dir.path().join("config"), data.clone());
        let mut settings = Settings::default();
        settings.phone.on = true;
        cx.update(|cx| test_pair(&dirs, &mut settings, cx));
        cx.update(|cx| test_subscribe("https://push.example.net/a", cx));
        let key = data.join("push.json");
        std::fs::write(&key, "x").unwrap();
        let send = |cx: &mut TestAppContext| {
            cx.update(|cx| notify(vec![push::Item::of_ghost("TIX-9")], Vec::new(), cx));
        };
        send(cx);
        until(cx, |cx| status(cx).unwrap().note.is_some());
        std::fs::remove_file(&key).unwrap();
        cx.update(|cx| set_push(push::tests::Fake::new(201), cx));
        send(cx);
        until(cx, |cx| status(cx).unwrap().note.is_none());
    }

    #[gpui::test]
    fn a_phone_that_was_not_reached_is_named(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let dirs = Dirs::new(dir.path().join("config"), data);
        let mut settings = Settings::default();
        settings.phone.on = true;
        cx.update(|cx| test_pair(&dirs, &mut settings, cx));
        cx.update(|cx| test_subscribe("https://push.example.net/a", cx));
        cx.update(|cx| set_push(push::tests::Fake::new(500), cx));
        cx.update(|cx| notify(vec![push::Item::of_ghost("TIX-9")], Vec::new(), cx));
        until(cx, |cx| {
            status(cx).unwrap().note.as_deref()
                == Some("Could not notify Pixel: the push service answered 500.")
        });
    }

    #[test]
    fn the_link_is_looked_at_often_while_a_phone_can_use_it() {
        assert_eq!(look_after(false, false), Duration::from_secs(60));
        assert_eq!(look_after(true, false), Duration::from_secs(10));
        assert_eq!(look_after(false, true), Duration::from_secs(10));
    }
}
