//! The user's todo list: `todo.md` in the Workspace, a markdown task list under `## High`,
//! `## Medium` (read: `## Normal` too), `## Low` and `## Done` (docs/FORMATS.md, ADR-0012). The order of the lines is the
//! priority. Every edit splices lines, so whatever else the file holds survives byte for byte.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use crate::error::{Error, Result};
use crate::textfile::{self, LineEnding, Loaded, Saved};
use crate::workspace::Workspace;

pub const TODO_FILE: &str = "todo.md";

const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
/// Tries when another program keeps writing the file between our read and our write.
const ATTEMPTS: usize = 5;

/// The priority of an item: the section it sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Band {
    High,
    Medium,
    Low,
}

impl Band {
    pub const ALL: [Band; 3] = [Band::High, Band::Medium, Band::Low];

    /// The band a heading or a `!word` names. `Normal` is the legacy name of Medium (ADR-0013).
    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.trim();
        if name.eq_ignore_ascii_case("normal") {
            return Some(Self::Medium);
        }
        Self::ALL
            .into_iter()
            .find(|b| name.eq_ignore_ascii_case(b.title()))
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::High => "High",
            Self::Medium => "Medium",
            Self::Low => "Low",
        }
    }
}

/// Which item an edit means. Items have no ID in the file, so one is named by its text and
/// whether it is ticked; `nth` counts earlier items (in file order) that share both. An edit
/// therefore still finds its item after another program added or moved lines.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ItemRef {
    pub text: String,
    pub done: bool,
    pub nth: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub key: ItemRef,
    /// The section's priority; Medium outside the three priority sections.
    pub band: Band,
}

impl Item {
    pub fn text(&self) -> &str {
        &self.key.text
    }

    pub fn done(&self) -> bool {
        self.key.done
    }
}

/// An item taken out of the list, with what is needed to put it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    /// The item line and the indented lines below it.
    pub lines: Vec<String>,
    /// The title of the section it was in; `None` above the first heading.
    pub section: Option<String>,
    /// Which of the sections with that title, from 0: a heading can be repeated.
    pub nth_section: usize,
    /// Its position among that section's items.
    pub index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// A new item at the end of `band`.
    Add {
        text: String,
        band: Band,
    },
    SetText {
        item: ItemRef,
        text: String,
    },
    /// Ticking moves the item to the top of Done; unticking moves it back to the end of Medium.
    SetDone {
        item: ItemRef,
        done: bool,
    },
    /// Into `band`, above `before`, or at the end of the band.
    Move {
        item: ItemRef,
        band: Band,
        before: Option<ItemRef>,
    },
    /// One place up or down; past the end of a band it enters the next band.
    Step {
        item: ItemRef,
        up: bool,
    },
    Remove {
        item: ItemRef,
    },
    ClearDone,
    /// Undoes a removal.
    Restore {
        removed: Vec<Removed>,
    },
}

/// What an [`Op`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The added, edited or moved item as it is now.
    pub item: Option<ItemRef>,
    /// What was taken out, for [`Op::Restore`].
    pub removed: Vec<Removed>,
}

