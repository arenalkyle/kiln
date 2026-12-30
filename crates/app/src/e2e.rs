//! Headless end-to-end tests: the real `AppView` in GPUI's `HeadlessAppContext` (no window is
//! shown), driven by keystrokes and view methods, with screenshots compared to baselines.
//!
//! What GPUI 0.3.0 offers per OS:
//! - macOS (Metal) and Linux (wgpu): screenshots are compared with `crates/app/e2e/<os>/`.
//! - Windows: no headless renderer in `gpui_platform`. The wgpu one is used when the machine
//!   has Vulkan or GL, only to write PNGs; its output depends on the GPU, so nothing is compared.
//!
//! Views whose baselines are not committed yet are only written (`e2e/shots.rs`).
//!
//! PNGs of the last run are in `target/e2e/out/`. `KILN_E2E_BLESS=1` writes the baselines
//! (refused when `CI` is set). `--smoke` stays: it is the only check of real windows.

use std::cell::{OnceCell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AppContext, Entity, Focusable, HeadlessAppContext, Keystroke,
    PlatformTextSystem, px, size,
};
use gpui_component::{Root, Theme, ThemeMode};
use image::RgbaImage;
use kiln_core::terminal::{ShellSpec, SpawnSpec, default_shell};
use kiln_core::ticket::{Priority, Ticket};
use kiln_core::{Dirs, Settings, Workspace};

use crate::app::{AppView, ScreenKind};

mod account_jobs;
mod account_removal;
mod account_shells;
mod accounts;
mod background;
mod bar;
mod card_text;
mod cards;
mod checks;
mod clipboard;
mod closing;
mod diff_wrap;
mod drop;
mod files;
mod find;
mod fold;
mod fresh;
mod ghosts;
mod graph;
mod keys;
mod live_card;
mod maximise;
mod no_comments;
mod notify;
mod page_shots;
mod panels;
mod phone;
mod plan;
mod processes;
mod restore;
mod retro;
mod scroll;
mod search;
mod sessions;
mod settings;
mod settings_beside;
mod settings_live;
mod settings_new;
mod shortcuts;
mod shots;
mod split_diff;
mod start_box;
mod status_bar;
mod ticket_repo;
mod ticket_usage;
mod timeline;
mod todo;
mod top_bar;
mod waiting;
mod warnings;

/// The shell of the e2e terminals: no profile, so that no screenshot shows who or where the
/// tests ran.
///
/// At `ShellSpec`: Not `sh`: Ubuntu's is dash, which has no Tab completion.
pub(crate) fn neutral_shell() -> ShellSpec {
    if cfg!(windows) {
        let mut shell = default_shell();
        shell.args = match shell.program.as_str() {
            "cmd.exe" => vec!["/d".into()],
            _ => vec!["-NoLogo".into(), "-NoProfile".into()],
        };
        shell
    } else if cfg!(target_os = "linux") {
        ShellSpec {
            program: "/bin/bash".into(),
            args: vec!["--noprofile".into(), "--norc".into(), "-i".into()],
        }
    } else {
        ShellSpec {
            program: "/bin/sh".into(),
            args: vec!["-i".into()],
        }
    }
}

/// Fixed prompt, user, host and home for everything a test's terminal runs.
///
/// At `spec.args.insert(0, …`: A Session's shell has its launch line typed into it. A line editor
/// that missed the view's size wraps that line at the spawn width and overwrites part of it, which
/// changes the screenshot. Without one the terminal wraps the echo itself.
pub(crate) fn neutral_spawn(spec: &mut SpawnSpec) {
    if spec.program.is_none() {
        let shell = neutral_shell();
        (spec.program, spec.args) = (Some(shell.program), shell.args);
    }
    if cfg!(unix) {
        if spec.env.iter().any(|(k, _)| k == "KILN_SESSION") {
            spec.args.insert(0, "--noediting".to_owned());
        }
        let vars = [
            ("PS1", "$ "),
            ("ENV", ""),
            ("USER", "kiln"),
            ("LOGNAME", "kiln"),
            ("HOSTNAME", "kiln"),
            ("HOME", "/tmp/kiln-shots"),
            ("BASH_SILENCE_DEPRECATION_WARNING", "1"),
        ];
        spec.env
            .extend(vars.map(|(k, v)| (k.to_owned(), v.to_owned())));
    }
}

