//! The retro: its switch and what it costs, when a pattern becomes a card, and the Sessions run
//! outside Kiln.

use std::ops::RangeInclusive;

use gpui::{App, AppContext as _, Context, Div, Entity, SharedString, Window, div, prelude::*, px};
use gpui_component::ActiveTheme as _;
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputState};
use kiln_core::Settings;
use kiln_core::Workspace;
use kiln_core::retro::store::{self, RetroRecord};
use kiln_core::settings::{RETRO_COUNT_RANGE, RETRO_DAYS_RANGE};

use crate::settings_view::SettingsView;
use crate::settings_view::registry::{Control, Errors, Part, Section, Setting};
use crate::tokens::{HIT_TARGET, space, text};

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Retro",
    rows: &[Setting {
        key: "retro",
        name: "Retro",
        description: "What Kiln learns from ended Sessions: the switch and its cost, when a \
                      pattern becomes a card, the smallest Session, and Claude Sessions run \
                      outside Kiln. Nothing of a retro leaves this computer, apart from the text \
                      Haiku reads.",
        default: "Off",
        changes: Part::Card,
        control: Some(Control {
            labelled: true,
            draw,
            store: save,
            reset: Some(|view, s, window, cx| view.retro.show(s, window, cx)),
        }),
    }],
};

pub(in crate::settings_view) struct State {
    on: bool,
    outside: bool,
    times: Entity<InputState>,
    sessions: Entity<InputState>,
    days: Entity<InputState>,
    min_tokens: Entity<InputState>,
    /// What one call has cost on average, once the records are read.
    cost: Option<String>,
}

impl State {
    pub(in crate::settings_view) fn new(
        s: &Settings,
        window: &mut Window,
        cx: &mut Context<SettingsView>,
    ) -> Self {
        let mut input = |value: String| {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
            cx.observe(&input, |_, _, cx| cx.notify()).detach();
            input
        };
        Self {
            on: s.retro.on,
            outside: s.retro.outside,
            times: input(s.retro.times.to_string()),
            sessions: input(s.retro.sessions.to_string()),
            days: input(s.retro.days.to_string()),
            min_tokens: input(s.retro.min_tokens.to_string()),
            cost: None,
        }
    }

    fn show(&mut self, s: &Settings, window: &mut Window, cx: &mut Context<SettingsView>) {
        self.on = s.retro.on;
        self.outside = s.retro.outside;
        for (input, value) in [
            (&self.times, s.retro.times.to_string()),
            (&self.sessions, s.retro.sessions.to_string()),
            (&self.days, s.retro.days.to_string()),
            (&self.min_tokens, s.retro.min_tokens.to_string()),
        ] {
            input.update(cx, |i, cx| i.set_value(value, window, cx));
        }
        cx.notify();
    }
}

/// The average of the retro's own calls.
fn average(records: &[RetroRecord]) -> String {
    let spent = store::add_up(records).spent;
    let t = spent.tokens;
    let tokens = t.input + t.cache_write + t.cache_read + t.output;
    match spent.calls {
        0 => "No call has been made yet, so its cost is not known.".to_owned(),
        calls => {
            let micros = spent.cost_micros / calls;
            format!(
                "A call has cost about {} tokens (${}.{:04}) on average, over {calls} calls.",
                tokens / calls,
                micros / 1_000_000,
                micros % 1_000_000 / 100
            )
        }
    }
}

impl SettingsView {
    /// Reads what the retro's calls have cost, off the UI thread.
    pub(in crate::settings_view) fn watch_retro(&self, cx: &mut Context<Self>) {
        let Some(root) = self.settings.workspace_path.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let cost = cx
                .background_executor()
                .spawn(async move {
                    Workspace::open(&root)
                        .ok()
                        .map(|ws| average(&store::records(&ws)))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.retro.cost = cost;
                cx.notify();
            });
        })
        .detach();
    }
}

fn number<T: std::str::FromStr + PartialOrd>(
    input: &Entity<InputState>,
    range: RangeInclusive<T>,
    cx: &App,
) -> Option<T> {
    let n = input.read(cx).value().trim().parse::<T>().ok()?;
    range.contains(&n).then_some(n)
}

fn save(view: &SettingsView, s: &mut Settings, errors: &mut Errors, cx: &App) {
    let state = &view.retro;
    s.retro.on = state.on;
    s.retro.outside = state.outside;
    let mut wrong = |message: &str| {
        errors.insert("retro".into(), message.into());
    };
    match number(&state.times, RETRO_COUNT_RANGE, cx) {
        Some(n) => s.retro.times = n,
        None => wrong("Times seen: enter a whole number from 1 to 1000"),
    }
    match number(&state.sessions, RETRO_COUNT_RANGE, cx) {
        Some(n) => s.retro.sessions = n,
        None => wrong("Sessions: enter a whole number from 1 to 1000"),
    }
    match number(&state.days, RETRO_DAYS_RANGE, cx) {
        Some(n) => s.retro.days = n,
        None => wrong("Days: enter a whole number from 1 to 3650"),
    }
    match number(&state.min_tokens, 0..=u64::MAX, cx) {
        Some(n) => s.retro.min_tokens = n,
        None => wrong("Smallest Session: enter a whole number of tokens"),
    }
}

fn check(
    id: &'static str,
    label: &'static str,
    on: bool,
    cx: &mut Context<SettingsView>,
    set: fn(&mut State, bool),
) -> Checkbox {
    Checkbox::new(SharedString::from(id))
        .min_h(HIT_TARGET)
        .py(space::XS)
        .label(label)
        .checked(on)
        .on_click(cx.listener(move |this, on: &bool, _, cx| {
            set(&mut this.retro, *on);
            cx.notify();
        }))
}

fn draw(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    let state = &view.retro;
    let muted = cx.theme().muted_foreground;
    let note = |words: String| {
        div()
            .text_size(text::SMALL)
            .text_color(muted)
            .child(SharedString::from(words))
    };
    let field = |label: &'static str, input: &Entity<InputState>| {
        div()
            .flex()
            .items_center()
            .gap(space::SM)
            .child(div().w(px(110.0)).child(Input::new(input)))
            .child(div().text_size(text::SMALL).child(label))
    };
    div()
        .flex()
        .flex_col()
        .gap(space::XS)
        .child(check(
            "setting-retro-on",
            "Read ended Sessions (retro)",
            state.on,
            cx,
            |s, on| s.on = on,
        ))
        .children(state.cost.clone().map(note))
        .child(note("A card needs a pattern seen this often:".to_owned()))
        .child(field("times", &state.times))
        .child(field("Sessions, at least", &state.sessions))
        .child(field("days back", &state.days))
        .child(field(
            "tokens: smaller Sessions are not read",
            &state.min_tokens,
        ))
        .child(check(
            "setting-retro-outside",
            "Also read Claude Sessions run outside Kiln",
            state.outside,
            cx,
            |s, on| s.outside = on,
        ))
        .child(note(
            "Nothing of a retro leaves this computer, apart from the text Haiku reads.".to_owned(),
        ))
}
