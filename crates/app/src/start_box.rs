//! The box that grows out of the bar's Claude and Shell buttons: a folder, an account when there
//! is more than one, and Start.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, IntoElement, PathPromptOptions,
    Render, ScrollHandle, SharedString, Subscription, Task, Window, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use gpui_component::{ActiveTheme, Disableable, Icon, Selectable, Sizable};
use kiln_core::accounts::{self, AccountName, SignIn};
use kiln_core::recent_folders::{self, FolderChange};
use kiln_core::settings::Account;

use crate::accounts_model::{Login, colour, program};
use crate::session_bar::{Launch, typed_folder};
use crate::status_bar_model::Level;
use crate::terminal_area::TerminalArea;
use crate::terminal_header::short_folder;
use crate::tokens::{HIT_TARGET, radius, space, text};

const WIDTH: f32 = 340.0;
const SIGN_IN_POLL: Duration = Duration::from_millis(200);

/// The name and colour name shown for the account `id` among the `further` accounts of Settings;
/// `None` is the first account, which has no colour.
pub(crate) fn account_label(
    names: &[AccountName],
    further: &[Account],
    id: Option<&str>,
) -> (String, Option<String>) {
    let name = names.iter().find(|n| n.id.as_deref() == id);
    let colour = id.and_then(|id| further.iter().find(|a| a.id == id));
    (
        name.map_or_else(|| "A removed account".to_owned(), |n| n.name.clone()),
        colour.map(|a| a.colour.clone()),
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
    (String::new(), Level::Normal)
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
    /// The account picked in the dropdown; `None` takes the folder's.
    picked: Option<Option<String>>,
    accounts_open: bool,
    logins: HashMap<Option<String>, Login>,
    signing: Option<(Option<String>, SignIn)>,
    folders_scroll: ScrollHandle,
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
                        this.selected = 0;
                        this.picked = None;
                        this.check_login(cx);
                        cx.notify();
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
            accounts_open: false,
            logins: HashMap::new(),
            signing: None,
            folders_scroll: ScrollHandle::new(),
            _poll: None,
            _subs: subs,
        }
    }

    /// Fills the box for `launch` and gives it the keyboard.
    pub fn open(&mut self, launch: Launch, window: &mut Window, cx: &mut Context<Self>) {
        self.launch = launch;
        self.rows.clear();
        self.selected = 0;
        self.picked = None;
        self.accounts_open = false;
        self.path_error = None;
        self.logins.clear();
        self.filter.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        self.load(cx);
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
                this.check_login(cx);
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
    pub(crate) fn signing(&self) -> bool {
        self.signing.is_some()
    }

    #[cfg(test)]
    pub(crate) fn folders_scrolled(&self) -> bool {
        self.folders_scroll.offset().y < px(0.0)
    }

    #[cfg(test)]
    pub(crate) fn focused(&self, window: &Window, cx: &gpui::App) -> Option<&'static str> {
        self.filter_focus(cx).is_focused(window).then_some("search")
    }

    pub(crate) fn pick(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.picked = Some(id);
        self.check_login(cx);
        cx.notify();
    }

    pub fn has_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.filter.read(cx).focus_handle(cx).is_focused(window)
            || self.path.read(cx).focus_handle(cx).is_focused(window)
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

    /// The account Start uses: the one picked, else the one last used in the folder or above it.
    pub fn account(&self, cx: &gpui::App) -> Option<String> {
        let settings = self.area.read(cx).settings()?;
        let known = |id: &str| settings.accounts.iter().any(|a| a.id == id);
        if let Some(picked) = &self.picked {
            return picked.clone().filter(|id| known(id));
        }
        let folder = self.folder(cx)?;
        recent_folders::account_for(&settings.folder_accounts, &folder)
            .filter(|id| known(id))
            .map(str::to_owned)
    }

    /// Asks `claude` whether the account shown is signed in.
    fn check_login(&mut self, cx: &mut Context<Self>) {
        let account = self.account(cx);
        if self.logins.contains_key(&account) {
            return;
        }
        let Some((program, folder)) = self.login_of(account.as_deref(), cx) else {
            return;
        };
        self.logins.insert(account.clone(), Login::Checking);
        let job = cx.background_spawn(async move { accounts::status(&program, folder.as_deref()) });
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
        match accounts::sign_in(&program, folder.as_deref()) {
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
        }
        self.check_login(cx);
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
        self.picked = None;
        self.check_login(cx);
        cx.notify();
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.folder(cx).filter(|f| f.is_dir()) else {
            return;
        };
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

    /// The account dropdown: the one Start uses and, once opened, all of them.
    fn render_accounts(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let dark = cx.theme().mode.is_dark();
        let chosen = self.account(cx);
        let accounts = self.accounts(cx);
        let all: Vec<(Option<String>, String, Option<Hsla>)> = self
            .area
            .read(cx)
            .account_names()
            .iter()
            .map(|n| {
                let further = accounts.iter().find(|a| Some(&a.id) == n.id.as_ref());
                let c = further.and_then(|a| colour(&a.colour, dark));
                (n.id.clone(), n.name.clone(), c)
            })
            .collect();
        let dot = |c: Option<Hsla>| {
            div()
                .flex_none()
                .size(px(8.0))
                .rounded_full()
                .when_some(c, |d, c| d.bg(c))
        };
        let current = all.iter().find(|a| a.0 == chosen).unwrap_or(&all[0]);
        let toggle = Button::new("start-account")
            .outline()
            .small()
            .h(HIT_TARGET)
            .w_full()
            .accessibility_label(SharedString::from(format!("Account: {}", current.1)))
            .child(dot(current.2))
            .child(current.1.clone())
            .on_click(cx.listener(|this, _, _, cx| {
                this.accounts_open = !this.accounts_open;
                cx.notify();
            }));
        let options =
            all.iter()
                .enumerate()
                .filter(|_| self.accounts_open)
                .map(|(n, (id, name, c))| {
                    let id = id.clone();
                    let selected = id == chosen;
                    Button::new(("start-account-option", n))
                        .ghost()
                        .small()
                        .h(HIT_TARGET)
                        .w_full()
                        .selected(selected)
                        .accessibility_label(SharedString::from(name.clone()))
                        .child(dot(*c))
                        .child(name.clone())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            window.focus(&this.filter_focus(cx), cx);
                            this.accounts_open = false;
                            this.pick(id.clone(), cx);
                        }))
                });
        div()
            .flex()
            .flex_col()
            .gap(space::XS)
            .child(toggle)
            .children(options.collect::<Vec<_>>())
    }
}

