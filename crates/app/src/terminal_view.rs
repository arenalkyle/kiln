//! GPUI view onto a [`TerminalHandle`]. Owns only view state (sub-line scroll,
//! focus, layout metrics); the pty and emulator live in the handle.

//! GPUI view onto a terminal in `kiln-core`'s service. Owns only view state (sub-line scroll,
//! focus, layout metrics); the pty and emulator live in core.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    App, Bounds, Context, EventEmitter, FocusHandle, Focusable, FontStyle, FontWeight, Hsla,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollEvent, SharedString, StrikethroughStyle, Task, TextAlign, TextRun, UnderlineStyle,
    Window, actions, canvas, div, fill, font, point, prelude::*, px, size,
};
use gpui_component::{ActiveTheme, Theme};
use kiln_core::terminal::colors::Palette;
use kiln_core::terminal::keys::{KeyMods, encode_key};
use kiln_core::terminal::mouse::{self, Cell as MCell, MouseAction, MouseButtonKind, MouseMods};
use kiln_core::terminal::scroll::{WheelOutcome, WheelRouter};
use kiln_core::terminal::snapshot::Snapshot;
use kiln_core::terminal::{CursorShape, GridSize, Rgb, TermMode, TerminalHandle};

actions!(kiln_terminal, [Paste]);

/// Emitted when something a tab bar shows (title, exit state) changed.
pub struct TerminalChanged;

/// Number of canvas paints so far (used by the smoke test).
pub static PAINTS: AtomicU64 = AtomicU64::new(0);

const FONT_SIZE: f32 = 14.0;

#[cfg(target_os = "windows")]
pub const FONT_FAMILY: &str = "Consolas";
#[cfg(target_os = "macos")]
pub const FONT_FAMILY: &str = "Menlo";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const FONT_FAMILY: &str = "DejaVu Sans Mono";

#[derive(Clone, Copy, Default)]
struct Metrics {
    origin: Point<Pixels>,
    cell_w: f32,
    cell_h: f32,
    cols: usize,
    rows: usize,
}

pub struct TerminalView {
    handle: TerminalHandle,
    focus: FocusHandle,
    router: WheelRouter,
    metrics: Rc<Cell<Metrics>>,
    want_focus: bool,
    pressed: Option<MouseButtonKind>,
    last_cell: Option<MCell>,
    /// Title and exit code last reported through [`TerminalChanged`].
    reported: (Option<String>, Option<u32>),
    _wake: Task<()>,
}

impl EventEmitter<TerminalChanged> for TerminalView {}

