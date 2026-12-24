//! Markdown to a small block model with source spans (pure, no UI).
//!
//! Every block and list item remembers the byte range of its source, so the viewer can edit one
//! block (or toggle one checkbox) by replacing exactly that range; every other byte of the file
//! stays identical (docs/FORMATS.md, "Working Doc").

use std::ops::Range;

use pulldown_cmark::{
    CodeBlockKind, Event, HeadingLevel, MetadataBlockKind, Options, Parser, Tag, TagEnd,
};

/// A run of inline text with uniform style.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: Option<String>,
    /// The span stands for an image; `link` is its source.
    pub image: bool,
}

/// One list item (nested items are flattened with a `depth`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub spans: Vec<Span>,
    /// `Some` for task-list items (`- [ ]`, `- [x]`).
    pub checked: Option<bool>,
    pub depth: usize,
    /// Source of the item's own text (after the marker and checkbox), when it can be edited.
    pub edit: Option<Range<usize>>,
    /// The `[ ]` / `[x]` source.
    pub check: Option<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
    Heading {
        level: u8,
        spans: Vec<Span>,
    },
    Paragraph(Vec<Span>),
    List {
        start: Option<u64>,
        items: Vec<Item>,
    },
    Code {
        lang: Option<String>,
        text: String,
    },
    Quote(Vec<Block>),
    Table {
        head: Vec<Vec<Span>>,
        rows: Vec<Vec<Vec<Span>>>,
    },
    /// A YAML frontmatter block at the top of the file (shown muted, never edited).
    Meta(String),
    Rule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    /// Source bytes of the whole block.
    pub range: Range<usize>,
    /// Whether the block's whole source can be replaced (top-level paragraphs and headings).
    pub editable: bool,
}

/// A parsed document: the source text and its blocks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Doc {
    pub src: String,
    pub blocks: Vec<Block>,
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
        image: false,
    });
}

/// The source range without trailing line terminators.
fn trim_eol(src: &str, mut r: Range<usize>) -> Range<usize> {
    while r.end > r.start && matches!(src.as_bytes()[r.end - 1], b'\n' | b'\r') {
        r.end -= 1;
    }
    r
}

/// Where an item's own text starts: after the list marker, spaces and the task checkbox.
fn item_text_start(src: &str, item: Range<usize>, check: Option<&Range<usize>>) -> usize {
    let b = src.as_bytes();
    let mut i = item.start;
    while i < item.end && matches!(b[i], b' ' | b'\t') {
        i += 1;
    }
    if i < item.end && matches!(b[i], b'-' | b'+' | b'*') {
        i += 1;
    } else {
        while i < item.end && b[i].is_ascii_digit() {
            i += 1;
        }
        if i < item.end && matches!(b[i], b'.' | b')') {
            i += 1;
        }
    }
    while i < item.end && matches!(b[i], b' ' | b'\t') {
        i += 1;
    }
    if let Some(c) = check
        && c.start >= i
    {
        i = c.end;
        while i < item.end && matches!(b[i], b' ' | b'\t') {
            i += 1;
        }
    }
    i
}

struct Draft {
    item: Item,
    range: Range<usize>,
    text_end: usize,
}

#[derive(Default)]
struct TableDraft {
    head: Vec<Vec<Span>>,
    rows: Vec<Vec<Vec<Span>>>,
    /// Cells of the row being read.
    cells: Vec<Vec<Span>>,
}

struct ListCtx {
    start: Option<u64>,
    range: Range<usize>,
    drafts: Vec<Draft>,
    stack: Vec<usize>,
    editable: bool,
}

