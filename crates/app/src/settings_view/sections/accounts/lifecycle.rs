//! Removing an account and bringing the first one back (ADR-0031).

use gpui::{
    AppContext as _, Context, Div, ParentElement as _, SharedString, Styled as _, Window, div,
};
use gpui_component::button::{Button, ButtonVariants};
use kiln_core::accounts::{self, First, share};

use crate::accounts_model::{FIRST_REMOVAL_TEXT, Login, Row, put_back, removal_text, take_out};
use crate::settings_view::{SettingsEvent, SettingsView};
use crate::tokens::{HIT_TARGET, space, text};

use super::{Pending, ROW};

impl SettingsView {
    /// Asks before removing; `None` is the first account.
    pub fn ask_remove_account(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        self.accounts.asked = Some(id.map(str::to_owned));
        cx.notify();
    }

    /// Takes the question back.
    pub fn keep_account(&mut self, cx: &mut Context<Self>) {
        self.accounts.asked = None;
        cx.notify();
    }

    /// Removes the account asked about: the first one is signed out and leaves the list, a
    /// further one loses its entry, then its login and its folder.
    pub fn remove_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.accounts.asked.take() else {
            return;
        };
        cx.notify();
        if self.accounts.pending.is_some() || self.in_use(id.as_deref(), cx) {
            return;
        }
        match id {
            Some(id) => self.remove_further(id, window, cx),
            None => self.remove_first(cx),
        }
    }

    /// Saved as removed first, so that nothing starts on the account while `claude auth logout`
    /// runs. The terminals own that job: the page may close before it ends.
    fn remove_first(&mut self, cx: &mut Context<Self>) {
        let Some(first) = self.first_account() else {
            self.accounts.message = Some("There is no home folder.".to_owned());
            return;
        };
        let Some(area) = self.accounts.area.as_ref().and_then(|a| a.upgrade()) else {
            return;
        };
        self.accounts.message = None;
        let program = self.claude();
        if self.drop_first(cx) {
            area.update(cx, |a, cx| a.sign_out_first(program, first, cx));
        }
    }

    /// The sign-out of the first account failed, and it is on the list again.
    pub(crate) fn first_sign_out_failed(&mut self, message: String, cx: &mut Context<Self>) {
        for kept in [&mut self.settings, &mut self.baseline] {
            kept.first_account_removed = false;
        }
        self.accounts.message = Some(message);
        self.check_login(None, cx);
        cx.notify();
    }

    /// Takes the first account off Kiln's list and leaves its login as it is.
    pub fn forget_first_account(&mut self, cx: &mut Context<Self>) {
        self.accounts.asked = None;
        cx.notify();
        if self.accounts.pending.is_none() && !self.in_use(None, cx) {
            self.accounts.message = None;
            self.drop_first(cx);
        }
    }

    fn drop_first(&mut self, cx: &mut Context<Self>) -> bool {
        let dropped = self.change_accounts(|s| s.first_account_removed = true, cx);
        if dropped {
            self.accounts.logins.remove(&None);
        }
        dropped
    }

    /// Keeps the page from starting anything else until the returned turn is answered.
    fn hold_page(&mut self, first: First) -> u64 {
        self.accounts.turn += 1;
        self.accounts.pending = Some(Pending {
            turn: self.accounts.turn,
            id: None,
            new: None,
            running: None,
            dirs: self.dirs.clone(),
            first,
        });
        self.accounts.turn
    }

    fn remove_further(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(account), Some(first)) = (self.account(&id), self.first_account()) else {
            return;
        };
        let folder = accounts::folder(&self.dirs, &account);
        let mut folders = Vec::new();
        let removed = self.change_accounts(|s| folders = take_out(s, &id), cx);
        if !removed {
            return;
        }
        let id = Some(id);
        self.accounts.names.remove(&id);
        self.accounts.logins.remove(&id);
        self.accounts.message = None;
        let (dirs, program, gone) = (self.dirs.clone(), self.claude(), account.clone());
        let job = cx.background_spawn(async move {
            let signed_out = match folder {
                Ok(f) if f.exists() && !share::overlap(&first.dir, &f) => {
                    accounts::sign_out(&program, Some(&f))
                }
                _ => Ok(()),
            };
            (signed_out, accounts::remove_folder(&dirs, &gone, &first))
        });
        cx.spawn_in(window, async move |this, cx| {
            let (signed_out, folder) = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match folder {
                    Err(e) => {
                        let back = account.clone();
                        if this.change_accounts(|s| put_back(s, back, folders), cx) {
                            let (id, name) = (account.id.clone(), account.name.clone());
                            this.name_input(Some(id), name, window, cx);
                            this.check_login(Some(account.id.clone()), cx);
                        }
                        this.accounts.message = Some(format!("Could not remove the account: {e}"));
                    }
                    Ok(_) => {
                        this.accounts.message = signed_out
                            .err()
                            .map(|e| format!("Removed, but signing out failed: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the Add account step for a Claude start that waits for one.
    pub fn ask_for_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_section_of(ROW, window, cx);
        self.ask_which_account(cx);
    }

    /// With the first account removed, adding asks whether to bring it back.
    pub(super) fn ask_which_account(&mut self, cx: &mut Context<Self>) {
        self.accounts.adding = true;
        cx.notify();
    }

    pub fn cancel_add(&mut self, cx: &mut Context<Self>) {
        self.accounts.adding = false;
        cx.emit(SettingsEvent::AccountStepEnded);
        cx.notify();
    }

    /// Brings the first account back, signing in only when it is signed out.
    pub fn add_first_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.accounts.pending.is_some() {
            return;
        }
        let area = self.accounts.area.as_ref().and_then(|a| a.upgrade());
        if area.is_some_and(|a| a.read(cx).signing_out_first()) {
            self.accounts.message = Some("The main account is still being signed out.".to_owned());
            cx.notify();
            return;
        }
        self.accounts.adding = false;
        self.accounts.message = None;
        let Some(first) = self.first_account() else {
            self.accounts.message = Some("There is no home folder.".to_owned());
            cx.notify();
            return;
        };
        let (turn, program) = (self.hold_page(first.clone()), self.claude());
        let job = cx.background_spawn(async move { accounts::status_first(&program, &first) });
        cx.spawn_in(window, async move |this, cx| {
            let status = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.accounts.pending.as_ref().map(|p| p.turn) != Some(turn) {
                    return;
                }
                this.accounts.pending = None;
                let why = status.as_ref().err().map(ToString::to_string);
                let login = Login::from_status(status);
                match login {
                    Login::In { .. } => {
                        this.note_email(None, &login, cx);
                        this.accounts.logins.insert(None, login);
                        this.change_accounts(|s| s.first_account_removed = false, cx);
                        cx.emit(SettingsEvent::AccountStepEnded);
                    }
                    Login::Out => this.sign_in_again(None, window, cx),
                    _ => {
                        let why = why.unwrap_or_else(|| "Claude did not answer".to_owned());
                        this.accounts.message = Some(format!("Could not add the account: {why}"));
                        cx.emit(SettingsEvent::AccountStepEnded);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The question about removing the account of `row`.
    pub(super) fn removal_question(
        &self,
        row: &Row,
        button: impl Fn(&str, &'static str) -> Button,
        cx: &mut Context<Self>,
    ) -> Div {
        let first = row.id.is_none();
        let asked = if first {
            FIRST_REMOVAL_TEXT
        } else {
            let account = row.id.as_deref().and_then(|id| self.account(id));
            removal_text(account.is_none_or(|a| a.dir.is_none()))
        };
        let mut buttons = div().flex().flex_wrap().gap(space::SM).child(
            button("confirm", "Remove account")
                .danger()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.keep_row_focus(ROW, window, cx);
                    this.remove_account(window, cx);
                })),
        );
        if first {
            buttons = buttons.child(button("forget", "Only remove from Kiln").on_click(
                cx.listener(|this, _, window, cx| {
                    this.keep_row_focus(ROW, window, cx);
                    this.forget_first_account(cx);
                }),
            ));
        }
        let keep = button("keep", if first { "Cancel" } else { "Keep" });
        buttons = buttons.child(keep.on_click(cx.listener(|this, _, window, cx| {
            this.keep_row_focus(ROW, window, cx);
            this.keep_account(cx);
        })));
        div()
            .flex()
            .flex_col()
            .gap(space::XS)
            .child(div().text_size(text::SMALL).child(asked))
            .child(buttons)
    }

    /// "Main account" or "New account".
    pub(super) fn which_account(&self, cx: &mut Context<Self>) -> Div {
        let button = |id: &'static str, label: &'static str| {
            Button::new(SharedString::from(id))
                .ghost()
                .h(HIT_TARGET)
                .label(label)
        };
        div()
            .flex()
            .flex_wrap()
            .gap(space::SM)
            .child(
                button("account-add-main", "Main account").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.keep_row_focus(ROW, window, cx);
                        this.add_first_account(window, cx);
                    },
                )),
            )
            .child(
                button("account-add-new", "New account").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.keep_row_focus(ROW, window, cx);
                        this.add_account(window, cx);
                    },
                )),
            )
            .child(button("account-add-cancel", "Cancel").on_click(cx.listener(
                |this, _, window, cx| {
                    this.keep_row_focus(ROW, window, cx);
                    this.cancel_add(cx);
                },
            )))
    }
}