/// An item's text as stored: one line, no control characters.
pub fn clean_text(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The text of the file, kept as lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoDoc {
    lines: Vec<String>,
}

impl Default for TodoDoc {
    fn default() -> Self {
        Self::parse("")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Above the first `## ` heading.
    Top,
    Band(Band),
    Done,
    /// A heading of the user's own; its lines are left alone.
    Other,
}

impl Kind {
    fn of(title: &str) -> Self {
        let title = title.trim();
        if title.eq_ignore_ascii_case("done") {
            return Self::Done;
        }
        Band::from_name(title).map_or(Self::Other, Self::Band)
    }
}

#[derive(Debug)]
struct Section {
    title: Option<String>,
    kind: Kind,
    /// Lines of the section, without its heading.
    start: usize,
    end: usize,
}

#[derive(Debug)]
struct Found {
    start: usize,
    end: usize,
    section: usize,
    done: bool,
    text: String,
}

/// `- [ ] text` (or `*`, `+`, `[x]`) at the start of a line: whether it is ticked, and its text.
fn task(line: &str) -> Option<(bool, &str)> {
    let line = line.trim_end();
    let rest = ["- [", "* [", "+ ["]
        .iter()
        .find_map(|p| line.strip_prefix(p))?;
    let mut chars = rest.chars();
    let done = match chars.next()? {
        ' ' => false,
        'x' | 'X' => true,
        _ => return None,
    };
    let text = chars.as_str().strip_prefix("] ")?.trim();
    (!text.is_empty()).then_some((done, text))
}

fn item_line(done: bool, text: &str) -> String {
    format!("- [{}] {text}", if done { 'x' } else { ' ' })
}

impl TodoDoc {
    /// `text` with `\n` line breaks.
    pub fn parse(text: &str) -> Self {
        Self {
            lines: text.split('\n').map(str::to_owned).collect(),
        }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// At `last.end = i + 1;`: Notes and sub-items travel with their item.
    fn scan(&self) -> (Vec<Section>, Vec<Found>) {
        let mut sections = vec![Section {
            title: None,
            kind: Kind::Top,
            start: 0,
            end: self.lines.len(),
        }];
        let mut items: Vec<Found> = Vec::new();
        let mut fence = false;
        for (i, line) in self.lines.iter().enumerate() {
            let start = line.trim_start();
            if start.starts_with("```") || start.starts_with("~~~") {
                fence = !fence;
                continue;
            }
            if fence {
                continue;
            }
            if let Some(title) = line.strip_prefix("## ") {
                let title = title.trim().to_owned();
                if let Some(last) = sections.last_mut() {
                    last.end = i;
                }
                sections.push(Section {
                    kind: Kind::of(&title),
                    title: Some(title),
                    start: i + 1,
                    end: self.lines.len(),
                });
                continue;
            }
            let section = sections.len() - 1;
            if sections[section].kind == Kind::Other {
                continue;
            }
            if let Some((done, text)) = task(line) {
                items.push(Found {
                    start: i,
                    end: i + 1,
                    section,
                    done,
                    text: text.to_owned(),
                });
            } else if let Some(last) = items.last_mut()
                && last.end == i
                && line.starts_with([' ', '\t'])
                && !line.trim().is_empty()
            {
                last.end = i + 1;
            }
        }
        (sections, items)
    }

    fn entries(&self) -> (Vec<Section>, Vec<(Item, Found)>) {
        let (sections, found) = self.scan();
        let mut out: Vec<(Item, Found)> = Vec::with_capacity(found.len());
        for f in found {
            let nth = out
                .iter()
                .filter(|(i, _)| i.key.done == f.done && i.key.text == f.text)
                .count();
            let band = match sections[f.section].kind {
                Kind::Band(b) => b,
                _ => Band::Medium,
            };
            out.push((
                Item {
                    key: ItemRef {
                        text: f.text.clone(),
                        done: f.done,
                        nth,
                    },
                    band,
                },
                f,
            ));
        }
        (sections, out)
    }

    /// Every item, in file order.
    pub fn items(&self) -> Vec<Item> {
        self.entries().1.into_iter().map(|(i, _)| i).collect()
    }

    /// The items still to do, highest priority first: the order they are numbered in.
    pub fn open(&self) -> Vec<Item> {
        let mut open: Vec<Item> = self.items().into_iter().filter(|i| !i.done()).collect();
        open.sort_by_key(|i| i.band);
        open
    }

    pub fn done(&self) -> Vec<Item> {
        self.items().into_iter().filter(Item::done).collect()
    }

    fn find(&self, key: &ItemRef) -> Result<(Vec<Section>, Item, Found)> {
        let (sections, entries) = self.entries();
        entries
            .into_iter()
            .find(|(i, _)| i.key == *key)
            .map(|(i, f)| (sections, i, f))
            .ok_or_else(|| Error::Todo(format!("\"{}\" is no longer in the list", key.text)))
    }

    /// The key of the item whose line is `line`.
    fn key_at(&self, line: usize) -> Option<ItemRef> {
        self.entries()
            .1
            .into_iter()
            .find(|(_, f)| f.start == line)
            .map(|(i, _)| i.key)
    }

    fn blank(&self, ix: usize) -> bool {
        self.lines.get(ix).is_some_and(|l| l.trim().is_empty())
    }

    /// Takes the lines out, without leaving two blank lines where there was one.
    fn cut(&mut self, start: usize, end: usize) -> Vec<String> {
        let out = self.lines.drain(start..end).collect();
        if start > 0 && self.blank(start - 1) && self.blank(start) && start + 1 < self.lines.len() {
            self.lines.remove(start);
        }
        out
    }

    /// The section titled `title`, made in its place among the four when it is missing.
    ///
    /// At `let newline = …`: Keep the newline the file ends with.
    fn section(&mut self, kind: Kind, title: &str) -> usize {
        let rank = |k: Kind| match k {
            Kind::Band(b) => Some(b as usize),
            Kind::Done => Some(Band::ALL.len()),
            Kind::Top | Kind::Other => None,
        };
        let (sections, _) = self.scan();
        if let Some(i) = sections.iter().position(|s| s.kind == kind) {
            return i;
        }
        if self.lines.iter().all(|l| l.trim().is_empty()) {
            self.lines = vec!["# Todo".into(), String::new()];
            for t in ["High", "Medium", "Low", "Done"] {
                self.lines.push(format!("## {t}"));
                self.lines.push(String::new());
            }
        } else {
            let mine = rank(kind);
            let next = sections
                .iter()
                .find(|s| rank(s.kind).is_some_and(|r| Some(r) > mine));
            match next {
                Some(s) => {
                    let at = s.start - 1;
                    self.lines
                        .splice(at..at, [format!("## {title}"), String::new()]);
                }
                None => {
                    let newline = self.lines.last().is_some_and(String::is_empty);
                    if !newline {
                        self.lines.push(String::new());
                    }
                    let n = self.lines.len();
                    if n >= 2 && !self.blank(n - 2) {
                        self.lines.push(String::new());
                    }
                    let at = self.lines.len() - 1;
                    self.lines
                        .splice(at..at, [format!("## {title}"), String::new()]);
                }
            }
        }
        let (sections, _) = self.scan();
        sections.iter().position(|s| s.kind == kind).unwrap_or(0)
    }

    /// The last section of `kind`, made when there is none: where "the end of the priority" is.
    /// Adds go to the first section (ADR-0013); moves and unticks go to the last.
    fn end_section(&mut self, kind: Kind, title: &str) -> usize {
        let (sections, _) = self.scan();
        match sections.iter().rposition(|s| s.kind == kind) {
            Some(i) => i,
            None => self.section(kind, title),
        }
    }

    /// Puts `block` at position `index` among the section's items (at the end when too large);
    /// returns the line its item is on.
    ///
    /// At `if lonely && at_end`: The line taken for a blank one was the file's last newline: give
    /// it back.
    ///
    /// At `if lonely`: The first item of a section keeps a blank line before the next heading.
    fn insert(&mut self, section: usize, index: usize, block: Vec<String>) -> usize {
        let (sections, items) = self.scan();
        let s = &sections[section];
        let inside: Vec<&Found> = items.iter().filter(|f| f.section == section).collect();
        let (at, lonely) = match (inside.get(index), inside.last()) {
            (Some(next), _) => (next.start, false),
            (None, Some(last)) => (last.end, false),
            (None, None) => {
                let after_blank = s.start < s.end && self.blank(s.start);
                (s.start + usize::from(after_blank), true)
            }
        };
        let len = block.len();
        let at_end = at == self.lines.len();
        self.lines.splice(at..at, block);
        if lonely && at_end {
            self.lines.push(String::new());
        }
        if lonely
            && self
                .lines
                .get(at + len)
                .is_some_and(|l| l.starts_with("## "))
        {
            self.lines.insert(at + len, String::new());
        }
        at
    }

    /// The item's position among its section's items.
    fn index_in_section(&self, found: &Found) -> usize {
        self.scan()
            .1
            .iter()
            .filter(|f| f.section == found.section && f.start < found.start)
            .count()
    }

    /// At `let target = match before`: Named by its line, as taking the item out renumbers items
    /// that share its text.
    fn move_to(&mut self, key: &ItemRef, band: Band, before: Option<&ItemRef>) -> Result<Outcome> {
        let (_, _, found) = self.find(key)?;
        let target = match before {
            Some(b) if b == key => {
                return Ok(Outcome {
                    item: Some(key.clone()),
                    ..Outcome::default()
                });
            }
            Some(b) => Some(self.find(b)?.2.start),
            None => None,
        };
        let count = self.lines.len();
        let block = self.cut(found.start, found.end);
        let gone = count - self.lines.len();
        let target = target.map(|t| if t > found.start { t - gone } else { t });
        let (section, index) = match target.and_then(|line| {
            let (_, items) = self.scan();
            items.into_iter().find(|f| f.start == line)
        }) {
            Some(f) => (f.section, self.index_in_section(&f)),
            None => (self.end_section(Kind::Band(band), band.title()), usize::MAX),
        };
        let at = self.insert(section, index, block);
        Ok(Outcome {
            item: self.key_at(at),
            ..Outcome::default()
        })
    }

    fn step(&mut self, key: &ItemRef, up: bool) -> Result<Outcome> {
        let (_, item, _) = self.find(key)?;
        if item.done() {
            return Err(Error::Todo("done items are not ordered".into()));
        }
        let band: Vec<Item> = self
            .open()
            .into_iter()
            .filter(|i| i.band == item.band)
            .collect();
        let at = band.iter().position(|i| i.key == *key).unwrap_or(0);
        let stay = Outcome {
            item: Some(key.clone()),
            ..Outcome::default()
        };
        let next_band = |by: isize| {
            (item.band as usize)
                .checked_add_signed(by)
                .and_then(|b| Band::ALL.get(b).copied())
        };
        if up {
            if at > 0 {
                self.move_to(key, item.band, Some(&band[at - 1].key))
            } else {
                match next_band(-1) {
                    Some(b) => self.move_to(key, b, None),
                    None => Ok(stay),
                }
            }
        } else if at + 1 < band.len() {
            let before = band.get(at + 2).map(|i| i.key.clone());
            self.move_to(key, item.band, before.as_ref())
        } else {
            match next_band(1) {
                Some(b) => {
                    let first = self.open().into_iter().find(|i| i.band == b).map(|i| i.key);
                    self.move_to(key, b, first.as_ref())
                }
                None => Ok(stay),
            }
        }
    }

    fn remove(&mut self, key: &ItemRef) -> Result<Removed> {
        let (sections, _, found) = self.find(key)?;
        let index = self.index_in_section(&found);
        let title = &sections[found.section].title;
        Ok(Removed {
            section: title.clone(),
            nth_section: sections[..found.section]
                .iter()
                .filter(|s| &s.title == title)
                .count(),
            index,
            lines: self.cut(found.start, found.end),
        })
    }

    /// At `self.lines.splice(found.start..found.start, …`: Ticked by hand where it was: it stays
    /// there.
    ///
    /// At `let mut item = None;`: Last out, first back: the positions are right again.
    pub fn apply(&mut self, op: &Op) -> Result<Outcome> {
        let empty = || Error::Todo("a todo needs some text".into());
        match op {
            Op::Add { text, band } => {
                let text = clean_text(text);
                if text.is_empty() {
                    return Err(empty());
                }
                let section = self.section(Kind::Band(*band), band.title());
                let at = self.insert(section, usize::MAX, vec![item_line(false, &text)]);
                Ok(Outcome {
                    item: self.key_at(at),
                    ..Outcome::default()
                })
            }
            Op::SetText { item, text } => {
                let text = clean_text(text);
                if text.is_empty() {
                    return Err(empty());
                }
                let (_, _, found) = self.find(item)?;
                self.lines[found.start] = item_line(found.done, &text);
                Ok(Outcome {
                    item: self.key_at(found.start),
                    ..Outcome::default()
                })
            }
            Op::SetDone { item, done } => {
                let (sections, _, found) = self.find(item)?;
                if found.done == *done {
                    return Ok(Outcome {
                        item: Some(item.clone()),
                        ..Outcome::default()
                    });
                }
                let in_done = sections[found.section].kind == Kind::Done;
                let mut block = self.cut(found.start, found.end);
                block[0] = item_line(*done, &found.text);
                let at = if *done {
                    let section = self.section(Kind::Done, "Done");
                    self.insert(section, 0, block)
                } else if in_done {
                    let section = self.end_section(Kind::Band(Band::Medium), Band::Medium.title());
                    self.insert(section, usize::MAX, block)
                } else {
                    self.lines.splice(found.start..found.start, block);
                    found.start
                };
                Ok(Outcome {
                    item: self.key_at(at),
                    ..Outcome::default()
                })
            }
            Op::Move { item, band, before } => self.move_to(item, *band, before.as_ref()),
            Op::Step { item, up } => self.step(item, *up),
            Op::Remove { item } => Ok(Outcome {
                item: None,
                removed: vec![self.remove(item)?],
            }),
            Op::ClearDone => {
                let mut removed = Vec::new();
                while let Some(key) = self.done().last().map(|i| i.key.clone()) {
                    removed.push(self.remove(&key)?);
                }
                Ok(Outcome {
                    item: None,
                    removed,
                })
            }
            Op::Restore { removed } => {
                let mut item = None;
                for r in removed.iter().rev() {
                    let section = match &r.section {
                        Some(title) => {
                            let (sections, _) = self.scan();
                            let same = sections
                                .iter()
                                .enumerate()
                                .filter(|(_, s)| s.title.as_ref() == Some(title))
                                .nth(r.nth_section);
                            match same {
                                Some((i, _)) => i,
                                None => self.section(Kind::of(title), title),
                            }
                        }
                        None => 0,
                    };
                    let at = self.insert(section, r.index, r.lines.clone());
                    item = self.key_at(at);
                }
                Ok(Outcome {
                    item,
                    removed: Vec::new(),
                })
            }
        }
    }

    /// The op that puts the open item numbered `from` at number `to` (both from 1): it takes the
    /// priority of the item that holds that number now.
    pub fn move_to_number(&self, from: usize, to: usize) -> Result<Op> {
        let open = self.open();
        let item = numbered(&open, from)?;
        let other = numbered(&open, to)?;
        let before = if to <= from {
            Some(other.key.clone())
        } else {
            open.get(to)
                .filter(|next| next.band == other.band)
                .map(|next| next.key.clone())
        };
        Ok(Op::Move {
            item: item.key.clone(),
            band: other.band,
            before,
        })
    }
}

/// The open item numbered `n` (from 1) in `open`.
pub fn numbered(open: &[Item], n: usize) -> Result<&Item> {
    n.checked_sub(1)
        .and_then(|i| open.get(i))
        .ok_or_else(|| Error::Todo(format!("no open todo number {n}")))
}

pub fn path(ws: &Workspace) -> PathBuf {
    ws.root().join(TODO_FILE)
}

struct Read {
    doc: TodoDoc,
    /// `None` when the file does not exist.
    disk: Option<Vec<u8>>,
    bom: bool,
    ending: LineEnding,
}

fn read(path: &Path) -> Result<Read> {
    if !path.exists() {
        return Ok(Read {
            doc: TodoDoc::default(),
            disk: None,
            bom: false,
            ending: LineEnding::Lf,
        });
    }
    let refuse = |why: &str| Error::Todo(format!("{}: {why}", path.display()));
    match textfile::load(path)? {
        Loaded::Text(t) => Ok(Read {
            doc: TodoDoc::parse(&t.text),
            bom: t.bom,
            ending: t.ending,
            disk: Some(t.disk),
        }),
        Loaded::TooLarge(_) => Err(refuse("the file is too large")),
        Loaded::Binary => Err(refuse("the file is not text")),
        Loaded::NotUtf8 => Err(refuse("the file is not UTF-8")),
    }
}

/// The list as it is on disk; empty when there is no file.
pub fn load(ws: &Workspace) -> Result<TodoDoc> {
    Ok(read(&path(ws))?.doc)
}

/// Applies `op` to the file as it is now and writes it back atomically. When another program
/// writes in between, the edit is applied again to what that program wrote.
pub fn change(ws: &Workspace, op: &Op) -> Result<(TodoDoc, Outcome)> {
    change_with(ws, |_| Ok(op.clone()))
}

/// [`change`] with an op chosen from what the file holds (the CLI's numbers).
///
/// At `if read.disk.is_none() && path.exists()`: A file that appeared since the read counts as
/// changed.
pub fn change_with(
    ws: &Workspace,
    op: impl Fn(&TodoDoc) -> Result<Op>,
) -> Result<(TodoDoc, Outcome)> {
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    let path = path(ws);
    for _ in 0..ATTEMPTS {
        let mut read = read(&path)?;
        let before = read.doc.clone();
        let outcome = read.doc.apply(&op(&read.doc)?)?;
        if read.doc == before {
            return Ok((read.doc, outcome));
        }
        let bytes = textfile::encode(&read.doc.text(), read.bom, read.ending);
        if read.disk.is_none() && path.exists() {
            continue;
        }
        if textfile::save(&path, &bytes, read.disk.as_deref())? == Saved::Written {
            return Ok((read.doc, outcome));
        }
    }
    Err(Error::Todo(
        "todo.md kept changing while it was being written; try again".into(),
    ))
}

#[cfg(test)]
mod tests;
