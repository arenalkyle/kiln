//! Markdown to a small block model (pure, no GPUI). Cards render this model.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// A run of inline text with uniform style.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading {
        level: u8,
        spans: Vec<Span>,
    },
    Paragraph(Vec<Span>),
    List {
        start: Option<u64>,
        items: Vec<Vec<Span>>,
    },
    Code {
        lang: Option<String>,
        text: String,
    },
    Rule,
}

fn level_num(l: HeadingLevel) -> u8 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

#[derive(Default)]
struct Style {
    bold: u32,
    italic: u32,
    link: Vec<String>,
}

fn push_text(spans: &mut Vec<Span>, style: &Style, text: &str, is_code: bool) {
    if text.is_empty() {
        return;
    }
    spans.push(Span {
        text: text.to_string(),
        bold: style.bold > 0,
        italic: style.italic > 0,
        code: is_code,
        link: style.link.last().cloned(),
    });
}

/// Parses markdown into blocks. Nested lists are flattened into their parent
/// list's items; unsupported constructs (tables, images, html) degrade to text.
pub fn parse(src: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut style = Style::default();
    let mut spans: Vec<Span> = Vec::new();
    let mut heading: Option<u8> = None;
    let mut code: Option<(Option<String>, String)> = None;
    let mut lists: Vec<(Option<u64>, Vec<Vec<Span>>)> = Vec::new();

    for ev in Parser::new_ext(src, Options::empty()) {
        match ev {
            Event::Start(Tag::Heading { level, .. }) => heading = Some(level_num(level)),
            Event::End(TagEnd::Heading(_)) => {
                blocks.push(Block::Heading {
                    level: heading.take().unwrap_or(1),
                    spans: std::mem::take(&mut spans),
                });
            }
            Event::End(TagEnd::Paragraph) => {
                if lists.is_empty() {
                    blocks.push(Block::Paragraph(std::mem::take(&mut spans)));
                }
            }
            Event::Start(Tag::List(start)) => lists.push((start, Vec::new())),
            Event::End(TagEnd::List(_)) => {
                if let Some((start, items)) = lists.pop() {
                    if let Some(parent) = lists.last_mut() {
                        parent.1.extend(items);
                    } else {
                        blocks.push(Block::List { start, items });
                    }
                }
            }
            Event::End(TagEnd::Item) => {
                if let Some(l) = lists.last_mut() {
                    l.1.push(std::mem::take(&mut spans));
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(l) if !l.is_empty() => Some(l.to_string()),
                    _ => None,
                };
                code = Some((lang, String::new()));
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((lang, text)) = code.take() {
                    blocks.push(Block::Code { lang, text });
                }
            }
            Event::Start(Tag::Strong) => style.bold += 1,
            Event::End(TagEnd::Strong) => style.bold = style.bold.saturating_sub(1),
            Event::Start(Tag::Emphasis) => style.italic += 1,
            Event::End(TagEnd::Emphasis) => style.italic = style.italic.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => style.link.push(dest_url.to_string()),
            Event::End(TagEnd::Link) => {
                style.link.pop();
            }
            Event::Text(t) => match code.as_mut() {
                Some((_, buf)) => buf.push_str(&t),
                None => push_text(&mut spans, &style, &t, false),
            },
            Event::Code(t) => push_text(&mut spans, &style, &t, true),
            Event::SoftBreak => push_text(&mut spans, &style, " ", false),
            Event::HardBreak => push_text(&mut spans, &style, "\n", false),
            Event::Rule => blocks.push(Block::Rule),
            _ => {}
        }
    }
    blocks
}

/// Plain text of spans.
pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

/// Condensed view of a card body: the leading blocks that fit `max_chars` of
/// text (at least one block). Returns the kept blocks and whether any were cut.
pub fn condense(blocks: &[Block], max_chars: usize) -> (Vec<Block>, bool) {
    let mut used = 0usize;
    let mut out = Vec::new();
    for b in blocks {
        let len = match b {
            Block::Heading { spans, .. } | Block::Paragraph(spans) => plain(spans).chars().count(),
            Block::List { items, .. } => items.iter().map(|i| plain(i).chars().count()).sum(),
            Block::Code { text, .. } => text.chars().count(),
            Block::Rule => 0,
        };
        if !out.is_empty() && used + len > max_chars {
            return (out, true);
        }
        used += len;
        out.push(b.clone());
    }
    (out, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sp(t: &str) -> Span {
        Span {
            text: t.into(),
            ..Default::default()
        }
    }

    #[test]
    fn heading_and_paragraph_with_styles() {
        let b = parse("# Title\n\nHello **bold** and *it* and `code` and [l](http://x).");
        assert_eq!(b.len(), 2);
        let Block::Heading { level, spans } = &b[0] else {
            panic!()
        };
        assert_eq!((*level, plain(spans).as_str()), (1, "Title"));
        let Block::Paragraph(s) = &b[1] else { panic!() };
        assert!(s.iter().any(|x| x.bold && x.text == "bold"));
        assert!(s.iter().any(|x| x.italic && x.text == "it"));
        assert!(s.iter().any(|x| x.code && x.text == "code"));
        assert!(s
            .iter()
            .any(|x| x.link.as_deref() == Some("http://x") && x.text == "l"));
    }

    #[test]
    fn lists_bullet_and_numbered() {
        let b = parse("- a\n- b\n\n3. x\n4. y\n");
        assert_eq!(
            b[0],
            Block::List {
                start: None,
                items: vec![vec![sp("a")], vec![sp("b")]]
            }
        );
        let Block::List { start, items } = &b[1] else {
            panic!()
        };
        assert_eq!((*start, items.len()), (Some(3), 2));
    }

    #[test]
    fn nested_list_is_flattened() {
        let b = parse("- a\n  - b\n- c\n");
        let Block::List { items, .. } = &b[0] else {
            panic!()
        };
        assert_eq!(items.len(), 3);
    }

    #[test]
    fn fenced_code_keeps_text_and_lang() {
        let b = parse("```rust\nfn main() {}\n```\n");
        assert_eq!(
            b,
            vec![Block::Code {
                lang: Some("rust".into()),
                text: "fn main() {}\n".into()
            }]
        );
    }

    #[test]
    fn rule_and_soft_break() {
        let b = parse("a\nb\n\n---\n");
        let Block::Paragraph(s) = &b[0] else { panic!() };
        assert_eq!(plain(s), "a b");
        assert_eq!(b[1], Block::Rule);
    }

    #[test]
    fn condense_cuts_after_budget_but_keeps_first() {
        let b = parse("# T\n\nfirst paragraph here\n\nsecond paragraph here\n");
        let (c, cut) = condense(&b, 25);
        assert!(cut);
        assert_eq!(c.len(), 2);
        let (c, cut) = condense(&b, 1000);
        assert!(!cut);
        assert_eq!(c.len(), 3);
        let (c, cut) = condense(&b, 0);
        assert!(cut && c.len() == 1);
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert_eq!(condense(&[], 5), (vec![], false));
    }
}