impl Doc {
    /// Parses markdown into blocks.
    ///
    /// At `if let Some(d) = l.stack.last().and_then(|i| …`: Loose item: the paragraph text belongs
    /// to the item.
    ///
    /// At `if let Some(d) = l.stack.last().and_then(|i| …`: The parent item's own text ends where
    /// its nested list starts.
    pub fn parse(src: &str) -> Self {
        let opts = Options::ENABLE_TABLES
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
        let mut containers: Vec<Vec<Block>> = vec![Vec::new()];
        let mut quote_ranges: Vec<Range<usize>> = Vec::new();
        let mut style = Style::default();
        let mut spans: Vec<Span> = Vec::new();
        let mut heading: Option<u8> = None;
        let mut code: Option<(Option<String>, String)> = None;
        let mut list: Option<ListCtx> = None;
        let mut depth_stack: Vec<Option<u64>> = Vec::new();
        let mut meta: Option<String> = None;
        let mut html: Option<String> = None;
        let mut image: Option<(String, String)> = None;
        let mut table: Option<TableDraft> = None;

        for (ev, range) in Parser::new_ext(src, opts).into_offset_iter() {
            let top = containers.len() == 1 && list.is_none();
            match ev {
                Event::Start(Tag::MetadataBlock(MetadataBlockKind::YamlStyle)) => {
                    meta = Some(String::new());
                }
                Event::End(TagEnd::MetadataBlock(_)) => {
                    if let Some(text) = meta.take()
                        && let Some(c) = containers.last_mut()
                    {
                        c.push(Block {
                            kind: BlockKind::Meta(text),
                            range: range.clone(),
                            editable: false,
                        });
                    }
                }
                Event::Start(Tag::Heading { level, .. }) => heading = Some(level_num(level)),
                Event::End(TagEnd::Heading(_)) => {
                    let kind = BlockKind::Heading {
                        level: heading.take().unwrap_or(1),
                        spans: std::mem::take(&mut spans),
                    };
                    if let Some(c) = containers.last_mut() {
                        c.push(Block {
                            kind,
                            range: trim_eol(src, range.clone()),
                            editable: top,
                        });
                    }
                }
                Event::End(TagEnd::Paragraph) => {
                    if let Some(l) = list.as_mut() {
                        if let Some(d) = l.stack.last().and_then(|i| l.drafts.get_mut(*i)) {
                            if !d.item.spans.is_empty() {
                                d.item.spans.push(Span {
                                    text: " ".into(),
                                    ..Span::default()
                                });
                            }
                            d.item.spans.append(&mut spans);
                            d.text_end = d.text_end.max(range.end);
                        }
                        spans.clear();
                    } else if let Some(c) = containers.last_mut() {
                        c.push(Block {
                            kind: BlockKind::Paragraph(std::mem::take(&mut spans)),
                            range: trim_eol(src, range.clone()),
                            editable: top,
                        });
                    }
                }
                Event::Start(Tag::List(start)) => {
                    if let Some(l) = list.as_mut() {
                        if let Some(d) = l.stack.last().and_then(|i| l.drafts.get_mut(*i)) {
                            d.item.spans.append(&mut spans);
                        }
                        spans.clear();
                        depth_stack.push(start);
                    } else {
                        list = Some(ListCtx {
                            start,
                            range: range.clone(),
                            drafts: Vec::new(),
                            stack: Vec::new(),
                            editable: containers.len() == 1,
                        });
                        depth_stack.push(start);
                    }
                }
                Event::End(TagEnd::List(_)) => {
                    depth_stack.pop();
                    if depth_stack.is_empty()
                        && let Some(l) = list.take()
                    {
                        let editable = l.editable;
                        let items = l
                            .drafts
                            .into_iter()
                            .map(|mut d| {
                                let start =
                                    item_text_start(src, d.range.clone(), d.item.check.as_ref());
                                let end = trim_eol(src, start..d.text_end.max(start)).end;
                                d.item.edit = editable.then_some(start..end.max(start));
                                d.item
                            })
                            .collect();
                        if let Some(c) = containers.last_mut() {
                            c.push(Block {
                                kind: BlockKind::List {
                                    start: l.start,
                                    items,
                                },
                                range: trim_eol(src, l.range),
                                editable: false,
                            });
                        }
                    }
                }
                Event::Start(Tag::Item) => {
                    if let Some(l) = list.as_mut() {
                        l.drafts.push(Draft {
                            item: Item {
                                spans: Vec::new(),
                                checked: None,
                                depth: depth_stack.len().saturating_sub(1),
                                edit: None,
                                check: None,
                            },
                            range: range.clone(),
                            text_end: range.start,
                        });
                        l.stack.push(l.drafts.len() - 1);
                    }
                }
                Event::End(TagEnd::Item) => {
                    if let Some(l) = list.as_mut() {
                        if let Some(d) = l.stack.pop().and_then(|i| l.drafts.get_mut(i)) {
                            d.item.spans.append(&mut spans);
                        }
                        spans.clear();
                    }
                }
                Event::TaskListMarker(done) => {
                    if let Some(l) = list.as_mut()
                        && let Some(d) = l.stack.last().and_then(|i| l.drafts.get_mut(*i))
                    {
                        d.item.checked = Some(done);
                        d.item.check = Some(range.clone());
                    }
                }
                Event::Start(Tag::BlockQuote(_)) => {
                    containers.push(Vec::new());
                    quote_ranges.push(range.clone());
                }
                Event::End(TagEnd::BlockQuote(_)) => {
                    if containers.len() > 1 {
                        let inner = containers.pop().unwrap_or_default();
                        let r = quote_ranges.pop().unwrap_or(range.clone());
                        if let Some(c) = containers.last_mut() {
                            c.push(Block {
                                kind: BlockKind::Quote(inner),
                                range: trim_eol(src, r),
                                editable: false,
                            });
                        }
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
                    if let Some((lang, text)) = code.take()
                        && let Some(c) = containers.last_mut()
                    {
                        c.push(Block {
                            kind: BlockKind::Code { lang, text },
                            range: trim_eol(src, range.clone()),
                            editable: false,
                        });
                    }
                }
                Event::Start(Tag::Table(_)) => {
                    table = Some(TableDraft::default());
                }
                Event::End(TagEnd::Table) => {
                    if let Some(TableDraft { head, rows, .. }) = table.take()
                        && let Some(c) = containers.last_mut()
                    {
                        c.push(Block {
                            kind: BlockKind::Table { head, rows },
                            range: trim_eol(src, range.clone()),
                            editable: false,
                        });
                    }
                }
                Event::End(TagEnd::TableHead) => {
                    if let Some(t) = table.as_mut() {
                        t.head = std::mem::take(&mut t.cells);
                    }
                }
                Event::End(TagEnd::TableRow) => {
                    if let Some(t) = table.as_mut() {
                        let row = std::mem::take(&mut t.cells);
                        t.rows.push(row);
                    }
                }
                Event::End(TagEnd::TableCell) => {
                    if let Some(t) = table.as_mut() {
                        t.cells.push(std::mem::take(&mut spans));
                    }
                }
                Event::Start(Tag::HtmlBlock) => html = Some(String::new()),
                Event::End(TagEnd::HtmlBlock) => {
                    if let Some(text) = html.take()
                        && let Some(c) = containers.last_mut()
                    {
                        let text = text.trim().to_owned();
                        c.push(Block {
                            kind: BlockKind::Paragraph(vec![Span {
                                text,
                                code: true,
                                ..Span::default()
                            }]),
                            range: trim_eol(src, range.clone()),
                            editable: false,
                        });
                    }
                }
                Event::Start(Tag::Strong) => style.bold += 1,
                Event::End(TagEnd::Strong) => {
                    style.bold = style.bold.saturating_sub(1);
                    track_text_end(&mut list, range.end);
                }
                Event::Start(Tag::Emphasis) => style.italic += 1,
                Event::End(TagEnd::Emphasis) => {
                    style.italic = style.italic.saturating_sub(1);
                    track_text_end(&mut list, range.end);
                }
                Event::Start(Tag::Link { dest_url, .. }) => style.link.push(dest_url.to_string()),
                Event::End(TagEnd::Link) => {
                    style.link.pop();
                    track_text_end(&mut list, range.end);
                }
                Event::Start(Tag::Image { dest_url, .. }) => {
                    image = Some((dest_url.to_string(), String::new()));
                }
                Event::End(TagEnd::Image) => {
                    if let Some((url, alt)) = image.take() {
                        let label = format!("[image: {alt}]");
                        spans.push(Span {
                            text: label,
                            link: Some(url),
                            image: true,
                            ..Span::default()
                        });
                        track_text_end(&mut list, range.end);
                    }
                }
                Event::Text(t) => {
                    if let Some(m) = meta.as_mut() {
                        m.push_str(&t);
                    } else if let Some(h) = html.as_mut() {
                        h.push_str(&t);
                    } else if let Some((_, alt)) = image.as_mut() {
                        alt.push_str(&t);
                    } else if let Some((_, buf)) = code.as_mut() {
                        buf.push_str(&t);
                    } else {
                        push_text(&mut spans, &style, &t, false);
                        track_text_end(&mut list, range.end);
                    }
                }
                Event::Code(t) => {
                    push_text(&mut spans, &style, &t, true);
                    track_text_end(&mut list, range.end);
                }
                Event::Html(t) => {
                    if let Some(h) = html.as_mut() {
                        h.push_str(&t);
                    }
                }
                Event::InlineHtml(t) => {
                    push_text(&mut spans, &style, &t, true);
                    track_text_end(&mut list, range.end);
                }
                Event::SoftBreak => push_text(&mut spans, &style, " ", false),
                Event::HardBreak => push_text(&mut spans, &style, "\n", false),
                Event::Rule => {
                    if let Some(c) = containers.last_mut() {
                        c.push(Block {
                            kind: BlockKind::Rule,
                            range: trim_eol(src, range.clone()),
                            editable: false,
                        });
                    }
                }
                _ => {}
            }
        }
        Self {
            src: src.to_owned(),
            blocks: containers.into_iter().next().unwrap_or_default(),
        }
    }

    /// The source with block `block` replaced by `text` (an edited paragraph or heading), or
    /// `None` when that block is not editable.
    pub fn replace_block(&self, block: usize, text: &str) -> Option<String> {
        let b = self.blocks.get(block).filter(|b| b.editable)?;
        Some(splice(&self.src, &b.range, text))
    }

    /// The source with the text of list item `item` of list `block` replaced by `text`.
    pub fn replace_item(&self, block: usize, item: usize, text: &str) -> Option<String> {
        let r = self.item(block, item)?.edit.clone()?;
        Some(splice(&self.src, &r, text))
    }

    /// The source with the checkbox of list item `item` of list `block` flipped.
    ///
    /// At `let mid = r.start + …`: `[ ]` or `[x]`: the middle byte is the mark.
    pub fn toggle_item(&self, block: usize, item: usize) -> Option<String> {
        let it = self.item(block, item)?;
        let r = it.check.clone()?;
        let mark = if it.checked? { " " } else { "x" };
        let mid = r.start + 1..r.end.saturating_sub(1).max(r.start + 1);
        let mut out = String::with_capacity(self.src.len() + 1);
        out.push_str(&self.src[..mid.start]);
        out.push_str(mark);
        out.push_str(&self.src[mid.end..]);
        Some(out)
    }

    /// Source text of a block as the editor shows it (line breaks as `\n`).
    pub fn block_source(&self, block: usize) -> Option<String> {
        let b = self.blocks.get(block)?;
        Some(self.src[b.range.clone()].replace("\r\n", "\n"))
    }

    /// Source text of a list item's own text as the editor shows it.
    pub fn item_source(&self, block: usize, item: usize) -> Option<String> {
        let r = self.item(block, item)?.edit.clone()?;
        Some(self.src[r].replace("\r\n", "\n"))
    }

    fn item(&self, block: usize, item: usize) -> Option<&Item> {
        match &self.blocks.get(block)?.kind {
            BlockKind::List { items, .. } => items.get(item),
            _ => None,
        }
    }

    fn eol(&self) -> &'static str {
        if self.src.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        }
    }
}

