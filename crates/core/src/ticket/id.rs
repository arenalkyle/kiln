//! Ticket IDs: `<prefix>-<n>`, children `<parent>.<n>`, and locked allocation.

use std::cmp::Ordering;
use std::fmt;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::str::FromStr;

use crate::error::{Error, Result};
use crate::settings::write_atomic;
use crate::workspace::{Workspace, validate_prefix};

/// A Ticket ID. Prefix is case-preserved and compared case-insensitively; every number is >= 1.
#[derive(Debug, Clone)]
pub struct TicketId {
    prefix: String,
    path: Vec<u32>,
}

fn invalid(text: impl Into<String>) -> Error {
    Error::InvalidTicketId(text.into())
}

fn segment(text: &str) -> Option<u32> {
    let canonical = !(text.len() > 1 && text.starts_with('0'));
    if canonical && !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        text.parse::<u32>().ok().filter(|n| *n >= 1)
    } else {
        None
    }
}

impl TicketId {
    pub fn new(prefix: &str, n: u32) -> Result<Self> {
        Self::from_parts(prefix, vec![n])
    }

    fn from_parts(prefix: &str, path: Vec<u32>) -> Result<Self> {
        let rendered = || {
            let numbers: Vec<String> = path.iter().map(u32::to_string).collect();
            format!("{prefix}-{}", numbers.join("."))
        };
        validate_prefix(prefix).map_err(|_| invalid(rendered()))?;
        if path.is_empty() || path.contains(&0) {
            return Err(invalid(rendered()));
        }
        Ok(Self {
            prefix: prefix.to_owned(),
            path,
        })
    }

    /// Parses `<prefix>-<n>[.<n>...]`, rejecting leading zeros and zero numbers.
    pub fn parse(text: &str) -> Result<Self> {
        let (prefix, rest) = text.split_once('-').ok_or_else(|| invalid(text))?;
        let path = rest
            .split('.')
            .map(segment)
            .collect::<Option<Vec<u32>>>()
            .ok_or_else(|| invalid(text))?;
        Self::from_parts(prefix, path).map_err(|_| invalid(text))
    }

    /// Child ID `<self>.<n>`.
    pub fn child(&self, n: u32) -> Result<Self> {
        let mut path = self.path.clone();
        path.push(n);
        Self::from_parts(&self.prefix, path)
    }

    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    pub fn numbers(&self) -> &[u32] {
        &self.path
    }

    /// The parent ID, or `None` for a top-level ID.
    pub fn parent(&self) -> Option<Self> {
        let (_, head) = self.path.split_last()?;
        (!head.is_empty()).then(|| Self {
            prefix: self.prefix.clone(),
            path: head.to_vec(),
        })
    }

    /// `Some(n)` when `self` is a direct child `<parent>.<n>`.
    fn child_index_of(&self, parent: &Self) -> Option<u32> {
        let (last, head) = self.path.split_last()?;
        (self.prefix.eq_ignore_ascii_case(&parent.prefix) && head == parent.path.as_slice())
            .then_some(*last)
    }
}

impl PartialEq for TicketId {
    fn eq(&self, other: &Self) -> bool {
        self.prefix.eq_ignore_ascii_case(&other.prefix) && self.path == other.path
    }
}

impl Eq for TicketId {}

impl Hash for TicketId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for b in self.prefix.bytes() {
            b.to_ascii_lowercase().hash(state);
        }
        self.path.hash(state);
    }
}

impl Ord for TicketId {
    fn cmp(&self, other: &Self) -> Ordering {
        self.prefix
            .to_ascii_lowercase()
            .cmp(&other.prefix.to_ascii_lowercase())
            .then_with(|| self.path.cmp(&other.path))
    }
}

impl PartialOrd for TicketId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for TicketId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-", self.prefix)?;
        for (i, n) in self.path.iter().enumerate() {
            if i > 0 {
                f.write_str(".")?;
            }
            write!(f, "{n}")?;
        }
        Ok(())
    }
}

impl FromStr for TicketId {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        Self::parse(s)
    }
}

