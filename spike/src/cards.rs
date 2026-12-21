//! GPUI rendering of markdown cards: a Decision card (title, body, Accept /
//! Dismiss) and an Info card (condensed body, expand to full text).

use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    div, hsla, prelude::*, px, rgb, Context, FontStyle, FontWeight, HighlightStyle, Hsla,
    IntoElement, Render, SharedString, StyledText, UnderlineStyle, Window,
};

use crate::md::{self, Block, Span};
use crate::view::FONT_FAMILY;

/// Number of times the cards window rendered (used by the smoke test).
pub static CARD_RENDERS: AtomicU64 = AtomicU64::new(0);

pub const DECISION_MD: &str =
    "The agent wants to **retry** the failing build with a larger timeout.\n\n\
- Raises `build.timeout` from 60 to *180* seconds\n\
- Touches one file: [config.toml](https://example.com/config)\n\n\
1. Accept to apply the change\n\
2. Dismiss to keep the current limit\n";

pub const INFO_MD: &str = "# Session summary\n\n\
The session fixed the **flaky login test** by waiting for the network to settle before asserting.\n\n\
```rust\nawait_idle(&page).await?;\nassert!(page.is_logged_in());\n```\n\n\
Follow-ups worth a look:\n\n\
- the same pattern exists in `signup.spec.ts`\n\
- the CI retry count could drop from 3 to 1\n\n\
---\n\n\
Full log: [session 42](https://example.com/s/42).\n";

/// Condensed length of the Info card body, in characters.
const CONDENSED_CHARS: usize = 150;

const FG: u32 = 0xd4d4d4;
const MUTED: u32 = 0x9a9a9a;
const LINK: u32 = 0x4fa3ff;

fn color(c: u32) -> Hsla {
    rgb(c).into()
}

/// Concatenated text plus per-span highlight ranges for [`StyledText`].
fn inline(spans: &[Span]) -> StyledText {
    let mut text = String::new();
    let mut hl = Vec::new();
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
            st.background_color = Some(hsla(0.0, 0.0, 1.0, 0.12));
            st.color = Some(color(0xe6b673));
        }
        if s.link.is_some() {
            st.color = Some(color(LINK));
            st.underline = Some(UnderlineStyle {
                thickness: px(1.0),
                color: Some(color(LINK)),
                wavy: false,
            });
        }
        if st != HighlightStyle::default() {
            hl.push((start..text.len(), st));
        }
    }
    StyledText::new(SharedString::from(text)).with_highlights(hl)
}

/// Renders blocks into a column.
pub fn render_blocks(blocks: &[Block]) -> gpui::Div {
    let mut col = div().flex().flex_col().gap_2();
    for b in blocks {
        col = col.child(match b {
            Block::Heading { level, spans } => {
                let size = match level {
                    1 => 20.0,
                    2 => 17.0,
                    _ => 15.0,
                };
                div()
                    .text_size(px(size))
                    .font_weight(FontWeight::BOLD)
                    .child(inline(spans))
            }
            Block::Paragraph(spans) => div().child(inline(spans)),
            Block::List { start, items } => {
                let mut l = div().flex().flex_col().gap_1().pl_3();
                for (i, item) in items.iter().enumerate() {
                    let marker = match start {
                        Some(n) => format!("{}.", n + i as u64),
                        None => "\u{2022}".to_string(),
                    };
                    l = l.child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .child(div().min_w(px(18.0)).text_color(color(MUTED)).child(marker))
                            .child(div().flex_1().child(inline(item))),
                    );
                }
                l
            }
            Block::Code { text, .. } => div()
                .p_2()
                .rounded_sm()
                .bg(color(0x1a1a1a))
                .border_1()
                .border_color(color(0x3a3a3a))
                .font_family(FONT_FAMILY)
                .text_size(px(13.0))
                .child(text.trim_end().to_string()),
            Block::Rule => div().h(px(1.0)).bg(color(0x3a3a3a)),
        });
    }
    col
}

fn button(label: &'static str, primary: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(label)
        .px_3()
        .py_1()
        .rounded_sm()
        .bg(if primary {
            rgb(0x0e639c)
        } else {
            rgb(0x3a3a3a)
        })
        .hover(|s| s.opacity(0.85))
        .cursor_pointer()
        .text_sm()
        .child(label)
}

fn card_frame(title: &str) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(color(0x3a3a3a))
        .bg(color(0x252526))
        .child(
            div()
                .text_xs()
                .text_color(color(MUTED))
                .child(title.to_uppercase()),
        )
}

pub struct CardsView {
    decision: Vec<Block>,
    info: Vec<Block>,
    expanded: bool,
    last_action: Option<&'static str>,
}

impl Default for CardsView {
    fn default() -> Self {
        Self::new()
    }
}

impl CardsView {
    pub fn new() -> Self {
        Self {
            decision: md::parse(DECISION_MD),
            info: md::parse(INFO_MD),
            expanded: false,
            last_action: None,
        }
    }

    pub fn expanded(&self) -> bool {
        self.expanded
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        self.expanded = !self.expanded;
        cx.notify();
    }

    pub fn act(&mut self, what: &'static str, cx: &mut Context<Self>) {
        println!("decision card: {what}");
        self.last_action = Some(what);
        cx.notify();
    }
}

impl Render for CardsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        CARD_RENDERS.fetch_add(1, Ordering::Relaxed);
        let (shown, cut) = if self.expanded {
            (self.info.clone(), false)
        } else {
            md::condense(&self.info, CONDENSED_CHARS)
        };
        let decision = card_frame("Decision")
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Raise the build timeout?"),
            )
            .child(render_blocks(&self.decision))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(
                        button("Accept", true)
                            .on_click(cx.listener(|this, _, _, cx| this.act("accepted", cx))),
                    )
                    .child(
                        button("Dismiss", false)
                            .on_click(cx.listener(|this, _, _, cx| this.act("dismissed", cx))),
                    )
                    .children(self.last_action.map(|a| {
                        div()
                            .text_sm()
                            .text_color(color(MUTED))
                            .child(format!("Last action: {a}"))
                    })),
            );
        let mut info = card_frame("Info").child(render_blocks(&shown));
        if cut || self.expanded {
            info = info.child(
                div().flex().flex_row().child(
                    button(
                        if self.expanded {
                            "Collapse"
                        } else {
                            "Show full text"
                        },
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
                ),
            );
        }
        div()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .bg(color(0x1e1e1e))
            .text_color(color(FG))
            .text_size(px(14.0))
            .child(decision)
            .child(info)
    }
}
