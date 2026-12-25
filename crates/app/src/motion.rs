//! Shared motion helpers, one per motion rule in `docs/UI.md`. Everything here follows
//! `App::reduce_motion` (GPUI and gpui-base jump to the end state), and none of it delays input.
//!
//! | Rule                     | Helper |
//! |--------------------------|--------|
//! | Pulse to confirm         | [`pulse`] |
//! | Expand the same element  | [`expand`] |
//! | Crossfade icons          | [`IconSwap`] (opacity and scale: GPUI 0.3.0 has no element blur) |
//! | Rubber band past the edge| [`rubber_band`] + [`settle`] for drags; scroll areas use gpui-component's `scroll_bounce(true)` |
//! | Reveal with masks        | [`wipe_in`] |
//! | Stage the focus          | [`staged`], [`crate::tokens::QUIET_OPACITY`] |
//! | Doherty threshold        | [`busy_after`] |

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, ContentMask, Element, ElementId,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, Pixels, RenderOnce,
    SharedString, Transformation, Window, div, prelude::*, px, size,
};
use gpui_base::{MotionReveal, Spring, Transition, spring, transition};
use gpui_component::{Icon, IconNamed};

use crate::tokens::motion::{BUSY_AFTER, FAST, NORMAL, PULSE, SLOW, STAGGER};

/// Decelerating curve for things that enter or move (cubic ease-out).
pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Strength of a single pulse at `t`: 0 at both ends, 1 a quarter of the way in.
pub fn pulse_strength(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.25 {
        ease_out(t / 0.25)
    } else {
        let rest = (t - 0.25) / 0.75;
        (1.0 - rest) * (1.0 - rest)
    }
}

/// Progress of the `rank`th staged element at `t` of [`stage_duration`]: the primary element
/// (rank 0) starts at once, each later one [`STAGGER`] after the one before.
pub fn stage_progress(rank: u32, t: f32) -> f32 {
    let total = stage_duration(rank).as_secs_f32();
    let delay = (STAGGER * rank).as_secs_f32();
    ease_out((t * total - delay) / NORMAL.as_secs_f32())
}

fn stage_duration(rank: u32) -> Duration {
    STAGGER * rank + NORMAL
}

/// How far a drag that is `excess` past a limit really moves, for an area `extent` long: it
/// follows at about half speed at first, then ever less, and never reaches `extent`.
pub fn rubber_band(excess: f32, extent: f32) -> f32 {
    const COEFFICIENT: f32 = 0.55;
    if extent <= 0.0 || !excess.is_finite() {
        return 0.0;
    }
    let pulled = excess.abs() * COEFFICIENT;
    (extent * pulled / (extent + pulled)).copysign(excess)
}

/// `value` held to `min..=max`, but stretching with resistance beyond them.
pub fn rubber_clamp(value: f32, min: f32, max: f32, extent: f32) -> f32 {
    let edge = value.clamp(min, max);
    edge + rubber_band(value - edge, extent)
}

/// Springs towards `target`: after a rubber-banded drag, set the target back to the limit.
/// The first call for an `id` starts at rest on the target.
pub fn settle(id: impl Into<ElementId>, target: f32, window: &mut Window, cx: &mut App) -> f32 {
    spring(
        id.into(),
        target,
        Spring::new(SLOW).with_epsilon(0.5),
        window,
        cx,
    )
}

/// One flash of `color` over the parent, which must be `relative()`. Raise `count` on each
/// success; 0 draws nothing. An element first drawn with `count > 0` also pulses, so keep the
/// count with the view that shows it.
pub fn pulse(id: &'static str, count: u64, color: Hsla) -> Option<impl IntoElement> {
    (count > 0).then(|| {
        div()
            .absolute()
            .inset_0()
            .rounded(crate::tokens::radius::MD)
            .bg(color)
            .opacity(0.0)
            .with_animation(
                ElementId::NamedInteger(id.into(), count),
                Animation::new(PULSE),
                |overlay, t| overlay.opacity(0.35 * pulse_strength(t)),
            )
    })
}