impl Render for StartBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible(cx);
        let rows: Vec<_> = visible
            .iter()
            .enumerate()
            .map(|(at, row)| self.render_row(at, row, cx))
            .collect();
        let several = !self.accounts(cx).is_empty();
        let can_start = visible.get(self.selected).is_none_or(|r| !r.gone);
        let signed_out = self.signed_out(cx);
        let signing = self.signing.is_some();
        let start = match self.launch {
            Launch::Shell => "Start shell",
            Launch::Claude => "Start Claude",
        };
        #[cfg(test)]
        parts::BOUNDS.with_borrow_mut(std::collections::HashMap::clear);
        part("box")
            .flex()
            .flex_col()
            .gap(space::XS)
            .w(px(WIDTH))
            .text_size(text::SMALL)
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
            .child(part("search").child(Input::new(&self.filter)))
            .child(
                part("folders").child(
                    div()
                        .id("start-folders")
                        .role(gpui::accesskit::Role::ListBox)
                        .aria_label("Folders")
                        .flex()
                        .flex_col()
                        .max_h(px(280.0))
                        .overflow_y_scroll()
                        .track_scroll(&self.folders_scroll)
                        .children(rows),
                ),
            )
            .child(
                Button::new("start-browse")
                    .ghost()
                    .small()
                    .h(HIT_TARGET)
                    .label("Browse\u{2026}")
                    .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
            )
            .when_some(self.path_error.clone(), |d, error| {
                d.child(error).child(Input::new(&self.path))
            })
            .when(several, |d| d.child(self.render_accounts(cx)))
            .when(signed_out, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(space::XS)
                        .child(if signing {
                            "Waiting for the browser"
                        } else {
                            "This account is not signed in."
                        })
                        .child(
                            Button::new("start-sign-in")
                                .outline()
                                .small()
                                .h(HIT_TARGET)
                                .label("Sign in")
                                .disabled(signing)
                                .on_click(cx.listener(|this, _, _, cx| this.sign_in(cx))),
                        ),
                )
            })
            .child(
                part("go").child(
                    Button::new("start-go")
                        .primary()
                        .small()
                        .h(HIT_TARGET)
                        .label(start)
                        .disabled(!can_start)
                        .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
                ),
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