fn track_text_end(list: &mut Option<ListCtx>, end: usize) {
    if let Some(l) = list
        && let Some(d) = l.stack.last().and_then(|i| l.drafts.get_mut(*i))
    {
        d.text_end = d.text_end.max(end);
    }
}

fn splice(src: &str, r: &Range<usize>, text: &str) -> String {
    let eol = if src.contains("\r\n") { "\r\n" } else { "\n" };
    let text = text.replace("\r\n", "\n").replace('\n', eol);
    let mut out = String::with_capacity(src.len() + text.len());
    out.push_str(&src[..r.start]);
    out.push_str(&text);
    out.push_str(&src[r.end..]);
    out
}

/// Plain text of spans.
pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

impl Doc {
    /// The line ending the document uses (for tests and callers that append text).
    pub fn line_ending(&self) -> &'static str {
        self.eol()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn text_of(b: &Block) -> String {
        match &b.kind {
            BlockKind::Heading { spans, .. } | BlockKind::Paragraph(spans) => plain(spans),
            _ => String::new(),
        }
    }

    #[test]
    fn heading_and_paragraph_with_styles() {
        let d = Doc::parse("# Title\n\nHello **bold** and *it* and `code` and [l](http://x).\n");
        assert_eq!(d.blocks.len(), 2);
        let BlockKind::Heading { level, spans } = &d.blocks[0].kind else {
            panic!()
        };
        assert_eq!((*level, plain(spans).as_str()), (1, "Title"));
        let BlockKind::Paragraph(s) = &d.blocks[1].kind else {
            panic!()
        };
        assert!(s.iter().any(|x| x.bold && x.text == "bold"));
        assert!(s.iter().any(|x| x.italic && x.text == "it"));
        assert!(s.iter().any(|x| x.code && x.text == "code"));
        assert!(
            s.iter()
                .any(|x| x.link.as_deref() == Some("http://x") && x.text == "l")
        );
    }