pub fn working_dot(color: Hsla, moving: bool) -> AnyElement {
    let dot = div().size(px(6.0)).rounded_full().bg(color);
    if !moving {
        return dot.into_any_element();
    }
    dot.with_animation(
        "working-dot",
        Animation::new(PULSE * 4).repeat().with_steps(8),
        |dot, t| dot.opacity(0.35 + 0.65 * pulse_strength(t)),
    )
    .into_any_element()
}

/// Details that grow out of the element above them and collapse back into it. Render it whether
/// open or not, so that both directions animate.
pub fn expand(
    id: impl Into<ElementId>,
    open: bool,
    content: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> MotionReveal {
    let id = id.into();
    let progress = transition(
        (id.clone(), "expand"),
        if open { 1.0_f32 } else { 0.0 },
        Transition::new(NORMAL).ease(ease_out),
        window,
        cx,
    );
    MotionReveal::new(id, progress, content.into_any_element())
}

/// An icon that crossfades to the new one when it changes.
#[derive(IntoElement)]
pub struct IconSwap {
    id: ElementId,
    icon: SharedString,
    color: Option<Hsla>,
    size: Option<Pixels>,
}

impl IconSwap {
    pub fn new(id: impl Into<ElementId>, icon: impl IconNamed) -> Self {
        Self {
            id: id.into(),
            icon: icon.path(),
            color: None,
            size: None,
        }
    }

    /// The icon's side; the text size without it.
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = Some(size);
        self
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }
}

#[derive(Default)]
struct Swap {
    current: Option<SharedString>,
    previous: Option<SharedString>,
    changes: u64,
}

impl RenderOnce for IconSwap {
    /// At `let (previous, changes) = state.update(cx, |swap, …`: No notify: this is the frame that
    /// draws the change.
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| Swap::default());
        let icon = self.icon;
        let (previous, changes) = state.update(cx, |swap, _| {
            let changed = swap
                .current
                .as_ref()
                .is_some_and(|current| *current != icon);
            if changed {
                swap.previous = swap.current.take();
                swap.changes += 1;
            }
            swap.current = Some(icon.clone());
            (swap.previous.clone(), swap.changes)
        });
        let color = self.color;
        let side = self.size;
        let layer = move |path: SharedString| {
            let mut icon = Icon::default().path(path);
            if let Some(side) = side {
                icon = icon.size(side);
            }
            match color {
                Some(c) => icon.text_color(c),
                None => icon,
            }
        };
        let fade = |icon: Icon, t: f32| {
            let scale = 0.7 + 0.3 * t;
            icon.opacity(t)
                .transform(Transformation::scale(size(scale, scale)))
        };
        let shown = layer(icon);
        div().relative().flex_none().map(|this| match previous {
            None => this.child(shown),
            Some(old) => this
                .child(shown.with_animation(
                    ElementId::NamedInteger("icon-in".into(), changes),
                    Animation::new(FAST).with_easing(ease_out),
                    fade,
                ))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .child(layer(old).with_animation(
                            ElementId::NamedInteger("icon-out".into(), changes),
                            Animation::new(FAST).with_easing(ease_out),
                            move |icon, t| fade(icon, 1.0 - t),
                        )),
                ),
        })
    }
}

/// Uncovers its child from the top behind a moving clip edge. The child is laid out at full size
/// from the first frame, so nothing around it moves.
pub struct Wipe {
    progress: f32,
    /// Uncover from the bottom edge up instead of from the top down.
    from_bottom: bool,
    /// Uncover sideways instead: `Some(true)` from the right edge, `Some(false)` from the left.
    sideways: Option<bool>,
    child: AnyElement,
}

impl Wipe {
    pub fn new(progress: f32, child: impl IntoElement) -> Self {
        Self {
            progress,
            from_bottom: false,
            sideways: None,
            child: child.into_any_element(),
        }
    }

    /// None once uncovered, so that shadows and outlines are no longer clipped.
    fn mask(&self, mut bounds: Bounds<Pixels>) -> Option<ContentMask<Pixels>> {
        (self.progress < 1.0).then(|| {
            if let Some(from_right) = self.sideways {
                let full = bounds.size.width;
                bounds.size.width *= self.progress.max(0.0);
                if from_right {
                    bounds.origin.x += full - bounds.size.width;
                }
                return ContentMask { bounds };
            }
            let full = bounds.size.height;
            bounds.size.height *= self.progress.max(0.0);
            if self.from_bottom {
                bounds.origin.y += full - bounds.size.height;
            }
            ContentMask { bounds }
        })
    }
}

