//! Before and after pictures on the Session card (42.2): taking them while the Session's browser
//! lives, reading what to show, and the rows. The files and the pairs are `core`'s
//! (`kiln_core::page_shots`); the pictures are drawn like markdown images.

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, IntoElement, SharedString, Task, Window,
    div, prelude::*, px,
};
use gpui_component::ActiveTheme;
use kiln_core::Dirs;
use kiln_core::activity::{ActivityTracker, context_for};
use kiln_core::cdp::{Endpoint, PageCapture};
use kiln_core::index::Index;
use kiln_core::page_shots::{self, Comparison, Shot};
use kiln_core::session::SessionRecord;

use crate::image_view::MarkdownImage;
use crate::motion;
use crate::terminal_area::TerminalArea;
use crate::tokens::{radius, space, text};

/// How wide each picture is until it is clicked: two of them side by side.
const SMALL_WIDTH: f32 = 140.0;

/// Takes pictures of a Session's browser for as long as the task is kept.
pub fn capture(
    endpoint: Endpoint,
    dirs: &Dirs,
    session: &str,
    keep_days: u32,
    cx: &mut Context<TerminalArea>,
) -> Task<()> {
    let capture = PageCapture::connect(endpoint, dirs, session, keep_days);
    let kept = capture.kept();
    cx.spawn(async move |this, cx| {
        let _capture = capture;
        while kept.recv_async().await.is_ok() {
            if this.update(cx, TerminalArea::page_shot_kept).is_err() {
                return;
            }
        }
    })
}

/// The pages of a Session's card. Reads files: call it off the UI thread.
///
/// At `let _ = activity.refresh(&log);`: Without the log there are no edit times, so no pair and no
/// section.
pub fn read(index: &Index, dirs: &Dirs, record: &SessionRecord) -> Vec<Comparison> {
    let folder = dirs.page_shots_dir(&record.id);
    if !folder.is_dir() {
        return Vec::new();
    }
    let mut activity = ActivityTracker::new(context_for(index, record));
    let log = dirs.events_dir().join(format!("{}.jsonl", record.id));
    let _ = activity.refresh(&log);
    listed(page_shots::compare(
        &folder,
        &page_shots::edit_times(activity.entries()),
    ))
}

/// Nothing unless some page has a pair; then every page.
fn listed(pages: Vec<Comparison>) -> Vec<Comparison> {
    if pages.iter().any(|p| p.before.is_some()) {
        pages
    } else {
        Vec::new()
    }
}

/// Names one page of one Session, for what is unfolded and animated.
pub fn key(session: &str, page: &Comparison) -> String {
    format!("{session} {} {}x{}", page.url, page.width, page.height)
}

fn caption(words: String, cx: &App) -> Div {
    div()
        .text_size(text::CAPTION)
        .text_color(cx.theme().muted_foreground)
        .child(SharedString::from(words))
}

fn picture(label: &str, shot: &Shot, width: f32, cx: &App) -> Div {
    let at = shot.taken.to_offset(kiln_core::time::UtcOffset::UTC);
    let words = format!("{label} \u{b7} {:02}:{:02} UTC", at.hour(), at.minute());
    div()
        .flex()
        .flex_col()
        .gap(space::XS)
        .w(px(width))
        .max_w_full()
        .child(caption(words, cx))
        .child(MarkdownImage {
            path: shot.path.clone(),
            link: caption("Picture not shown".to_owned(), cx).into_any_element(),
        })
}

/// How one page's row is drawn.
#[derive(Debug, Clone, Copy)]
pub struct Shown {
    /// Names the viewport too.
    pub sized: bool,
    pub grown: bool,
    /// Off for a folded row, whose pictures are then not decoded.
    pub pictures: bool,
    /// The width of a grown picture.
    pub full: f32,
}

