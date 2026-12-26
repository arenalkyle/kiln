//! Cards: things that need the user's call (Decision cards) or are worth knowing (Info cards).
//! This is the minimal model of 5.2; the full card UI comes later.
//!
//! The store is one append-only file in local app data (`cards.jsonl`, format: `docs/FORMATS.md`,
//! "Cards"). Reading is tolerant: bad lines are skipped and counted, an unfinished last line is
//! ignored, and records with another version are skipped.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::error::{Error, Result};
use crate::events::{append_line, format_ts};
use crate::result_record::{Content, ResultRecord, merge_content};
use crate::session::{SessionId, SessionRecord, SessionState};

/// Card line format version this build writes and reads.
pub const CARDS_VERSION: u64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardKind {
    Decision,
    Info,
}

impl CardKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Info => "info",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "decision" => Some(Self::Decision),
            "info" => Some(Self::Info),
            _ => None,
        }
    }
}

/// What a card is, shown as a tag before its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
    Decision,
    Pr,
    Finding,
    Script,
    Skill,
    Hook,
    Result,
}

impl Label {
    pub const ALL: [Self; 7] = [
        Self::Decision,
        Self::Pr,
        Self::Finding,
        Self::Script,
        Self::Skill,
        Self::Hook,
        Self::Result,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Pr => "pr",
            Self::Finding => "finding",
            Self::Script => "script",
            Self::Skill => "skill",
            Self::Hook => "hook",
            Self::Result => "result",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.as_str() == text)
    }

    /// The labels `kiln decide --label` takes; the others are Kiln's own.
    pub fn for_agents(self) -> bool {
        matches!(
            self,
            Self::Decision | Self::Skill | Self::Hook | Self::Script
        )
    }
}

/// `meta.type` of a card an agent raised with `kiln decide` (ADR-0014).
pub const DECISION_META: &str = "agent_decision";

/// `meta` key holding the name of the phone that answered a card.
pub const ANSWERED_FROM: &str = "answered_from";

/// Marks `card` as answered from `phone` (see [`CardStore::append_answered_from`]).
pub fn set_answered_from(card: &mut Card, phone: &str) {
    if !card.meta.is_object() {
        card.meta = json!({});
    }
    card.meta[ANSWERED_FROM] = json!(phone);
}

/// Answer keys every agent Decision card takes besides its own options.
pub const OTHER: &str = "other";
pub const DECLINE: &str = "decline";
pub const PASSED: &str = "passed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassedReason {
    SessionEnded,
    TicketClosed,
}

impl PassedReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::SessionEnded => "session_ended",
            Self::TicketClosed => "ticket_closed",
        }
    }
}

pub fn pass_old(
    store: &CardStore,
    sessions: &[SessionRecord],
    closed: &dyn Fn(&str) -> bool,
    restorable: &dyn Fn(&str) -> bool,
    now: OffsetDateTime,
) -> Result<usize> {
    if !store.path().exists() {
        return Ok(0);
    }
    let _lock = crate::decide::lock(store)?;
    let mut passed = 0;
    for card in store.load()?.open() {
        let kind = card.meta["type"].as_str();
        if kind != Some(DECISION_META) && kind != Some(crate::drift::META_TYPE) {
            continue;
        }
        let Some(session) = card
            .session
            .as_ref()
            .and_then(|id| sessions.iter().find(|s| s.id == id.as_str()))
        else {
            continue;
        };
        let reason = if card.ticket.as_deref().is_some_and(closed) {
            PassedReason::TicketClosed
        } else if session.state == SessionState::Ended && !restorable(&session.id) {
            PassedReason::SessionEnded
        } else {
            continue;
        };
        store.append_passed(&card.id, card.answer.as_deref(), reason, now)?;
        passed += 1;
    }
    Ok(passed)
}

/// Longest note or own answer of a resolution, in characters.
pub const ANSWER_TEXT_CHARS: usize = 1000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardOption {
    pub key: String,
    pub label: String,
    /// What choosing it gives up.
    pub gives: Option<String>,
    pub gets: Option<String>,
    /// What choosing it does.
    pub effect: Option<String>,
    pub recommended: bool,
}

impl CardOption {
    /// As stored: the optional keys only when set.
    pub fn to_json(&self) -> Value {
        let mut v = json!({"key": self.key, "label": self.label});
        for (k, text) in [
            ("gives", &self.gives),
            ("gets", &self.gets),
            ("effect", &self.effect),
        ] {
            if let Some(text) = text {
                v[k] = json!(text);
            }
        }
        if self.recommended {
            v["recommended"] = json!(true);
        }
        v
    }

