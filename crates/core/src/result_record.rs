use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::decide::{check_image, inside, line, max_chars, plain};
use crate::error::{Error, Result};
use crate::page_shots::Comparison;
use crate::session::SessionId;
use crate::workspace::{KILN_DIR, Workspace};

pub const MAX_PICTURE_FILES: usize = 12;
pub const MAX_PICTURE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_PAIRS: usize = 6;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    #[default]
    Done,
    Partial,
    Failed,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ResultDraft {
    pub(crate) headline: String,
    pub(crate) outcome: Outcome,
    pub(crate) ticket: Option<String>,
    pub(crate) added: Vec<String>,
    pub(crate) removed: Vec<String>,
    pub(crate) changed: Vec<String>,
    pub(crate) numbers: Vec<Measure>,
    pub(crate) notes: Vec<String>,
    pub(crate) pictures: Vec<PictureDraft>,
    pub(crate) parts: Vec<PartDraft>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Measure {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    pub after: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PictureDraft {
    pub(crate) path: Option<String>,
    pub(crate) before: Option<String>,
    pub(crate) after: Option<String>,
    pub(crate) caption: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PartDraft {
    pub(crate) headline: String,
    pub(crate) outcome: Outcome,
    pub(crate) ticket: Option<String>,
    pub(crate) label: Option<String>,
    pub(crate) added: Vec<String>,
    pub(crate) removed: Vec<String>,
    pub(crate) changed: Vec<String>,
    pub(crate) numbers: Vec<Measure>,
    pub(crate) notes: Vec<String>,
    pub(crate) pictures: Vec<PictureDraft>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Picture {
    One {
        file: String,
        #[serde(default)]
        caption: String,
    },
    Pair {
        before: String,
        after: String,
        #[serde(default)]
        caption: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResultFacts {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tickets: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_micros: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prices: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<(usize, u64, u64)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<(u64, u64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PartState {
    Failed,
    Open,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub state: PartState,
    pub content: Content,
    #[serde(default)]
    pub facts: ResultFacts,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Content {
    pub headline: String,
    #[serde(default)]
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub numbers: Vec<Measure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<Picture>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultRecord {
    pub content: Content,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Part>,
    #[serde(default)]
    pub facts: ResultFacts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<TreeState>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeState {
    pub total: usize,
    pub finished: usize,
    pub failed: usize,
    pub ended: bool,
    pub stopped: bool,
}

#[derive(Debug, Clone)]
pub struct CheckedResult {
    draft: ResultDraft,
    sources: Vec<PathBuf>,
}

impl CheckedResult {
    pub(crate) fn ticket(&self) -> Option<&str> {
        self.draft.ticket.as_deref().filter(|t| !t.is_empty())
    }

    pub(crate) fn part_tickets(&self) -> impl Iterator<Item = &str> {
        let named = self.draft.parts.iter().filter_map(|p| p.ticket.as_deref());
        named.filter(|t| !t.is_empty())
    }
}

pub(crate) fn merge_content(old: Content, new: Content) -> Content {
    fn newest<T: PartialEq>(new: Vec<T>, old: Vec<T>, max: usize) -> Vec<T> {
        let mut all = Vec::new();
        for item in new.into_iter().chain(old) {
            if all.len() < max && !all.contains(&item) {
                all.push(item);
            }
        }
        all
    }
    fn or_older<T>(new: Vec<T>, old: Vec<T>) -> Vec<T> {
        if new.is_empty() { old } else { new }
    }
    Content {
        headline: new.headline,
        outcome: new.outcome,
        added: newest(new.added, old.added, MAX_ITEMS),
        removed: newest(new.removed, old.removed, MAX_ITEMS),
        changed: newest(new.changed, old.changed, MAX_ITEMS),
        numbers: or_older(new.numbers, old.numbers),
        notes: newest(new.notes, old.notes, MAX_NOTES),
        pictures: or_older(new.pictures, old.pictures),
    }
}

pub(crate) fn merge_parts(mut old: Vec<Part>, new: Vec<Part>, next: &mut usize) -> Vec<Part> {
    let same = |a: &Part, b: &Part| match (&a.ticket, &b.ticket) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        (None, None) => a.label == b.label,
        _ => false,
    };
    for part in new {
        match old.iter_mut().find(|p| same(p, &part)) {
            Some(found) => *found = part,
            None => old.push(part),
        }
    }
    for part in old.split_off(old.len().min(MAX_PARTS)) {
        let at = *next % MAX_PARTS;
        old[at] = part;
        *next = (at + 1) % MAX_PARTS;
    }
    old
}

pub(crate) const HEADLINE_CHARS: usize = 80;
const ITEM_CHARS: usize = 120;
const MAX_ITEMS: usize = 8;
pub(crate) const MAX_NOTES: usize = 5;
pub(crate) const NOTE_CHARS: usize = 200;
const MAX_NUMBERS: usize = 3;
const NUMBER_LABEL_CHARS: usize = 24;
const VALUE_CHARS: usize = 16;
const MAX_PARTS: usize = 20;
const PART_LABEL_CHARS: usize = 80;
const CAPTION_CHARS: usize = 80;

struct List<'a> {
    name: &'static str,
    items: &'a mut Vec<String>,
    max: usize,
    chars: usize,
}

fn lists<'a>(
    added: &'a mut Vec<String>,
    removed: &'a mut Vec<String>,
    changed: &'a mut Vec<String>,
    notes: &'a mut Vec<String>,
) -> [List<'a>; 4] {
    let list = |name, items, max, chars| List {
        name,
        items,
        max,
        chars,
    };
    [
        list("added", added, MAX_ITEMS, ITEM_CHARS),
        list("removed", removed, MAX_ITEMS, ITEM_CHARS),
        list("changed", changed, MAX_ITEMS, ITEM_CHARS),
        list("notes", notes, MAX_NOTES, NOTE_CHARS),
    ]
}

fn max_items(name: &str, n: usize, max: usize, broken: &mut Vec<String>) {
    if n > max {
        broken.push(format!("{name} has {n} items, at most {max}"));
    }
}

struct Checker<'a> {
    base: &'a Path,
    roots: &'a [PathBuf],
    known: &'a dyn Fn(&str) -> bool,
    broken: Vec<String>,
    sources: Vec<PathBuf>,
    files: usize,
    bytes: u64,
}

impl Checker<'_> {
    fn text(&mut self, name: &str, text: &mut String, max: usize) {
        *text = line(name, text, &mut self.broken);
        max_chars(name, text, max, &mut self.broken);
    }

    fn ticket(&mut self, name: &str, ticket: &mut Option<String>) {
        if let Some(id) = ticket {
            *id = line(name, id, &mut self.broken);
            if !id.is_empty() && !(self.known)(id) {
                self.broken
                    .push(format!("{name} \"{id}\" is not a Ticket in this Workspace"));
            }
        }
    }

    fn body(
        &mut self,
        at: &str,
        headline: &mut String,
        lists: [List<'_>; 4],
        numbers: &mut [Measure],
        pictures: &mut [PictureDraft],
    ) {
        self.text(&format!("{at}headline"), headline, HEADLINE_CHARS);
        for list in lists {
            let name = format!("{at}{}", list.name);
            max_items(&name, list.items.len(), list.max, &mut self.broken);
            for (i, item) in list.items.iter_mut().enumerate() {
                self.text(&format!("{name}[{i}]"), item, list.chars);
            }
        }
        let name = format!("{at}numbers");
        max_items(&name, numbers.len(), MAX_NUMBERS, &mut self.broken);
        for (i, n) in numbers.iter_mut().enumerate() {
            let label = format!("{name}[{i}].label");
            self.text(&label, &mut n.label, NUMBER_LABEL_CHARS);
            if let Some(before) = &mut n.before {
                self.text(&format!("{name}[{i}].before"), before, VALUE_CHARS);
            }
            self.text(&format!("{name}[{i}].after"), &mut n.after, VALUE_CHARS);
        }
        for (i, picture) in pictures.iter_mut().enumerate() {
            self.picture(&format!("{at}pictures[{i}]"), picture);
        }
    }

    fn picture(&mut self, at: &str, picture: &mut PictureDraft) {
        if picture.caption.trim().is_empty() {
            picture.caption.clear();
        } else {
            let name = format!("{at}.caption");
            self.text(&name, &mut picture.caption, CAPTION_CHARS);
        }
        match (&picture.path, &picture.before, &picture.after) {
            (Some(path), None, None) => self.file(&format!("{at}.path"), path),
            (None, Some(before), Some(after)) => {
                self.file(&format!("{at}.before"), before);
                self.file(&format!("{at}.after"), after);
            }
            _ => self
                .broken
                .push("picture needs path, or before and after".to_owned()),
        }
    }

    fn file(&mut self, name: &str, text: &str) {
        self.files += 1;
        let before = self.broken.len();
        let text = line(name, text, &mut self.broken);
        if self.broken.len() > before {
            return;
        }
        let found = inside(&text, self.base, self.roots).and_then(|path| {
            check_image(&path)?;
            let len = fs::metadata(&path).map_err(|e| format!("cannot be read: {e}"))?;
            Ok((path, len.len()))
        });
        match found {
            Ok((path, len)) => {
                self.bytes += len;
                self.sources.push(path);
            }
            Err(e) => self.broken.push(format!("picture \"{text}\" {e}")),
        }
    }
}

pub fn check(
    draft: &ResultDraft,
    base: &Path,
    roots: &[PathBuf],
    known: &dyn Fn(&str) -> bool,
) -> std::result::Result<CheckedResult, Vec<String>> {
    let mut draft = draft.clone();
    let mut c = Checker {
        base,
        roots,
        known,
        broken: Vec::new(),
        sources: Vec::new(),
        files: 0,
        bytes: 0,
    };
    let d = &mut draft;
    c.body(
        "",
        &mut d.headline,
        lists(&mut d.added, &mut d.removed, &mut d.changed, &mut d.notes),
        &mut d.numbers,
        &mut d.pictures,
    );
    c.ticket("ticket", &mut d.ticket);
    max_items("parts", d.parts.len(), MAX_PARTS, &mut c.broken);
    for (i, p) in d.parts.iter_mut().enumerate() {
        let at = format!("parts[{i}]");
        if p.ticket.is_none() && p.label.is_none() {
            c.broken.push(format!("{at} needs a ticket or a label"));
        }
        c.ticket(&format!("{at}.ticket"), &mut p.ticket);
        if let Some(label) = &mut p.label {
            c.text(&format!("{at}.label"), label, PART_LABEL_CHARS);
        }
        c.body(
            &format!("{at}."),
            &mut p.headline,
            lists(&mut p.added, &mut p.removed, &mut p.changed, &mut p.notes),
            &mut p.numbers,
            &mut p.pictures,
        );
    }
    if c.files > MAX_PICTURE_FILES {
        c.broken.push(format!(
            "pictures are {} files, at most {MAX_PICTURE_FILES}",
            c.files
        ));
    }
    if c.bytes > MAX_PICTURE_BYTES {
        c.broken.push(format!(
            "pictures are {} bytes, at most {MAX_PICTURE_BYTES} (20 MB)",
            c.bytes
        ));
    }
    if !c.broken.is_empty() {
        return Err(c.broken);
    }
    let sources = c.sources;
    Ok(CheckedResult { draft, sources })
}

fn stored(drafts: &[PictureDraft], names: &mut impl Iterator<Item = String>) -> Vec<Picture> {
    drafts
        .iter()
        .filter_map(|d| {
            let caption = d.caption.clone();
            if d.path.is_some() {
                let file = names.next()?;
                Some(Picture::One { file, caption })
            } else {
                Some(Picture::Pair {
                    before: names.next()?,
                    after: names.next()?,
                    caption,
                })
            }
        })
        .collect()
}

pub fn copy_pictures(ws: &Workspace, card: &str, checked: &CheckedResult) -> Result<ResultRecord> {
    let names = if checked.sources.is_empty() {
        Vec::new()
    } else {
        copy_files(ws, card, &checked.sources)?
    };
    let mut names = names.into_iter();
    let d = &checked.draft;
    let content = Content {
        headline: d.headline.clone(),
        outcome: d.outcome,
        added: d.added.clone(),
        removed: d.removed.clone(),
        changed: d.changed.clone(),
        numbers: d.numbers.clone(),
        notes: d.notes.clone(),
        pictures: stored(&d.pictures, &mut names),
    };
    let parts = d
        .parts
        .iter()
        .map(|p| Part {
            ticket: p.ticket.clone(),
            label: p.label.clone(),
            state: match p.outcome {
                Outcome::Done => PartState::Done,
                Outcome::Partial => PartState::Open,
                Outcome::Failed => PartState::Failed,
            },
            content: Content {
                headline: p.headline.clone(),
                outcome: p.outcome,
                added: p.added.clone(),
                removed: p.removed.clone(),
                changed: p.changed.clone(),
                numbers: p.numbers.clone(),
                notes: p.notes.clone(),
                pictures: stored(&p.pictures, &mut names),
            },
            facts: ResultFacts::default(),
        })
        .collect();
    Ok(ResultRecord {
        content,
        parts,
        facts: ResultFacts::default(),
        tree: None,
    })
}

pub(crate) fn copy_pairs(ws: &Workspace, card: &str, pairs: &[Comparison]) -> Result<Vec<Picture>> {
    let size = |path: &Path| fs::metadata(path).map_or(0, |m| m.len());
    let mut sources = Vec::new();
    let mut captions = Vec::new();
    let mut bytes = 0;
    for pair in pairs {
        let Some(before) = &pair.before else { continue };
        let more = size(&before.path) + size(&pair.after.path);
        if captions.len() == MAX_PAIRS || bytes + more > MAX_PICTURE_BYTES {
            continue;
        }
        bytes += more;
        sources.extend([before.path.clone(), pair.after.path.clone()]);
        captions.push(pair.url.chars().take(CAPTION_CHARS).collect::<String>());
    }
    if sources.is_empty() {
        return Ok(Vec::new());
    }
    let mut names = copy_files(ws, card, &sources)?.into_iter();
    Ok(captions
        .into_iter()
        .filter_map(|caption| {
            Some(Picture::Pair {
                before: names.next()?,
                after: names.next()?,
                caption,
            })
        })
        .collect())
}

fn cards_dir(ws: &Workspace) -> PathBuf {
    ws.root().join(KILN_DIR).join("cards")
}

pub fn picture_path(workspace: &Path, file: &str) -> Option<PathBuf> {
    let (card, name) = file.split_once('/')?;
    let plain = |part: &str| !matches!(part, "" | "." | "..") && !part.contains(['/', '\\', ':']);
    (plain(card) && plain(name))
        .then(|| workspace.join(KILN_DIR).join("cards").join(card).join(name))
}

fn copy_files(ws: &Workspace, card: &str, sources: &[PathBuf]) -> Result<Vec<String>> {
    let cards = cards_dir(ws);
    let staging = cards.join(format!(".staging-{}", SessionId::generate()));
    fs::create_dir_all(&staging).map_err(|e| Error::io("create", &staging, e))?;
    let folder = cards.join(card);
    let created = !folder.exists();
    let mut moved = Vec::new();
    let names =
        stage(&staging, sources).and_then(|staged| move_staged(&folder, card, &staged, &mut moved));
    if names.is_err() {
        for path in &moved {
            let _ = fs::remove_file(path);
        }
        if created {
            let _ = fs::remove_dir(&folder);
        }
    }
    let _ = fs::remove_dir_all(&staging);
    names
}

fn stage(staging: &Path, sources: &[PathBuf]) -> Result<Vec<(PathBuf, &'static str)>> {
    let mut staged = Vec::new();
    for (i, source) in sources.iter().enumerate() {
        let path = staging.join(i.to_string());
        fs::copy(source, &path).map_err(|e| Error::io("copy", source, e))?;
        check_image(&path).map_err(|e| Error::Card(format!("picture {} {e}", plain(source))))?;
        let mut first = [0];
        fs::File::open(&path)
            .and_then(|mut f| f.read_exact(&mut first))
            .map_err(|e| Error::io("read", &path, e))?;
        staged.push((path, if first == [0xff] { "jpg" } else { "png" }));
    }
    Ok(staged)
}

fn move_staged(
    folder: &Path,
    card: &str,
    staged: &[(PathBuf, &str)],
    moved: &mut Vec<PathBuf>,
) -> Result<Vec<String>> {
    fs::create_dir_all(folder).map_err(|e| Error::io("create", folder, e))?;
    let mut n = highest(folder)?;
    let mut names = Vec::new();
    for (from, extension) in staged {
        loop {
            n += 1;
            let name = format!("{n}.{extension}");
            let to = folder.join(&name);
            match fs::File::create_new(&to) {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(Error::io("create", &to, e)),
            }
            moved.push(to.clone());
            fs::rename(from, &to).map_err(|e| Error::io("move", &to, e))?;
            names.push(format!("{card}/{name}"));
            break;
        }
    }
    Ok(names)
}

fn highest(folder: &Path) -> Result<u64> {
    let mut highest = 0;
    for entry in fs::read_dir(folder).map_err(|e| Error::io("read", folder, e))? {
        let path = entry.map_err(|e| Error::io("read", folder, e))?.path();
        let n = path.file_stem().and_then(|s| s.to_str()?.parse().ok());
        highest = highest.max(n.unwrap_or(0));
    }
    Ok(highest)
}

pub fn plain_text(content: &Content, parts: &[Part]) -> String {
    let numbers = content.numbers.iter().map(|n| match &n.before {
        Some(before) => format!("{}: {before} → {}", n.label, n.after),
        None => format!("{}: {}", n.label, n.after),
    });
    let parts = parts.iter().map(|p| {
        let name = p.ticket.as_deref().or(p.label.as_deref());
        format!("{}: {}", name.unwrap_or_default(), p.content.headline)
    });
    let sections = [
        ("Added", content.added.clone()),
        ("Removed", content.removed.clone()),
        ("Changed", content.changed.clone()),
        ("Numbers", numbers.collect()),
        ("Notes", content.notes.clone()),
        ("Parts", parts.collect()),
    ];
    let mut text = content.headline.clone();
    for (heading, items) in sections {
        if !items.is_empty() {
            text.push_str(&format!("\n\n{heading}"));
            for item in items {
                text.push_str(&format!("\n- {item}"));
            }
        }
    }
    text
}

pub(crate) fn prune_pictures(ws: &Workspace, card: &str, record: &ResultRecord) {
    let contents = std::iter::once(&record.content).chain(record.parts.iter().map(|p| &p.content));
    let named: HashSet<&str> = contents
        .flat_map(|c| &c.pictures)
        .flat_map(|p| match p {
            Picture::One { file, .. } => vec![file.as_str()],
            Picture::Pair { before, after, .. } => vec![before.as_str(), after.as_str()],
        })
        .collect();
    let Ok(entries) = fs::read_dir(cards_dir(ws).join(card)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = format!("{card}/{}", entry.file_name().to_string_lossy());
        if !named.contains(name.as_str()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";
    const JPEG: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 0x00];

    struct Fixture {
        dir: tempfile::TempDir,
        ws: Workspace,
        roots: Vec<PathBuf>,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::init(dir.path().join("ws"), "kiln").unwrap();
        let roots = vec![fs::canonicalize(ws.root()).unwrap()];
        for name in ["a.png", "b.png", "c.png"] {
            fs::write(ws.root().join(name), PNG).unwrap();
        }
        fs::write(ws.root().join("d.jpg"), JPEG).unwrap();
        Fixture { dir, ws, roots }
    }

    impl Fixture {
        fn check(&self, draft: Value) -> std::result::Result<CheckedResult, Vec<String>> {
            let draft: ResultDraft = serde_json::from_value(draft).unwrap();
            check(&draft, self.ws.root(), &self.roots, &|id| id != "zz-9")
        }

        fn card_dir(&self, card: &str) -> PathBuf {
            self.ws.root().join(".kiln").join("cards").join(card)
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .map(|entries| {
                entries
                    .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    fn one(file: &str, caption: &str) -> Picture {
        Picture::One {
            file: file.into(),
            caption: caption.into(),
        }
    }

    #[test]
    fn every_broken_rule_is_reported_at_once() {
        let f = fixture();
        let broken = f
            .check(json!({
                "headline": "h".repeat(81),
                "added": vec!["x"; 9],
                "ticket": "zz-9",
            }))
            .map(|_| ());
        assert_eq!(
            broken,
            Err(vec![
                "headline has 81 characters, at most 80".to_owned(),
                "added has 9 items, at most 8".to_owned(),
                "ticket \"zz-9\" is not a Ticket in this Workspace".to_owned(),
            ])
        );
    }

    #[test]
    fn an_unknown_key_is_refused() {
        let parsed = serde_json::from_str::<ResultDraft>(r#"{"headline":"a","color":"red"}"#);
        let message = parsed.map(|_| ()).map_err(|e| e.to_string());
        assert!(
            matches!(&message, Err(m) if m.contains("color")),
            "{message:?}"
        );
    }

    #[test]
    fn only_a_headline_is_required() {
        let f = fixture();
        let checked = f.check(json!({"headline": "a"})).unwrap();
        let record = copy_pictures(&f.ws, "01a2", &checked).unwrap();
        assert_eq!(record.content.headline, "a");
        assert_eq!(record.content.outcome, Outcome::Done);
        assert_eq!(
            serde_json::to_value(&record).unwrap(),
            json!({"content": {"headline": "a", "outcome": "done"}, "facts": {}})
        );
    }

    #[test]
    fn pictures_are_copied_and_numbered() {
        let f = fixture();
        let checked = f
            .check(json!({"headline": "a", "pictures": [
                {"path": "a.png", "caption": "Card"},
                {"before": "b.png", "after": "c.png", "caption": "Bar"},
            ]}))
            .unwrap();
        let record = copy_pictures(&f.ws, "01a2", &checked).unwrap();
        assert_eq!(
            record.content.pictures,
            [
                one("01a2/1.png", "Card"),
                Picture::Pair {
                    before: "01a2/2.png".into(),
                    after: "01a2/3.png".into(),
                    caption: "Bar".into(),
                },
            ]
        );
        let checked = f
            .check(json!({"headline": "a", "pictures": [{"path": "a.png"}]}))
            .unwrap();
        let record = copy_pictures(&f.ws, "01a2", &checked).unwrap();
        assert_eq!(record.content.pictures, [one("01a2/4.png", "")]);
        assert_eq!(
            names(&f.card_dir("01a2")),
            ["1.png", "2.png", "3.png", "4.png"]
        );
        assert_eq!(names(f.card_dir("01a2").parent().unwrap()), ["01a2"]);
    }

    #[test]
    fn too_many_or_outside_pictures_are_refused() {
        let f = fixture();
        let many = f
            .check(json!({"headline": "a", "pictures": vec![json!({"path": "a.png"}); 13]}))
            .map(|_| ());
        assert_eq!(
            many,
            Err(vec!["pictures are 13 files, at most 12".to_owned()])
        );
        let outside = f.dir.path().join("out.png");
        fs::write(&outside, PNG).unwrap();
        let path = outside.to_string_lossy().into_owned();
        let refused = f
            .check(json!({"headline": "a", "pictures": [{"path": path}]}))
            .map(|_| ());
        assert_eq!(
            refused,
            Err(vec![format!(
                "picture \"{path}\" is outside the Session's repository and the Workspace"
            )])
        );
    }

    #[test]
    fn a_failed_copy_leaves_nothing() {
        let f = fixture();
        let checked = f
            .check(json!({"headline": "a", "pictures": [{"path": "a.png"}, {"path": "b.png"}]}))
            .unwrap();
        fs::remove_file(f.ws.root().join("b.png")).unwrap();
        assert!(copy_pictures(&f.ws, "01a2", &checked).is_err());
        assert!(!f.card_dir("01a2").exists());
        assert!(names(f.card_dir("01a2").parent().unwrap()).is_empty());
    }

    #[test]
    fn parts_are_stored_and_their_unnamed_pictures_pruned() {
        let f = fixture();
        let checked = f
            .check(
                json!({"headline": "a", "pictures": [{"path": "a.png"}], "parts": [
                    {"ticket": "kiln-7.1", "headline": "b", "outcome": "partial"},
                    {"label": "c", "headline": "d", "outcome": "failed",
                     "pictures": [{"path": "d.jpg"}]},
                ]}),
            )
            .unwrap();
        let record = copy_pictures(&f.ws, "01a2", &checked).unwrap();
        let states: Vec<PartState> = record.parts.iter().map(|p| p.state).collect();
        assert_eq!(states, [PartState::Open, PartState::Failed]);
        assert_eq!(record.parts[1].content.pictures, [one("01a2/2.jpg", "")]);
        fs::write(f.card_dir("01a2").join("9.png"), PNG).unwrap();
        prune_pictures(&f.ws, "01a2", &record);
        assert_eq!(names(&f.card_dir("01a2")), ["1.png", "2.jpg"]);
    }

    #[test]
    fn parts_past_the_cap_take_the_oldest_places() {
        let part = |label: String| Part {
            ticket: None,
            label: Some(label),
            state: PartState::Done,
            content: Content::default(),
            facts: ResultFacts::default(),
        };
        let parts = |from: usize, to: usize| -> Vec<Part> {
            (from..to).map(|i| part(i.to_string())).collect()
        };
        let labels = |parts: &[Part]| -> Vec<String> {
            parts.iter().filter_map(|p| p.label.clone()).collect()
        };
        let mut next = 0;
        let mut all = merge_parts(parts(0, MAX_PARTS), parts(20, 22), &mut next);
        assert_eq!(all.len(), MAX_PARTS);
        assert_eq!(labels(&all)[..4], ["20", "21", "2", "3"]);
        assert_eq!(next, 2);
        all = merge_parts(all, parts(22, 23), &mut next);
        assert_eq!(labels(&all)[..4], ["20", "21", "22", "3"]);
        assert_eq!(labels(&all)[19], "19");
        assert_eq!(next, 3);
    }

    #[test]
    fn a_picture_path_stays_in_its_cards_folder() {
        let ws = Path::new("ws");
        assert_eq!(
            picture_path(ws, "card/1.png"),
            Some(ws.join(".kiln").join("cards").join("card").join("1.png"))
        );
        for outside in [
            "1.png",
            "../1.png",
            "card/..",
            "card/../1.png",
            "card/a/1.png",
            "card\\1.png",
            "c:/1.png",
            "/1.png",
        ] {
            assert_eq!(picture_path(ws, outside), None, "{outside}");
        }
    }

    #[test]
    fn every_list_is_a_heading_in_the_plain_text() {
        let content: Content = serde_json::from_value(json!({
            "headline": "h", "added": ["a"], "removed": ["r"], "changed": ["c"],
            "numbers": [{"label": "Cold start", "before": "900 ms", "after": "420 ms"},
                        {"label": "Size", "after": "4 MB"}],
            "notes": ["n"],
        }))
        .unwrap();
        assert_eq!(
            plain_text(&content, &[]),
            "h\n\nAdded\n- a\n\nRemoved\n- r\n\nChanged\n- c\n\nNumbers\n\
             - Cold start: 900 ms → 420 ms\n- Size: 4 MB\n\nNotes\n- n"
        );
    }

    #[test]
    fn parts_follow_the_notes_named_by_ticket_or_label() {
        let content: Content =
            serde_json::from_value(json!({"headline": "h", "notes": ["n"]})).unwrap();
        let parts: Vec<Part> = serde_json::from_value(json!([
            {"ticket": "kiln-7.1", "label": "x", "state": "done", "content": {"headline": "b"}},
            {"label": "c", "state": "failed", "content": {"headline": "d"}},
        ]))
        .unwrap();
        assert_eq!(
            plain_text(&content, &parts),
            "h\n\nNotes\n- n\n\nParts\n- kiln-7.1: b\n- c: d"
        );
    }
}