fn read_counter(path: &Path) -> Result<u32> {
    match fs::read_to_string(path) {
        Ok(text) => text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|n| *n >= 1)
            .ok_or_else(|| Error::Parse {
                path: path.to_path_buf(),
                message: format!(
                    "counter must be a positive integer, found {:?}",
                    text.trim()
                ),
            }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(1),
        Err(e) => Err(Error::io("read", path, e)),
    }
}

/// Next top-level ID: advances `.kiln/counter`. The caller must hold the Workspace lock and create
/// the file (see `ticket::create_ticket`); this does not reserve anything by itself.
pub(crate) fn allocate_top(ws: &Workspace) -> Result<TicketId> {
    let path = ws.counter_path();
    let n = read_counter(&path)?;
    let next = n.checked_add(1).ok_or_else(|| Error::Parse {
        path: path.clone(),
        message: "counter overflow".to_owned(),
    })?;
    write_atomic(
        &path,
        format!(
            "{next}
"
        )
        .as_bytes(),
    )?;
    TicketId::new(ws.prefix(), n)
}

/// Next free child of `parent`: max existing `tickets/<parent>.<n>.md` plus one, or 1. The caller
/// must hold the Workspace lock and create the file.
pub(crate) fn allocate_child(ws: &Workspace, parent: &TicketId) -> Result<TicketId> {
    let dir = ws.tickets_dir();
    let mut max = 0u32;
    match fs::read_dir(&dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|e| Error::io("read", &dir, e))?;
                let name = entry.file_name();
                let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".md")) else {
                    continue;
                };
                let Ok(id) = TicketId::parse(stem) else {
                    continue;
                };
                if let Some(n) = id.child_index_of(parent) {
                    max = max.max(n);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(Error::io("read", &dir, e)),
    }
    let next = max
        .checked_add(1)
        .ok_or_else(|| invalid(parent.to_string()))?;
    parent.child(next)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn parse_and_format_round_trip_preserves_case() {
        let id: TicketId = "TIX-3".parse().unwrap();
        assert_eq!(id.to_string(), "TIX-3");
        assert_eq!(id.prefix(), "TIX");
        assert_eq!(id, TicketId::parse("tix-3").unwrap());
        assert_eq!(
            TicketId::parse("kiln-12.1.3").unwrap().numbers(),
            &[12, 1, 3]
        );
        assert_eq!(
            TicketId::parse("kiln-12.1.3").unwrap().to_string(),
            "kiln-12.1.3"
        );
    }

    #[test]
    fn invalid_ids_are_rejected() {
        for bad in [
            "kiln",
            "kiln-",
            "kiln-0",
            "kiln-01",
            "kiln-1.",
            "kiln-1.0",
            "kiln-a",
            "1kiln-1",
            "ki-ln-1",
            "kiln-+1",
            "-1",
            "kiln-1..2",
        ] {
            assert!(TicketId::parse(bad).is_err(), "{bad} should be invalid");
        }
    }

    #[test]
    fn children_and_parents() {
        let root = TicketId::new("kiln", 12).unwrap();
        let child = root.child(1).unwrap();
        let grand = child.child(3).unwrap();
        assert_eq!(child.to_string(), "kiln-12.1");
        assert_eq!(grand.to_string(), "kiln-12.1.3");
        assert_eq!(grand.parent(), Some(child.clone()));
        assert_eq!(child.parent(), Some(root.clone()));
        assert_eq!(root.parent(), None);
        assert!(root.child(0).is_err());
    }

    #[test]
    fn ordering_is_numeric_and_children_follow_parents() {
        let mut ids: Vec<TicketId> = ["kiln-10", "kiln-2.1", "kiln-2", "KILN-1"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect();
        ids.sort();
        let sorted: Vec<String> = ids.iter().map(ToString::to_string).collect();
        assert_eq!(sorted, ["KILN-1", "kiln-2", "kiln-2.1", "kiln-10"]);
    }

    #[test]
    fn equal_ids_hash_equal_across_prefix_case() {
        let a: TicketId = "kiln-1".parse().unwrap();
        let b: TicketId = "KILN-1".parse().unwrap();
        let set: HashSet<TicketId> = [a, b].into_iter().collect();
        assert_eq!(set.len(), 1);
    }
}