    #[test]
    fn an_image_is_marked_and_keeps_its_source() {
        let d = Doc::parse("![shot](img/a.png)\n");
        let BlockKind::Paragraph(s) = &d.blocks[0].kind else {
            panic!()
        };
        assert_eq!(s.len(), 1);
        assert!(s[0].image);
        assert_eq!(s[0].link.as_deref(), Some("img/a.png"));
        assert_eq!(s[0].text, "[image: shot]");
    }

    #[test]
    fn block_ranges_cover_their_source() {
        let src = "# Title\n\nFirst para\ncontinues.\n\nSecond.\n";
        let d = Doc::parse(src);
        let got: Vec<&str> = d.blocks.iter().map(|b| &src[b.range.clone()]).collect();
        assert_eq!(got, ["# Title", "First para\ncontinues.", "Second."]);
    }

    #[test]
    fn editing_one_block_leaves_every_other_byte_alone() {
        let src = "# Title\n\nFirst para\n\n- a\n- b\n\n```rs\nx\n```\n\nLast.\n";
        let d = Doc::parse(src);
        let out = d.replace_block(1, "Changed *text*").unwrap();
        assert_eq!(
            out,
            "# Title\n\nChanged *text*\n\n- a\n- b\n\n```rs\nx\n```\n\nLast.\n"
        );
        let out = d.replace_block(0, "## New title").unwrap();
        assert_eq!(&out[..13], "## New title\n");
        assert_eq!(out[out.len() - 28..], src[src.len() - 28..]);
        assert!(d.replace_block(2, "x").is_none());
        assert!(d.replace_block(3, "x").is_none());
    }

