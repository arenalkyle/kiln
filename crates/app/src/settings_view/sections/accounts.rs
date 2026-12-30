//! Claude accounts (ADR-0019): one row each, adding, signing in again and removing. What is
//! done here is written at once, not on Save.

mod lifecycle;

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
    AppContext as _, Context, Div, Entity, ParentElement as _, SharedString, Styled as _,
    WeakEntity, Window, div, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{ActiveTheme, Selectable as _};
use kiln_core::Settings;
use kiln_core::accounts::{self, AccountName, First, SignIn, share};
use kiln_core::settings::Account;

use crate::accounts_model::{
    COLOURS, Login, Row, RowState, colour, free_colour, keep_accounts, new_id, program, row, used,
    users_first,
};
use crate::settings_view::registry::{Control, Part, Section, Setting};
use crate::settings_view::{SettingsEvent, SettingsView};
use crate::terminal_area::TerminalArea;
use crate::tokens::{HIT_TARGET, space, text};

/// How often a waiting sign-in is looked at.
const POLL: Duration = Duration::from_millis(200);

/// The key of the section's one row, which takes the keyboard when a button of it goes.
const ROW: &str = "accounts";

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Accounts",
    rows: &[
        Setting {
            key: ROW,
            name: "Claude accounts",
            description: "Your own login and further ones. Changes here apply at once, not on \
                          Save.",
            default: "None",
            changes: Part::Text,
            control: Some(Control {
                labelled: false,
                draw,
                store: |_, _, _, _| {},
                reset: None,
            }),
        },
        Setting::hidden(
            "folder_accounts",
            "Accounts by folder",
            "The account last used in each folder.",
            "None",
            Part::Text,
        ),
        Setting::hidden(
            "first_account_name",
            "First account name",
            "The name shown for your own login.",
            "None",
            Part::Text,
        ),
        Setting::hidden(
            "first_account_colour",
            "First account colour",
            "The colour of your own login.",
            "None",
            Part::Text,
        ),
        Setting::hidden(
            "first_account_removed",
            "First account removed",
            "Your own login is off Kiln's list.",
            "Off",
            Part::Text,
        ),
    ],
};

/// What the section keeps beside the settings.
#[derive(Default)]
pub(in crate::settings_view) struct Accounts {
    /// The first account, once asked for.
    first: Option<First>,
    checked: bool,
    /// By account id; `None` is the first account.
    logins: HashMap<Option<String>, Login>,
    pending: Option<Pending>,
    /// Counts sign-ins, so that the answer to a cancelled one is dropped.
    turn: u64,
    /// The account the page asks about removing; `Some(None)` is the first one.
    asked: Option<Option<String>>,
    /// The page asks whether to bring the first account back or add a new one.
    adding: bool,
    /// Where the first account's sign-in button was last drawn.
    #[cfg(test)]
    first_sign_in: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    names: HashMap<Option<String>, Entity<InputState>>,
    message: Option<String>,
    /// Knows which Sessions run.
    area: Option<WeakEntity<TerminalArea>>,
}

/// A sign-in under way. Dropping it, as closing the page does, cancels it.
struct Pending {
    turn: u64,
    /// `None` is the first account.
    id: Option<String>,
    /// The account being added, which is in no settings yet.
    new: Option<Account>,
    /// `None` once Claude has ended.
    running: Option<SignIn>,
    dirs: kiln_core::Dirs,
    first: First,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.running = None;
        if let Some(account) = &self.new {
            // Nothing to tell: what is left is a folder no settings name.
            let _ = accounts::remove_folder(&self.dirs, account, &self.first);
        }
    }
}

impl SettingsView {
    /// Makes the name fields of the accounts there are.
    pub(in crate::settings_view) fn watch_accounts(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let first = self.settings.first_account_name.clone();
        self.name_input(None, first, window, cx);
        for account in self.settings.accounts.clone() {
            self.name_input(Some(account.id), account.name, window, cx);
        }
        cx.observe_in(&cx.entity(), window, |this, _, window, cx| {
            this.place_names(window, cx);
        })
        .detach();
    }

    fn shown_names(&self, settings: &Settings, cx: &gpui::App) -> Vec<AccountName> {
        let area = self.accounts.area.as_ref().and_then(WeakEntity::upgrade);
        accounts::account_names(
            settings,
            &|id| {
                let login = self.accounts.logins.get(&id.map(str::to_owned));
                login.and_then(Login::email).map(str::to_owned)
            },
            &|id| {
                area.as_ref()
                    .map(|a| a.read(cx).account_profile(id))
                    .unwrap_or_default()
            },
        )
    }