/// Real time a condition may take (watcher threads and shells are real).
/// How long one wait may take. A shell and an agent that start in a second on an idle machine
/// take tens of seconds beside other builds and test runs; nextest kills a test at 90 s.
const TIMEOUT: Duration = Duration::from_secs(60);
/// [`Harness::limit`] of the tests that `.config/nextest.toml` lets run for longer.
const LOADED_TIMEOUT: Duration = Duration::from_secs(240);

#[cfg(target_os = "macos")]
fn text_system() -> Arc<dyn PlatformTextSystem> {
    Arc::new(gpui_platform_apple::AppleTextSystem::new())
}

#[cfg(target_os = "linux")]
fn text_system() -> Arc<dyn PlatformTextSystem> {
    gpui_platform::current_platform(true).text_system()
}

#[cfg(windows)]
fn text_system() -> Arc<dyn PlatformTextSystem> {
    Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new("Segoe UI"))
}

/// The renderer for screenshots; `None` only on a Windows machine without Vulkan or GL.
fn renderer() -> anyhow::Result<Option<Box<dyn gpui::PlatformHeadlessRenderer>>> {
    #[cfg(windows)]
    {
        Ok(gpui_renderer_wgpu::WgpuHeadlessRenderer::new()
            .map(|r| Box::new(r) as Box<dyn gpui::PlatformHeadlessRenderer>)
            .ok())
    }
    #[cfg(not(windows))]
    {
        gpui_platform::current_headless_renderer()
    }
}

struct Harness {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    view: Entity<AppView>,
    dirs: Dirs,
    /// Relative to the package dir (the tests' working dir), so that paths shown in the UI are
    /// the same on every machine.
    root: PathBuf,
    /// See [`Harness::neutral`].
    neutral: OnceCell<PathBuf>,
    /// Screenshot mismatches, reported by [`Harness::finish`] so that one run writes every PNG.
    mismatches: Vec<String>,
    /// How long one wait may take.
    limit: Duration,
    _name_lock: fs::File,
}

fn lock_name(name: &str) -> fs::File {
    let dir = Path::new("../../target/e2e");
    fs::create_dir_all(dir).expect("e2e dir");
    let file = fs::File::create(dir.join(format!("{name}.lock"))).expect("lock file");
    if let Err(e) = file.try_lock() {
        panic!(
            "the e2e folder name {name:?} is in use: two tests must not share a Harness name ({e})"
        );
    }
    file
}

/// Makes `folder` a repository of its own that ignores all it holds, as the ignored `target/` of
/// the checkout did, so that no Session in it snapshots the checkout.
fn own_repository(folder: &Path) {
    shots::git(folder, &["init", "-q", "-b", "main", "--template="]);
    let info = folder.join(".git/info");
    fs::create_dir_all(&info).expect("git info folder");
    fs::write(info.join("exclude"), "*\n").expect("git exclude");
    shots::git(folder, &["commit", "-q", "--allow-empty", "-m", "init"]);
}

#[test]
#[should_panic(expected = "two tests must not share a Harness name")]
fn a_second_harness_with_one_name_fails() {
    let _first = lock_name("name-lock");
    lock_name("name-lock");
}

impl Harness {
    fn new(name: &str) -> Self {
        Self::sized(name, 1000.0)
    }

    /// At `cx.update(|cx| cx.set_reduce_motion(true));`: Screenshots show end states, never an
    /// animation in flight.
    fn sized(name: &str, width: f32) -> Self {
        Self::sized_with(name, width, None)
    }

    /// `sized`, with `edit` applied to the temp Settings before the app starts.
    fn sized_with(name: &str, width: f32, edit: Option<fn(&mut Settings)>) -> Self {
        Self::build(name, width, edit, false)
    }