    #[test]
    fn multi_line_paragraph_edit_and_crlf() {
        let src = "# T\r\n\r\nline one\r\nline two\r\n\r\nend\r\n";
        let d = Doc::parse(src);
        assert_eq!(d.block_source(1).unwrap(), "line one\nline two");
        let out = d.replace_block(1, "a\nb\nc").unwrap();
        assert_eq!(out, "# T\r\n\r\na\r\nb\r\nc\r\n\r\nend\r\n");
        assert_eq!(d.line_ending(), "\r\n");
    }

    #[test]
    fn task_lists_and_toggle() {
        let src = "Intro\n\n- [ ] one\n- [x] two\n- plain\n\nTail\n";
        let d = Doc::parse(src);
        let BlockKind::List { items, .. } = &d.blocks[1].kind else {
            panic!()
        };
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].checked, Some(false));
        assert_eq!(items[1].checked, Some(true));
        assert_eq!(items[2].checked, None);
        assert_eq!(
            d.toggle_item(1, 0).unwrap(),
            "Intro\n\n- [x] one\n- [x] two\n- plain\n\nTail\n"
        );
        assert_eq!(
            d.toggle_item(1, 1).unwrap(),
            "Intro\n\n- [ ] one\n- [ ] two\n- plain\n\nTail\n"
        );
        assert!(d.toggle_item(1, 2).is_none());
        assert!(d.toggle_item(0, 0).is_none());
    }

    #[test]
    fn toggle_in_crlf_changes_one_byte() {
        let src = "- [ ] a\r\n- [ ] b\r\n";
        let d = Doc::parse(src);
        let out = d.toggle_item(0, 1).unwrap();
        assert_eq!(out, "- [ ] a\r\n- [x] b\r\n");
        assert_eq!(out.len(), src.len());
    }

    #[test]
    fn item_text_edit_keeps_marker_and_checkbox() {
        let src = "1. first\n2. [x] second\n   - nested *em*\n3. third\n";
        let d = Doc::parse(src);
        let BlockKind::List { start, items } = &d.blocks[0].kind else {
            panic!()
        };
        assert_eq!(*start, Some(1));
        assert_eq!(items.len(), 4);
        assert_eq!(
            (items[2].depth, plain(&items[2].spans)),
            (1, "nested em".into())
        );
        assert_eq!(d.item_source(0, 0).unwrap(), "first");
        assert_eq!(d.item_source(0, 1).unwrap(), "second");
        assert_eq!(d.item_source(0, 2).unwrap(), "nested *em*");
        assert_eq!(
            d.replace_item(0, 1, "SECOND").unwrap(),
            "1. first\n2. [x] SECOND\n   - nested *em*\n3. third\n"
        );
        assert_eq!(
            d.replace_item(0, 2, "n").unwrap(),
            "1. first\n2. [x] second\n   - n\n3. third\n"
        );
        assert_eq!(
            d.replace_item(0, 3, "last").unwrap(),
            "1. first\n2. [x] second\n   - nested *em*\n3. last\n"
        );
    }

    #[test]
    fn loose_list_items_are_editable() {
        let src = "- a\n\n- b\n";
        let d = Doc::parse(src);
        assert_eq!(d.item_source(0, 1).unwrap(), "b");
        assert_eq!(d.replace_item(0, 1, "B").unwrap(), "- a\n\n- B\n");
    }

    #[test]
    fn quotes_tables_code_rules_images_and_frontmatter() {
        let src = "---\nid: x\n---\n# H\n\n> quoted *text*\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n\n---\n\n![alt text](http://i/x.png)\n";
        let d = Doc::parse(src);
        let kinds: Vec<&str> = d
            .blocks
            .iter()
            .map(|b| match &b.kind {
                BlockKind::Meta(_) => "meta",
                BlockKind::Heading { .. } => "h",
                BlockKind::Quote(_) => "quote",
                BlockKind::Table { .. } => "table",
                BlockKind::Code { .. } => "code",
                BlockKind::Rule => "rule",
                BlockKind::Paragraph(_) => "p",
                BlockKind::List { .. } => "list",
            })
            .collect();
        assert_eq!(kinds, ["meta", "h", "quote", "table", "code", "rule", "p"]);
        let BlockKind::Meta(m) = &d.blocks[0].kind else {
            panic!()
        };
        assert_eq!(m, "id: x\n");
        let BlockKind::Quote(inner) = &d.blocks[2].kind else {
            panic!()
        };
        assert_eq!(text_of(&inner[0]), "quoted text");
        assert!(!inner[0].editable);
        let BlockKind::Table { head, rows } = &d.blocks[3].kind else {
            panic!()
        };
        assert_eq!((head.len(), rows.len()), (2, 1));
        assert_eq!(plain(&rows[0][1]), "2");
        let BlockKind::Paragraph(s) = &d.blocks[6].kind else {
            panic!()
        };
        assert_eq!(s[0].text, "[image: alt text]");
        assert_eq!(s[0].link.as_deref(), Some("http://i/x.png"));
        assert!(
            d.replace_block(1, "# Other")
                .unwrap()
                .starts_with("---\nid: x\n---\n# Other\n")
        );
    }

    #[test]
    fn toggle_works_inside_a_quote_but_edits_do_not() {
        let src = "> - [ ] q\n";
        let d = Doc::parse(src);
        let BlockKind::Quote(inner) = &d.blocks[0].kind else {
            panic!()
        };
        let BlockKind::List { items, .. } = &inner[0].kind else {
            panic!()
        };
        assert_eq!(items[0].checked, Some(false));
        assert!(items[0].edit.is_none());
        assert!(items[0].check.is_some());
    }

    #[test]
    fn empty_and_marker_only_input() {
        assert!(Doc::parse("").blocks.is_empty());
        let d = Doc::parse("- \n");
        assert_eq!(d.blocks.len(), 1);
    }
}
