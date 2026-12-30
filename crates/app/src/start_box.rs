//! The box that grows out of the bar's Claude and Shell buttons: a folder, an account when there
//! is more than one, and Start.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, IntoElement, KeyBinding,
    KeyDownEvent, PathPromptOptions, Pixels, Render, ScrollHandle, SharedString, Subscription,
    Task, Window, actions, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use gpui_component::{ActiveTheme, Disableable, Icon, Selectable, Sizable};
use kiln_core::accounts::{self, AccountName, SignIn};
use kiln_core::recent_folders::{self, FolderChange};
use kiln_core::settings::Account;

use crate::accounts_model::{Login, colour, program};
use crate::session_bar::{Launch, typed_folder};
use crate::status_bar_model::{Level, level};
use crate::terminal_area::TerminalArea;
use crate::terminal_header::short_folder;
use crate::tokens::{HIT_TARGET, radius, space, text};

const NARROW: f32 = 360.0;
const WIDE: f32 = 580.0;
const TWO_COLUMNS_FROM: f32 = 660.0;
const LIST_HEIGHT: f32 = 280.0;
const ACCOUNT_LINE_HEIGHT: f32 = 14.0;
const SIGN_IN_POLL: Duration = Duration::from_millis(200);

actions!(start_box, [NextField, PreviousField]);

/// The name and colour name shown for the account `id` among the `further` accounts of Settings;
/// `None` is the first account, whose colour name is `first` (blank for none).
pub(crate) fn account_label(
    names: &[AccountName],
    first: &str,
    further: &[Account],
    id: Option<&str>,
) -> (String, Option<String>) {
    let name = names.iter().find(|n| n.id.as_deref() == id);
    let colour = match id {
        Some(id) => further
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.colour.clone()),
        None => (!first.is_empty()).then(|| first.to_owned()),
    };
    (
        name.map_or_else(|| "A removed account".to_owned(), |n| n.name.clone()),
        colour,
    )
}

#[cfg(test)]
pub(crate) mod parts {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use gpui::{Bounds, Pixels};

    thread_local! {
        pub(crate) static BOUNDS: RefCell<HashMap<&'static str, Bounds<Pixels>>> =
            RefCell::default();
    }
}

#[cfg_attr(not(test), allow(unused_variables))]
fn part(name: &'static str) -> gpui::Div {
    let wrap = div().relative();
    #[cfg(test)]
    let wrap = wrap.child(
        gpui::canvas(
            move |bounds, _, _| {
                parts::BOUNDS.with_borrow_mut(|b| b.insert(name, bounds));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    );
    wrap
}

fn account_line(plan: Option<&str>, used: Option<u32>) -> (String, Level) {
    let left = used.map(|used| format!("{}% left", 100u32.saturating_sub(used)));
    let line: Vec<_> = plan.map(str::to_owned).into_iter().chain(left).collect();
    (line.join(" · "), used.map_or(Level::Normal, level))
}

fn focus_ring(wrap: gpui::Div, focused: bool, colour: Hsla) -> gpui::Div {
    wrap.when(focused, |d| {
        d.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded(radius::SM)
                .border_1()
                .border_color(colour),
        )
    })
}

pub(crate) fn bind_keys(cx: &mut App) {
    for context in ["StartBox", "StartBox > Input"] {
        cx.bind_keys([
            KeyBinding::new("tab", NextField, Some(context)),
            KeyBinding::new("shift-tab", PreviousField, Some(context)),
        ]);
    }
}

pub enum StartBoxEvent {
    Start {
        launch: Launch,
        folder: PathBuf,
        /// `None` is the first account.
        account: Option<String>,
    },
    Close,
}

/// One folder of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub folder: PathBuf,
    pub gone: bool,
}