    fn from_json(v: &Value) -> Option<Self> {
        let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        Some(Self {
            key: text("key")?,
            label: text("label")?,
            gives: text("gives"),
            gets: text("gets"),
            effect: text("effect"),
            recommended: v.get("recommended").and_then(Value::as_bool) == Some(true),
        })
    }
}

/// A file that backs a card up: its path, never its contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRef {
    pub path: String,
    pub line: Option<u32>,
}

/// An HTML mock-up that backs a card up: its path and title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mock {
    pub path: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evidence {
    pub files: Vec<FileRef>,
    /// The Session's diff belongs to the card.
    pub diff: bool,
    pub image: Option<String>,
    pub mock: Option<Mock>,
}

impl Evidence {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && !self.diff && self.image.is_none() && self.mock.is_none()
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "files": self.files.iter()
                .map(|f| json!({"path": f.path, "line": f.line}))
                .collect::<Vec<_>>(),
            "diff": self.diff,
            "image": self.image,
        });
        if let Some(mock) = &self.mock {
            v["mock"] = json!({"path": mock.path, "title": mock.title});
        }
        v
    }

    fn from_json(v: &Value) -> Self {
        let text = |v: &Value| v.as_str().map(str::to_owned);
        Self {
            files: v["files"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|f| {
                            Some(FileRef {
                                path: text(&f["path"])?,
                                line: f["line"].as_u64().and_then(|n| u32::try_from(n).ok()),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
            diff: v["diff"].as_bool() == Some(true),
            image: text(&v["image"]),
            mock: text(&v["mock"]["path"]).map(|path| Mock {
                path,
                title: text(&v["mock"]["title"]).unwrap_or_default(),
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub option_key: String,
    pub at: OffsetDateTime,
    /// The user's note, or their own answer with [`OTHER`].
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// Time-sortable unique ID (same shape as a Session ID).
    pub id: String,
    pub kind: CardKind,
    /// The stored label; [`Card::label`] also answers for cards without one.
    pub label: Option<Label>,
    pub title: String,
    pub body_md: String,
    pub options: Vec<CardOption>,
    /// The one-sentence answer the agent proposes.
    pub answer: Option<String>,
    pub urgent: bool,
    pub evidence: Evidence,
    pub session: Option<SessionId>,
    pub ticket: Option<String>,
    /// Canonical Workspace root the card belongs to.
    pub workspace: String,
    /// What the card is about, for the code that acts on the decision (opaque to the store).
    pub meta: Value,
    pub created: OffsetDateTime,
    pub resolved: Option<Resolution>,
    /// The user said "later": still open. Kept by its own record, not by `card_created`.
    pub put_aside: bool,
    pub result: Option<ResultRecord>,
}

impl Card {
    /// A new open card with a fresh ID and no Session, Ticket or options.
    pub fn new(kind: CardKind, title: impl Into<String>, workspace: impl Into<String>) -> Self {
        Self {
            id: SessionId::generate().to_string(),
            kind,
            label: None,
            title: title.into(),
            body_md: String::new(),
            options: Vec::new(),
            answer: None,
            urgent: false,
            evidence: Evidence::default(),
            session: None,
            ticket: None,
            workspace: workspace.into(),
            meta: Value::Null,
            created: OffsetDateTime::now_utc(),
            resolved: None,
            put_aside: false,
            result: None,
        }
    }

    /// The stored label, else the one that follows from what the card is.
    pub fn label(&self) -> Label {
        self.label
            .unwrap_or_else(|| match self.meta.get("type").and_then(Value::as_str) {
                Some(crate::review::cards::FINDING_META) => Label::Finding,
                Some(crate::scripts::card::META_TYPE) => Label::Script,
                Some(crate::pr_card::PR_META) => Label::Pr,
                _ if self.kind == CardKind::Info => Label::Result,
                _ => Label::Decision,
            })
    }

    pub fn is_open(&self) -> bool {
        self.resolved.is_none()
    }

    /// Whether the card is about a Ticket, so it is hidden while Tickets are off. Review cards
    /// are about the code, whatever Ticket their Session has.
    pub fn is_ticket_card(&self) -> bool {
        let kind = self.meta.get("type").and_then(Value::as_str);
        self.ticket.is_some()
            && !matches!(
                kind,
                Some(
                    crate::review::cards::FINDING_META
                        | crate::review::cards::INFO_META
                        | DECISION_META
                        | crate::pr_card::PR_META
                )
            )
    }

    pub fn has_option(&self, key: &str) -> bool {
        self.options.iter().any(|o| o.key == key)
    }

    fn to_json(&self) -> Value {
        let mut v = json!({
            "id": self.id,
            "kind": self.kind.as_str(),
            "title": self.title,
            "body_md": self.body_md,
            "options": self.options.iter().map(CardOption::to_json).collect::<Vec<_>>(),
            "session": self.session.as_ref().map(SessionId::as_str),
            "ticket": self.ticket,
            "workspace": self.workspace,
            "meta": self.meta,
            "created": format_ts(self.created),
        });
        if let Some(label) = self.label {
            v["label"] = json!(label.as_str());
        }
        if let Some(answer) = &self.answer {
            v["answer"] = json!(answer);
        }
        if self.urgent {
            v["urgent"] = json!(true);
        }
        if !self.evidence.is_empty() {
            v["evidence"] = self.evidence.to_json();
        }
        if let Some(result) = &self.result {
            v["result"] = json!(result);
        }
        v
    }

    fn from_json(v: &Value) -> Option<Self> {
        let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let options = v
            .get("options")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(CardOption::from_json).collect())
            .unwrap_or_default();
        Some(Self {
            id: text("id").filter(|id| !id.is_empty())?,
            kind: CardKind::parse(v.get("kind")?.as_str()?)?,
            label: text("label").map(|l| Label::parse(&l).unwrap_or(Label::Decision)),
            title: text("title")?,
            body_md: text("body_md").unwrap_or_default(),
            options,
            answer: text("answer"),
            urgent: v.get("urgent").and_then(Value::as_bool) == Some(true),
            evidence: v
                .get("evidence")
                .map(Evidence::from_json)
                .unwrap_or_default(),
            session: text("session").and_then(|s| SessionId::parse(&s).ok()),
            ticket: text("ticket"),
            workspace: text("workspace").unwrap_or_default(),
            meta: v.get("meta").cloned().unwrap_or(Value::Null),
            created: parse_ts(v.get("created")?.as_str()?)?,
            resolved: None,
            put_aside: false,
            result: v
                .get("result")
                .and_then(|r| ResultRecord::deserialize(r).ok()),
        })
    }
}

fn parse_ts(text: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(text, &Rfc3339).ok()
}

pub fn counts(card: &Card) -> bool {
    let tree = card.result.as_ref().and_then(|r| r.tree.as_ref());
    card.is_open()
        && tree.is_none_or(|t| t.failed > 0 || t.ended || t.stopped || card.meta["counted"] == true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub session: String,
    pub content: Content,
}

/// Everything read from the store.
#[derive(Debug, Default)]
pub struct CardLog {
    /// Oldest first.
    pub cards: Vec<Card>,
    /// Lines that were not valid records.
    pub skipped: usize,
    pub held: BTreeMap<(String, String), Held>,
}

impl CardLog {
    pub fn open(&self) -> impl Iterator<Item = &Card> {
        self.cards.iter().filter(|c| c.is_open())
    }

    /// The card whose ID is `text` or its unique prefix.
    pub fn find(&self, text: &str) -> Result<&Card> {
        let text = text.trim();
        if let Some(c) = self.cards.iter().find(|c| c.id == text) {
            return Ok(c);
        }
        let found: Vec<&Card> = self
            .cards
            .iter()
            .filter(|c| !text.is_empty() && c.id.starts_with(text))
            .collect();
        match found.as_slice() {
            [] => Err(Error::CardNotFound(text.to_owned())),
            [one] => Ok(one),
            many => Err(Error::AmbiguousCardId {
                text: text.to_owned(),
                matches: many.iter().map(|c| c.id.clone()).collect(),
            }),
        }
    }
}

/// The cards file.
#[derive(Debug, Clone)]
pub struct CardStore {
    path: PathBuf,
}

impl CardStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn line(ty: &str, ts: OffsetDateTime, fields: Value) -> String {
        let mut obj = json!({"v": CARDS_VERSION, "ts": format_ts(ts), "type": ty});
        if let (Some(o), Some(extra)) = (obj.as_object_mut(), fields.as_object()) {
            o.extend(extra.clone());
        }
        format!("{obj}\n")
    }

    pub fn append_created(&self, card: &Card) -> Result<()> {
        let line = Self::line(
            "card_created",
            card.created,
            json!({ "card": card.to_json() }),
        );
        append_line(&self.path, &line)
    }

    pub fn append_result(&self, card: &Card) -> Result<()> {
        let fields = json!({
            "id": card.id,
            "title": card.title,
            "body_md": card.body_md,
            "ticket": card.ticket,
            "meta": card.meta,
            "result": card.result,
            "options": card.options.iter().map(CardOption::to_json).collect::<Vec<_>>(),
        });
        let line = Self::line("card_result", OffsetDateTime::now_utc(), fields);
        append_line(&self.path, &line)
    }

    pub(crate) fn append_ghost_result(
        &self,
        workspace: &str,
        ticket: &str,
        session: &str,
        content: &Content,
    ) -> Result<()> {
        let fields = json!({
            "workspace": workspace,
            "ticket": ticket,
            "session": session,
            "content": content,
        });
        let line = Self::line("ghost_result", OffsetDateTime::now_utc(), fields);
        append_line(&self.path, &line)
    }

    pub fn append_resolved(&self, id: &str, option_key: &str, at: OffsetDateTime) -> Result<()> {
        self.append_answered(id, option_key, None, at)
    }

    /// [`Self::append_resolved`] with the user's text.
    pub fn append_answered(
        &self,
        id: &str,
        option_key: &str,
        text: Option<&str>,
        at: OffsetDateTime,
    ) -> Result<()> {
        let mut fields = json!({"id": id, "option": option_key});
        if let Some(text) = text {
            fields["text"] = json!(text);
        }
        append_line(&self.path, &Self::line("card_resolved", at, fields))
    }

    pub fn append_passed(
        &self,
        id: &str,
        answer: Option<&str>,
        reason: PassedReason,
        at: OffsetDateTime,
    ) -> Result<()> {
        let mut fields = json!({"id": id, "option": PASSED, "reason": reason.as_str()});
        if let Some(answer) = answer {
            fields["text"] = json!(answer);
        }
        append_line(&self.path, &Self::line("card_resolved", at, fields))
    }

    /// Replaces the title and `meta` of the open card `id`: the thing it is about has changed.
    pub fn append_updated(&self, id: &str, title: &str, meta: &Value) -> Result<()> {
        let fields = json!({"id": id, "title": title, "meta": meta});
        let line = Self::line("card_updated", OffsetDateTime::now_utc(), fields);
        append_line(&self.path, &line)
    }

    /// Records that the answer to card `id` came from the paired phone `phone`. It is kept in the
    /// card's `meta` under [`ANSWERED_FROM`], also once the card is resolved.
    pub fn append_answered_from(&self, id: &str, phone: &str) -> Result<()> {
        let fields = json!({"id": id, "phone": phone});
        let line = Self::line("card_answered_from", OffsetDateTime::now_utc(), fields);
        append_line(&self.path, &line)
    }

    /// Puts the open card `id` (or unique prefix) aside, or takes it back with `on` false.
    /// Returns the card as it is now.
    pub fn put_aside(&self, id: &str, on: bool) -> Result<Card> {
        let mut card = self.load()?.find(id)?.clone();
        if !card.is_open() {
            return Err(Error::Card(format!("card {} is already resolved", card.id)));
        }
        if card.put_aside != on {
            let fields = json!({"id": card.id, "on": on});
            let line = Self::line("card_put_aside", OffsetDateTime::now_utc(), fields);
            append_line(&self.path, &line)?;
            card.put_aside = on;
        }
        Ok(card)
    }

    /// Replays the file. A missing file is empty. The first resolution of a card wins.
    ///
    /// At `continue;`: An unfinished last line is left for the next read.
    pub fn load(&self) -> Result<CardLog> {
        let bytes = match fs::read(&self.path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(CardLog::default()),
            Err(e) => return Err(Error::io("read", &self.path, e)),
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut log = CardLog::default();
        let complete = text.ends_with('\n');
        let lines: Vec<&str> = text.split('\n').collect();
        for (i, raw) in lines.iter().enumerate() {
            let last = i + 1 == lines.len();
            let line = raw.trim_end_matches('\r');
            if line.trim().is_empty() || (last && !complete) {
                continue;
            }
            if !log.apply_line(line) {
                log.skipped += 1;
            }
        }
        Ok(log)
    }

    /// Open cards of one Workspace, oldest first.
    pub fn open_for(&self, workspace: &str) -> Result<Vec<Card>> {
        Ok(self
            .load()?
            .cards
            .into_iter()
            .filter(|c| c.is_open() && c.workspace == workspace)
            .collect())
    }
}

impl CardLog {
    /// At `Some(card) if card.meta["type"] == …`: Cards of the removed worktree feature stay in the
    /// file but are not shown.
    fn apply_line(&mut self, line: &str) -> bool {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return false;
        };
        if v.get("v").and_then(Value::as_u64) != Some(CARDS_VERSION) {
            return false;
        }
        match v.get("type").and_then(Value::as_str) {
            Some("card_created") => match v.get("card").and_then(Card::from_json) {
                Some(card) if card.meta["type"] == "shared_checkout" => true,
                Some(card) => {
                    if !self.cards.iter().any(|c| c.id == card.id) {
                        self.cards.push(card);
                    }
                    true
                }
                None => false,
            },
            Some("card_resolved") => {
                let id = v.get("id").and_then(Value::as_str);
                let option = v.get("option").and_then(Value::as_str);
                let at = v.get("ts").and_then(Value::as_str).and_then(parse_ts);
                let (Some(id), Some(option), Some(at)) = (id, option, at) else {
                    return false;
                };
                if let Some(card) = self.cards.iter_mut().find(|c| c.id == id)
                    && card.resolved.is_none()
                {
                    card.resolved = Some(Resolution {
                        option_key: option.to_owned(),
                        at,
                        text: v.get("text").and_then(Value::as_str).map(str::to_owned),
                    });
                    if option == PASSED
                        && let Some(reason) = v.get("reason").and_then(Value::as_str)
                        && let Some(meta) = card.meta.as_object_mut()
                    {
                        meta.insert("passed_reason".to_owned(), json!(reason));
                    }
                }
                true
            }
            Some("card_updated") => {
                let id = v.get("id").and_then(Value::as_str);
                let title = v.get("title").and_then(Value::as_str);
                let (Some(id), Some(title), Some(meta)) = (id, title, v.get("meta")) else {
                    return false;
                };
                if let Some(card) = self.cards.iter_mut().find(|c| c.id == id)
                    && (card.resolved.is_none() || meta["undone"] == true)
                {
                    card.title = title.to_owned();
                    card.meta = meta.clone();
                }
                true
            }
            Some("card_result") => {
                let text = |k: &str| v.get(k).and_then(Value::as_str);
                let result = v.get("result").map(Option::<ResultRecord>::deserialize);
                let (Some(id), Some(title), Some(body), Some(meta), Some(Ok(result))) = (
                    text("id"),
                    text("title"),
                    text("body_md"),
                    v.get("meta"),
                    result,
                ) else {
                    return false;
                };
                if let Some(card) = self.cards.iter_mut().find(|c| c.id == id)
                    && card.resolved.is_none()
                {
                    card.title = title.to_owned();
                    card.body_md = body.to_owned();
                    card.ticket = text("ticket").map(str::to_owned);
                    card.meta = meta.clone();
                    card.result = result;
                    if let Some(list) = v.get("options").and_then(Value::as_array) {
                        card.options = list.iter().filter_map(CardOption::from_json).collect();
                    }
                }
                true
            }
            Some("ghost_result") => {
                let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
                let content = v.get("content").map(Content::deserialize);
                let (Some(workspace), Some(ticket), Some(session), Some(Ok(content))) =
                    (text("workspace"), text("ticket"), text("session"), content)
                else {
                    return false;
                };
                match self.held.entry((workspace, ticket)) {
                    Entry::Vacant(free) => {
                        free.insert(Held { session, content });
                    }
                    Entry::Occupied(taken) => {
                        let held = taken.into_mut();
                        held.content = if held.session == session {
                            content
                        } else {
                            merge_content(std::mem::take(&mut held.content), content)
                        };
                    }
                }
                true
            }
            Some("card_put_aside") => {
                let id = v.get("id").and_then(Value::as_str);
                let on = v.get("on").and_then(Value::as_bool);
                let (Some(id), Some(on)) = (id, on) else {
                    return false;
                };
                if let Some(card) = self.cards.iter_mut().find(|c| c.id == id) {
                    card.put_aside = on;
                }
                true
            }
            Some("card_answered_from") => {
                let id = v.get("id").and_then(Value::as_str);
                let phone = v.get("phone").and_then(Value::as_str);
                let (Some(id), Some(phone)) = (id, phone) else {
                    return false;
                };
                if let Some(card) = self.cards.iter_mut().find(|c| c.id == id) {
                    set_answered_from(card, phone);
                }
                true
            }
            _ => false,
        }
    }
}

/// The cards to show: all of them with Tickets on; with them off, no Ticket cards, and no
/// Ticket named on the others. Only the view changes, never the store.
pub fn visible_cards(mut cards: Vec<Card>, tickets: bool) -> Vec<Card> {
    if !tickets {
        cards.retain(|c| !c.is_ticket_card());
        for c in &mut cards {
            c.ticket = None;
        }
    }
    cards
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::events::{KilnEvent, kiln_line, parse_line};
    use crate::session::Binding;

    fn store() -> (tempfile::TempDir, CardStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = CardStore::new(dir.path().join("data").join("cards.jsonl"));
        (dir, store)
    }

    #[test]
    fn a_result_line_updates_only_an_open_card() {
        let (_dir, store) = store();
        let mut card = sample();
        store.append_created(&card).unwrap();
        let mut result = ResultRecord::default();
        result.content.headline = "b".into();
        card.title = "b".into();
        card.ticket = None;
        card.result = Some(result);
        store.append_result(&card).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.cards[0].title, "b");
        assert_eq!(loaded.cards[0].ticket, None);
        assert_eq!(loaded.cards[0].result, card.result);

        store
            .append_resolved(&card.id, "a", OffsetDateTime::now_utc())
            .unwrap();
        card.title = "c".into();
        store.append_result(&card).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.cards[0].title, "b");
        assert_eq!(loaded.skipped, 0);
    }

    fn sample() -> Card {
        let mut c = Card::new(CardKind::Decision, "Pick \"one\"\nplease é", "/w");
        c.body_md = "Some *markdown*\n\nwith lines".into();
        c.options = vec![
            CardOption {
                key: "a".into(),
                label: "Option A".into(),
                ..Default::default()
            },
            CardOption {
                key: "b".into(),
                label: "Option B".into(),
                ..Default::default()
            },
        ];
        c.session = Some(SessionId::parse("s-1").unwrap());
        c.ticket = Some("kiln-3".into());
        c.meta = json!({"type": "x", "n": 1});
        c.created = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
        c
    }

    #[test]
    fn a_card_keeps_which_phone_answered_it() {
        let (_dir, store) = store();
        let card = sample();
        store.append_created(&card).unwrap();
        store.append_resolved(&card.id, "a", card.created).unwrap();
        store.append_answered_from(&card.id, "Pixel").unwrap();
        let log = store.load().unwrap();
        assert_eq!(log.cards[0].meta[ANSWERED_FROM], "Pixel");
        assert_eq!(log.cards[0].meta["n"], 1);
    }

    /// At `store.append_resolved(&card.id, "a", at).unwrap();`: A second resolution of the same
    /// card is ignored.
    #[test]
    fn cards_round_trip_and_resolve() {
        let (_d, store) = store();
        assert!(store.load().unwrap().cards.is_empty());
        let card = sample();
        store.append_created(&card).unwrap();
        let log = store.load().unwrap();
        assert_eq!(log.cards, vec![card.clone()]);
        assert_eq!(log.open().count(), 1);

        let at = OffsetDateTime::from_unix_timestamp(1_800_000_100).unwrap();
        store.append_resolved(&card.id, "b", at).unwrap();
        store.append_resolved(&card.id, "a", at).unwrap();
        let log = store.load().unwrap();
        assert_eq!(log.open().count(), 0);
        assert_eq!(
            log.cards[0].resolved,
            Some(Resolution {
                option_key: "b".into(),
                at,
                text: None,
            })
        );
        assert!(store.open_for("/w").unwrap().is_empty());
    }

    #[test]
    fn old_cards_get_their_label_from_what_they_are() {
        let (_t, store) = store();
        let kinds = [
            (CardKind::Decision, Value::Null, Label::Decision),
            (
                CardKind::Decision,
                json!({"type": "drift"}),
                Label::Decision,
            ),
            (
                CardKind::Decision,
                json!({"type": DECISION_META}),
                Label::Decision,
            ),
            (CardKind::Decision, json!({"type": "script"}), Label::Script),
            (
                CardKind::Decision,
                json!({"type": "review_finding"}),
                Label::Finding,
            ),
            (
                CardKind::Info,
                json!({"type": "review_info"}),
                Label::Result,
            ),
            (
                CardKind::Info,
                json!({"type": "session_result"}),
                Label::Result,
            ),
        ];
        for (kind, meta, _) in &kinds {
            let mut card = Card::new(*kind, "t", "/w");
            card.meta = meta.clone();
            store.append_created(&card).unwrap();
        }
        assert!(
            !fs::read_to_string(store.path())
                .unwrap()
                .contains("\"label\"")
        );
        let cards = store.load().unwrap().cards;
        let labels: Vec<Label> = cards.iter().map(Card::label).collect();
        assert_eq!(labels, kinds.map(|k| k.2));
    }

    #[test]
    fn a_stored_label_round_trips_and_an_unknown_one_is_a_decision() {
        let (_t, store) = store();
        for label in Label::ALL {
            let mut card = sample();
            card.id = format!("card-{}", label.as_str());
            card.label = Some(label);
            store.append_created(&card).unwrap();
        }
        let mut card = sample();
        card.label = Some(Label::Hook);
        store.append_created(&card).unwrap();
        let text = fs::read_to_string(store.path()).unwrap();
        let last = text.lines().last().unwrap();
        fs::write(store.path(), last.replace("\"hook\"", "\"mystery\"") + "\n").unwrap();
        assert_eq!(store.load().unwrap().cards[0].label(), Label::Decision);
        fs::write(store.path(), text).unwrap();
        let cards = store.load().unwrap().cards;
        assert!(cards.iter().zip(Label::ALL).all(|(c, l)| c.label() == l));
    }

    #[test]
    fn an_update_changes_only_an_open_card() {
        let (_t, store) = store();
        let card = sample();
        store.append_created(&card).unwrap();
        store
            .append_updated(&card.id, "new", &json!({"n": 2}))
            .unwrap();
        let now = store.load().unwrap().cards.remove(0);
        assert_eq!((now.title.as_str(), &now.meta), ("new", &json!({"n": 2})));
        store.append_resolved(&card.id, "a", card.created).unwrap();
        store
            .append_updated(&card.id, "late", &Value::Null)
            .unwrap();
        let log = store.load().unwrap();
        assert_eq!((log.cards[0].title.as_str(), log.skipped), ("new", 0));
    }

    #[test]
    fn old_shared_checkout_cards_are_ignored() {
        let (_t, s) = store();
        let mut old = sample();
        old.meta = json!({"type": "shared_checkout", "sessions": ["a", "b"]});
        s.append_created(&old).unwrap();
        s.append_resolved(&old.id, "ignore", old.created).unwrap();
        let log = s.load().unwrap();
        assert!(log.cards.is_empty());
        assert_eq!(log.skipped, 0);
    }

    /// At `assert_eq!(log.skipped, 3);`: The bad line, the other version and the unknown type; a
    /// resolution of an unknown card is harmless and not an error; the unfinished last line is not
    /// counted.
    #[test]
    fn reader_is_tolerant() {
        let (_d, store) = store();
        let card = sample();
        store.append_created(&card).unwrap();
        let mut text = fs::read_to_string(store.path()).unwrap();
        text.push_str("not json\n");
        text.push_str("{\"v\":2,\"type\":\"card_created\"}\n");
        text.push_str("{\"v\":1,\"type\":\"mystery\"}\n");
        text.push_str("{\"v\":1,\"type\":\"card_resolved\",\"id\":\"nope\",\"option\":\"a\",\"ts\":\"2026-01-01T00:00:00.000Z\"}\n");
        text.push_str("{\"v\":1,\"type\":\"card_cre");
        fs::write(store.path(), text).unwrap();
        let log = store.load().unwrap();
        assert_eq!(log.cards.len(), 1);
        assert_eq!(log.skipped, 3);
        assert_eq!(store.open_for("/w").unwrap().len(), 1);
        assert!(store.open_for("/other").unwrap().is_empty());
    }

    #[test]
    fn cards_are_found_by_unique_prefix() {
        let (_d, store) = store();
        let mut a = sample();
        a.id = "0000aaaa1".into();
        let mut b = sample();
        b.id = "0000aaab2".into();
        store.append_created(&a).unwrap();
        store.append_created(&b).unwrap();
        let log = store.load().unwrap();
        assert_eq!(log.find("0000aaaa").unwrap().id, "0000aaaa1");
        assert!(matches!(
            log.find("0000aaa"),
            Err(Error::AmbiguousCardId { .. })
        ));
        assert!(matches!(log.find("zzz"), Err(Error::CardNotFound(_))));
        assert!(matches!(log.find(""), Err(Error::CardNotFound(_))));
    }

    #[test]
    fn with_tickets_off_ticket_cards_are_hidden_and_review_cards_lose_their_ticket() {
        let mut plain = Card::new(CardKind::Info, "plain", "ws");
        plain.meta = Value::Null;
        let mut about_ticket = Card::new(CardKind::Decision, "drift", "ws");
        about_ticket.ticket = Some("kiln-1".into());
        let mut finding = Card::new(CardKind::Decision, "finding", "ws");
        finding.ticket = Some("kiln-1".into());
        finding.meta = json!({"type": crate::review::cards::FINDING_META});
        let all = vec![plain, about_ticket, finding];

        assert_eq!(visible_cards(all.clone(), true), all);
        let off = visible_cards(all, false);
        let shown: Vec<(&str, Option<&str>)> = off
            .iter()
            .map(|c| (c.title.as_str(), c.ticket.as_deref()))
            .collect();
        assert_eq!(shown, [("plain", None), ("finding", None)]);
    }

    #[test]
    fn decision_fields_round_trip_and_an_old_line_reads_without_them() {
        let mut card = sample();
        card.answer = Some("Yes.".into());
        card.urgent = true;
        card.evidence = Evidence {
            files: vec![FileRef {
                path: "/r/a.rs".into(),
                line: None,
            }],
            diff: true,
            image: Some("/r/p.png".into()),
            mock: Some(Mock {
                path: "/r/m.html".into(),
                title: "Panel".into(),
            }),
        };
        card.options[0].gives = Some("g".into());
        card.options[0].recommended = true;
        let back = Card::from_json(&card.to_json()).unwrap();
        assert_eq!(back.options, card.options);
        assert_eq!(
            (back.answer, back.urgent, back.evidence),
            (card.answer, true, card.evidence)
        );

        let old = r#"{"v":1,"ts":"2026-12-21T10:00:00.000Z","type":"card_created","card":{"id":"a","kind":"decision","title":"t","options":[{"key":"keep","label":"Keep"}],"created":"2026-12-21T10:00:00.000Z"}}"#;
        let mut log = CardLog::default();
        assert!(log.apply_line(old));
        let c = &log.cards[0];
        assert_eq!((&c.answer, c.urgent), (&None, false));
        assert!(c.evidence.is_empty());
        assert_eq!(
            c.options,
            [CardOption {
                key: "keep".into(),
                label: "Keep".into(),
                ..Default::default()
            }]
        );
    }

    fn session(id: &str, state: SessionState) -> SessionRecord {
        let event = KilnEvent::SessionStarted {
            binding: Binding::Scratch,
            workspace: "/w".into(),
            cwd: "/w".into(),
            agent: "claude".into(),
            branch: None,
            pid: None,
            resumed_from: None,
        };
        let line = kiln_line(id, OffsetDateTime::UNIX_EPOCH, &event);
        let record = parse_line(line.trim_end()).unwrap();
        let mut session = SessionRecord::from_started(&record).unwrap();
        session.state = state;
        session
    }

    fn question(session: &str) -> Card {
        let mut card = Card::new(CardKind::Decision, "Go on?", "/w");
        card.answer = Some("yes".into());
        card.session = Some(SessionId::parse(session).unwrap());
        card.ticket = Some("kiln-3".into());
        card.meta = json!({"type": DECISION_META});
        card
    }

    fn pass(
        store: &CardStore,
        sessions: &[SessionRecord],
        closed: bool,
        restorable: bool,
    ) -> usize {
        pass_old(
            store,
            sessions,
            &|_| closed,
            &|_| restorable,
            OffsetDateTime::now_utc(),
        )
        .unwrap()
    }

    #[test]
    fn an_ended_sessions_question_passes() {
        let (_dir, store) = store();
        store.append_created(&question("s-1")).unwrap();
        let ended = [session("s-1", SessionState::Ended)];
        assert_eq!(pass(&store, &ended, false, false), 1);
        let card = store.load().unwrap().cards.remove(0);
        let resolved = card.resolved.unwrap();
        assert_eq!(resolved.option_key, "passed");
        assert_eq!(resolved.text.as_deref(), Some("yes"));
        assert_eq!(card.meta["passed_reason"], "session_ended");
    }

    #[test]
    fn a_closed_ticket_passes_a_live_sessions_question() {
        let (_dir, store) = store();
        store.append_created(&question("s-1")).unwrap();
        let running = [session("s-1", SessionState::Running)];
        assert_eq!(pass(&store, &running, true, true), 1);
        let card = store.load().unwrap().cards.remove(0);
        assert_eq!(card.meta["passed_reason"], "ticket_closed");
    }

    #[test]
    fn a_restorable_or_waited_on_card_stays() {
        let (_dir, store) = store();
        store.append_created(&question("s-1")).unwrap();
        let ended = [session("s-1", SessionState::Ended)];
        assert_eq!(pass(&store, &ended, false, true), 0);
        assert!(store.load().unwrap().cards[0].is_open());
    }

    #[test]
    fn other_cards_stay() {
        let (_dir, store) = store();
        for kind in ["review_finding", "script"] {
            let mut card = question("s-1");
            card.meta = json!({"type": kind});
            store.append_created(&card).unwrap();
        }
        store.append_created(&question("s-2")).unwrap();
        let ended = [session("s-1", SessionState::Ended)];
        assert_eq!(pass(&store, &ended, true, false), 0);
        assert_eq!(store.load().unwrap().open().count(), 3);
    }

    #[test]
    fn a_second_pass_changes_nothing() {
        let (_dir, store) = store();
        store.append_created(&question("s-1")).unwrap();
        let ended = [session("s-1", SessionState::Ended)];
        assert_eq!(pass(&store, &ended, false, false), 1);
        let length = fs::metadata(store.path()).unwrap().len();
        assert_eq!(pass(&store, &ended, false, false), 0);
        assert_eq!(fs::metadata(store.path()).unwrap().len(), length);
    }
}
