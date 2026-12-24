//! The main window's size and position across restarts (15.2). The clamping to a connected
//! display is [`WindowState::fit`].

use gpui::{
    App, Bounds, DisplayId, Pixels, PlatformDisplay, Window, WindowBounds, point, px, size,
};
use kiln_core::Dirs;
use kiln_core::ui_state::{Coordinates, Display, WindowState};
use std::rc::Rc;

/// Size of a main window that was never saved.
const DEFAULT_SIZE: (f32, f32) = (1100.0, 760.0);

fn id_of(display: &Rc<dyn PlatformDisplay>) -> Option<String> {
    display.uuid().ok().map(|u| u.to_string())
}

/// Where to open the main window: as it was last, moved onto a connected display if needed.
///
/// At `let primary = cx.primary_display().map(|d| …`: The primary display first: that is where a
/// lost window is centred.
pub fn restore(dirs: &Dirs, cx: &App) -> (WindowBounds, Option<DisplayId>) {
    let Some(saved) = WindowState::load(dirs) else {
        let size = size(px(DEFAULT_SIZE.0), px(DEFAULT_SIZE.1));
        return (
            WindowBounds::Windowed(Bounds::centered(None, size, cx)),
            None,
        );
    };
    let mut all = cx.displays();
    let primary = cx.primary_display().map(|d| d.id());
    all.sort_by_key(|d| Some(d.id()) != primary);
    let displays: Vec<Display> = all
        .iter()
        .map(|d| {
            let b = d.visible_bounds();
            Display {
                id: id_of(d),
                x: b.origin.x.as_f32(),
                y: b.origin.y.as_f32(),
                width: b.size.width.as_f32(),
                height: b.size.height.as_f32(),
            }
        })
        .collect();
    let (w, index) = saved.fit(&displays, Coordinates::native());
    let bounds: Bounds<Pixels> =
        Bounds::new(point(px(w.x), px(w.y)), size(px(w.width), px(w.height)));
    let bounds = if w.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    (bounds, index.map(|i| all[i].id()))
}

/// The window as it should be remembered. Full screen is not restored.
pub fn current(window: &Window, cx: &App) -> WindowState {
    let (bounds, maximized) = match window.window_bounds() {
        WindowBounds::Windowed(b) | WindowBounds::Fullscreen(b) => (b, false),
        WindowBounds::Maximized(b) => (b, true),
    };
    WindowState {
        x: bounds.origin.x.as_f32(),
        y: bounds.origin.y.as_f32(),
        width: bounds.size.width.as_f32(),
        height: bounds.size.height.as_f32(),
        maximized,
        display: window.display(cx).as_ref().and_then(id_of),
    }
}