pub struct StartBox {
    area: Entity<TerminalArea>,
    launch: Launch,
    filter: Entity<InputState>,
    /// The path field, for where there is no system folder dialog.
    path: Entity<InputState>,
    path_error: Option<String>,
    rows: Vec<Row>,
    /// Into [`Self::visible`].
    selected: usize,
    /// The account picked in the list; `None` takes the folder's.
    picked: Option<Option<String>>,
    logins: HashMap<Option<String>, Login>,
    signing: Option<(Option<String>, SignIn)>,
    /// The last start had to wait for an account: what was typed stays if none was added.
    keep: bool,
    folders_scroll: ScrollHandle,
    accounts_scroll: ScrollHandle,
    folders_focus: FocusHandle,
    browse_focus: FocusHandle,
    accounts_focus: FocusHandle,
    go_focus: FocusHandle,
    _poll: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<StartBoxEvent> for StartBox {}

impl StartBox {
    pub fn new(area: Entity<TerminalArea>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter folders"));
        let path = cx.new(|cx| InputState::new(window, cx).placeholder("Folder path"));
        let subs = vec![
            cx.subscribe_in(
                &filter,
                window,
                |this, _, ev: &InputEvent, _, cx| match ev {
                    InputEvent::PressEnter { .. } => this.start(cx),
                    InputEvent::Change => {
                        this.select(0, cx);
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(&path, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.use_path(window, cx);
                }
            }),
        ];
        Self {
            area,
            launch: Launch::Claude,
            filter,
            path,
            path_error: None,
            rows: Vec::new(),
            selected: 0,
            picked: None,
            logins: HashMap::new(),
            keep: false,
            signing: None,
            folders_scroll: ScrollHandle::new(),
            accounts_scroll: ScrollHandle::new(),
            folders_focus: cx.focus_handle(),
            browse_focus: cx.focus_handle(),
            accounts_focus: cx.focus_handle(),
            go_focus: cx.focus_handle(),
            _poll: None,
            _subs: subs,
        }
    }

    /// Fills the box for `launch` and gives it the keyboard.
    pub fn open(&mut self, launch: Launch, window: &mut Window, cx: &mut Context<Self>) {
        let keep = std::mem::take(&mut self.keep) && self.area.read(cx).account_needed(false);
        self.launch = launch;
        self.rows.clear();
        self.selected = 0;
        if !keep {
            self.picked = None;
        }
        self.path_error = None;
        self.logins.clear();
        self.folders_scroll.scroll_to_item(0);
        self.accounts_scroll.scroll_to_item(0);
        self.filter.update(cx, |input, cx| {
            if !keep {
                input.set_value("", window, cx);
            }
            input.focus(window, cx);
        });
        self.load(cx);
        self.check_logins(cx);
        cx.notify();
    }

    /// Lists the folders, off the UI thread.
    fn load(&mut self, cx: &mut Context<Self>) {
        let area = self.area.read(cx);
        let dirs = area.dirs().clone();
        let pinned = area
            .settings()
            .map(|s| s.pinned_folders)
            .unwrap_or_default();
        let mut sessions: Vec<_> = area
            .sessions()
            .iter()
            .map(|s| (s.started_at, PathBuf::from(&s.cwd)))
            .collect();
        sessions.sort_by_key(|s| std::cmp::Reverse(s.0));
        let root = area.cwd().to_path_buf();
        let job = cx.background_spawn(async move {
            let recent = recent_folders::load(&dirs);
            let latest = recent
                .iter()
                .map(|r| r.folder.as_path())
                .chain(sessions.iter().map(|s| s.1.as_path()))
                .chain([root.as_path()]);
            recent_folders::listed(&pinned, latest)
                .into_iter()
                .map(|folder| Row {
                    gone: !folder.is_dir(),
                    folder,
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let rows = job.await;
            let _ = this.update(cx, |this, cx| {
                this.rows = rows;
                cx.notify();
            });
        })
        .detach();
    }

    #[cfg(test)]
    pub(crate) fn launch(&self) -> Launch {
        self.launch
    }

    #[cfg(test)]
    pub(crate) fn signed_in(&self, cx: &gpui::App) -> bool {
        let login = self.logins.get(&self.account(cx));
        matches!(login, Some(Login::In { .. }))
    }

    #[cfg(test)]
    pub(crate) fn signing(&self) -> bool {
        self.signing.is_some()
    }

    #[cfg(test)]
    pub(crate) fn folders_scrolled(&self) -> bool {
        self.folders_scroll.offset().y < px(0.0)
    }

    #[cfg(test)]
    pub(crate) fn focused(&self, window: &Window, cx: &gpui::App) -> Option<&'static str> {
        let ring = self.ring(cx);
        let found = ring.into_iter().find(|(_, f)| f.is_focused(window));
        found.map(|(name, _)| name)
    }

    pub(crate) fn pick(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.picked = Some(id);
        cx.notify();
    }

    pub fn has_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.path.read(cx).focus_handle(cx).is_focused(window)
            || self.ring(cx).iter().any(|(_, f)| f.is_focused(window))
    }

    fn filter_focus(&self, cx: &gpui::App) -> FocusHandle {
        self.filter.read(cx).focus_handle(cx)
    }

    /// The rows that match what is typed.
    pub fn visible(&self, cx: &gpui::App) -> Vec<Row> {
        let typed = self.filter.read(cx).value();
        self.rows
            .iter()
            .filter(|r| recent_folders::matches(&r.folder, &typed))
            .cloned()
            .collect()
    }

    pub fn selected_folder(&self, cx: &gpui::App) -> Option<PathBuf> {
        let visible = self.visible(cx);
        visible.get(self.selected).map(|r| r.folder.clone())
    }

    /// The folder Start uses: the selected row, else the path typed where no row matches.
    fn folder(&self, cx: &gpui::App) -> Option<PathBuf> {
        self.selected_folder(cx).or_else(|| {
            let typed = self.filter.read(cx).value();
            (!typed.trim().is_empty()).then(|| typed_folder(&typed))
        })
    }

    fn accounts(&self, cx: &gpui::App) -> Vec<Account> {
        let settings = self.area.read(cx).settings();
        settings.map(|s| s.accounts).unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn typed(&self, cx: &gpui::App) -> String {
        self.filter.read(cx).value().to_string()
    }

    /// The accounts the list offers: all but a removed first one.
    pub(crate) fn offered(&self, cx: &gpui::App) -> Vec<AccountName> {
        let area = self.area.read(cx);
        let removed = area.settings().is_some_and(|s| s.first_account_removed);
        let names = area.account_names().iter();
        names
            .filter(|n| !(removed && n.id.is_none()))
            .cloned()
            .collect()
    }

    /// The account Start uses: the one picked, else the one last used in the folder or above it,
    /// and in place of a removed first one the account that serves.
    pub fn account(&self, cx: &gpui::App) -> Option<String> {
        let settings = self.area.read(cx).settings()?;
        let known = |id: &str| settings.accounts.iter().any(|a| a.id == id);
        let chosen = match &self.picked {
            Some(picked) => picked.clone().filter(|id| known(id)),
            None => self.folder(cx).and_then(|folder| {
                recent_folders::account_for(&settings.folder_accounts, &folder)
                    .filter(|id| known(id))
                    .map(str::to_owned)
            }),
        };
        accounts::serving(&settings, chosen.as_deref())
            .ok()
            .flatten()
    }

    fn check_logins(&mut self, cx: &mut Context<Self>) {
        let settings = self.area.read(cx).settings();
        if !settings.is_some_and(|s| s.first_account_removed) {
            self.check_login(None, cx);
        }
        for account in self.accounts(cx) {
            self.check_login(Some(account.id), cx);
        }
    }

    /// Asks `claude` whether the account is signed in.
    fn check_login(&mut self, account: Option<String>, cx: &mut Context<Self>) {
        if self.logins.contains_key(&account) {
            return;
        }
        let Some((program, folder)) = self.login_of(account.as_deref(), cx) else {
            return;
        };
        self.logins.insert(account.clone(), Login::Checking);
        let first = self.first_of(account.as_deref(), cx);
        let job = cx.background_spawn(async move {
            match first {
                Some(first) => accounts::status_first(&program, &first),
                None => accounts::status(&program, folder.as_deref()),
            }
        });
        cx.spawn(async move |this, cx| {
            let login = Login::from_status(job.await);
            let _ = this.update(cx, |this, cx| {
                let email = login.email().map(str::to_owned);
                this.area.update(cx, |a, cx| {
                    a.note_status_email(account.clone(), email, cx);
                });
                this.logins.insert(account, login);
                cx.notify();
            });
        })
        .detach();
    }

    /// The `claude` to ask and the account's folder (none for the first).
    fn login_of(&self, account: Option<&str>, cx: &gpui::App) -> Option<(String, Option<PathBuf>)> {
        let area = self.area.read(cx);
        let settings = area.settings()?;
        let folder = match account {
            Some(id) => {
                let account = settings.accounts.iter().find(|a| a.id == id)?;
                Some(accounts::folder(area.dirs(), account).ok()?)
            }
            None => None,
        };
        Some((program(&settings.agent_command), folder))
    }

    /// The first account's files, when `account` is it.
    fn first_of(&self, account: Option<&str>, cx: &gpui::App) -> Option<accounts::First> {
        account
            .is_none()
            .then(|| self.area.read(cx).first_account())
            .flatten()
    }

    pub fn signed_out(&self, cx: &gpui::App) -> bool {
        self.logins.get(&self.account(cx)) == Some(&Login::Out)
    }

    fn sign_in(&mut self, cx: &mut Context<Self>) {
        let account = self.account(cx);
        let Some((program, folder)) = self.login_of(account.as_deref(), cx) else {
            return;
        };
        let first = self.area.read(cx).first_account();
        if let (Some(first), Some(folder)) = (first, &folder)
            && accounts::share::overlap(&first.dir, folder)
        {
            let message = "That account's folder is inside your own login's folder.";
            self.area
                .update(cx, |a, cx| a.set_notice(message.into(), cx));
            return;
        }
        let started = match self.first_of(account.as_deref(), cx) {
            Some(first) => accounts::sign_in_first(&program, &first),
            None => accounts::sign_in(&program, folder.as_deref()),
        };
        match started {
            Ok(running) => {
                self.signing = Some((account, running));
                self._poll = Some(cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(SIGN_IN_POLL).await;
                        let waiting = this.update(cx, |this, cx| this.poll_sign_in(cx));
                        if !matches!(waiting, Ok(true)) {
                            break;
                        }
                    }
                }));
            }
            Err(e) => {
                let message = format!("Could not sign in: {e}");
                self.area.update(cx, |a, cx| a.set_notice(message, cx));
            }
        }
        cx.notify();
    }

