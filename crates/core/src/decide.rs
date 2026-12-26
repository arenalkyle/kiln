//! Decision cards raised by an agent with `kiln decide` (ADR-0014): typed fields with limits.
//! Every broken rule is reported at once, and then nothing is written.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::json;
use time::OffsetDateTime;

use crate::cards::{
    Card, CardKind, CardOption, CardStore, DECISION_META, Evidence, FileRef, Label, Mock,
};
use crate::error::{Error, Result};
use crate::git::repo_info;
use crate::review::deliver::clean;
use crate::session::{SessionId, SessionRecord};

pub const QUESTION_CHARS: usize = 80;
pub const ANSWER_WORDS: usize = 25;
pub const LABEL_CHARS: usize = 40;
/// Limit of `gives` and `gets`.
pub const TRADE_WORDS: usize = 12;
pub const EFFECT_WORDS: usize = 25;
pub const MAX_FILES: usize = 5;
pub const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024;
pub const MAX_OPEN_PER_SESSION: usize = 3;
pub const MAX_MOCK_BYTES: u64 = 2 * 1024 * 1024;
const MOCK_TITLE_CHARS: usize = 80;
/// The resolution of a card that another one replaced.
pub const REPLACED: &str = "replaced";

/// A card as the agent writes it (the `--json-input` shape).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Draft {
    pub question: String,
    pub answer: String,
    pub options: Vec<DraftOption>,
    pub urgent: bool,
    pub evidence: DraftEvidence,
    /// ID (or unique prefix) of the open card this one takes the place of.
    pub replaces: Option<String>,
    /// `decision` (also when left out), `skill`, `hook` or `script`.
    pub label: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DraftOption {
    pub label: String,
    pub gives: String,
    pub gets: String,
    pub effect: String,
    pub recommended: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DraftEvidence {
    /// `path` or `path:line`.
    pub files: Vec<String>,
    pub diff: bool,
    pub image: Option<String>,
    /// An HTML mock-up.
    pub mock: Option<String>,
}

/// The text of a draft after the rules: safe to show, with resolved paths.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub question: String,
    pub answer: String,
    pub options: Vec<CardOption>,
    pub urgent: bool,
    pub evidence: Evidence,
    pub label: Option<Label>,
}

/// One line of safe text; records a broken rule when it is empty or spans lines.
///
/// At `let out = clean(text, text.len().max(1));`: The cap is the byte length, so `clean` removes
/// but never cuts.
pub(crate) fn line(name: &str, text: &str, broken: &mut Vec<String>) -> String {
    let out = clean(text, text.len().max(1));
    if out.is_empty() {
        broken.push(format!("{name} is missing"));
    } else if out.contains('\n') {
        broken.push(format!("{name} must be one line"));
    }
    out
}

fn word_count(text: &str) -> usize {
    text.split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count()
}

fn max_words(name: &str, text: &str, max: usize, broken: &mut Vec<String>) {
    let n = word_count(text);
    if n > max {
        broken.push(format!("{name} has {n} words, at most {max}"));
    }
}

pub(crate) fn max_chars(name: &str, text: &str, max: usize, broken: &mut Vec<String>) {
    let n = text.chars().count();
    if n > max {
        broken.push(format!("{name} has {n} characters, at most {max}"));
    }
}

/// A sentence ends at `.`, `!` or `?` followed by more words; common abbreviations do not count.
fn sentence_count(text: &str) -> usize {
    const ABBREVIATIONS: [&str; 6] = ["e.g.", "i.e.", "etc.", "vs.", "cf.", "approx."];
    let words: Vec<&str> = text.split_whitespace().collect();
    let ends = words
        .iter()
        .take(words.len().saturating_sub(1))
        .filter(|w| {
            let w = w.trim_end_matches(['"', '\'', ')', ']']);
            w.ends_with(['.', '!', '?'])
                && !ABBREVIATIONS.iter().any(|a| {
                    w.trim_start_matches(['(', '"', '\''])
                        .eq_ignore_ascii_case(a)
                })
        })
        .count();
    ends + 1
}

