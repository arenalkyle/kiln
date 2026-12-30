//! GPUI rendering of the markdown block model (`kiln_core::md`): the Working Doc viewer and the
//! ticket detail body. Links open in the system browser; with an action handler, task-list
//! checkboxes toggle and paragraphs, headings and list items start an in-place edit.

use crate::image_view::{MarkdownImage, local_image};
use crate::selectable::{self, Selectable};
use crate::tokens::HIT_TARGET;
use std::cell::Cell;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use crate::ui::paint_probe;
use gpui::{
    AnyElement, App, Div, FontStyle, FontWeight, HighlightStyle, InteractiveText, MouseButton,
    MouseDownEvent, SharedString, Stateful, StyledText, UnderlineStyle, Window, div, hsla,
    prelude::*, px,
};
use gpui_component::button::Button;
use gpui_component::{Sizable, Theme};
use kiln_core::md::{Block, BlockKind, Doc, Item, Span, plain};

/// What the user is editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Block(usize),
    Item(usize, usize),
}

/// What a click in the document asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocAction {
    Edit(Target),
    Toggle(usize, usize),
}

pub type OnAction = Rc<dyn Fn(DocAction, &mut Window, &mut App)>;
pub type OnCheck = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Boxes that take a click without the rest of the document being editable.
#[derive(Clone)]
pub struct Checks {
    /// Offsets in the source of the character between each box's brackets.
    pub marks: Vec<usize>,
    /// Takes the index in `marks` of the clicked box.
    pub on_check: OnCheck,
}

/// Takes a clicked link that is not a web or mail link.
pub type OnLink = Rc<dyn Fn(&str, &mut App)>;
/// Takes the text of the Mermaid block whose **Show diagram** was clicked.
pub type OnDiagram = Rc<dyn Fn(&str, &mut App)>;

/// Whether a code block's info string names Mermaid.
fn is_mermaid(lang: &str) -> bool {
    lang.split(|c: char| c.is_whitespace() || c == ',')
        .next()
        .is_some_and(|l| l.eq_ignore_ascii_case("mermaid"))
}

/// Links are opened only when they are web or mail links.
pub fn safe_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("http://") || u.starts_with("https://") || u.starts_with("mailto:")
}

/// One render of a document.
pub struct DocRender<'a> {
    pub theme: &'a Theme,
    /// Unique element-ID prefix (several documents can be on screen).
    pub id: &'a str,
    /// Set when a link was clicked, so the block under it does not start an edit.
    pub link_clicked: Rc<Cell<bool>>,
    /// `None` renders read-only.
    pub on_action: Option<OnAction>,
    /// The task lines that can be ticked in an otherwise read-only document.
    pub checks: Option<Checks>,
    /// `None` leaves file links inert.
    pub on_link: Option<OnLink>,
    /// `None` shows Mermaid blocks as code only.
    pub on_diagram: Option<OnDiagram>,
    /// The element shown in place of the part being edited.
    pub editing: Option<(Target, AnyElement)>,
    /// The document's folder, to show the images it names. `None` leaves them as links.
    pub dir: Option<&'a Path>,
    /// The text can be selected with the mouse and copied.
    pub selectable: bool,
}

