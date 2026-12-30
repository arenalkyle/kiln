//! The phone (ADR-0023): the switch, the `tailscale serve` command, pairing and the paired
//! phones. Everything under the switch acts at once, not on Save.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
    Bounds, ClipboardItem, Context, Div, SharedString, Window, canvas, div, fill, point,
    prelude::*, px, size,
};
use gpui_component::ActiveTheme;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use kiln_core::Settings;
use qrcodegen::{QrCode, QrCodeEcc};

use crate::phone::push::Kind;
use crate::phone::{self, Status, tailscale::serve_command};
use crate::settings_view::registry::{Control, Section, Setting};
use crate::settings_view::{SettingsView, switch};
use crate::tokens::{HIT_TARGET, space, text};
use crate::ui::error_text;

/// The side of one module of the QR code, and the white around it in modules.
const MODULE: f32 = 4.0;
const QUIET: i32 = 4;

pub(in crate::settings_view) struct State {
    phone_on: bool,
    phone_keep_awake: bool,
    /// The kinds of notification switched off.
    phone_notify_off: Vec<String>,
}

impl State {
    pub(in crate::settings_view) fn new(
        s: &Settings,
        _: &mut Window,
        _: &mut Context<SettingsView>,
    ) -> Self {
        Self {
            phone_on: s.phone.on,
            phone_keep_awake: s.phone.keep_awake,
            phone_notify_off: s.phone.notify_off.clone(),
        }
    }
}

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Phone",
    rows: &[Setting {
        key: "phone",
        name: "Phone access",
        description: "Answer cards from a phone on your own Tailscale network.",
        default: "Off",
        control: Some(Control {
            labelled: true,
            draw,
            store: |view, s, _, _| {
                s.phone.on = view.phone.phone_on;
                s.phone.keep_awake = view.phone.phone_keep_awake;
                s.phone.notify_off.clone_from(&view.phone.phone_notify_off);
            },
            reset: Some(|view, s, _, cx| {
                view.phone.phone_on = s.phone.on;
                view.phone.phone_keep_awake = s.phone.keep_awake;
                view.phone.phone_notify_off.clone_from(&s.phone.notify_off);
                cx.notify();
            }),
        }),
    }],
};

impl SettingsView {
    /// Draws the page again when a phone pairs, a code runs out or Tailscale answers.
    pub(in crate::settings_view) fn watch_phone(cx: &mut Context<Self>) {
        let mut seen = phone::version(cx);
        if seen.is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let alive = this.update(cx, |_, cx| {
                    let now = phone::version(cx);
                    if now != seen {
                        seen = now;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}

fn button(id: impl Into<SharedString>, label: &'static str) -> Button {
    Button::new(id.into()).h(HIT_TARGET).label(label)
}

fn draw(view: &SettingsView, row: &Setting, cx: &mut Context<SettingsView>) -> Div {
    let toggle = switch(row, view.phone.phone_on, true, cx, |this, on, cx| {
        this.phone.phone_on = on;
        cx.notify();
    });
    let mut col = div().flex().flex_col().gap(space::SM).child(toggle);
    let status = phone::status(cx);
    if view.phone.phone_on {
        col = col.child(
            Checkbox::new("setting-phone-keep-awake")
                .min_h(HIT_TARGET)
                .py(space::XS)
                .label("Keep the computer awake while something waits")
                .checked(view.phone.phone_keep_awake)
                .on_click(cx.listener(|this, on: &bool, _, cx| {
                    this.phone.phone_keep_awake = *on;
                    cx.notify();
                })),
        );
        col = col.child(div().text_size(text::SMALL).child(
            "Notify a paired phone while you are away from the computer. Switch it on in the \
             app on the phone. The mute button stops it.",
        ));
        for kind in Kind::ALL {
            let key = kind.key();
            col = col.child(
                Checkbox::new(SharedString::from(format!("setting-phone-notify-{key}")))
                    .min_h(HIT_TARGET)
                    .py(space::XS)
                    .label(kind.label())
                    .checked(!view.phone.phone_notify_off.iter().any(|k| k == key))
                    .on_click(cx.listener(move |this, on: &bool, _, cx| {
                        this.phone.phone_notify_off.retain(|k| k != key);
                        if !*on {
                            this.phone.phone_notify_off.push(key.to_owned());
                        }
                        cx.notify();
                    })),
            );
        }
        if let Some(e) = phone::error(cx) {
            col = col.child(error_text(&e, cx)).child(div().flex().child(
                button("phone-retry", "Try again").on_click(cx.listener(|_, _, _, cx| {
                    phone::retry(cx);
                    cx.notify();
                })),
            ));
        } else if let Some((status, port)) = status.as_ref().and_then(|s| Some((s, s.port?))) {
            col = col.child(server(status, port, cx));
        } else {
            col = col.child(div().text_size(text::SMALL).child("Save to switch it on."));
        }
    }
    // Shown with Phone off too: what switching off left behind, and the phones to unpair.
    match status {
        Some(status) => col
            .children(status.note.as_ref().map(|n| error_text(n, cx)))
            .child(phones(&status, cx)),
        None => col,
    }
}

fn server(status: &Status, port: u16, cx: &mut Context<SettingsView>) -> Div {
    let mut col = div()
        .flex()
        .flex_col()
        .gap(space::SM)
        .child(format!(
            "Listening on 127.0.0.1:{port}, this computer only."
        ))
        .children(status.problem.as_ref().map(|p| error_text(p, cx)));
    let check = button("phone-check", "Check again")
        .ghost()
        .on_click(cx.listener(|_, _, _, cx| {
            phone::look(cx);
            cx.notify();
        }));
    if status.busy {
        col = col.child("Asking Tailscale...");
    }
    if let Some(route) = &status.route {
        let https = route.https_port;
        if let Some(off) = &route.funnel {
            col = col.child(error_text(
                &format!(
                    "Funnel puts Kiln on the public internet, so Kiln refuses every request. \
                     Turn it off with: {off}"
                ),
                cx,
            ));
        }
        if route.served {
            col = col
                .child(format!("On your Tailscale network at {}", route.address))
                .child(
                    div()
                        .text_size(text::SMALL)
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "To stop sharing: tailscale serve --https={https} off"
                        )),
                )
                .child(div().flex().child(check));
            if route.funnel.is_none() {
                col = col.child(pairing(status, &route.address, cx));
            }
        } else {
            let command = serve_command(https, port);
            let copied = command.clone();
            col =
                col.child("To reach it from your phone, Kiln runs this command:")
                    .child(
                        div()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(command),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(button("phone-run", "Run it").on_click(cx.listener(
                                move |_, _, _, cx| {
                                    phone::share(https, cx);
                                    cx.notify();
                                },
                            )))
                            .child(button("phone-copy", "Copy").ghost().on_click(
                                move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copied.clone(),
                                    ));
                                },
                            ))
                            .child(check),
                    );
        }
    } else {
        col = col.child(div().flex().child(check));
    }
    col
}

