//! Desktop notifications: the platform's own, shown off the UI thread. The app reaches it
//! through the [`Desktop`] global, which only a real run sets, so tests and smoke runs cannot
//! show one. Clicking a notification sends its terminal back where the platform reports clicks
//! (Windows, Linux); on macOS the click only brings Kiln forward.

use gpui::Global;
use kiln_core::terminal::TerminalId;

/// The identity Windows files the toasts under: the installer registers it and puts it on the
/// Start menu shortcut (`packaging/windows/kiln.iss`).
#[cfg(windows)]
pub const WINDOWS_APP_ID: &str = "dev.kiln.app";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The terminal it is about; `None` for one about Kiln as a whole.
    pub terminal: Option<TerminalId>,
    pub title: String,
    pub body: String,
    /// Kiln plays its own sound: the notification makes none.
    pub silent: bool,
}

pub trait Notifier: Send + Sync {
    /// Shows `notice` without blocking; a click sends its terminal to `clicked`.
    fn show(&self, notice: Notice, clicked: flume::Sender<Option<TerminalId>>);
}

/// The notifier of this run.
pub struct Desktop(pub std::sync::Arc<dyn Notifier>);

impl Global for Desktop {}

/// The operating system's notifications. A failure to show one is only logged.
pub struct OsNotifier;

impl Notifier for OsNotifier {
    fn show(&self, notice: Notice, clicked: flume::Sender<Option<TerminalId>>) {
        let spawned = std::thread::Builder::new()
            .name("notify".into())
            .spawn(move || {
                if let Err(e) = show_now(&notice, clicked) {
                    eprintln!("kiln: could not show a notification: {e}");
                }
            });
        if let Err(e) = spawned {
            eprintln!("kiln: could not show a notification: {e}");
        }
    }
}

/// At `let _ = clicked.send(terminal);`: Nobody listening means Kiln is quitting.
#[cfg(windows)]
fn show_now(notice: &Notice, clicked: flume::Sender<Option<TerminalId>>) -> Result<(), String> {
    let terminal = notice.terminal;
    let mut toast = tauri_winrt_notification::Toast::new(WINDOWS_APP_ID);
    if notice.silent {
        toast = toast.sound(None);
    }
    toast
        .title(&notice.title)
        .text1(&notice.body)
        .on_activated(move |_| {
            let _ = clicked.send(terminal);
            Ok(())
        })
        .show()
        .map_err(|e| e.to_string())
}

/// Waits, on its own thread, until the notification is clicked or closed.
///
/// At `.action("default", "Open")`: The action a click on the notification itself invokes.
#[cfg(all(unix, not(target_os = "macos")))]
fn show_now(notice: &Notice, clicked: flume::Sender<Option<TerminalId>>) -> Result<(), String> {
    let mut toast = notify_rust::Notification::new();
    if notice.silent {
        toast.hint(notify_rust::Hint::SuppressSound(true));
    }
    let handle = toast
        .appname("Kiln")
        .summary(&notice.title)
        .body(&notice.body)
        .icon(crate::ui::APP_ID)
        .hint(notify_rust::Hint::DesktopEntry(crate::ui::APP_ID.into()))
        .action("default", "Open")
        .show()
        .map_err(|e| e.to_string())?;
    handle.wait_for_action(|action| {
        if action == "default" {
            let _ = clicked.send(notice.terminal);
        }
    });
    Ok(())
}

/// At `let _ = …`: No sound name is set, so it is silent either way. Files it under Kiln's bundle,
/// so a click opens Kiln. Fails outside the installed app (and on every call but the first): the
/// notification still shows.
#[cfg(target_os = "macos")]
fn show_now(notice: &Notice, _clicked: flume::Sender<Option<TerminalId>>) -> Result<(), String> {
    let _ = notify_rust::set_application("dev.kiln.app");
    notify_rust::Notification::new()
        .summary(&notice.title)
        .body(&notice.body)
        .show()
        .map(drop)
        .map_err(|e| e.to_string())
}