/// A panel that grows out of the element it was opened from and collapses back into it: upwards
/// with `from_bottom`, else downwards. Call it on every render so that both directions animate;
/// `None` once it is closed and gone.
pub fn grow(
    id: &'static str,
    open: bool,
    from_bottom: bool,
    child: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> Option<Wipe> {
    let progress = transition(
        (ElementId::from(id), "grow"),
        if open { 1.0_f32 } else { 0.0 },
        Transition::new(NORMAL).ease(ease_out),
        window,
        cx,
    );
    (open || progress > 0.0).then(|| {
        let mut wipe = Wipe::new(progress, child);
        wipe.from_bottom = from_bottom;
        wipe
    })
}

/// [`wipe_in`] from a side edge of the window: from the right one with `from_right`.
pub fn wipe_in_from_side(
    id: impl Into<ElementId>,
    from_right: bool,
    child: impl IntoElement,
) -> impl IntoElement {
    let mut wipe = Wipe::new(0.0, child);
    wipe.sideways = Some(from_right);
    wipe.with_animation(
        id,
        Animation::new(NORMAL).with_easing(ease_out),
        |mut wipe, t| {
            wipe.progress = t;
            wipe
        },
    )
}

/// A [`Wipe`] that runs once when first drawn.
pub fn wipe_in(id: impl Into<ElementId>, child: impl IntoElement) -> impl IntoElement {
    Wipe::new(0.0, child).with_animation(
        id,
        Animation::new(NORMAL).with_easing(ease_out),
        |mut wipe, t| {
            wipe.progress = t;
            wipe
        },
    )
}

impl Element for Wipe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    /// At `window.with_content_mask(self.mask(bounds), …`: Masked here too, so that what is still
    /// covered cannot be clicked.
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(self.mask(bounds), |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(self.mask(bounds), |window| {
            self.child.paint(window, cx);
        });
    }
}

/// Fades `element` in as the `rank`th of a staged group: 0 is the primary element.
pub fn staged<E>(element: E, id: impl Into<ElementId>, rank: u32) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    element.with_animation(
        id,
        Animation::new(stage_duration(rank)),
        move |element, t| element.opacity(stage_progress(rank, t)),
    )
}

