use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value, json};

use crate::cards::{Card, CardStore};
use crate::decide;
use crate::error::Result;
use crate::result::format_duration;
use crate::result_record::{
    Content, Outcome, Part, PartState, Picture, ResultFacts, ResultRecord, TreeState, picture_path,
};
use crate::session::workspace_key_of;
use crate::settings::write_atomic;
use crate::usage::format_cost;
use crate::workspace::{KILN_DIR, Workspace};

const PAGE_META: &str = "page";

const HEAD: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src data:; \
style-src 'unsafe-inline'\">\n\
<style>\n\
:root{color-scheme:light dark}\n\
body{margin:0 auto;max-width:60rem;padding:1.5rem;font:15px/1.5 system-ui,sans-serif;\
background:#fff;color:#1c1c1c;overflow-wrap:anywhere}\n\
section{border:1px solid #ddd;border-radius:8px;padding:0 1rem;margin:1rem 0}\n\
.message{white-space:pre-wrap}\n\
.pair{display:flex;gap:1rem}\n\
.pair figure{flex:1;min-width:0}\n\
figure{margin:0 0 1rem}\n\
img{max-width:100%;height:auto}\n\
@media (prefers-color-scheme: dark){body{background:#161616;color:#e6e6e6}\
section{border-color:#3a3a3a}}\n\
</style>\n";

pub fn html(card: &Card, _ws: &Workspace) -> String {
    let ResultRecord {
        content,
        mut parts,
        facts,
        tree,
    } = card.result.clone().unwrap_or_default();
    let workspace = Path::new(&card.workspace);
    let headline = match content.headline.is_empty() {
        true => card.title.as_str(),
        false => content.headline.as_str(),
    };
    let mut out = format!(
        "{HEAD}<title>{}</title>\n</head>\n<body>\n<h1>{}</h1>\n",
        escape(&card.title),
        escape(&card.title)
    );
    if headline != card.title {
        out.push_str(&format!("<h2>{}</h2>\n", escape(headline)));
    }
    if let Some(ticket) = &card.ticket {
        out.push_str(&format!("<p>Ticket: {}</p>\n", escape(ticket)));
    }
    out.push_str(&outcome_line(content.outcome));
    if is_empty(&content) && parts.is_empty() {
        let body = card.body_md.trim();
        let (first, rest) = body.split_once('\n').unwrap_or((body, ""));
        let message = match first.trim() == headline {
            true => rest.trim_start_matches(['\r', '\n']),
            false => body,
        };
        if !message.is_empty() {
            let message = escape(message);
            out.push_str(&format!("<p class=\"message\">{message}</p>\n"));
        }
    }
    content_sections(&mut out, workspace, &content);
    let cost_lines = cost_lines(&facts, &parts);
    let check_lines = check_lines(&facts, &parts);
    parts.sort_by_key(|p| p.state);
    if !parts.is_empty() || tree.is_some() {
        out.push_str("<section>\n<h3>Parts</h3>\n");
        if let Some(tree) = &tree {
            out.push_str(&format!("<p>{}</p>\n", tree_text(tree)));
        }
        for part in &parts {
            part_section(&mut out, workspace, part);
        }
        out.push_str("</section>\n");
    }
    list_section(&mut out, "Cost", &cost_lines);
    list_section(&mut out, "Checks", &check_lines);
    list_section(&mut out, "Facts", &fact_lines(&facts));
    out.push_str("</body>\n</html>\n");
    out
}

pub fn page_name(card: &Card) -> String {
    let safe = |c: char| match c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
        true => c,
        false => '-',
    };
    let name = match &card.ticket {
        Some(ticket) => ticket.chars().map(safe).collect(),
        None => "result".to_owned(),
    };
    format!("{name}-{}.html", card.id)
}

pub fn save_page(card: &Card, ws: &Workspace, path: &Path) -> Result<()> {
    write_atomic(path, html(card, ws).as_bytes())
}