/// Concatenated text, highlights and link ranges for one run of spans.
fn inline(
    id: SharedString,
    spans: &[Span],
    theme: &Theme,
    flag: &Rc<Cell<bool>>,
    on_link: &Option<OnLink>,
    selectable: bool,
) -> AnyElement {
    let mut text = String::new();
    let mut hl: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut urls: Vec<String> = Vec::new();
    for s in spans {
        let start = text.len();
        text.push_str(&s.text);
        let mut st = HighlightStyle::default();
        if s.bold {
            st.font_weight = Some(FontWeight::BOLD);
        }
        if s.italic {
            st.font_style = Some(FontStyle::Italic);
        }
        if s.code {
            st.background_color = Some(theme.secondary);
        }
        if let Some(url) = &s.link {
            st.color = Some(theme.link);
            st.underline = Some(UnderlineStyle {
                thickness: px(1.0),
                color: Some(theme.link),
                wavy: false,
            });
            ranges.push(start..text.len());
            urls.push(url.clone());
        }
        if st != HighlightStyle::default() {
            hl.push((start..text.len(), st));
        }
    }
    let text = SharedString::from(text);
    if ranges.is_empty() && selectable {
        return selectable::text(id, text).highlights(hl).into_any_element();
    }
    let styled = StyledText::new(text.clone()).with_highlights(hl);
    if ranges.is_empty() {
        return styled.into_any_element();
    }
    let layout = styled.layout().clone();
    let flag = flag.clone();
    let on_link = on_link.clone();
    let links = InteractiveText::new(id.clone(), styled).on_click(ranges, move |ix, window, cx| {
        flag.set(true);
        if selectable && selectable::selecting(window, cx) {
            return;
        }
        match urls.get(ix) {
            Some(url) if safe_url(url) => cx.open_url(url),
            Some(url) => {
                if let Some(f) = &on_link {
                    f(url, cx);
                }
            }
            None => {}
        }
    });
    if selectable {
        Selectable::new(id, text, layout, links).into_any_element()
    } else {
        links.into_any_element()
    }
}

fn heading_size(level: u8) -> f32 {
    match level {
        1 => 22.0,
        2 => 18.0,
        3 => 16.0,
        _ => 14.0,
    }
}

/// The mark before each item of a list: its box, its number or a bullet.
fn markers(start: Option<u64>, items: &[Item]) -> Vec<String> {
    let mut number = start;
    let mut last_depth = 0;
    items
        .iter()
        .map(|item| {
            if item.depth != last_depth {
                number = None;
                last_depth = item.depth;
            }
            match (item.checked, number) {
                (Some(true), _) => "[x]".to_owned(),
                (Some(false), _) => "[ ]".to_owned(),
                (None, Some(n)) => {
                    number = Some(n + 1);
                    format!("{n}.")
                }
                (None, None) => BULLET.to_owned(),
            }
        })
        .collect()
}

const BULLET: &str = "\u{2022}";

/// The text of `doc` as [`render_doc`] draws it: no markdown syntax and no link addresses.
pub fn drawn_text(doc: &Doc) -> String {
    blocks_text(&doc.blocks)
}