/// A busy indicator that stays invisible for [`BUSY_AFTER`], so that quick work does not flash
/// one. Render it from the moment the work starts.
pub fn busy_after<E>(indicator: E, id: impl Into<ElementId>) -> impl IntoElement
where
    E: IntoElement + Styled + 'static,
{
    let total = BUSY_AFTER + FAST;
    let hidden = BUSY_AFTER.as_secs_f32() / total.as_secs_f32();
    indicator.with_animation(id, Animation::new(total), move |element, t| {
        element.opacity(((t - hidden) / (1.0 - hidden)).clamp(0.0, 1.0))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Render, TestAppContext, canvas, px};
    use gpui_component::IconName;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn easing_and_pulse_start_and_end_where_they_should() {
        assert_eq!(
            (ease_out(-1.0), ease_out(0.0), ease_out(1.0)),
            (0.0, 0.0, 1.0)
        );
        assert!(ease_out(0.5) > 0.5);
        assert_eq!(pulse_strength(0.0), 0.0);
        assert_eq!(pulse_strength(0.25), 1.0);
        assert_eq!(pulse_strength(1.0), 0.0);
    }

    /// At `let at = |rank| 0.060 / …`: 60 ms in, the primary element is under way and the next has
    /// not started.
    #[test]
    fn staged_elements_follow_the_primary_one() {
        for rank in 0..4 {
            assert_eq!(stage_progress(rank, 1.0), 1.0);
        }
        let at = |rank| 0.060 / stage_duration(rank).as_secs_f32();
        assert!(stage_progress(0, at(0)) > 0.5);
        assert!(stage_progress(1, at(1)) < 1e-3);
    }

    /// At `assert!(far > near && far - near < near);`: Resistance grows: the second 10 px move less
    /// than the first.
    #[test]
    fn rubber_band_resists_and_never_passes_the_extent() {
        assert_eq!(rubber_band(0.0, 100.0), 0.0);
        let (near, far) = (rubber_band(10.0, 100.0), rubber_band(20.0, 100.0));
        assert!(near > 0.0 && near < 10.0);
        assert!(far > near && far - near < near);
        assert!(rubber_band(1e9, 100.0) <= 100.0);
        assert_eq!(rubber_band(-10.0, 100.0), -near);
        assert_eq!(rubber_band(10.0, 0.0), 0.0);
        assert_eq!(rubber_band(f32::NAN, 100.0), 0.0);
    }

    #[test]
    fn rubber_clamp_is_exact_inside_the_limits() {
        assert_eq!(rubber_clamp(300.0, 200.0, 640.0, 100.0), 300.0);
        let under = rubber_clamp(150.0, 200.0, 640.0, 100.0);
        assert!(under > 150.0 && under < 200.0);
        let over = rubber_clamp(700.0, 200.0, 640.0, 100.0);
        assert!(over > 640.0 && over < 700.0);
    }

    struct Expanding {
        open: bool,
        height: Rc<Cell<f32>>,
    }

    impl Render for Expanding {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let height = self.height.clone();
            let content = div().h(px(80.0)).w_full();
            let reveal = expand("details", self.open, content, window, cx);
            div().w(px(100.0)).child(
                div().relative().flex().flex_col().child(reveal).child(
                    canvas(
                        move |bounds, _, _| height.set(bounds.size.height.into()),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                ),
            )
        }
    }

    #[gpui::test]
    fn expand_grows_to_the_content_and_back(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let height = Rc::new(Cell::new(-1.0));
        let shared = height.clone();
        let (view, cx) = cx.add_window_view(move |_, _| Expanding {
            open: false,
            height: shared,
        });
        let frame = |cx: &mut gpui::VisualTestContext, ms| {
            cx.executor().advance_clock(Duration::from_millis(ms));
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        frame(cx, 0);
        frame(cx, 500);
        assert_eq!(height.get(), 0.0);

        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.open = true;
                cx.notify();
            })
        });
        frame(cx, 0);
        frame(cx, 50);
        let part = height.get();
        assert!(part > 0.0 && part < 80.0, "{part}");
        frame(cx, 500);
        assert_eq!(height.get(), 80.0);

        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.open = false;
                cx.notify();
            })
        });
        frame(cx, 0);
        frame(cx, 500);
        assert_eq!(height.get(), 0.0);
    }

    struct Every {
        icon: IconName,
        clicks: Rc<Cell<u32>>,
    }

    impl Render for Every {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let clicks = self.clicks.clone();
            let button = div()
                .id("covered")
                .h(px(40.0))
                .w(px(100.0))
                .on_click(move |_, _, _| clicks.set(clicks.get() + 1));
            div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .child(wipe_in("wipe", button))
                .child(IconSwap::new("icon", self.icon.clone()))
                .child(staged(div().h(px(4.0)), "staged", 2))
                .child(busy_after(div().h(px(4.0)), "busy"))
                .children(pulse("pulse", 1, gpui::red()))
        }
    }

    #[gpui::test]
    fn wipe_blocks_clicks_until_uncovered_and_every_helper_draws(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let clicks = Rc::new(Cell::new(0));
        let shared = clicks.clone();
        let (view, cx) = cx.add_window_view(move |_, _| Every {
            icon: IconName::Check,
            clicks: shared,
        });
        let low = gpui::point(px(10.0), px(30.0));
        cx.run_until_parked();
        cx.simulate_click(low, gpui::Modifiers::default());
        assert_eq!(clicks.get(), 0, "still covered");

        cx.executor().advance_clock(Duration::from_secs(1));
        cx.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.icon = IconName::Close;
                cx.notify();
            });
            window.draw(cx).clear(cx);
        });
        cx.simulate_click(low, gpui::Modifiers::default());
        assert_eq!(clicks.get(), 1);
    }
}