/// `path:line` split; a drive letter's colon stays in the path.
fn split_line(spec: &str) -> (&str, Option<u32>) {
    match spec.rsplit_once(':') {
        Some((path, n)) if !path.is_empty() => match n.parse() {
            Ok(n) if n > 0 => (path, Some(n)),
            _ => (spec, None),
        },
        _ => (spec, None),
    }
}

/// Without the Windows verbatim prefix `canonicalize` adds.
pub(crate) fn plain(path: &Path) -> String {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned(),
    }
}

/// `text` (relative to `base`) as a file under one of `roots`.
pub(crate) fn inside(
    text: &str,
    base: &Path,
    roots: &[PathBuf],
) -> std::result::Result<PathBuf, String> {
    let path = fs::canonicalize(base.join(text)).map_err(|_| "does not exist".to_owned())?;
    if !roots.iter().any(|r| path.starts_with(r)) {
        return Err("is outside the Session's repository and the Workspace".to_owned());
    }
    if !path.is_file() {
        return Err("is not a file".to_owned());
    }
    let shown = plain(&path);
    if clean(&shown, shown.len()) != shown || shown.contains('\n') {
        return Err("has unsafe characters in its path".to_owned());
    }
    Ok(path)
}

pub(crate) fn check_image(path: &Path) -> std::result::Result<(), String> {
    let read = || -> std::io::Result<(u64, Vec<u8>)> {
        let file = fs::File::open(path)?;
        let len = file.metadata()?.len();
        let mut head = Vec::new();
        file.take(8).read_to_end(&mut head)?;
        Ok((len, head))
    };
    let (len, head) = read().map_err(|e| format!("cannot be read: {e}"))?;
    if !head.starts_with(b"\x89PNG\r\n\x1a\n") && !head.starts_with(&[0xff, 0xd8, 0xff]) {
        return Err("is not a PNG or JPEG".to_owned());
    }
    if len > MAX_IMAGE_BYTES {
        return Err(format!("is {len} bytes, at most {MAX_IMAGE_BYTES} (5 MB)"));
    }
    Ok(())
}

/// The mock-up's title: its `<title>`, else its file name.
fn mock_title(path: &Path) -> std::result::Result<String, String> {
    let extension = path.extension().map(|e| e.to_ascii_lowercase());
    if !extension.is_some_and(|e| e == "html" || e == "htm") {
        return Err("is not an .html file".to_owned());
    }
    let unreadable = |e: std::io::Error| format!("cannot be read: {e}");
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(MAX_MOCK_BYTES + 1).read_to_end(&mut bytes))
        .map_err(unreadable)?;
    if bytes.len() as u64 > MAX_MOCK_BYTES {
        return Err(format!("is over {MAX_MOCK_BYTES} bytes (2 MB)"));
    }
    let text = String::from_utf8_lossy(&bytes);
    let lower = text.to_ascii_lowercase();
    let title = lower.find("<title>").and_then(|at| {
        let from = at + "<title>".len();
        let to = from + lower[from..].find("</title>")?;
        Some(clean(&text[from..to].replace(['\r', '\n', '\t'], " "), 400))
    });
    let name = || {
        path.file_name()
            .map(|n| clean(&n.to_string_lossy(), 400))
            .unwrap_or_default()
    };
    let title = title.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
    let title = title.unwrap_or_else(name);
    Ok(title.chars().take(MOCK_TITLE_CHARS).collect())
}