pub fn rgb_to_hsla(c: Rgb) -> Hsla {
    gpui::rgb((c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32).into()
}

fn to_rgb(c: Hsla) -> Rgb {
    let c = gpui::Rgba::from(c);
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgb {
        r: b(c.r),
        g: b(c.g),
        b: b(c.b),
    }
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Rgb {
        r: m(a.r, b.r),
        g: m(a.g, b.g),
        b: m(a.b, b.b),
    }
}

/// The terminal palette of the active theme: its foreground, background and ANSI colours.
pub fn theme_palette(theme: &Theme) -> Palette {
    let (fg, bg) = (to_rgb(theme.foreground), to_rgb(theme.background));
    let t = |c: Hsla| to_rgb(c);
    Palette {
        fg,
        bg,
        ansi: [
            mix(bg, fg, 0.25),
            t(theme.red),
            t(theme.green),
            t(theme.yellow),
            t(theme.blue),
            t(theme.magenta),
            t(theme.cyan),
            mix(bg, fg, 0.85),
            mix(bg, fg, 0.5),
            t(theme.red_light),
            t(theme.green_light),
            t(theme.yellow_light),
            t(theme.blue_light),
            t(theme.magenta_light),
            t(theme.cyan_light),
            fg,
        ],
    }
}

impl TerminalView {
    /// The wake-up task is app-level (not tied to a window) so the view can move between windows.
    pub fn new(handle: TerminalHandle, cx: &mut Context<Self>) -> Self {
        let rx = handle.subscribe();
        let h2 = handle.clone();
        let wake = cx.spawn(async move |this, cx| {
            while rx.recv_async().await.is_ok() {
                h2.ack_wake();
                if this.update(cx, |t, cx| t.refresh(cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            handle,
            focus: cx.focus_handle(),
            router: WheelRouter::default(),
            metrics: Rc::new(Cell::new(Metrics::default())),
            want_focus: true,
            pressed: None,
            last_cell: None,
            reported: (None, None),
            _wake: wake,
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let state = (self.handle.title(), self.handle.exit_status());
        if state != self.reported {
            self.reported = state;
            cx.emit(TerminalChanged);
        }
        cx.notify();
    }

    pub fn request_focus(&mut self, cx: &mut Context<Self>) {
        self.want_focus = true;
        cx.notify();
    }

    fn cell_at(&self, pos: Point<Pixels>) -> MCell {
        let m = self.metrics.get();
        let x = (pos.x - m.origin.x).as_f32().max(0.0);
        let y = (pos.y - m.origin.y).as_f32().max(0.0);
        MCell {
            col: ((x / m.cell_w.max(1.0)) as usize).min(m.cols.saturating_sub(1)),
            row: ((y / m.cell_h.max(1.0)) as usize).min(m.rows.saturating_sub(1)),
        }
    }

    fn mode(&self) -> TermMode {
        self.handle.with_model(|m| m.mode())
    }

    fn send_mouse(
        &self,
        button: MouseButtonKind,
        action: MouseAction,
        mods: MouseMods,
        cell: MCell,
    ) {
        let sgr = self.mode().contains(TermMode::SGR_MOUSE);
        if let Some(bytes) = mouse::encode(sgr, button, action, mods, cell) {
            self.handle.write(&bytes);
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        if m.platform || m.function {
            return;
        }
        let key_char = ks.key_char.as_deref();
        // AltGr on Windows reports ctrl+alt with the composed character.
        let bytes = if m.control && m.alt && key_char.is_some_and(|s| !s.is_empty()) {
            key_char.map(|s| s.as_bytes().to_vec())
        } else {
            let mods = KeyMods {
                ctrl: m.control,
                alt: m.alt,
                shift: m.shift,
            };
            let app_cursor = self.mode().contains(TermMode::APP_CURSOR);
            encode_key(&ks.key, key_char, mods, app_cursor)
        };
        if let Some(bytes) = bytes {
            self.handle.with_model(|t| t.scroll_to_bottom());
            self.router.pixel.reset();
            self.handle.write_user(&bytes);
            cx.notify();
        }
    }

    fn on_paste(&mut self, _: &Paste, _w: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.handle.with_model(|t| t.scroll_to_bottom());
            self.router.pixel.reset();
            self.handle.paste(&text);
            cx.notify();
        }
    }

    fn on_scroll(&mut self, ev: &ScrollEvent, _w: &mut Window, cx: &mut Context<Self>) {
        let m = self.metrics.get();
        let lh = m.cell_h.max(1.0);
        let dy = ev.delta.pixel_delta(px(lh)).y.as_f32();
        let mods = MouseMods {
            shift: ev.modifiers.shift,
            alt: ev.modifiers.alt,
            ctrl: ev.modifiers.control,
        };
        let cell = self.cell_at(ev.position);
        let router = &mut self.router;
        let outcome = self
            .handle
            .with_model(|t| router.route(t, dy, lh, mods, cell));
        match outcome {
            WheelOutcome::Report(bytes) | WheelOutcome::Keys(bytes) => self.handle.write(&bytes),
            WheelOutcome::Scrolled(_) => cx.notify(),
            WheelOutcome::None => {}
        }
    }

    fn button_kind(b: MouseButton) -> Option<MouseButtonKind> {
        match b {
            MouseButton::Left => Some(MouseButtonKind::Left),
            MouseButton::Middle => Some(MouseButtonKind::Middle),
            MouseButton::Right => Some(MouseButtonKind::Right),
            _ => None,
        }
    }

    fn mods_of(m: gpui::Modifiers) -> MouseMods {
        MouseMods {
            shift: m.shift,
            alt: m.alt,
            ctrl: m.control,
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some(button) = Self::button_kind(ev.button) else {
            return;
        };
        if self.mode().intersects(TermMode::MOUSE_MODE) && !ev.modifiers.shift {
            let cell = self.cell_at(ev.position);
            self.pressed = Some(button);
            self.last_cell = Some(cell);
            self.send_mouse(
                button,
                MouseAction::Press,
                Self::mods_of(ev.modifiers),
                cell,
            );
        }
    }

    fn on_mouse_up(&mut self, ev: &MouseUpEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        let Some(button) = Self::button_kind(ev.button) else {
            return;
        };
        if self.pressed.take() == Some(button) {
            let cell = self.cell_at(ev.position);
            self.send_mouse(
                button,
                MouseAction::Release,
                Self::mods_of(ev.modifiers),
                cell,
            );
        }
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        let mode = self.mode();
        let Some(button) = self.pressed else { return };
        if !mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
            return;
        }
        let cell = self.cell_at(ev.position);
        if self.last_cell != Some(cell) {
            self.last_cell = Some(cell);
            self.send_mouse(button, MouseAction::Drag, Self::mods_of(ev.modifiers), cell);
        }
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

struct Prepared {
    snap: Snapshot,
    cell_w: f32,
    cell_h: f32,
    fg: Rgb,
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.want_focus {
            self.want_focus = false;
            window.focus(&self.focus, cx);
        }
        let focused = self.focus.is_focused(window);
        let pal = theme_palette(cx.theme());
        let handle = self.handle.clone();
        let metrics = self.metrics.clone();
        let frac = self.router.pixel.frac;

        div()
            .id(SharedString::from(format!(
                "terminal-{}",
                self.handle.id().0
            )))
            .size_full()
            .bg(rgb_to_hsla(pal.bg))
            .track_focus(&self.focus)
            .key_context("Terminal")
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(
                canvas(
                    move |bounds: Bounds<Pixels>, window: &mut Window, _cx: &mut App| {
                        let fnt = font(SharedString::from(FONT_FAMILY));
                        let fsize = px(FONT_SIZE);
                        let ts = window.text_system();
                        let id = ts.resolve_font(&fnt);
                        let cell_w = ts
                            .advance(id, fsize, 'm')
                            .map(|s| s.width.as_f32())
                            .unwrap_or(FONT_SIZE * 0.6)
                            .max(1.0);
                        let cell_h =
                            ((ts.ascent(id, fsize) + ts.descent(id, fsize).abs()).as_f32() * 1.1)
                                .ceil()
                                .max(FONT_SIZE);
                        let cols = ((bounds.size.width.as_f32() / cell_w) as usize).max(2);
                        let rows = ((bounds.size.height.as_f32() / cell_h) as usize).max(1);
                        handle.resize(GridSize { cols, lines: rows });
                        metrics.set(Metrics {
                            origin: bounds.origin,
                            cell_w,
                            cell_h,
                            cols,
                            rows,
                        });
                        let snap = handle.snapshot(frac > 0.0, &pal);
                        Prepared {
                            snap,
                            cell_w,
                            cell_h,
                            fg: pal.fg,
                        }
                    },
                    move |bounds, prep, window, cx| {
                        PAINTS.fetch_add(1, Ordering::Relaxed);
                        paint_snapshot(bounds, prep, frac, focused, window, cx);
                    },
                )
                .size_full(),
            )
    }
}

fn paint_snapshot(
    bounds: Bounds<Pixels>,
    prep: Prepared,
    frac: f32,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let Prepared {
        snap,
        cell_w,
        cell_h,
        fg,
    } = prep;
    let (cw, ch) = (px(cell_w), px(cell_h));
    let fsize = px(FONT_SIZE);
    let mask = gpui::ContentMask { bounds };
    window.with_content_mask(Some(mask), |window| {
        let y_of = |row: i32| bounds.origin.y + ch * row as f32 + px(frac);
        let x_of = |col: usize| bounds.origin.x + cw * col as f32;
        for row in &snap.rows {
            for bg in &row.bgs {
                let b = Bounds::new(
                    point(x_of(bg.col), y_of(row.row)),
                    size(cw * bg.cells as f32, ch),
                );
                window.paint_quad(fill(b, rgb_to_hsla(bg.color)));
            }
        }
        if let Some(cur) = snap.cursor {
            let b = Bounds::new(point(x_of(cur.col), y_of(cur.row)), size(cw, ch));
            let c = rgb_to_hsla(fg);
            match (focused, cur.shape) {
                (_, CursorShape::Hidden) => {}
                (true, CursorShape::Beam) => {
                    window.paint_quad(fill(Bounds::new(b.origin, size(px(2.0), ch)), c));
                }
                (true, CursorShape::Underline) => {
                    let o = point(b.origin.x, b.origin.y + ch - px(2.0));
                    window.paint_quad(fill(Bounds::new(o, size(cw, px(2.0))), c));
                }
                (true, _) => window.paint_quad(fill(b, Hsla { a: 0.7, ..c })),
                (false, _) => {
                    // Hollow cursor when unfocused.
                    for edge in [
                        Bounds::new(b.origin, size(cw, px(1.0))),
                        Bounds::new(
                            point(b.origin.x, b.origin.y + ch - px(1.0)),
                            size(cw, px(1.0)),
                        ),
                        Bounds::new(b.origin, size(px(1.0), ch)),
                        Bounds::new(
                            point(b.origin.x + cw - px(1.0), b.origin.y),
                            size(px(1.0), ch),
                        ),
                    ] {
                        window.paint_quad(fill(edge, c));
                    }
                }
            }
        }
        for row in &snap.rows {
            for seg in &row.segs {
                let mut f = font(SharedString::from(FONT_FAMILY));
                if seg.bold {
                    f.weight = FontWeight::BOLD;
                }
                if seg.italic {
                    f.style = FontStyle::Italic;
                }
                let color = rgb_to_hsla(seg.fg);
                let run = TextRun {
                    len: seg.text.len(),
                    font: f,
                    color,
                    background_color: None,
                    underline: seg.underline.then_some(UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(color),
                        wavy: false,
                    }),
                    strikethrough: seg.strike.then_some(StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(color),
                    }),
                };
                let force = if seg.wide { cw * 2.0 } else { cw };
                let line = window.text_system().shape_line(
                    SharedString::from(seg.text.clone()),
                    fsize,
                    &[run],
                    Some(force),
                );
                let _ = line.paint(
                    point(x_of(seg.col), y_of(row.row)),
                    ch,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
    });
}