    /// With absolute Dirs: for a test that runs git in another folder, which would read a
    /// relative worktree path from there.
    fn absolute(name: &str) -> Self {
        Self::build(name, 1000.0, None, true)
    }

    fn build(name: &str, width: f32, edit: Option<fn(&mut Settings)>, absolute: bool) -> Self {
        let name_lock = lock_name(name);
        let root = PathBuf::from("../../target/e2e").join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("scratch dir");
        own_repository(&root);
        let base = match absolute {
            true => std::path::absolute(&root).expect("absolute root"),
            false => root.clone(),
        };
        let dirs = Dirs::new(base.join("config"), base.join("data"));
        if let Some(edit) = edit {
            let mut settings = Settings::load_from(&dirs).expect("settings");
            edit(&mut settings);
            settings.save_to(&dirs).expect("settings");
        }

        let mut cx = HeadlessAppContext::with_platform(
            text_system(),
            Arc::new(crate::assets::Assets),
            renderer,
        );
        cx.allow_parking();
        cx.update(crate::init_app);
        cx.update(|cx| cx.set_reduce_motion(true));
        let slot = Rc::new(RefCell::new(None));
        let (out, app_dirs) = (slot.clone(), dirs.clone());
        let window = cx
            .open_window(size(px(width), px(700.0)), move |window, cx| {
                Theme::change(ThemeMode::Dark, Some(window), cx);
                let view = cx.new(|cx| AppView::new(app_dirs, window, cx));
                *out.borrow_mut() = Some(view.clone());
                cx.new(|cx| Root::new(view, window, cx))
            })
            .expect("headless window");
        let view = slot.borrow_mut().take().expect("root view");
        let mut this = Self {
            cx,
            window: window.into(),
            view,
            dirs,
            root,
            neutral: OnceCell::new(),
            mismatches: Vec::new(),
            limit: TIMEOUT,
            _name_lock: name_lock,
        };
        this.settle();
        this
    }

    /// A folder for what a terminal shows (its folder, the paths typed into it): the same on
    /// every machine of one OS and without the user's name, unlike [`Harness::root`].
    fn neutral(&self) -> &Path {
        self.neutral.get_or_init(|| {
            let name = self.root.file_name().expect("a name").to_string_lossy();
            shots::fixture(&format!("{name}-terminal"))
        })
    }

    fn update<R>(&mut self, f: impl FnOnce(&mut gpui::Window, &mut App) -> R) -> R {
        self.cx
            .update_window(self.window, |_, window, cx| f(window, cx))
            .expect("window is open")
    }