    /// Whether the sign-in still waits for the browser.
    fn poll_sign_in(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((_, running)) = &mut self.signing else {
            return false;
        };
        if running.poll().is_none() {
            return true;
        }
        if let Some((account, _)) = self.signing.take() {
            self.logins.remove(&account);
            self.check_login(account, cx);
        }
        cx.notify();
        false
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.visible(cx).len();
        if n == 0 {
            return;
        }
        let at = (self.selected as isize + by).rem_euclid(n as isize);
        self.select(at as usize, cx);
    }

    fn select(&mut self, at: usize, cx: &mut Context<Self>) {
        self.selected = at;
        self.folders_scroll.scroll_to_item(at);
        cx.notify();
    }

    fn step_account(&mut self, by: isize, cx: &mut Context<Self>) {
        let names = self.offered(cx);
        let ids: Vec<_> = names.iter().map(|n| n.id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        let chosen = self.account(cx);
        let at = ids.iter().position(|id| *id == chosen).unwrap_or(0);
        let next = (at as isize + by).rem_euclid(ids.len() as isize) as usize;
        self.accounts_scroll.scroll_to_item(next);
        self.pick(ids[next].clone(), cx);
    }

    fn list_key(
        &mut self,
        step: fn(&mut Self, isize, &mut Context<Self>),
        ev: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        if ev.keystroke.modifiers.modified() {
            return;
        }
        match ev.keystroke.key.as_str() {
            "up" => step(self, -1, cx),
            "down" => step(self, 1, cx),
            "enter" => self.start(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn ring(&self, cx: &gpui::App) -> Vec<(&'static str, FocusHandle)> {
        let mut ring = vec![
            ("search", self.filter_focus(cx)),
            ("folders", self.folders_focus.clone()),
            ("browse", self.browse_focus.clone()),
        ];
        if self.path_error.is_some() {
            ring.push(("path", self.path.read(cx).focus_handle(cx)));
        }
        if !self.accounts(cx).is_empty() {
            ring.push(("accounts", self.accounts_focus.clone()));
        }
        ring.push(("go", self.go_focus.clone()));
        ring
    }

    fn travel(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let ring = self.ring(cx);
        let at = ring.iter().position(|(_, f)| f.is_focused(window));
        let next = at.map_or(0, |at| {
            (at as isize + by).rem_euclid(ring.len() as isize) as usize
        });
        window.focus(&ring[next].1, cx);
        cx.notify();
    }

    fn needs_sign_in(&self, cx: &gpui::App) -> bool {
        self.launch == Launch::Claude && self.signed_out(cx)
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.needs_sign_in(cx) {
            if self.signing.is_none() {
                self.sign_in(cx);
            }
            return;
        }
        let Some(folder) = self.folder(cx).filter(|f| f.is_dir()) else {
            return;
        };
        let area = self.area.read(cx);
        self.keep = self.launch == Launch::Claude && area.account_needed(false);
        cx.emit(StartBoxEvent::Start {
            launch: self.launch,
            folder,
            account: self.account(cx),
        });
    }

    /// Puts a chosen folder at the top of the list and selects it.
    fn choose(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.rows
            .retain(|r| !recent_folders::same_folder(&r.folder, &folder));
        self.rows.insert(
            0,
            Row {
                gone: false,
                folder,
            },
        );
        self.path_error = None;
        self.filter.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        self.select(0, cx);
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Start here".into()),
        });
        cx.spawn_in(window, async move |this, cx| match rx.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update_in(cx, |this, window, cx| this.choose(path, window, cx));
                }
            }
            Ok(Err(e)) => {
                let error = format!("No folder picker, type the path instead. ({e:#})");
                let _ = this.update_in(cx, |this, window, cx| this.open_path(error, window, cx));
            }
            Ok(Ok(None)) | Err(_) => {}
        })
        .detach();
    }

    /// Shows the path field and gives it the keyboard.
    pub(crate) fn open_path(&mut self, error: String, window: &mut Window, cx: &mut Context<Self>) {
        self.path_error = Some(error);
        self.path.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn use_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.path.read(cx).value().to_string();
        let folder = typed_folder(&typed);
        if folder.is_dir() {
            self.choose(folder, window, cx);
        } else {
            self.path_error = Some(format!("\"{}\" is not a folder", typed.trim()));
            cx.notify();
        }
    }

    fn pin(&mut self, folder: PathBuf, pinned: bool, cx: &mut Context<Self>) {
        let gone = self.rows.iter().any(|r| r.gone && r.folder == folder);
        if gone && !pinned {
            self.rows.retain(|r| r.folder != folder);
            self.selected = 0;
        }
        let change = FolderChange::Pin { folder, pinned };
        self.area.update(cx, |a, cx| a.change_folders(change, cx));
        cx.notify();
    }

    fn render_row(&self, at: usize, row: &Row, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let settings = self.area.read(cx).settings().unwrap_or_default();
        let dot: Option<Hsla> = recent_folders::account_for(&settings.folder_accounts, &row.folder)
            .and_then(|id| settings.accounts.iter().find(|a| a.id == id))
            .and_then(|a| colour(&a.colour, dark));
        let pinned = settings
            .pinned_folders
            .iter()
            .any(|f| recent_folders::same_folder(f, &row.folder));
        let home = std::env::home_dir();
        let name = row.folder.file_name().map_or_else(
            || row.folder.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let path: SharedString = short_folder(&row.folder, home.as_deref()).into();
        let label = SharedString::from(if row.gone {
            format!("{name}, {path}, gone")
        } else {
            format!("{name}, {path}")
        });
        let selected = at == self.selected;
        let folder = row.folder.clone();
        let hover = theme.border;
        let pin_words = if pinned { "Unpin folder" } else { "Pin folder" };
        div()
            .id(("start-folder", at))
            .role(gpui::accesskit::Role::ListBoxOption)
            .aria_label(label)
            .aria_selected(selected)
            .flex()
            .flex_none()
            .items_center()
            .gap(space::XS)
            .h(HIT_TARGET)
            .px(space::XS)
            .rounded(radius::SM)
            .cursor_pointer()
            .when(selected, |d| d.bg(theme.list_active))
            .hover(move |d| d.bg(hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.filter_focus(cx), cx);
                this.select(at, cx);
            }))
            .child(
                div()
                    .flex_none()
                    .size(px(8.0))
                    .rounded_full()
                    .when_some(dot, |d, c| d.bg(c)),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(130.0))
                    .truncate()
                    .when(row.gone, |d| d.line_through())
                    .child(name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.muted_foreground)
                    .when(row.gone, |d| d.line_through())
                    .child(path),
            )
            .child(
                Button::new(("start-pin", at))
                    .ghost()
                    .size(HIT_TARGET)
                    .selected(pinned)
                    .icon(Icon::empty().path("icons/pin.svg"))
                    .accessibility_label(pin_words)
                    .tooltip(pin_words)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.pin(folder.clone(), !pinned, cx);
                    })),
            )
    }

    fn render_accounts(&self, height: Pixels, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let chosen = self.account(cx);
        let offered = self.offered(cx);
        let area = self.area.read(cx);
        let settings = area.settings().unwrap_or_default();
        let all: Vec<_> = offered
            .iter()
            .map(|n| {
                let further = settings
                    .accounts
                    .iter()
                    .find(|a| Some(&a.id) == n.id.as_ref());
                let name = further.map_or(&settings.first_account_colour, |a| &a.colour);
                let dot = colour(name, dark);
                let plan = self.logins.get(&n.id).and_then(Login::plan_words);
                let limits = area.usage().of(n.id.as_deref()).limits;
                let used = limits.five_hour.map(|l| l.used_percentage);
                let (line, level) = account_line(plan.as_deref(), used);
                (n.id.clone(), n.name.clone(), dot, line, level)
            })
            .collect();
        let rows: Vec<_> = all
            .into_iter()
            .enumerate()
            .map(|(at, (id, name, dot, line, level))| {
                let label = SharedString::from(if line.is_empty() {
                    name.clone()
                } else {
                    format!("{name}, {line}")
                });
                let selected = id == chosen;
                let hover = theme.border;
                let line_colour = match level {
                    Level::Normal => theme.muted_foreground,
                    Level::Warning => theme.warning,
                    Level::Danger => theme.danger,
                };
                div()
                    .id(("start-account", at))
                    .role(gpui::accesskit::Role::ListBoxOption)
                    .aria_label(label)
                    .aria_selected(selected)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(space::XS)
                    .h(HIT_TARGET)
                    .px(space::XS)
                    .rounded(radius::SM)
                    .cursor_pointer()
                    .when(selected, |d| d.bg(theme.list_active))
                    .hover(move |d| d.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.accounts_focus, cx);
                        this.pick(id.clone(), cx);
                    }))
                    .child(
                        div()
                            .flex_none()
                            .size(px(8.0))
                            .rounded_full()
                            .when_some(dot, |d, c| d.bg(c)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .line_height(px(ACCOUNT_LINE_HEIGHT))
                            .child(div().truncate().child(name))
                            .when(!line.is_empty(), |d| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(text::CAPTION)
                                        .text_color(line_colour)
                                        .child(line),
                                )
                            }),
                    )
            })
            .collect();
        div()
            .id("start-accounts")
            .role(gpui::accesskit::Role::ListBox)
            .aria_label("Accounts")
            .track_focus(&self.accounts_focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.accounts_focus.is_focused(window) {
                    this.list_key(Self::step_account, ev, cx);
                }
            }))
            .flex()
            .flex_col()
            .max_h(height)
            .overflow_y_scroll()
            .track_scroll(&self.accounts_scroll)
            .children(rows)
    }
}

