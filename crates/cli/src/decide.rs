//! `kiln decide`: an agent asks the user on a Decision card (docs/CLI.md, "Decide").

use std::io::Read;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::Args;
use kiln_core::Dirs;
use kiln_core::cards::CardStore;
use kiln_core::decide::{self, Draft, DraftEvidence, DraftOption, Outcome};
use serde_json::json;

use crate::cards::card_json;
use crate::tickets::{Session, print_json};

/// The flags that describe the card; `--json-input` replaces all of them.
const FLAGS: [&str; 11] = [
    "question",
    "answer",
    "option",
    "recommend",
    "urgent",
    "file",
    "diff",
    "image",
    "mock",
    "replaces",
    "label",
];

#[derive(Args)]
pub struct DecideArgs {
    /// The whole card as JSON, from a file or `-` for stdin (docs/CLI.md).
    #[arg(long, value_name = "FILE", conflicts_with_all = FLAGS)]
    json_input: Option<String>,
    /// At most 80 characters, ending in `?`.
    #[arg(long)]
    question: Option<String>,
    /// Your answer: one sentence of at most 25 words.
    #[arg(long)]
    answer: Option<String>,
    /// `label|gives|gets|effect`, 2 or 3 times: what it is called (40 characters), what it gives
    /// up and gets (12 words each) and what choosing it does (25 words).
    #[arg(long, value_name = "TEXT")]
    option: Vec<String>,
    /// The recommended option, counting from 1.
    #[arg(long, value_name = "N")]
    recommend: Option<usize>,
    #[arg(long)]
    urgent: bool,
    /// `path` or `path:line`, up to 5 times.
    #[arg(long, value_name = "PATH[:LINE]")]
    file: Vec<String>,
    /// Show this Session's diff with the card.
    #[arg(long)]
    diff: bool,
    /// A PNG or JPEG of at most 5 MB.
    #[arg(long, value_name = "PATH")]
    image: Option<String>,
    /// An HTML mock-up of at most 2 MB, opened in its own window from the card.
    #[arg(long, value_name = "FILE")]
    mock: Option<String>,
    /// The open card of this Session that this one takes the place of.
    #[arg(long, value_name = "CARD")]
    replaces: Option<String>,
    /// What the card is: `decision` (also when left out), `skill`, `hook` or `script`.
    #[arg(long, value_name = "LABEL")]
    label: Option<String>,
    /// Check the card and write nothing.
    #[arg(long)]
    check: bool,
    #[arg(long)]
    json: bool,
}

/// UTF-8 with or without BOM, or the UTF-16 that Windows PowerShell's `>` and `Out-File` write.
fn decode(bytes: &[u8]) -> Result<String> {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|p| unit(*p)).collect();
        String::from_utf16(&units).context("the JSON is not valid UTF-16")
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => {
            let text = std::str::from_utf8(bytes).context("the JSON is not valid UTF-8")?;
            Ok(text.trim_start_matches('\u{feff}').to_owned())
        }
    }
}

pub(crate) fn read_input(source: &str) -> Result<String> {
    let bytes = if source == "-" {
        let mut bytes = Vec::new();
        std::io::stdin().read_to_end(&mut bytes)?;
        bytes
    } else {
        std::fs::read(source).with_context(|| format!("cannot read {source}"))?
    };
    decode(&bytes)
}

/// The draft from the flags, plus the broken rules only flags can have.
fn from_flags(a: &DecideArgs) -> (Draft, Vec<String>) {
    let mut broken = Vec::new();
    let mut options: Vec<DraftOption> = a
        .option
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let parts: Vec<&str> = text.split('|').collect();
            if parts.len() != 4 {
                broken.push(format!(
                    "--option {} has {} parts, 4 needed: label|gives|gets|effect",
                    i + 1,
                    parts.len()
                ));
            }
            let part = |n: usize| parts.get(n).map_or_else(String::new, |p| (*p).to_owned());
            DraftOption {
                label: part(0),
                gives: part(1),
                gets: part(2),
                effect: part(3),
                recommended: false,
            }
        })
        .collect();
    if let Some(n) = a.recommend {
        match n.checked_sub(1).and_then(|i| options.get_mut(i)) {
            Some(o) => o.recommended = true,
            None => broken.push(format!("--recommend {n} names no option")),
        }
    }
    let draft = Draft {
        question: a.question.clone().unwrap_or_default(),
        answer: a.answer.clone().unwrap_or_default(),
        options,
        urgent: a.urgent,
        evidence: DraftEvidence {
            files: a.file.clone(),
            diff: a.diff,
            image: a.image.clone(),
            mock: a.mock.clone(),
        },
        replaces: a.replaces.clone(),
        label: a.label.clone(),
    };
    (draft, broken)
}

/// Exit code 2 with every broken rule, one per line.
fn refuse(rules: &[String]) -> ExitCode {
    eprintln!("error: the card was not raised:");
    for rule in rules {
        eprintln!("- {rule}");
    }
    ExitCode::from(2)
}

/// At `let (session, synced) = match s.index.session(&id)`: `--check` and refused cards write
/// nothing, so Sessions are synced only for a card about to be raised, or when this one is not
/// indexed yet.
pub fn run(s: &mut Session, dirs: &Dirs, a: DecideArgs) -> Result<ExitCode> {
    let Some(id) = std::env::var("KILN_SESSION").ok().filter(|v| !v.is_empty()) else {
        bail!(
            "KILN_SESSION is not set: `kiln decide` only works inside a Session started by Kiln; \
             ask with your own question prompt instead"
        );
    };
    let (draft, mut broken) = match &a.json_input {
        Some(source) => match serde_json::from_str::<Draft>(&read_input(source)?) {
            Ok(draft) => (draft, Vec::new()),
            Err(e) => return Ok(refuse(&[format!("the JSON does not fit a card: {e}")])),
        },
        None => from_flags(&a),
    };
    let (session, synced) = match s.index.session(&id) {
        Ok(session) => (session, false),
        Err(_) => {
            s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
            (s.index.session(&id)?, true)
        }
    };
    let store = CardStore::new(dirs.cards_file());
    let base = std::env::current_dir()?;
    let write = !a.check && broken.is_empty();
    let mut outcome = decide::raise(&store, &session, &base, &draft, false)?;
    if write && !matches!(outcome, Outcome::Refused(_)) {
        let session = if synced {
            session
        } else {
            s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
            s.index.session(&id)?
        };
        outcome = decide::raise(&store, &session, &base, &draft, true)?;
    }
    let (card, existing) = match outcome {
        Outcome::Refused(rules) => {
            broken.extend(rules);
            return Ok(refuse(&broken));
        }
        _ if !broken.is_empty() => return Ok(refuse(&broken)),
        Outcome::Existing(card) => (Some(card), true),
        Outcome::Raised(card) => (Some(card), false),
        Outcome::Valid => (None, false),
    };
    match card {
        _ if a.check && a.json => print_json(&json!({"ok": true}))?,
        _ if a.check => println!("ok"),
        Some(card) if a.json => {
            let mut v = card_json(&card)?;
            v["existing"] = json!(existing);
            print_json(&v)?;
        }
        Some(card) => println!("{}", card.id),
        None => {}
    }
    Ok(ExitCode::SUCCESS)
}