    /// Runs due tasks and draws a frame.
    fn settle(&mut self) {
        self.cx.run_until_parked();
        self.update(|window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    fn wait_for(&mut self, what: &str, ok: impl FnMut(&mut Self) -> bool) {
        self.wait_for_or(what, ok, String::new);
    }

    /// [`Self::wait_for`], with what to say beside `what` when the time is up.
    ///
    /// At `eprintln!("e2e: {what} after {:?}", …`: Shown for a test that fails or is killed: where
    /// its time went.
    fn wait_for_or(
        &mut self,
        what: &str,
        mut ok: impl FnMut(&mut Self) -> bool,
        detail: impl Fn() -> String,
    ) {
        let start = Instant::now();
        let end = start + self.limit;
        let mut last = start;
        loop {
            self.settle();
            if ok(self) {
                eprintln!("e2e: {what} after {:?}", start.elapsed());
                return;
            }
            assert!(
                Instant::now() < end,
                "timed out waiting for {what}{}",
                detail()
            );
            // Never slower than real time, which a loaded machine's loop would otherwise be.
            let now = Instant::now();
            self.cx
                .advance_clock(now.duration_since(last).max(Duration::from_millis(50)));
            last = now;
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn press(&mut self, key: &'static str) {
        let key = Keystroke::parse(key).expect("keystroke");
        self.update(|window, cx| window.dispatch_keystroke(key, cx));
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let key = Keystroke {
                key: if c == ' ' {
                    "space".to_owned()
                } else {
                    c.to_string()
                },
                key_char: Some(c.to_string()),
                ..Default::default()
            };
            self.update(|window, cx| window.dispatch_keystroke(key, cx));
        }
        self.settle();
    }

    fn screen(&mut self) -> ScreenKind {
        self.view.clone().read_with(&self.cx, |v, _| v.screen())
    }

    /// First run to the main screen over a new Workspace. No terminal is started.
    fn open_workspace(&mut self) -> Workspace {
        let folder = self.root.join("ws");
        fs::create_dir_all(&folder).expect("workspace folder");
        own_repository(&folder);
        let ws = Workspace::init(&folder, "kiln").expect("init Workspace");
        let (view, opened) = (self.view.clone(), ws.clone());
        self.update(|window, cx| {
            view.update(cx, |v, cx| v.workspace_opened(opened, window, cx));
        });
        self.settle();
        let area = self
            .view
            .read_with(&self.cx, |v, _| v.terminals().cloned())
            .expect("terminal area");
        assert_eq!(area.read_with(&self.cx, |a, _| a.summary().terminals), 0);
        ws
    }

    /// Switches Tickets on (off by default), through the Settings screen.
    fn enable_tickets(&mut self) {
        let view = self.view.clone();
        self.update(|window, cx| {
            view.update(cx, |v, cx| v.open_settings(window, cx));
        });
        let settings = self
            .view
            .read_with(&self.cx, |v, _| v.settings_view().cloned())
            .expect("settings view");
        self.cx.update(|cx| {
            settings.update(cx, |s, cx| {
                s.set_tickets_enabled(true, cx);
                s.save(cx);
            });
        });
        self.close_settings();
        self.wait_for("the main screen", |h| h.screen() == ScreenKind::Main);
    }

    /// Closes Settings, which Save keeps open.
    fn close_settings(&mut self) {
        self.settle();
        let page = self
            .view
            .read_with(&self.cx, |v, _| v.settings_view().cloned());
        if let Some(page) = page {
            self.update(|window, cx| page.update(cx, |p, cx| p.request_close(window, cx)));
        }
    }

    /// Focuses the root view, as a click on the header would: app-wide key bindings apply only
    /// while something inside it has focus.
    fn focus_app(&mut self) {
        let view = self.view.clone();
        self.update(|window, cx| {
            let focus = view.focus_handle(cx);
            window.focus(&focus, cx);
        });
        self.settle();
    }

    /// Writes `target/e2e/out/<name>.png` and, off Windows, compares it with the baseline.
    fn screenshot(&mut self, name: &str) {
        self.capture(name, false);
    }

    /// [`Harness::screenshot`] for a view whose baseline may not be committed yet: without one
    /// the PNG is only written, for review. Once it is there it is compared like any other.
    fn screenshot_pending(&mut self, name: &str) {
        self.capture(name, true);
    }

    /// At `self.cx.advance_clock(Duration::from_secs(2));`: Let transitions finish.
    fn capture(&mut self, name: &str, pending: bool) {
        self.update(|window, cx| {
            window.blur(cx);
            window.refresh();
        });
        self.cx.advance_clock(Duration::from_secs(2));
        self.settle();
        let first = match self.cx.capture_screenshot(self.window) {
            Ok(image) => image,
            Err(e) if cfg!(windows) => {
                println!("screenshot {name} skipped: {e:#}");
                return;
            }
            Err(e) => panic!("screenshot {name}: {e:#}"),
        };
        self.settle();
        let second = self.cx.capture_screenshot(self.window).expect("screenshot");
        if first != second {
            let (mut min, mut max) = ((u32::MAX, u32::MAX), (0, 0));
            for (x, y, p) in first.enumerate_pixels() {
                if second.get_pixel_checked(x, y) != Some(p) {
                    min = (min.0.min(x), min.1.min(y));
                    max = (max.0.max(x), max.1.max(y));
                }
            }
            let out = PathBuf::from("../../target/e2e/out");
            let _ = fs::create_dir_all(&out);
            let _ = first.save(out.join(format!("{name}-first.png")));
            let _ = second.save(out.join(format!("{name}-second.png")));
            panic!("{name}: two captures of one frame differ, within {min:?}..{max:?}");
        }
        self.mismatches
            .extend(check_image(name, &first, pending).err());
    }

    /// Every test that takes screenshots ends with this.
    fn finish(self) {
        assert!(self.mismatches.is_empty(), "{}", self.mismatches.join("\n"));
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let view = self.view.clone();
        if let Some(area) = view.read_with(&self.cx, |v, _| v.terminals().cloned()) {
            self.cx
                .update(|cx| area.update(cx, |a, cx| a.close_all(cx)));
        }
    }
}

/// Mesa's software renderer rounds differently from one CPU to the next, by up to 2 of 255.
const ROUNDING: u8 = 2;

fn same_colour(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= ROUNDING)
}

#[test]
fn only_rounding_counts_as_the_same_colour() {
    let base = [20, 128, 250, 255];
    assert!(same_colour(base, [22, 126, 251, 255]));
    for channel in 0..4 {
        let mut other = base;
        other[channel] -= ROUNDING + 1;
        assert!(!same_colour(base, other), "channel {channel}");
    }
}

fn check_image(name: &str, image: &RgbaImage, pending: bool) -> Result<(), String> {
    let file = format!("{name}.png");
    let out = Path::new("../../target/e2e/out");
    fs::create_dir_all(out).expect("output dir");
    image.save(out.join(&file)).expect("save screenshot");
    if cfg!(windows) {
        return Ok(());
    }
    let dir = Path::new("e2e").join(std::env::consts::OS);
    let baseline = dir.join(&file);
    if std::env::var_os("KILN_E2E_BLESS").is_some() {
        assert!(
            std::env::var_os("CI").is_none(),
            "baselines are never written in CI"
        );
        fs::create_dir_all(&dir).expect("baseline dir");
        image.save(&baseline).expect("save baseline");
        return Ok(());
    }
    if pending && !baseline.exists() {
        println!(
            "no baseline {} yet; review target/e2e/out/{file}",
            baseline.display()
        );
        return Ok(());
    }
    let expected = image::open(&baseline)
        .map_err(|e| {
            format!(
                "no baseline {} ({e}); review target/e2e/out/{file} and add it",
                baseline.display()
            )
        })?
        .to_rgba8();
    if expected.dimensions() != image.dimensions() {
        return Err(format!("{name}: size differs from {}", baseline.display()));
    }
    let differing = expected
        .pixels()
        .zip(image.pixels())
        .filter(|(a, b)| !same_colour(a.0, b.0))
        .count();
    if differing != 0 {
        return Err(format!(
            "{name}: {differing} pixels differ from {}; see target/e2e/out/{file}",
            baseline.display()
        ));
    }
    Ok(())
}

#[test]
fn first_run_to_main_screen() {
    let mut h = Harness::new("first-run");
    assert_eq!(h.screen(), ScreenKind::FirstRun);
    h.screenshot("first-run");

    let ws = h.open_workspace();
    assert_eq!(h.screen(), ScreenKind::Main);
    let saved = Settings::load_from(&h.dirs).expect("settings");
    assert_eq!(saved.workspace_path.as_deref(), Some(ws.root()));
    h.screenshot("main-empty");
    h.finish();
}

#[test]
fn settings_open_by_keystroke_and_save() {
    let mut h = Harness::new("settings");
    h.open_workspace();
    h.focus_app();
    h.press(crate::SETTINGS_KEY);
    assert_eq!(h.screen(), ScreenKind::Settings);
    h.screenshot("settings");

    let settings = h
        .view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");
    h.update(|window, cx| {
        settings.update(cx, |s, cx| {
            s.set_agent_command("my-agent --fast", window, cx);
            s.save(cx);
        });
    });
    h.close_settings();
    h.wait_for("the main screen", |h| h.screen() == ScreenKind::Main);
    let saved = Settings::load_from(&h.dirs).expect("settings");
    assert_eq!(saved.agent_command, "my-agent --fast");
    h.finish();
}

#[test]
fn quick_create_a_ticket_by_typing() {
    let mut h = Harness::new("quick-create");
    let ws = h.open_workspace();
    h.enable_tickets();
    let sidebar = h
        .view
        .read_with(&h.cx, |v, _| v.sidebar().cloned())
        .expect("sidebar");
    h.wait_for("the sidebar to load", |h| {
        sidebar.read_with(&h.cx, |s, _| s.loaded())
    });
    let new_ticket = if cfg!(target_os = "macos") {
        "cmd-n"
    } else {
        "ctrl-shift-n"
    };
    h.focus_app();
    h.press(new_ticket);
    h.type_text("Fix login #auth !high");
    h.press("enter");
    h.wait_for("the new row", |h| {
        sidebar.read_with(&h.cx, |s, _| s.groups().todo.len() == 1)
    });
    let id = sidebar
        .read_with(&h.cx, |s, _| s.selected().map(str::to_owned))
        .expect("the new ticket is selected");
    let ticket = Ticket::read(&ws.tickets_dir().join(format!("{id}.md"))).expect("ticket file");
    assert_eq!(ticket.title, "Fix login");
    assert_eq!(ticket.labels, ["auth"]);
    assert_eq!(ticket.priority, Some(Priority::High));
    h.screenshot("quick-create");
    h.finish();
}

#[test]
fn browser_button_follows_the_pages_of_the_browser() {
    use kiln_core::cdp::fake::FakeBrowser;
    use kiln_core::terminal::TerminalId;

    let mut h = Harness::new("browser-button");
    h.open_workspace();
    let area = h
        .view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminal area");
    let fake = FakeBrowser::start().expect("fake browser");
    let id = TerminalId(1);
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.test_watch_browser(id, fake.endpoint.clone(), cx)
        });
    });
    let shown = |h: &mut Harness| area.read_with(&h.cx, |a, _| a.has_browser(id));
    assert!(fake.until("Target.setDiscoverTargets").is_some());
    fake.open_page("a", "about:blank");
    assert!(!shown(&mut h));
    fake.open_page("b", "http://localhost/");
    h.wait_for("the button", shown);
    fake.close_page("b");
    h.wait_for("no button", |h| !shown(h));
}

