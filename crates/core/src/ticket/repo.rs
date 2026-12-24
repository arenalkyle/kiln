//! The repository a Ticket names with its `repo` key (ADR-0020): a name from `[[repos]]` in
//! Settings, or a path. Without one, the nearest parent's counts.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::{Ticket, TicketId};
use crate::error::{Error, Result};
use crate::index::IndexedTicket;
use crate::settings::Repo;

/// A repository on this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRef {
    pub name: String,
    pub path: PathBuf,
}

/// What a Ticket calls `repo`: its name, or else its folder's name.
pub fn repo_name(repo: &Repo) -> String {
    let name = repo.name.trim();
    if !name.is_empty() {
        return name.to_owned();
    }
    folder_name(&repo.path)
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.to_string_lossy(), |n| n.to_string_lossy())
        .into_owned()
}

/// The repository `value` means on this PC. An exact name wins over one that differs only in
/// case; an absolute path is accepted without a `[[repos]]` entry. `Err` is the message to show.
pub fn resolve_repo(repos: &[Repo], value: &str) -> std::result::Result<RepoRef, String> {
    let value = value.trim();
    let entry = |r: &Repo| RepoRef {
        name: repo_name(r),
        path: r.path.clone(),
    };
    if let Some(r) = repos.iter().find(|r| repo_name(r) == value).or_else(|| {
        repos
            .iter()
            .find(|r| repo_name(r).eq_ignore_ascii_case(value))
    }) {
        return Ok(entry(r));
    }
    let path = Path::new(value);
    if path.is_absolute() {
        return Ok(repos.iter().find(|r| r.path == path).map_or_else(
            || RepoRef {
                name: folder_name(path),
                path: path.to_path_buf(),
            },
            entry,
        ));
    }
    Err(format!("no repository named {value:?} in Settings"))
}

/// The `repo` of the Ticket `id`, or else of its nearest parent that has one, and the Ticket that
/// names it. `find` looks a Ticket up; a missing one or a parent loop ends the search.
pub fn nearest_repo(
    id: &TicketId,
    mut find: impl FnMut(&TicketId) -> Result<Option<IndexedTicket>>,
) -> Result<Option<(String, TicketId)>> {
    let mut seen = HashSet::new();
    let mut next = Some(id.clone());
    while let Some(id) = next {
        if !seen.insert(id.to_string().to_lowercase()) {
            break;
        }
        let Some(found) = find(&id)? else { break };
        let ticket = match Ticket::read(&found.path) {
            Ok(t) => t,
            Err(Error::Io { .. }) => break,
            Err(e) => return Err(e),
        };
        if let Some(repo) = ticket.repo {
            return Ok(Some((repo, id)));
        }
        next = ticket.parent;
    }
    Ok(None)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_name_or_a_path_resolves_and_an_unknown_name_does_not() {
        let tmp = tempfile::tempdir().unwrap();
        let repos = [
            Repo {
                name: "App".into(),
                path: tmp.path().join("one"),
                ..Repo::default()
            },
            Repo {
                path: tmp.path().join("two words"),
                ..Repo::default()
            },
        ];
        assert_eq!(resolve_repo(&repos, "app").unwrap().path, repos[0].path);
        assert_eq!(
            resolve_repo(&repos, "two words").unwrap().path,
            repos[1].path
        );
        let other = tmp.path().join("three");
        let found = resolve_repo(&repos, other.to_str().unwrap()).unwrap();
        assert_eq!((found.name.as_str(), found.path), ("three", other));
        let listed = resolve_repo(&repos, repos[0].path.to_str().unwrap()).unwrap();
        assert_eq!(listed.name, "App");
        let err = resolve_repo(&repos, "nothing").unwrap_err();
        assert!(err.contains("\"nothing\""), "{err}");
    }
}
