//! The retro: a look back at finished work (ADR-0024). The facts of a Session are gathered
//! without a model ([`facts`] from bytes, [`read`] from the files of a transcript), scored by one
//! small model call ([`score`]) and kept in the Workspace ([`store`]).
//!
//! [`read`] blocks on the disk; call it off the UI thread.

mod facts;
mod normal;
pub mod outside;
pub mod patterns;
pub mod raise;
#[cfg(test)]
mod raise_tests;
pub mod score;
#[cfg(test)]
mod score_tests;
pub mod store;
#[cfg(test)]
mod tests;

use std::fs;
use std::io::Read as _;
use std::path::Path;

pub(crate) use facts::list_cost_micros;
pub use facts::{
    CommandFacts, Context, Counted, Expired, Facts, FileCount, OutputSplit, PRICES_DATE, Reader,
    Repair, Rewrite, Role, Sequence, SubAgent, TokenCounts, UsageRow,
};
pub use normal::normal_form;

use crate::events::Record;
use crate::usage::subagent_transcripts;
use crate::{Error, Result};

/// The facts of a Session: its main transcript, its sub-agents' as `(name, bytes)`, and the
/// records of its event log.
pub fn facts(main: &[u8], subagents: &[(&str, &[u8])], log: &[Record]) -> Facts {
    let mut reader = Reader::default();
    reader.transcript(None, main);
    for (name, bytes) in subagents {
        reader.transcript(Some(name), bytes);
    }
    reader.events(log);
    reader.facts()
}

fn feed(reader: &mut Reader, agent: Option<&str>, path: &Path) -> Result<()> {
    let mut file = fs::File::open(path).map_err(|e| Error::io("open", path, e))?;
    let mut chunk = vec![0; 1 << 20];
    loop {
        let n = file
            .read(&mut chunk)
            .map_err(|e| Error::io("read", path, e))?;
        if n == 0 {
            return Ok(());
        }
        reader.transcript(agent, &chunk[..n]);
    }
}

/// The facts of the transcript at `transcript` and of its sub-agents, with the Session's event
/// log. A sub-agent's file that cannot be read is left out.
pub fn read(transcript: &Path, log: &[Record]) -> Result<Facts> {
    let mut reader = Reader::default();
    feed(&mut reader, None, transcript)?;
    for path in subagent_transcripts(transcript) {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        // Its absence from `subagents` is all that can be said.
        let _ = feed(&mut reader, Some(&name), &path);
    }
    reader.events(log);
    Ok(reader.facts())
}