/// At `assert_eq!(drag(&mut h, None), None);`: Where window positions are unknown the window stays
/// as it is.
#[test]
fn a_lone_detached_tab_let_go_on_the_desktop_takes_its_window_there() {
    use kiln_core::windows::MAIN_WINDOW;

    use crate::terminal_area::DragSource;

    let mut h = Harness::new("lone-window");
    h.open_workspace();
    let area = h
        .view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminal area");
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    let terminal = area
        .read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW))
        .expect("a terminal");
    let window =
        h.cx.update(|cx| area.update(cx, |a, cx| a.detach(terminal, cx)))
            .expect("detached");
    h.wait_for("its window", |h| {
        area.read_with(&h.cx, |a, _| a.window_handle(window).is_some())
    });
    let before = area.read_with(&h.cx, |a, _| a.window_handle(window));
    let drag = |h: &mut Harness, screen: Option<gpui::Point<f32>>| {
        let source = DragSource { window, screen };
        h.cx.update(|cx| area.update(cx, |a, cx| a.drag_out(terminal, source, cx)))
    };
    assert_eq!(drag(&mut h, None), None);
    assert_eq!(
        drag(&mut h, Some(gpui::point(5000.0, 4000.0))),
        Some(window)
    );
    h.wait_for("the window at the new place", |h| {
        area.read_with(&h.cx, |a, _| {
            a.window_handle(window).is_some_and(|w| Some(w) != before)
        })
    });
    assert_eq!(area.read_with(&h.cx, |a, _| a.summary().windows), 2);
}
