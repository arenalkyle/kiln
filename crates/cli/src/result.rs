use std::process::ExitCode;

use anyhow::{Result, bail};
use clap::Args;
use kiln_core::Dirs;
use kiln_core::cards::CardStore;
use kiln_core::index::Index;
use kiln_core::result::{HandIn, hand_in, hold};
use kiln_core::result_record::ResultDraft;
use kiln_core::session::{SessionId, SessionRecord, is_ghost};
use kiln_core::workspace::Workspace;
use serde_json::json;

use crate::cards::card_json;
use crate::decide::read_input;
use crate::tickets::{Session, print_json};

const LONG: &str = r#"Hand in what this Session did, on a result card. Only works inside a Session.

The result is one JSON object:

  {"headline": "Added dark mode", "outcome": "done", "ticket": "kiln-12",
   "added": ["a theme switch"], "removed": [], "changed": ["the settings page"],
   "numbers": [{"label": "tests", "before": "40", "after": "43"}],
   "notes": ["restart once"],
   "pictures": [{"path": "after.png", "caption": "Dark"},
                {"before": "old.png", "after": "new.png", "caption": "Menu"}],
   "parts": [{"label": "phone page", "outcome": "partial", "headline": "Half done"}]}

Only "headline" is required. Every text is one line.

  headline          at most 80 characters
  outcome           done (also when left out), partial or failed
  ticket            a Ticket of this Workspace; the Session's when left out
  added, removed,   at most 8 items each, 120 characters an item
    changed
  notes             at most 5 items, 200 characters each
  numbers           at most 3; "label" at most 24 characters, "before" (optional)
                    and "after" at most 16
  pictures          "path", or "before" and "after"; "caption" at most 80 characters
  parts             at most 20; the same keys without "parts", each with a
                    "ticket" or a "label" of at most 80 characters

Pictures are PNG or JPEG files of at most 5 MB each, at most 12 files and 20 MB in all,
inside the repository or the Workspace; relative paths start at the current folder.
Other keys are refused. A refused result writes nothing and exits with code 2. It prints
every broken rule, but for an unknown key or a wrong type only the first problem.
Handing in again replaces what this Session alone put on the open result card of the
same Ticket; a card that other Sessions worked on is merged. A card this Session made
without a Ticket moves to the Ticket of its next result and is replaced by it; when that
Ticket already has an open card, the result joins that one and the card without a Ticket
stays as it is."#;

type Give = fn(
    &CardStore,
    &Workspace,
    &Index,
    &SessionRecord,
    &ResultDraft,
    &std::path::Path,
    bool,
) -> kiln_core::Result<HandIn>;

#[derive(Args)]
#[command(long_about = LONG)]
pub struct ResultArgs {
    #[arg(
        long,
        value_name = "FILE|-",
        help = "The result as JSON, from a file or `-` for stdin."
    )]
    file: String,
    #[arg(long, help = "Check the result and write nothing.")]
    check: bool,
    #[arg(long)]
    json: bool,
}

fn refuse(rules: &[String]) -> ExitCode {
    eprintln!("error: the result was not handed in:");
    for rule in rules {
        eprintln!("- {rule}");
    }
    ExitCode::from(2)
}

pub fn run(s: &mut Session, dirs: &Dirs, a: ResultArgs) -> Result<ExitCode> {
    let Some(id) = std::env::var("KILN_SESSION").ok().filter(|v| !v.is_empty()) else {
        bail!("KILN_SESSION is not set: `kiln result` only works inside a Session started by Kiln");
    };
    let draft = match serde_json::from_str::<ResultDraft>(&read_input(&a.file)?) {
        Ok(draft) => draft,
        Err(e) => return Ok(refuse(&[format!("the JSON does not fit a result: {e}")])),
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
    let ghost = session.binding.id().is_some()
        && SessionId::parse(&session.id).is_ok_and(|id| is_ghost(dirs, &id));
    let give = if ghost { hold as Give } else { hand_in };
    let mut outcome = give(&store, &s.ws, &s.index, &session, &draft, &base, false)?;
    if !a.check && matches!(outcome, HandIn::Valid) {
        let session = if synced {
            session
        } else {
            s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
            s.index.session(&id)?
        };
        outcome = give(&store, &s.ws, &s.index, &session, &draft, &base, true)?;
    }
    match outcome {
        HandIn::Refused(rules) => return Ok(refuse(&rules)),
        HandIn::Valid if a.json => println!("{}", json!({"valid": true})),
        HandIn::Valid => println!("the result is valid"),
        HandIn::Written(cards) if a.json => {
            let cards = cards.iter().map(card_json).collect::<Result<Vec<_>>>()?;
            print_json(&json!({ "cards": cards }))?;
        }
        HandIn::Written(cards) if cards.is_empty() => println!("handed in"),
        HandIn::Written(cards) => {
            for card in cards {
                println!("handed in: card {}", card.id);
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}