/// One page: its address and its pictures, which a click grows to `full` (one above the other,
/// as they no longer fit side by side) and shrinks again.
pub fn page(
    key: &str,
    page: &Comparison,
    shown: Shown,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let target = if shown.grown { shown.full } else { SMALL_WIDTH };
    let id = ElementId::Name(SharedString::from(format!("live-page-{key}")));
    let width = motion::settle(id.clone(), target, window, cx);
    let mut address = page.url.clone();
    if shown.sized {
        address = format!("{address} \u{b7} {}\u{d7}{}", page.width, page.height);
    }
    let pictures = match &page.before {
        _ if !shown.pictures => Vec::new(),
        Some(before) => vec![
            picture("Before", before, width, cx),
            picture("After", &page.after, width, cx),
        ],
        None => vec![picture("Latest", &page.after, width, cx)],
    };
    let ring = cx.theme().primary;
    div()
        .flex()
        .flex_col()
        .gap(space::XS)
        .child(
            div()
                .text_size(text::SMALL)
                .child(SharedString::from(address)),
        )
        .children(
            page.before
                .is_none()
                .then(|| caption("first seen after the change".to_owned(), cx)),
        )
        .child(
            div()
                .id(id)
                .flex()
                .flex_wrap()
                .items_start()
                .gap(space::SM)
                .rounded(radius::MD)
                .border_1()
                .border_color(gpui::transparent_black())
                .focus_visible(move |d| d.border_color(ring))
                .tab_index(0)
                .cursor_pointer()
                .on_click(on_click)
                .children(pictures),
        )
        .into_any_element()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::fs;
    use std::path::Path;

    use kiln_core::time::OffsetDateTime;
    use kiln_core::time::format_description::well_known::Rfc3339;

    use super::*;

    /// Writes an index of pages `(url, first time, latest time)` and their picture files.
    fn written(dir: &Path, pages: &[(&str, &str, Option<&str>)]) {
        let pages: Vec<_> = pages
            .iter()
            .enumerate()
            .map(|(n, (url, first, latest))| {
                let shot = |name: String, ts: &str| {
                    fs::write(dir.join(&name), b"png").unwrap();
                    serde_json::json!({"file": name, "ts": ts, "bytes": 3})
                };
                let mut page = serde_json::json!({"url": url, "width": 800, "height": 600,
                    "first": shot(format!("{n}-a.png"), first)});
                if let Some(latest) = latest {
                    page["latest"] = shot(format!("{n}-b.png"), latest);
                }
                page
            })
            .collect();
        let index = serde_json::json!({"version": 1, "pages": pages});
        fs::write(dir.join("index.json"), index.to_string()).unwrap();
    }

    fn pages(dir: &Path) -> Vec<Comparison> {
        let edit = OffsetDateTime::parse("2026-12-01T10:02:00Z", &Rfc3339).unwrap();
        listed(page_shots::compare(dir, &[edit]))
    }

    const BEFORE: &str = "2026-12-01T10:00:00Z";
    const AFTER: &str = "2026-12-01T10:05:00Z";

    #[test]
    fn a_pair_is_listed() {
        let dir = tempfile::tempdir().unwrap();
        written(dir.path(), &[("http://x/a", BEFORE, Some(AFTER))]);
        let pages = pages(dir.path());
        assert_eq!(pages.len(), 1);
        assert!(pages[0].before.is_some());
    }

    #[test]
    fn without_any_before_there_is_no_section() {
        let dir = tempfile::tempdir().unwrap();
        written(dir.path(), &[("http://x/a", AFTER, None)]);
        assert!(pages(dir.path()).is_empty());
    }

    #[test]
    fn several_pages_keep_their_order_and_a_new_one_has_no_before() {
        let dir = tempfile::tempdir().unwrap();
        written(
            dir.path(),
            &[
                ("http://x/a", BEFORE, Some(AFTER)),
                ("http://x/new", AFTER, None),
            ],
        );
        let pages = pages(dir.path());
        let urls: Vec<&str> = pages.iter().map(|p| p.url.as_str()).collect();
        assert_eq!(urls, ["http://x/a", "http://x/new"]);
        assert!(pages[1].before.is_none());
        assert_ne!(key("s", &pages[0]), key("s", &pages[1]));
    }

    #[test]
    fn files_that_are_gone_take_their_page_or_their_before_with_them() {
        let dir = tempfile::tempdir().unwrap();
        written(
            dir.path(),
            &[
                ("http://x/a", BEFORE, Some(AFTER)),
                ("http://x/b", BEFORE, Some(AFTER)),
            ],
        );
        fs::remove_file(dir.path().join("0-a.png")).unwrap();
        let now = pages(dir.path());
        assert!(now[0].before.is_none() && now[1].before.is_some());
        fs::remove_file(dir.path().join("1-a.png")).unwrap();
        fs::remove_file(dir.path().join("1-b.png")).unwrap();
        assert!(pages(dir.path()).is_empty());
    }
}