fn pairing(status: &Status, address: &str, cx: &mut Context<SettingsView>) -> Div {
    let col = div().flex().flex_col().gap(space::SM);
    let Some(code) = &status.code else {
        return col.child(
            div()
                .flex()
                .child(button("phone-pair", "Pair a phone").on_click(cx.listener(
                    |_, _, _, cx| {
                        phone::pairing(true, cx);
                        cx.notify();
                    },
                ))),
        );
    };
    let url = format!("{address}/pair#{code}");
    let (first, last) = code.split_at(code.len() / 2);
    col.child("Scan with the phone's camera. The code works once, for 5 minutes.")
        .children(
            QrCode::encode_text(&url, QrCodeEcc::Medium)
                .ok()
                .map(picture),
        )
        .child(format!("{address}/pair"))
        .child(format!("Code: {first}-{last}"))
        .child(
            div()
                .flex()
                .child(
                    button("phone-cancel", "Cancel pairing")
                        .ghost()
                        .on_click(cx.listener(|_, _, _, cx| {
                            phone::pairing(false, cx);
                            cx.notify();
                        })),
                ),
        )
}

/// Black on white in every theme, so that cameras read it.
fn picture(qr: QrCode) -> Div {
    let side = px(MODULE * (qr.size() + 2 * QUIET) as f32);
    div().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                window.paint_quad(fill(bounds, gpui::white()));
                for y in 0..qr.size() {
                    for x in 0..qr.size() {
                        if qr.get_module(x, y) {
                            let at = |n: i32| px(MODULE * (n + QUIET) as f32);
                            let origin = bounds.origin + point(at(x), at(y));
                            let module = size(px(MODULE), px(MODULE));
                            window.paint_quad(fill(Bounds::new(origin, module), gpui::black()));
                        }
                    }
                }
            },
        )
        .size(side),
    )
}

/// "just now", "5 min ago", "3 h ago" or "2 days ago".
fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86_400 => format!("{} h ago", seconds / 3600),
        86_400..172_800 => "1 day ago".into(),
        _ => format!("{} days ago", seconds / 86_400),
    }
}

fn phones(status: &Status, cx: &mut Context<SettingsView>) -> Div {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    status
        .phones
        .iter()
        .fold(div().flex().flex_col().gap(space::XS), |col, device| {
            let user = device
                .user
                .as_ref()
                .map(|u| format!(", {u}"))
                .unwrap_or_default();
            let id = device.id.clone();
            col.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(format!(
                        "{}{user}, seen {}",
                        device.name,
                        ago(now.saturating_sub(device.last_seen))
                    ))
                    .child(
                        button(format!("phone-unpair-{id}"), "Unpair")
                            .ghost()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                phone::unpair(&id, cx);
                                cx.notify();
                            })),
                    ),
            )
        })
}