impl Render for StartBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible(cx);
        let rows: Vec<_> = visible
            .iter()
            .enumerate()
            .map(|(at, row)| self.render_row(at, row, cx))
            .collect();
        let several = !self.accounts(cx).is_empty();
        let can_start = visible.get(self.selected).is_none_or(|r| !r.gone);
        let needs_sign_in = self.needs_sign_in(cx);
        let signing = self.signing.is_some();
        let start = match self.launch {
            _ if needs_sign_in => "Sign in",
            Launch::Shell => "Start shell",
            Launch::Claude => "Start Claude",
        };
        let disabled = if needs_sign_in { signing } else { !can_start };
        let viewport = window.viewport_size();
        let one_column = viewport.width < px(TWO_COLUMNS_FROM);
        let wide = several && !one_column;
        let list_height = if several && one_column {
            ((viewport.height - px(140.0)) / 2.0)
                .max(px(84.0))
                .min(px(LIST_HEIGHT))
        } else {
            px(LIST_HEIGHT)
        };
        let ring = cx.theme().ring;
        #[cfg(test)]
        parts::BOUNDS.with_borrow_mut(std::collections::HashMap::clear);
        let folders = div()
            .flex()
            .flex_col()
            .gap(space::XS)
            .min_w_0()
            .when(wide, |d| d.flex_1())
            .child(focus_ring(
                part("folders").child(
                    div()
                        .id("start-folders")
                        .role(gpui::accesskit::Role::ListBox)
                        .aria_label("Folders")
                        .track_focus(&self.folders_focus)
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                            if this.folders_focus.is_focused(window) {
                                this.list_key(Self::step, ev, cx);
                            }
                        }))
                        .flex()
                        .flex_col()
                        .max_h(list_height)
                        .overflow_y_scroll()
                        .track_scroll(&self.folders_scroll)
                        .children(rows),
                ),
                self.folders_focus.is_focused(window),
                ring,
            ))
            .child(
                Button::new("start-browse")
                    .ghost()
                    .small()
                    .h(HIT_TARGET)
                    .track_focus(&self.browse_focus)
                    .label("Browse\u{2026}")
                    .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
            )
            .when_some(self.path_error.clone(), |d, error| {
                d.child(error).child(Input::new(&self.path))
            });
        let accounts = several.then(|| {
            focus_ring(
                part("accounts").child(self.render_accounts(list_height, cx)),
                self.accounts_focus.is_focused(window),
                ring,
            )
            .min_w_0()
            .when(wide, |d| d.flex_1())
        });
        part("box")
            .key_context("StartBox")
            .flex()
            .flex_col()
            .gap(space::XS)
            .w(px(if wide { WIDE } else { NARROW }))
            .text_size(text::SMALL)
            .on_action(cx.listener(|this, _: &NextField, window, cx| this.travel(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousField, window, cx| this.travel(-1, window, cx)),
            )
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                this.step(-1, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                this.step(1, cx);
            }))
            .capture_action(cx.listener(|_, _: &Escape, _, cx| {
                cx.stop_propagation();
                cx.emit(StartBoxEvent::Close);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(space::XS)
                    .child(
                        part("search")
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.filter)),
                    )
                    .child(
                        part("go").flex_none().child(
                            Button::new("start-go")
                                .primary()
                                .small()
                                .h(HIT_TARGET)
                                .track_focus(&self.go_focus)
                                .label(start)
                                .disabled(disabled)
                                .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
                        ),
                    ),
            )
            .when(needs_sign_in, |d| {
                d.child(if signing {
                    "Waiting for the browser"
                } else {
                    "This account is not signed in."
                })
            })
            .child(
                div()
                    .flex()
                    .gap(space::XS)
                    .when(wide, |d| d.items_start())
                    .when(!wide, |d| d.flex_col())
                    .child(folders)
                    .children(accounts),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_line_says_plan_and_what_is_left() {
        let login = Login::In {
            email: None,
            plan: Some("max".into()),
        };
        let words = login.plan_words();
        let plan = words.as_deref();
        let line = |used| account_line(plan, used);
        assert_eq!(
            line(Some(38)),
            ("Max plan · 62% left".into(), Level::Normal)
        );
        assert_eq!(
            line(Some(75)),
            ("Max plan · 25% left".into(), Level::Warning)
        );
        assert_eq!(
            line(Some(90)),
            ("Max plan · 10% left".into(), Level::Danger)
        );
        assert_eq!(line(None), ("Max plan".into(), Level::Normal));
        assert_eq!(account_line(None, None), (String::new(), Level::Normal));
    }
}