pub fn tree_pages(store: &CardStore, ws: &Workspace, on: bool) -> Result<Vec<PathBuf>> {
    if !on {
        return Ok(Vec::new());
    }
    let key = workspace_key_of(ws);
    let due = |c: &&Card| {
        let tree = c.result.as_ref().and_then(|r| r.tree.as_ref());
        c.workspace == key
            && tree.is_some_and(|t| t.ended || t.stopped)
            && c.meta.get(PAGE_META).is_none()
    };
    if !store.load()?.open().any(|c| due(&c)) {
        return Ok(Vec::new());
    }
    let _lock = decide::lock(store)?;
    let log = store.load()?;
    let mut written = Vec::new();
    let mut failed = None;
    for card in log.open().filter(due) {
        match tree_page(store, ws, card) {
            Ok(path) => written.extend(path),
            Err(e) => failed = Some(e),
        }
    }
    match failed {
        Some(e) => Err(e),
        None => Ok(written),
    }
}

fn tree_page(store: &CardStore, ws: &Workspace, card: &Card) -> Result<Option<PathBuf>> {
    let path = ws.root().join(KILN_DIR).join("pages").join(page_name(card));
    let fresh = !path.exists();
    if fresh {
        save_page(card, ws, &path)?;
    }
    let mut meta = card.meta.as_object().cloned().unwrap_or_else(Map::new);
    meta.insert(PAGE_META.to_owned(), json!(true));
    store.append_updated(&card.id, &card.title, &Value::Object(meta))?;
    Ok(fresh.then_some(path))
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn outcome_line(outcome: Outcome) -> String {
    let word = match outcome {
        Outcome::Done => "Done",
        Outcome::Partial => "Partial",
        Outcome::Failed => "Failed",
    };
    format!("<p>Outcome: {word}</p>\n")
}

fn is_empty(content: &Content) -> bool {
    content.added.is_empty()
        && content.removed.is_empty()
        && content.changed.is_empty()
        && content.numbers.is_empty()
        && content.notes.is_empty()
        && content.pictures.is_empty()
}

fn list_section(out: &mut String, title: &str, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    out.push_str(&format!("<section>\n<h3>{title}</h3>\n<ul>\n"));
    for line in lines {
        out.push_str(&format!("<li>{}</li>\n", escape(line)));
    }
    out.push_str("</ul>\n</section>\n");
}

fn content_sections(out: &mut String, workspace: &Path, content: &Content) {
    if !content.pictures.is_empty() {
        out.push_str("<section>\n<h3>Pictures</h3>\n");
        for picture in &content.pictures {
            picture_block(out, workspace, picture);
        }
        out.push_str("</section>\n");
    }
    let marked = [
        ('+', &content.added),
        ('-', &content.removed),
        ('~', &content.changed),
    ];
    let changed: Vec<String> = marked
        .into_iter()
        .flat_map(|(mark, items)| items.iter().map(move |item| format!("{mark} {item}")))
        .collect();
    list_section(out, "Changed", &changed);
    let numbers: Vec<String> = content
        .numbers
        .iter()
        .map(|n| match &n.before {
            Some(before) => format!("{}: {before} \u{2192} {}", n.label, n.after),
            None => format!("{}: {}", n.label, n.after),
        })
        .collect();
    list_section(out, "Numbers", &numbers);
    list_section(out, "Notes", &content.notes);
}

fn picture_block(out: &mut String, workspace: &Path, picture: &Picture) {
    let caption = match picture {
        Picture::One { file, caption } => {
            out.push_str("<figure>\n");
            image(out, workspace, file, caption);
            out.push_str("</figure>\n");
            caption
        }
        Picture::Pair {
            before,
            after,
            caption,
        } => {
            out.push_str("<div class=\"pair\">\n");
            for (word, file) in [("Before", before), ("After", after)] {
                out.push_str(&format!("<figure>\n<figcaption>{word}</figcaption>\n"));
                image(out, workspace, file, caption);
                out.push_str("</figure>\n");
            }
            out.push_str("</div>\n");
            caption
        }
    };
    if !caption.is_empty() {
        out.push_str(&format!("<p>{}</p>\n", escape(caption)));
    }
}

fn image(out: &mut String, workspace: &Path, file: &str, caption: &str) {
    let bytes = picture_path(workspace, file).and_then(|path| fs::read(path).ok());
    let data = bytes.and_then(|bytes| {
        let kind = match bytes.as_slice() {
            [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => "png",
            [0xff, 0xd8, 0xff, ..] => "jpeg",
            _ => return None,
        };
        Some(format!(
            "data:image/{kind};base64,{}",
            STANDARD.encode(bytes)
        ))
    });
    match data {
        Some(data) => out.push_str(&format!(
            "<img src=\"{data}\" alt=\"{}\">\n",
            escape(caption)
        )),
        None => {
            let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
            out.push_str(&format!("<p>Picture missing: {}</p>\n", escape(name)));
        }
    }
}

fn part_name(part: &Part) -> &str {
    let name = part.ticket.as_ref().or(part.label.as_ref());
    name.map_or("", String::as_str)
}

fn part_section(out: &mut String, workspace: &Path, part: &Part) {
    let state = match part.state {
        PartState::Failed => "Failed",
        PartState::Open => "Open",
        PartState::Done => "Done",
    };
    out.push_str(&format!(
        "<section>\n<h3>{} \u{b7} {state}</h3>\n",
        escape(part_name(part))
    ));
    if !part.content.headline.is_empty() {
        let headline = escape(&part.content.headline);
        out.push_str(&format!("<p>{headline}</p>\n"));
    }
    out.push_str(&outcome_line(part.content.outcome));
    content_sections(out, workspace, &part.content);
    list_section(out, "Facts", &fact_lines(&part.facts));
    out.push_str("</section>\n");
}

fn tree_text(tree: &TreeState) -> String {
    let mut text = format!("{} of {}", tree.finished, tree.total);
    if tree.failed > 0 {
        text.push_str(&format!(" \u{b7} {} failed", tree.failed));
    }
    if tree.stopped {
        text.push_str(" \u{b7} stopped");
    }
    text
}

fn cost_lines(facts: &ResultFacts, parts: &[Part]) -> Vec<String> {
    let priced = parts.iter().filter(|p| p.facts.cost_micros.is_some());
    if facts.cost_micros.is_none() || priced.count() < 2 {
        return Vec::new();
    }
    let lines = parts.iter().filter_map(|p| {
        let cost = format_cost(p.facts.cost_micros?);
        Some(format!("{}: {cost}", part_name(p)))
    });
    let total = facts
        .cost_micros
        .map(|c| format!("Total: {}", format_cost(c)));
    lines.chain(total).collect()
}

fn check_lines(facts: &ResultFacts, parts: &[Part]) -> Vec<String> {
    let failed = |f: &ResultFacts| f.checks.is_some_and(|(_, failed)| failed > 0);
    if !failed(facts) && !parts.iter().any(|p| failed(&p.facts)) {
        return Vec::new();
    }
    let lines = parts.iter().filter_map(|p| {
        let checks = checks_text(p.facts.checks?)?;
        Some(format!("{}: {checks}", part_name(p)))
    });
    let total = facts.checks.and_then(checks_text);
    lines.chain(total.map(|t| format!("Total: {t}"))).collect()
}

fn checks_text((passed, failed): (u64, u64)) -> Option<String> {
    let all = passed + failed;
    let noun = |n: u64| if n == 1 { "check" } else { "checks" };
    match (all, failed) {
        (0, _) => None,
        (_, 0) => Some(format!("{passed} {} passed", noun(passed))),
        _ => Some(format!("{passed} of {all} {} passed", noun(all))),
    }
}

fn fact_lines(facts: &ResultFacts) -> Vec<String> {
    let listed = |name: &str, items: &[String]| {
        (!items.is_empty()).then(|| format!("{name}: {}", items.join(", ")))
    };
    let cost = facts.cost_micros.map(|c| match &facts.prices {
        Some(date) => format!("Cost: {} (prices of {date})", format_cost(c)),
        None => format!("Cost: {}", format_cost(c)),
    });
    let files = facts.files.map(|(files, added, removed)| match files {
        0 => "No code changes".to_owned(),
        1 => format!("1 file +{added} -{removed}"),
        _ => format!("{files} files +{added} -{removed}"),
    });
    [
        listed("Tickets", &facts.tickets),
        listed("Sessions", &facts.sessions),
        cost,
        facts.shared.then(|| "Cost shared".to_owned()),
        facts.tokens.map(|t| format!("Tokens: {t}")),
        facts.secs.map(|s| format!("Time: {}", format_duration(s))),
        files,
        facts.checks.and_then(checks_text),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::cards::CardKind;
    use crate::result_record::{Content, Picture, ResultRecord, TreeState};
    use crate::session::workspace_key_of;

    fn workspace() -> (TempDir, Workspace) {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::init(dir.path().join("ws"), "kiln").unwrap();
        (dir, ws)
    }

    fn card(ws: &Workspace, content: Content) -> Card {
        let mut card = Card::new(CardKind::Info, "Title", workspace_key_of(ws));
        card.result = Some(ResultRecord {
            content,
            ..ResultRecord::default()
        });
        card
    }

    fn pictured(ws: &Workspace, file: &str) -> Card {
        card(
            ws,
            Content {
                pictures: vec![Picture::One {
                    file: file.into(),
                    caption: String::new(),
                }],
                ..Content::default()
            },
        )
    }

    fn tree(ws: &Workspace, ended: bool) -> Card {
        let mut tree = card(ws, Content::default());
        if let Some(record) = &mut tree.result {
            record.tree = Some(TreeState {
                total: 2,
                finished: if ended { 2 } else { 1 },
                ended,
                ..TreeState::default()
            });
        }
        tree
    }

    #[test]
    fn agent_text_is_escaped() {
        let (_dir, ws) = workspace();
        let content = Content {
            headline: "<script>alert(1)</script>".into(),
            ..Content::default()
        };
        let page = html(&card(&ws, content), &ws);
        assert!(page.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!page.contains("<script"));
    }

    #[test]
    fn a_picture_is_embedded() {
        let (_dir, ws) = workspace();
        let folder = ws.root().join(".kiln").join("cards").join("c");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("1.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        let page = html(&pictured(&ws, "c/1.png"), &ws);
        assert!(page.contains("data:image/png;base64,iVBORw0KGgo="));
    }

    #[test]
    fn a_missing_picture_is_named() {
        let (_dir, ws) = workspace();
        let page = html(&pictured(&ws, "c/gone.png"), &ws);
        assert!(page.contains("Picture missing: gone.png"));
    }

    #[test]
    fn the_page_reads_in_light_and_dark() {
        let (_dir, ws) = workspace();
        let page = html(&card(&ws, Content::default()), &ws);
        assert!(page.contains("@media (prefers-color-scheme: dark)"));
        assert!(!page.contains("http://") && !page.contains("https://"));
    }

    #[test]
    fn the_file_name_is_safe() {
        let (_dir, ws) = workspace();
        let mut card = card(&ws, Content::default());
        card.id = "abc".into();
        card.ticket = Some("acme/app#12".into());
        assert_eq!(page_name(&card), "acme-app-12-abc.html");
        card.ticket = None;
        assert_eq!(page_name(&card), "result-abc.html");
    }

    #[test]
    fn a_finished_tree_gets_one_page() {
        let (dir, ws) = workspace();
        let store = CardStore::new(dir.path().join("cards.jsonl"));
        store.append_created(&tree(&ws, true)).unwrap();
        let written = tree_pages(&store, &ws, true).unwrap();
        assert_eq!(written.len(), 1);
        assert!(written[0].starts_with(ws.root().join(".kiln").join("pages")));
        assert!(written[0].is_file());
        assert_eq!(tree_pages(&store, &ws, true).unwrap().len(), 0);
        fs::remove_file(&written[0]).unwrap();
        assert_eq!(tree_pages(&store, &ws, true).unwrap().len(), 0);
        assert!(!written[0].exists());
    }

    #[test]
    fn the_setting_off_writes_no_page() {
        let (dir, ws) = workspace();
        let store = CardStore::new(dir.path().join("cards.jsonl"));
        store.append_created(&tree(&ws, true)).unwrap();
        assert_eq!(tree_pages(&store, &ws, false).unwrap().len(), 0);
        assert!(!ws.root().join(".kiln").join("pages").exists());
    }

    #[test]
    fn only_a_finished_tree_gets_a_page() {
        let (dir, ws) = workspace();
        let store = CardStore::new(dir.path().join("cards.jsonl"));
        store.append_created(&tree(&ws, false)).unwrap();
        store
            .append_created(&card(&ws, Content::default()))
            .unwrap();
        assert_eq!(tree_pages(&store, &ws, true).unwrap().len(), 0);
    }

    #[test]
    fn a_poll_with_nothing_due_takes_no_lock() {
        let (dir, ws) = workspace();
        let store = CardStore::new(dir.path().join("cards.jsonl"));
        store.append_created(&tree(&ws, false)).unwrap();
        let held = decide::lock(&store).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let other = store.clone();
        let polled =
            std::thread::spawn(move || tx.send(tree_pages(&other, &ws, true).unwrap().len()));
        let answer = rx.recv_timeout(std::time::Duration::from_secs(20));
        drop(held);
        polled.join().unwrap().unwrap();
        assert_eq!(answer, Ok(0));
    }

    #[test]
    fn a_failed_write_is_tried_again() {
        let (dir, ws) = workspace();
        let store = CardStore::new(dir.path().join("cards.jsonl"));
        store.append_created(&tree(&ws, true)).unwrap();
        let pages = ws.root().join(".kiln").join("pages");
        fs::write(&pages, "in the way").unwrap();
        assert!(tree_pages(&store, &ws, true).is_err());
        fs::remove_file(&pages).unwrap();
        assert_eq!(tree_pages(&store, &ws, true).unwrap().len(), 1);
    }

    #[test]
    fn the_page_loads_nothing_from_outside() {
        let (_dir, ws) = workspace();
        let page = html(&card(&ws, Content::default()), &ws);
        assert!(
            page.contains(
                "content=\"default-src 'none'; img-src data:; style-src 'unsafe-inline'\""
            )
        );
    }

    #[test]
    fn a_pair_is_shown_side_by_side() {
        let (_dir, ws) = workspace();
        let folder = ws.root().join(".kiln").join("cards").join("c");
        fs::create_dir_all(&folder).unwrap();
        for name in ["1.png", "2.png"] {
            fs::write(folder.join(name), b"\x89PNG\r\n\x1a\n").unwrap();
        }
        let content = Content {
            pictures: vec![Picture::Pair {
                before: "c/1.png".into(),
                after: "c/2.png".into(),
                caption: String::new(),
            }],
            ..Content::default()
        };
        let page = html(&card(&ws, content), &ws);
        assert!(page.contains("class=\"pair\""));
        assert_eq!(page.matches("data:image/png;base64,").count(), 2);
        assert!(page.find("Before") < page.find("After"));
    }

    #[test]
    fn every_part_and_more_than_twelve_pictures_are_shown() {
        let (_dir, ws) = workspace();
        let folder = ws.root().join(".kiln").join("cards").join("c");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("1.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        let picture = Picture::One {
            file: "c/1.png".into(),
            caption: String::new(),
        };
        let mut card = card(&ws, Content::default());
        if let Some(record) = &mut card.result {
            record.parts = ["first-part", "second-part"]
                .map(|name| Part {
                    ticket: None,
                    label: Some(name.into()),
                    state: PartState::Done,
                    content: Content {
                        pictures: vec![picture.clone(); 7],
                        ..Content::default()
                    },
                    facts: ResultFacts::default(),
                })
                .into();
        }
        let page = html(&card, &ws);
        assert!(page.contains("first-part") && page.contains("second-part"));
        assert_eq!(page.matches("data:image/png;base64,").count(), 14);
    }
}