fn blocks_text(blocks: &[Block]) -> String {
    let texts = blocks.iter().map(|b| match &b.kind {
        BlockKind::Heading { spans, .. } | BlockKind::Paragraph(spans) => plain(spans),
        BlockKind::List { start, items } => markers(*start, items)
            .into_iter()
            .zip(items)
            .map(|(mark, item)| {
                let indent = "  ".repeat(item.depth);
                format!("{indent}{mark} {}", plain(&item.spans))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        BlockKind::Code { text, .. } | BlockKind::Meta(text) => text.trim_end().to_owned(),
        BlockKind::Quote(inner) => blocks_text(inner),
        BlockKind::Table { head, rows } => std::iter::once(head)
            .chain(rows)
            .map(|row| row.iter().map(|c| plain(c)).collect::<Vec<_>>().join("\t"))
            .collect::<Vec<_>>()
            .join("\n"),
        BlockKind::Rule => String::new(),
    });
    texts
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The source of an image that is all of its paragraph.
fn lone_image(spans: &[Span]) -> Option<&str> {
    let mut content = spans.iter().filter(|s| !s.text.trim().is_empty());
    match (content.next(), content.next()) {
        (Some(s), None) if s.image => s.link.as_deref(),
        _ => None,
    }
}

/// Renders the whole document into a column.
pub fn render_doc(doc: &Doc, r: &mut DocRender<'_>) -> gpui::Div {
    render_blocks(&doc.blocks, r, "", true)
}

fn render_blocks(blocks: &[Block], r: &mut DocRender<'_>, path: &str, top: bool) -> gpui::Div {
    let mut col = div().flex().flex_col().gap_2();
    for (ix, b) in blocks.iter().enumerate() {
        col = col.child(render_block(b, ix, r, path, top));
    }
    col
}

/// Wraps an editable part: click starts an edit unless a link inside took the click.
fn editable(
    id: SharedString,
    r: &DocRender<'_>,
    target: Target,
    content: impl IntoElement,
) -> AnyElement {
    let (Some(act), flag) = (r.on_action.clone(), r.link_clicked.clone()) else {
        return div().child(content).into_any_element();
    };
    let down = flag.clone();
    div()
        .id(id)
        .rounded_sm()
        .cursor_text()
        .hover(|d| d.bg(hsla(0.0, 0.0, 0.5, 0.12)))
        .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, _| {
            down.set(false);
        })
        .on_click(move |_, window, cx| {
            if !flag.replace(false) {
                act(DocAction::Edit(target), window, cx);
            }
        })
        .child(content)
        .into_any_element()
}

fn render_block(b: &Block, ix: usize, r: &mut DocRender<'_>, path: &str, top: bool) -> AnyElement {
    let theme = r.theme;
    let key = format!("{}{path}-b{ix}", r.id);
    let flag = r.link_clicked.clone();
    if top
        && matches!(&r.editing, Some((Target::Block(i), _)) if *i == ix)
        && let Some((_, el)) = r.editing.take()
    {
        return el;
    }
    match &b.kind {
        BlockKind::Heading { level, spans } => {
            let text = div()
                .text_size(px(heading_size(*level)))
                .font_weight(FontWeight::BOLD)
                .child(inline(
                    key.clone().into(),
                    spans,
                    theme,
                    &flag,
                    &r.on_link,
                    r.selectable,
                ));
            if top && b.editable {
                editable(key.into(), r, Target::Block(ix), text)
            } else {
                text.into_any_element()
            }
        }
        BlockKind::Paragraph(spans) => {
            let id = key.clone().into();
            let link = inline(id, spans, theme, &flag, &r.on_link, r.selectable);
            let text = match lone_image(spans).zip(r.dir) {
                Some((src, dir)) => match local_image(src, dir) {
                    Some(path) => div().child(MarkdownImage {
                        path,
                        link: div().child(link).into_any_element(),
                    }),
                    None => div().child(link),
                },
                None => div().child(link),
            };
            if top && b.editable {
                editable(key.into(), r, Target::Block(ix), text)
            } else {
                text.into_any_element()
            }
        }
        BlockKind::List { start, items } => render_list(*start, items, ix, r, &key, top),
        BlockKind::Code { lang, text } => div()
            .p_2()
            .rounded_sm()
            .bg(theme.secondary)
            .border_1()
            .border_color(theme.border)
            .font_family(theme.mono_font_family.clone())
            .text_size(px(13.0))
            .children(
                r.on_diagram
                    .clone()
                    .filter(|_| lang.as_deref().is_some_and(is_mermaid))
                    .map(|show| {
                        let source = text.clone();
                        div().flex().mb_2().child(
                            Button::new(SharedString::from(format!("{key}-diagram")))
                                .small()
                                .h(HIT_TARGET)
                                .label("Show diagram")
                                .on_click(move |_, _, cx| show(&source, cx)),
                        )
                    }),
            )
            .child(raw(&key, text, r.selectable))
            .into_any_element(),
        BlockKind::Quote(inner) => div()
            .pl_3()
            .border_l_2()
            .border_color(theme.border)
            .text_color(theme.muted_foreground)
            .child(render_blocks(inner, r, &format!("{path}-q{ix}"), false))
            .into_any_element(),
        BlockKind::Table { head, rows } => {
            let selectable = r.selectable;
            let cell = |spans: &[Span], bold: bool, k: String| {
                div()
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .py_1()
                    .border_1()
                    .border_color(theme.border)
                    .when(bold, |d| d.font_weight(FontWeight::BOLD))
                    .child(inline(
                        k.into(),
                        spans,
                        theme,
                        &flag,
                        &r.on_link,
                        selectable,
                    ))
            };
            let mut t = div().flex().flex_col();
            t = t.child(
                div().flex().children(
                    head.iter()
                        .enumerate()
                        .map(|(c, s)| cell(s, true, format!("{key}-h{c}"))),
                ),
            );
            for (ri, row) in rows.iter().enumerate() {
                t = t.child(
                    div().flex().children(
                        row.iter()
                            .enumerate()
                            .map(|(c, s)| cell(s, false, format!("{key}-r{ri}c{c}"))),
                    ),
                );
            }
            t.into_any_element()
        }
        BlockKind::Meta(text) => div()
            .p_2()
            .rounded_sm()
            .border_1()
            .border_color(theme.border)
            .text_xs()
            .font_family(theme.mono_font_family.clone())
            .text_color(theme.muted_foreground)
            .child(raw(&key, text, r.selectable))
            .into_any_element(),
        BlockKind::Rule => div().h(px(1.0)).bg(theme.border).into_any_element(),
    }
}

/// The text of a block shown as written.
fn raw(key: &str, text: &str, selectable: bool) -> AnyElement {
    let text = text.trim_end().to_owned();
    if selectable {
        selectable::text(SharedString::from(format!("{key}-raw")), text).into_any_element()
    } else {
        text.into_any_element()
    }
}

/// At `Some(act) => m`: A taller target than the line, without moving the lines.
fn render_list(
    start: Option<u64>,
    items: &[Item],
    block: usize,
    r: &mut DocRender<'_>,
    key: &str,
    top: bool,
) -> AnyElement {
    let theme = r.theme;
    let mut col = div().flex().flex_col().gap_1();
    let marks = markers(start, items);
    for (ix, (item, label)) in items.iter().zip(marks).enumerate() {
        let marker = match item.checked {
            Some(_) => {
                let m = div()
                    .id(SharedString::from(format!("{key}-c{ix}")))
                    .min_w(px(26.0))
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.primary)
                    .child(label);
                let check = r.checks.as_ref().and_then(|c| {
                    let mark = item.check.as_ref()?.end.checked_sub(2)?;
                    let n = c.marks.iter().position(|m| *m == mark)?;
                    Some((n, c.on_check.clone()))
                });
                let box_target = |m: Stateful<Div>| {
                    m.flex()
                        .items_center()
                        .min_w(HIT_TARGET)
                        .h(HIT_TARGET)
                        .my(px(-4.0))
                        .cursor_pointer()
                };
                match (r.on_action.clone(), check) {
                    (Some(act), _) => box_target(m)
                        .on_click(move |_, window, cx| {
                            act(DocAction::Toggle(block, ix), window, cx);
                        })
                        .into_any_element(),
                    (None, Some((n, on_check))) => box_target(m)
                        .relative()
                        .child(paint_probe("criterion-box"))
                        .on_click(move |_, window, cx| on_check(n, window, cx))
                        .into_any_element(),
                    (None, None) => m.into_any_element(),
                }
            }
            None => div()
                .min_w(px(if label == BULLET { 18.0 } else { 22.0 }))
                .text_color(theme.muted_foreground)
                .child(label)
                .into_any_element(),
        };
        let body: AnyElement = if top
            && matches!(&r.editing, Some((Target::Item(b, i), _)) if *b == block && *i == ix)
            && let Some((_, el)) = r.editing.take()
        {
            el
        } else {
            let text = div().child(inline(
                format!("{key}-i{ix}").into(),
                &item.spans,
                theme,
                &r.link_clicked,
                &r.on_link,
                r.selectable,
            ));
            if top && item.edit.is_some() {
                editable(
                    format!("{key}-i{ix}").into(),
                    r,
                    Target::Item(block, ix),
                    text,
                )
            } else {
                text.into_any_element()
            }
        };
        col = col.child(
            div()
                .flex()
                .gap_2()
                .pl(px(16.0 * item.depth as f32))
                .child(marker)
                .child(div().flex_1().min_w_0().child(body)),
        );
    }
    col.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mermaid_blocks_are_found() {
        let doc = Doc::parse("```mermaid\nflowchart LR\n  a-->b\n```\n\n```rust\nfn a() {}\n```\n");
        let found: Vec<&str> = doc
            .blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Code { lang, text } if lang.as_deref().is_some_and(is_mermaid) => {
                    Some(text.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(found, ["flowchart LR\n  a-->b\n"]);
        assert!(is_mermaid("Mermaid") && is_mermaid("mermaid title=x"));
        assert!(!is_mermaid("mermaidx") && !is_mermaid(""));
    }
}
