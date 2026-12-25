//! Text that can be selected with the mouse and copied with the platform copy key, through the
//! window selection of `gpui_component::Root`.

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior,
    InspectorElementId, IntoElement, LayoutId, Pixels, SharedString, Subscription, TextLayout,
    Window, fill, point,
};
use gpui_base::{
    SelectableText, TextSelection, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun,
};
use gpui_component::ActiveTheme;

/// A plain run of text that joins the window selection where it is painted.
pub fn text(id: impl Into<ElementId>, text: impl Into<SharedString>) -> SelectableText {
    SelectableText::new(id, text).in_paint_order()
}

/// Whether text is selected: the click that ends a drag over something clickable is not a click.
pub fn selecting(window: &mut Window, cx: &mut App) -> bool {
    !TextSelection::selected_text(window, cx).is_empty()
}

/// A run of text whose element has its own clicks, such as one with links, made selectable.
pub struct Selectable {
    id: ElementId,
    text: SharedString,
    layout: TextLayout,
    inner: AnyElement,
}

impl Selectable {
    /// `layout` is that of the `StyledText` inside `inner`, which shows `text`.
    pub fn new(
        id: impl Into<ElementId>,
        text: SharedString,
        layout: TextLayout,
        inner: impl IntoElement,
    ) -> Self {
        Self {
            id: id.into(),
            text,
            layout,
            inner: inner.into_any_element(),
        }
    }
}

impl Element for Selectable {
    type RequestLayoutState = TextSelectionHandle;
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, TextSelectionHandle) {
        let content = self.text.clone();
        let handle = window.with_element_state(
            global_id.expect("the element has an id"),
            |kept: Option<(TextSelectionHandle, Subscription)>, window| {
                let kept = kept.unwrap_or_else(|| {
                    let handle = TextSelectionHandle::new(content, cx);
                    // A drag changes the selection without a frame of its own.
                    let refresh = handle.refresh_window_on_change(window, cx);
                    (handle, refresh)
                });
                (kept.0.clone(), kept)
            },
        );
        (self.inner.request_layout(window, cx), handle)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut TextSelectionHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.inner.prepaint(window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        handle: &mut TextSelectionHandle,
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let registration = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(handle, window, cx)
            .in_paint_order();
        handle.register(registration, window, cx);
        let run = TextSelectionRun::new(self.text.clone(), self.layout.clone(), bounds);
        let projection = handle.update_runs(&[run], cx);
        let color = cx.theme().selection;
        let line = self.layout.line_height();
        for range in projection.ranges().iter().flatten() {
            let (Some(start), Some(end)) = (
                self.layout.position_for_index(range.start),
                self.layout.position_for_index(range.end),
            ) else {
                continue;
            };
            // One quad on one line, else the first line's end, the lines between and the last.
            let quad = |a, b| fill(Bounds::from_corners(a, b), color);
            if start.y == end.y {
                window.paint_quad(quad(start, point(end.x, end.y + line)));
            } else {
                window.paint_quad(quad(start, point(bounds.right(), start.y + line)));
                window.paint_quad(quad(
                    point(bounds.left(), start.y + line),
                    point(bounds.right(), end.y),
                ));
                window.paint_quad(quad(
                    point(bounds.left(), end.y),
                    point(end.x, end.y + line),
                ));
            }
        }
        self.inner.paint(window, cx);
    }
}