    fn fallback_name(&self, id: Option<&str>, cx: &gpui::App) -> String {
        let mut settings = self.settings.clone();
        match id {
            None => settings.first_account_name.clear(),
            Some(id) => {
                if let Some(account) = settings.accounts.iter_mut().find(|a| a.id == id) {
                    account.name.clear();
                }
            }
        }
        self.shown_names(&settings, cx)
            .into_iter()
            .find(|n| n.id.as_deref() == id)
            .map(|n| n.name)
            .unwrap_or_default()
    }

    fn place_names(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (id, input) in self.accounts.names.clone() {
            let name = self.fallback_name(id.as_deref(), cx);
            input.update(cx, |input, cx| input.set_placeholder(name, window, cx));
        }
    }

    /// The terminals, which know whose Sessions run.
    pub fn watch_sessions(&mut self, area: &Entity<TerminalArea>, cx: &mut Context<Self>) {
        self.accounts.area = Some(area.downgrade());
        cx.observe(area, |_, _, cx| cx.notify()).detach();
        if self.accounts.first.is_none() {
            self.accounts.first = area.read(cx).first_account();
        }
        self.find_agents(area, cx);
    }

    fn name_input(
        &mut self,
        id: Option<String>,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = self.fallback_name(id.as_deref(), cx);
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(name)
                .placeholder(placeholder)
        });
        let of = id.clone();
        cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let name = input.read(cx).value().to_string();
                match &of {
                    Some(id) => this.set_account_name(id, &name, cx),
                    None => this.set_first_account_name(&name, cx),
                }
            }
        })
        .detach();
        self.accounts.names.insert(id, input);
    }

    pub(in crate::settings_view) fn first_account(&mut self) -> Option<First> {
        if self.accounts.first.is_none() {
            self.accounts.first = users_first(&self.dirs, Some(&self.settings));
        }
        self.accounts.first.clone()
    }

    #[cfg(test)]
    pub fn first_sign_in_bounds(&self) -> gpui::Bounds<gpui::Pixels> {
        self.accounts.first_sign_in.get()
    }

    #[cfg(test)]
    pub fn set_first_account(&mut self, first: First) {
        self.accounts.first = Some(first);
        self.accounts.checked = false;
    }

    fn claude(&self) -> String {
        program(&self.settings.agent_command)
    }

    /// Asks `claude` about every account, once for each opening of the page.
    fn check_accounts(&mut self, cx: &mut Context<Self>) {
        if self.accounts.checked {
            return;
        }
        self.accounts.checked = true;
        if !self.settings.first_account_removed {
            self.check_login(None, cx);
        }
        for account in self.settings.accounts.clone() {
            self.check_login(Some(account.id), cx);
        }
    }

    fn check_login(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let folder = match &id {
            None => Ok(None),
            Some(id) => match self.account(id) {
                Some(account) => accounts::folder(&self.dirs, &account).map(Some),
                None => return,
            },
        };
        self.accounts.logins.insert(id.clone(), Login::Checking);
        let first = id.is_none().then(|| self.first_account()).flatten();
        let program = self.claude();
        let job = cx.background_spawn(async move {
            match first {
                Some(first) => accounts::status_first(&program, &first),
                None => folder.and_then(|folder| accounts::status(&program, folder.as_deref())),
            }
        });
        cx.spawn(async move |this, cx| {
            let login = Login::from_status(job.await);
            let _ = this.update(cx, |this, cx| {
                this.note_email(id.clone(), &login, cx);
                this.accounts.logins.insert(id, login);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn note_email(&self, id: Option<String>, login: &Login, cx: &mut Context<Self>) {
        if let Some(area) = self.accounts.area.as_ref().and_then(WeakEntity::upgrade) {
            let email = login.email().map(str::to_owned);
            area.update(cx, |a, cx| a.note_status_email(id, email, cx));
        }
    }

    fn account(&self, id: &str) -> Option<Account> {
        self.settings.accounts.iter().find(|a| a.id == id).cloned()
    }

    fn in_use(&self, id: Option<&str>, cx: &gpui::App) -> bool {
        self.used(id, kiln_core::retro::store::running(&self.dirs), cx)
    }

    fn used(&self, id: Option<&str>, retro: bool, cx: &gpui::App) -> bool {
        let area = self.accounts.area.as_ref().and_then(WeakEntity::upgrade);
        area.is_some_and(|area| {
            let area = area.read(cx);
            let ghosts = &area.ghosts().accounts;
            used(area.sessions(), ghosts, retro, id, std::process::id())
        })
    }

    /// Writes a change of the accounts into the settings file as it is by then, apart from what
    /// Save writes, and tells the app.
    fn change_accounts(
        &mut self,
        edit: impl FnOnce(&mut Settings),
        cx: &mut Context<Self>,
    ) -> bool {
        let saved = Settings::load_from(&self.dirs).and_then(|mut s| {
            edit(&mut s);
            s.save_to(&self.dirs)?;
            Ok(s)
        });
        match saved {
            Ok(s) => {
                for kept in [&mut self.settings, &mut self.baseline] {
                    keep_accounts(kept, &s);
                }
                cx.emit(SettingsEvent::AccountsChanged {
                    accounts: s.accounts,
                    folder_accounts: s.folder_accounts,
                    first_account_name: s.first_account_name,
                    first_account_colour: s.first_account_colour,
                    first_account_removed: s.first_account_removed,
                });
                cx.notify();
                true
            }
            Err(e) => {
                self.accounts.message = Some(format!("Could not save settings: {e}"));
                cx.notify();
                false
            }
        }
    }

    pub fn set_account_name(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        let name = name.trim().to_owned();
        if self.account(id).is_none_or(|a| a.name == name) {
            return;
        }
        self.change_accounts(
            |s| {
                if let Some(account) = s.accounts.iter_mut().find(|a| a.id == id) {
                    account.name = name;
                }
            },
            cx,
        );
    }

    fn set_first_account_name(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.trim().to_owned();
        if self.settings.first_account_name != name {
            self.change_accounts(|s| s.first_account_name = name, cx);
        }
    }

    /// `None` is the first account.
    pub fn set_account_colour(&mut self, id: Option<&str>, colour: &str, cx: &mut Context<Self>) {
        self.change_accounts(
            |s| match id {
                None => colour.clone_into(&mut s.first_account_colour),
                Some(id) => {
                    if let Some(account) = s.accounts.iter_mut().find(|a| a.id == id) {
                        colour.clone_into(&mut account.colour);
                    }
                }
            },
            cx,
        );
    }

    pub fn add_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let data = self.dirs.data_dir().join("accounts");
        let account = Account {
            id: new_id(
                &self.settings.accounts,
                |id| data.join(id).exists(),
                seconds,
            ),
            colour: free_colour(&self.settings.accounts, &self.settings.first_account_colour)
                .to_owned(),
            ..Account::default()
        };
        self.start_sign_in(Some(account.id.clone()), Some(account), window, cx);
    }

    pub fn sign_in_again(&mut self, id: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.start_sign_in(id.map(str::to_owned), None, window, cx);
    }

    fn start_sign_in(
        &mut self,
        id: Option<String>,
        new: Option<Account>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.accounts.pending.is_some() {
            return;
        }
        self.accounts.message = None;
        self.accounts.asked = None;
        self.accounts.adding = false;
        let Some(first) = self.first_account() else {
            self.accounts.message = Some("There is no home folder.".to_owned());
            cx.notify();
            return;
        };
        let account = new.clone().or_else(|| self.account(id.as_deref()?));
        let folder = account
            .map(|account| accounts::folder(&self.dirs, &account))
            .transpose();
        let program = self.claude();
        let started = folder.and_then(|folder| match folder {
            None => accounts::sign_in_first(&program, &first),
            Some(f) if share::overlap(&first.dir, &f) => Err(kiln_core::Error::Session(
                "that account's folder holds your own".to_owned(),
            )),
            Some(f) => accounts::sign_in(&program, Some(&f)),
        });
        self.accounts.turn += 1;
        let turn = self.accounts.turn;
        let mut pending = Pending {
            turn,
            id,
            new,
            running: None,
            dirs: self.dirs.clone(),
            first,
        };
        match started {
            Ok(running) => pending.running = Some(running),
            Err(e) => {
                self.accounts.message = Some(format!("Could not sign in: {e}"));
                cx.notify();
                return;
            }
        }
        self.accounts.pending = Some(pending);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let ended = this.update(cx, |this, _| {
                    let pending = this.accounts.pending.as_mut().filter(|p| p.turn == turn)?;
                    Some(pending.running.as_mut()?.poll())
                });
                match ended {
                    Ok(Some(None)) => {}
                    Ok(Some(Some(ok))) => {
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.sign_in_ended(ok, window, cx);
                        });
                        break;
                    }
                    _ => break,
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        if self
            .accounts
            .pending
            .as_ref()
            .is_some_and(|p| p.running.is_some())
        {
            let cancelled = self.accounts.pending.take();
            if cancelled.is_some_and(|p| self.was_adding(&p.id, p.new.is_some())) {
                cx.emit(SettingsEvent::AccountStepEnded);
            }
            cx.notify();
        }
    }

    /// Whether a sign-in of `id` was one that adds an account.
    fn was_adding(&self, id: &Option<String>, new: bool) -> bool {
        new || (id.is_none() && self.settings.first_account_removed)
    }

    fn sign_in_ended(&mut self, ok: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.accounts.pending.as_mut() else {
            return;
        };
        pending.running = None;
        // Cancel goes now.
        self.keep_row_focus(ROW, window, cx);
        let Some(pending) = self.accounts.pending.as_ref() else {
            return;
        };
        let (turn, id, account) = (pending.turn, pending.id.clone(), pending.new.clone());
        if !ok {
            self.sign_in_failed(id, cx);
            return;
        }
        let account = account.or_else(|| self.account(id.as_deref()?));
        let folder = account
            .map(|account| accounts::folder(&self.dirs, &account))
            .transpose();
        let first = pending.first.clone();
        let program = self.claude();
        let job = cx.background_spawn(async move {
            folder.and_then(|folder| match folder {
                None => accounts::status_first(&program, &first),
                Some(folder) => accounts::status(&program, Some(&folder)),
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let login = Login::from_status(job.await);
            let _ = this.update_in(cx, |this, window, cx| {
                if this.accounts.pending.as_ref().map(|p| p.turn) != Some(turn) {
                    return;
                }
                if !matches!(login, Login::In { .. }) {
                    this.sign_in_failed(id, cx);
                    return;
                }
                this.note_email(id.clone(), &login, cx);
                let mut pending = this.accounts.pending.take();
                let new = pending.as_ref().is_some_and(|p| p.new.is_some());
                let adding = this.was_adding(&id, new);
                if adding && id.is_none() {
                    this.change_accounts(|s| s.first_account_removed = false, cx);
                }
                if let Some(account) = pending.as_ref().and_then(|p| p.new.clone()) {
                    let added = account.clone();
                    if !this.change_accounts(|s| s.accounts.push(added), cx) {
                        return;
                    }
                    if let Some(pending) = &mut pending {
                        pending.new = None;
                    }
                    this.accounts.logins.insert(id.clone(), login.clone());
                    this.name_input(Some(account.id), account.name, window, cx);
                }
                this.accounts.logins.insert(id, login);
                if adding {
                    cx.emit(SettingsEvent::AccountStepEnded);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn sign_in_failed(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let added = self
            .accounts
            .pending
            .take()
            .is_some_and(|p| p.new.is_some());
        self.accounts.message = Some("The sign-in did not finish.".to_owned());
        if self.was_adding(&id, added) {
            cx.emit(SettingsEvent::AccountStepEnded);
        }
        if !added {
            self.check_login(id, cx);
        }
        cx.notify();
    }

    /// The rows of the section, the one being added last.
    pub fn account_rows(&self, cx: &gpui::App) -> Vec<Row> {
        let pending = self.accounts.pending.as_ref();
        let retro = kiln_core::retro::store::running(&self.dirs);
        let state = |id: Option<&str>| RowState {
            waiting: pending.is_some_and(|p| p.id.as_deref() == id && p.running.is_some()),
            signing_in: pending.is_some(),
            in_use: self.used(id, retro, cx),
            confirming: self.accounts.asked.as_ref().map(Option::as_deref) == Some(id),
        };
        let login = |id: Option<&str>| self.accounts.logins.get(&id.map(str::to_owned));
        let mut settings = self.settings.clone();
        settings
            .accounts
            .extend(pending.and_then(|p| p.new.clone()));
        // The removed first account has no row, save while it is being brought back.
        let removed = settings.first_account_removed
            && !pending.is_some_and(|p| p.id.is_none() && p.new.is_none());
        let colours = std::iter::once(settings.first_account_colour.as_str())
            .chain(settings.accounts.iter().map(|a| a.colour.as_str()));
        self.shown_names(&settings, cx)
            .iter()
            .zip(colours)
            .filter(|(n, _)| !(removed && n.id.is_none()))
            .map(|(n, colour)| {
                let id = n.id.as_deref();
                row(id, &n.name, colour, login(id), state(id))
            })
            .collect()
    }

    pub fn account_message(&self) -> Option<&str> {
        self.accounts.message.as_deref()
    }

    fn account_row(&self, row: Row, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (dark, muted, border) = (theme.mode.is_dark(), theme.muted_foreground, theme.border);
        let key = row.id.clone().unwrap_or_else(|| "first".to_owned());
        let part = |what: &str| SharedString::from(format!("account-{what}-{key}"));
        let dot = |c: gpui::Hsla| div().flex_none().size(px(12.0)).rounded_full().bg(c);
        let input = self.accounts.names.get(&row.id);
        let name = match input {
            Some(input) => div().flex_1().min_w_0().child(Input::new(input)),
            None => div()
                .flex_1()
                .min_w_0()
                .text_size(text::BODY)
                .child(row.name.clone()),
        };
        let button = |what: &str, label: &'static str| {
            Button::new(part(what))
                .ghost()
                .h(HIT_TARGET)
                .label(label)
                .accessibility_label(format!("{label}: {}", row.name))
        };
        let mut col = div()
            .flex()
            .flex_col()
            .gap(space::XS)
            .p(space::SM)
            .border_1()
            .border_color(border)
            .rounded(theme.radius)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(space::SM)
                    .child(dot(colour(&row.colour, dark).unwrap_or(muted)))
                    .child(name),
            )
            .child(
                div()
                    .text_size(text::SMALL)
                    .text_color(muted)
                    .child(row.line.clone()),
            );
        if input.is_some() {
            let swatches = COLOURS.iter().map(|&(name, ..)| {
                let of = row.id.clone();
                Button::new(part(name))
                    .ghost()
                    .h(HIT_TARGET)
                    .w(HIT_TARGET)
                    .selected(row.colour == name)
                    .accessibility_label(format!("Colour {name}"))
                    .tooltip(name)
                    .child(dot(colour(name, dark).unwrap_or(muted)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_account_colour(of.as_deref(), name, cx)
                    }))
            });
            col = col.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(space::XS)
                    .children(swatches)
                    .child(div().text_size(text::SMALL).child(row.colour.clone())),
            );
        }
        let mut buttons = div().flex().flex_wrap().items_center().gap(space::SM);
        if row.waiting {
            buttons = buttons.child(button("cancel", "Cancel").on_click(cx.listener(
                |this, _, window, cx| {
                    this.keep_row_focus(ROW, window, cx);
                    this.cancel_sign_in(cx);
                },
            )));
        }
        if row.can_sign_in {
            let id = row.id.clone();
            let out = self.accounts.logins.get(&None) == Some(&Login::Out);
            let label = if row.id.is_none() && out {
                "Sign in"
            } else {
                "Sign in again"
            };
            let sign_in =
                button("sign-in", label).on_click(cx.listener(move |this, _, window, cx| {
                    this.keep_row_focus(ROW, window, cx);
                    this.sign_in_again(id.as_deref(), window, cx);
                }));
            #[cfg(test)]
            let sign_in = if row.id.is_none() {
                let seen = self.accounts.first_sign_in.clone();
                gpui::ParentElement::child(
                    sign_in,
                    gpui::canvas(move |bounds, _, _| seen.set(bounds), |_, _, _, _| ())
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                )
            } else {
                sign_in
            };
            buttons = buttons.child(sign_in);
        }
        if row.can_remove && !row.confirming {
            let id = row.id.clone();
            buttons = buttons.child(button("remove", "Remove").on_click(cx.listener(
                move |this, _, window, cx| {
                    this.keep_row_focus(ROW, window, cx);
                    this.ask_remove_account(id.as_deref(), cx);
                },
            )));
        }
        col = col.child(buttons);
        if row.in_use {
            col = col.child(
                div()
                    .text_size(text::SMALL)
                    .text_color(muted)
                    .child("Remove is off while Claude runs on it."),
            );
        }
        if row.confirming {
            col = col.child(self.removal_question(&row, button, cx));
        }
        col
    }
}

fn draw(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    if !view.accounts.checked {
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this, cx| this.check_accounts(cx));
        })
        .detach();
    }
    let rows: Vec<Div> = view
        .account_rows(cx)
        .into_iter()
        .map(|row| view.account_row(row, cx))
        .collect();
    let add = Button::new("account-add")
        .h(HIT_TARGET)
        .label("+ Add account")
        .on_click(cx.listener(|this, _, window, cx| {
            this.keep_row_focus(ROW, window, cx);
            if this.settings.first_account_removed {
                this.ask_which_account(cx);
            } else {
                this.add_account(window, cx);
            }
        }));
    let add = if view.accounts.pending.is_some() {
        gpui_component::Disableable::disabled(add, true)
    } else {
        add
    };
    let add = if view.accounts.adding {
        view.which_account(cx)
    } else {
        div().flex().child(add)
    };
    let message = view.account_message().map(str::to_owned);
    div()
        .flex()
        .flex_col()
        .gap(space::SM)
        .children(rows)
        .child(add)
        .children(message.map(|m| crate::ui::error_text(&m, cx)))
}