/// Applies every rule to `draft`. Relative paths start at `base`; files must lie under one of
/// `roots` (canonical folders). `Err` lists every broken rule.
pub fn validate(
    draft: &Draft,
    base: &Path,
    roots: &[PathBuf],
) -> std::result::Result<Checked, Vec<String>> {
    let mut broken = Vec::new();

    let question = line("question", &draft.question, &mut broken);
    max_chars("question", &question, QUESTION_CHARS, &mut broken);
    if !question.is_empty() && !question.ends_with('?') {
        broken.push("question must end in `?`".to_owned());
    }

    let answer = line("answer", &draft.answer, &mut broken);
    max_words("answer", &answer, ANSWER_WORDS, &mut broken);
    let sentences = sentence_count(&answer);
    if sentences > 1 {
        broken.push(format!("answer has {sentences} sentences, exactly one"));
    }

    let n = draft.options.len();
    if !(2..=3).contains(&n) {
        broken.push(format!("{n} options, 2 or 3 needed"));
    }
    let options: Vec<CardOption> = draft
        .options
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let key = (i + 1).to_string();
            let name = |field: &str| format!("option {key} {field}");
            let label = line(&name("label"), &o.label, &mut broken);
            max_chars(&name("label"), &label, LABEL_CHARS, &mut broken);
            let mut words = |field: &str, text: &str, max| {
                let out = line(&name(field), text, &mut broken);
                max_words(&name(field), &out, max, &mut broken);
                Some(out)
            };
            CardOption {
                label,
                gives: words("gives", &o.gives, TRADE_WORDS),
                gets: words("gets", &o.gets, TRADE_WORDS),
                effect: words("effect", &o.effect, EFFECT_WORDS),
                recommended: o.recommended,
                key,
            }
        })
        .collect();
    let recommended = draft.options.iter().filter(|o| o.recommended).count();
    if recommended != 1 {
        broken.push(format!("{recommended} options recommended, exactly one"));
    }

    let e = &draft.evidence;
    if e.files.len() > MAX_FILES {
        broken.push(format!("{} files, at most {MAX_FILES}", e.files.len()));
    }
    let mut files = Vec::new();
    for spec in &e.files {
        let (text, line) = split_line(spec);
        match inside(text, base, roots) {
            Ok(path) => files.push(FileRef {
                path: plain(&path),
                line,
            }),
            Err(why) => broken.push(format!("file {:?} {why}", clean(text, 200))),
        }
    }
    let image = e.image.as_ref().and_then(|text| {
        match inside(text, base, roots).and_then(|p| check_image(&p).map(|()| p)) {
            Ok(path) => Some(plain(&path)),
            Err(why) => {
                broken.push(format!("image {:?} {why}", clean(text, 200)));
                None
            }
        }
    });

    let mock = e.mock.as_ref().and_then(|text| {
        let found =
            inside(text, base, roots).and_then(|p| mock_title(&p).map(|title| (plain(&p), title)));
        match found {
            Ok((path, title)) => Some(Mock { path, title }),
            Err(why) => {
                broken.push(format!("mock-up {:?} {why}", clean(text, 200)));
                None
            }
        }
    });

    let label = draft.label.as_deref().and_then(|text| {
        let label = Label::parse(text).filter(|l| l.for_agents());
        if label.is_none() {
            broken.push(format!(
                "label {:?} is not decision, skill, hook or script",
                clean(text, 40)
            ));
        }
        label
    });

    if !broken.is_empty() {
        return Err(broken);
    }
    Ok(Checked {
        question,
        answer,
        options,
        urgent: draft.urgent,
        label,
        evidence: Evidence {
            files,
            diff: e.diff,
            image,
            mock,
        },
    })
}

#[derive(Debug)]
pub enum Outcome {
    /// Every broken rule; nothing was written.
    Refused(Vec<String>),
    /// `write` was false and no rule is broken.
    Valid,
    /// The same question was open in this Session already; nothing was written.
    Existing(Box<Card>),
    Raised(Box<Card>),
}

/// The canonical folders evidence may come from.
///
/// At `let repo = repo_info(cwd)?.map_or_else(|| …`: A Session outside git has its own folder
/// instead of a repository.
pub(crate) fn roots(session: &SessionRecord) -> Result<Vec<PathBuf>> {
    let cwd = Path::new(&session.cwd);
    let repo = repo_info(cwd)?.map_or_else(|| cwd.to_path_buf(), |r| r.toplevel);
    Ok([repo, PathBuf::from(&session.workspace)]
        .iter()
        .filter(|p| p.is_absolute())
        .filter_map(|p| fs::canonicalize(p).ok())
        .collect())
}

/// Held while reading and writing, so agents deciding at once keep to the limits.
pub(crate) fn lock(store: &CardStore) -> Result<fs::File> {
    let path = store.path().with_extension("lock");
    let open = || -> std::io::Result<fs::File> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)?;
        file.lock()?;
        Ok(file)
    };
    open().map_err(|e| Error::io("lock", &path, e))
}

/// Checks `draft` for `session` and, when `write` is set, raises its card. Without `write`, and
/// for a refused draft, nothing is written, the lock file included.
///
/// At `let _lock = lock(store)?;`: Decided again under the lock: another agent may have raised in
/// between.
pub fn raise(
    store: &CardStore,
    session: &SessionRecord,
    base: &Path,
    draft: &Draft,
    write: bool,
) -> Result<Outcome> {
    let checked = validate(draft, base, &roots(session)?);
    let id = SessionId::parse(&session.id)?;
    let (outcome, pending) = decide(store, session, &id, draft, checked.clone(), false)?;
    if !write || !pending {
        return Ok(outcome);
    }
    let _lock = lock(store)?;
    Ok(decide(store, session, &id, draft, checked, true)?.0)
}

/// The outcome against the log as it is, and whether writing would change it.
///
/// At `Ok(old)`: A retry of a --replaces that already went through: its card is returned.
///
/// At `if write && let Some(old) = replaced`: Another open card asks this already: the replaced one
/// still goes.
///
/// At `let nanos = u32::from(card.created.millisecond()) …`: The log keeps milliseconds: the
/// returned card says what `cards show` will.
fn decide(
    store: &CardStore,
    session: &SessionRecord,
    id: &SessionId,
    draft: &Draft,
    checked: std::result::Result<Checked, Vec<String>>,
    write: bool,
) -> Result<(Outcome, bool)> {
    let log = store.load()?;
    let open: Vec<&Card> = log
        .open()
        .filter(|c| c.session.as_ref() == Some(id) && c.meta["type"] == DECISION_META)
        .collect();
    let question = clean(&draft.question, draft.question.len().max(1));

    let mut broken = Vec::new();
    let mut replaced = None;
    if let Some(text) = &draft.replaces {
        match log.find(text) {
            Ok(old) if open.iter().any(|c| c.id == old.id) => replaced = Some(old),
            Ok(old)
                if old.session.as_ref() == Some(id)
                    && old
                        .resolved
                        .as_ref()
                        .is_some_and(|r| r.option_key == REPLACED)
                    && open.iter().any(|c| c.title == question) => {}
            Ok(_) => broken.push("replaces: not an open card of this Session".to_owned()),
            Err(e) => broken.push(format!("replaces: {e}")),
        }
    }
    let others: Vec<&&Card> = open
        .iter()
        .filter(|c| replaced.is_none_or(|r| r.id != c.id))
        .collect();
    let same = others.iter().find(|c| c.title == question);
    if same.is_none() && replaced.is_none() && others.len() >= MAX_OPEN_PER_SESSION {
        broken.push(format!(
            "this Session has {} open cards, at most {MAX_OPEN_PER_SESSION}: replace one",
            others.len()
        ));
    }
    let checked = match checked {
        Ok(c) if broken.is_empty() => c,
        Ok(_) => return Ok((Outcome::Refused(broken), false)),
        Err(mut rules) => {
            rules.append(&mut broken);
            return Ok((Outcome::Refused(rules), false));
        }
    };
    if let Some(card) = same {
        if write && let Some(old) = replaced {
            store.append_resolved(&old.id, REPLACED, OffsetDateTime::now_utc())?;
        }
        let existing = Outcome::Existing(Box::new((**card).clone()));
        return Ok((existing, replaced.is_some()));
    }
    if !write {
        return Ok((Outcome::Valid, true));
    }

    let mut card = Card::new(
        CardKind::Decision,
        checked.question,
        session.workspace.clone(),
    );
    card.label = checked.label;
    card.answer = Some(checked.answer);
    card.options = checked.options;
    card.urgent = checked.urgent;
    card.evidence = checked.evidence;
    card.ticket = session.binding.id().map(str::to_owned);
    card.session = Some(id.clone());
    card.meta = json!({"type": DECISION_META});
    if let Some(old) = replaced {
        card.created = old.created;
    }
    let nanos = u32::from(card.created.millisecond()) * 1_000_000;
    card.created = card
        .created
        .replace_nanosecond(nanos)
        .unwrap_or(card.created);
    store.append_created(&card)?;
    if let Some(old) = replaced {
        store.append_resolved(&old.id, REPLACED, OffsetDateTime::now_utc())?;
    }
    Ok((Outcome::Raised(Box::new(card)), true))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn words(n: usize) -> String {
        vec!["w"; n].join(" ")
    }

    fn draft() -> Draft {
        let option = |label: &str, recommended| DraftOption {
            label: label.into(),
            gives: "speed".into(),
            gets: "safety".into(),
            effect: "I do it".into(),
            recommended,
        };
        Draft {
            question: "Which way?".into(),
            answer: "Take the first.".into(),
            options: vec![option("A", true), option("B", false)],
            ..Draft::default()
        }
    }

    #[test]
    fn only_the_agents_labels_are_taken() {
        for (text, label) in [
            (None, None),
            (Some("decision"), Some(Label::Decision)),
            (Some("skill"), Some(Label::Skill)),
            (Some("hook"), Some(Label::Hook)),
            (Some("script"), Some(Label::Script)),
        ] {
            let mut d = draft();
            d.label = text.map(str::to_owned);
            assert_eq!(validate(&d, Path::new("."), &[]).unwrap().label, label);
        }
        for wrong in ["pr", "finding", "result", "Skill", ""] {
            let mut d = draft();
            d.label = Some(wrong.into());
            assert_eq!(broken(&d).len(), 1, "{wrong}");
        }
    }

    fn broken(d: &Draft) -> Vec<String> {
        validate(d, Path::new("."), &[]).err().unwrap_or_default()
    }

    #[test]
    fn each_limit_holds_at_and_fails_just_over_it() {
        type Set = fn(&mut Draft, usize);
        let cases: [(&str, usize, Set); 6] = [
            ("question", QUESTION_CHARS, |d, n| {
                d.question = format!("{}?", "é".repeat(n - 1));
            }),
            ("answer", ANSWER_WORDS, |d, n| d.answer = words(n)),
            ("option 1 label", LABEL_CHARS, |d, n| {
                d.options[0].label = "é".repeat(n);
            }),
            ("option 1 gives", TRADE_WORDS, |d, n| {
                d.options[0].gives = words(n);
            }),
            ("option 2 gets", TRADE_WORDS, |d, n| {
                d.options[1].gets = words(n);
            }),
            ("option 2 effect", EFFECT_WORDS, |d, n| {
                d.options[1].effect = words(n);
            }),
        ];
        for (name, max, set) in cases {
            let mut d = draft();
            set(&mut d, max);
            assert_eq!(broken(&d), Vec::<String>::new(), "{name}");
            set(&mut d, max + 1);
            let b = broken(&d);
            assert_eq!(b.len(), 1, "{name}: {b:?}");
            assert!(b[0].starts_with(name), "{b:?}");
            assert!(b[0].contains(&(max + 1).to_string()), "{b:?}");
        }
    }

    #[test]
    fn counts_of_options_and_recommendations() {
        let mut d = draft();
        d.options.push(d.options[1].clone());
        assert!(broken(&d).is_empty());
        d.options.push(d.options[1].clone());
        assert_eq!(broken(&d), ["4 options, 2 or 3 needed"]);
        d.options.truncate(1);
        assert_eq!(broken(&d), ["1 options, 2 or 3 needed"]);
        let mut d = draft();
        d.options[1].recommended = true;
        assert_eq!(broken(&d), ["2 options recommended, exactly one"]);
        d.options.iter_mut().for_each(|o| o.recommended = false);
        assert_eq!(broken(&d), ["0 options recommended, exactly one"]);
    }

    #[test]
    fn sentences_and_words() {
        for one in [
            "Yes",
            "Use v1.2 of src/a.rs.",
            "Keep it small, e.g. one file, i.e. this one.",
            "Is it (\"done?\")",
        ] {
            assert_eq!(sentence_count(one), 1, "{one}");
        }
        assert_eq!(sentence_count("Do it. Then stop."), 2);
        assert_eq!(sentence_count("Why? because! yes"), 3);
        assert_eq!(word_count("a - b — c 2 +"), 4);
    }

    #[test]
    fn every_broken_rule_is_reported_and_text_is_made_safe() {
        assert!(broken(&Draft::default()).len() >= 4);
        let mut d = draft();
        d.question = "Which".into();
        d.answer = "One. Two.".into();
        d.options[0].label = "a\nb".into();
        assert_eq!(broken(&d).len(), 3);

        let mut d = draft();
        d.question = "\u{1b}[31mWhich\u{202e} way\u{7}?\u{1b}]0;t\u{7}".into();
        d.options[0].label = "\u{200b}".into();
        assert_eq!(broken(&d), ["option 1 label is missing"]);
        d.options[0].label = "<b>A</b>".into();
        let c = validate(&d, Path::new("."), &[]).unwrap();
        assert_eq!(c.question, "Which way?");
        assert_eq!(c.options[0].label, "<b>A</b>");
    }

    #[test]
    fn files_and_images_stay_inside_the_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        fs::create_dir(&repo).unwrap();
        fs::write(repo.join("a.rs"), "x").unwrap();
        fs::write(tmp.path().join("secret"), "x").unwrap();
        fs::write(repo.join("ok.png"), b"\x89PNG\r\n\x1a\nrest").unwrap();
        fs::write(repo.join("ok.jpg"), [0xff, 0xd8, 0xff, 0]).unwrap();
        fs::write(repo.join("no.png"), "GIF89a").unwrap();
        let mut big = b"\x89PNG\r\n\x1a\n".to_vec();
        big.resize(usize::try_from(MAX_IMAGE_BYTES).unwrap(), 0);
        fs::write(repo.join("max.png"), &big).unwrap();
        big.push(0);
        fs::write(repo.join("big.png"), &big).unwrap();
        let roots = [fs::canonicalize(&repo).unwrap()];
        let check = |files: &[&str], image: Option<&str>| {
            let mut d = draft();
            d.evidence.files = files.iter().map(|f| (*f).to_owned()).collect();
            d.evidence.image = image.map(str::to_owned);
            validate(&d, &repo, &roots)
        };

        let c = check(&["a.rs:7", "a.rs"], Some("ok.png")).unwrap();
        assert_eq!(c.evidence.files[0].line, Some(7));
        assert_eq!(c.evidence.files[1].line, None);
        assert!(c.evidence.files[0].path.ends_with("a.rs"));
        assert!(!c.evidence.files[0].path.starts_with(r"\\?\"));
        assert!(Path::new(&c.evidence.files[0].path).is_absolute());
        assert!(check(&["a.rs"; 5], Some("ok.jpg")).is_ok());
        assert!(check(&[], Some("max.png")).is_ok());

        let outside = plain(&tmp.path().join("secret"));
        let b = check(&["../secret", &outside, "gone", "."], None).unwrap_err();
        assert_eq!(b.len(), 4, "{b:?}");
        assert!(b[0].contains("outside") && b[1].contains("outside"));
        assert!(b[2].contains("does not exist") && b[3].contains("not a file"));
        assert_eq!(check(&["a.rs"; 6], None).unwrap_err().len(), 1);
        for image in ["no.png", "big.png", "../secret"] {
            assert_eq!(check(&[], Some(image)).unwrap_err().len(), 1, "{image}");
        }
    }

    #[test]
    fn a_mock_up_is_an_html_file_inside_the_roots_named_by_its_title() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        fs::create_dir(&repo).unwrap();
        fs::write(
            repo.join("a.html"),
            "<head><TITLE>\n New\tpanel </title></head>",
        )
        .unwrap();
        fs::write(repo.join("b.htm"), "<p>no title</p>").unwrap();
        fs::write(repo.join("c.txt"), "x").unwrap();
        fs::write(tmp.path().join("out.html"), "x").unwrap();
        let roots = [fs::canonicalize(&repo).unwrap()];
        let check = |mock: &str| {
            let mut d = draft();
            d.evidence.mock = Some(mock.to_owned());
            validate(&d, &repo, &roots)
        };

        let titled = check("a.html").unwrap().evidence.mock.unwrap();
        assert_eq!(titled.title, "New panel");
        assert_eq!(
            check("b.htm").unwrap().evidence.mock.unwrap().title,
            "b.htm"
        );
        for bad in ["c.txt", "../out.html", "gone.html"] {
            assert_eq!(check(bad).unwrap_err().len(), 1, "{bad}");
        }
    }
}
