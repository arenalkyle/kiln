use std::path::PathBuf;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{op} {}: {source}", path.display())]
    Io {
        op: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot parse {}: {message}", path.display())]
    Parse { path: PathBuf, message: String },
    #[error("{} was written by a newer Kiln; it is left as it is", .0.display())]
    NewerUiState(PathBuf),
    #[error("cannot serialize {what}: {message}")]
    Serialize { what: &'static str, message: String },
    #[error(
        "invalid ID prefix {0:?}: use ASCII letters and digits, starting with a letter (e.g. kiln)"
    )]
    InvalidPrefix(String),
    #[error("not a Kiln Workspace: {} has no .kiln/ folder (run `kiln workspace init`)", .0.display())]
    NotAWorkspace(PathBuf),
    #[error("{} is already a Kiln Workspace", .0.display())]
    AlreadyAWorkspace(PathBuf),
    #[error("unsupported Workspace format version {found} (this build supports {supported})")]
    UnsupportedFormat { found: u32, supported: u32 },
    #[error("Workspace is locked by another process ({})", .0.display())]
    Locked(PathBuf),
    #[error("invalid Ticket ID {0:?}: expected <prefix>-<n>[.<n>...] with n >= 1 (e.g. kiln-12.1)")]
    InvalidTicketId(String),
    #[error(
        "invalid External ticket ID {0:?}: use ASCII letters, digits, '-' and '_' (e.g. UX-692)"
    )]
    InvalidExternalId(String),
    #[error("{} changed on disk; it was reloaded, try again", .0.display())]
    Conflict(PathBuf),
    #[error("no Ticket matches {0:?}")]
    TicketNotFound(String),
    #[error("{id} has no acceptance criterion {n} (it has {count})")]
    NoCriterion { id: String, n: usize, count: usize },
    #[error("{id}: the checkbox of acceptance criterion {n} was not found; nothing was written")]
    CriterionMark { id: String, n: usize },
    #[error("{id}: acceptance criterion {n} changed on disk; nothing was written")]
    CriterionChanged { id: String, n: usize },
    #[error("Ticket ID {text:?} is ambiguous: matches {}", matches.join(", "))]
    AmbiguousTicketId { text: String, matches: Vec<String> },
    #[error("index error: {0}")]
    Index(String),
    #[error("file watcher error: {0}")]
    Watch(String),
    #[error("terminal error: {0}")]
    Terminal(String),
    #[error(
        "invalid layout name {0:?}: use up to 64 letters, digits, spaces, '-', '_' or '.', not starting with '.'"
    )]
    InvalidLayoutName(String),
    #[error("session error: {0}")]
    Session(String),
    #[error("no Session matches {0:?}")]
    SessionNotFound(String),
    #[error("Session ID {text:?} is ambiguous: matches {}", matches.join(", "))]
    AmbiguousSessionId { text: String, matches: Vec<String> },
    #[error("no card matches {0:?}")]
    CardNotFound(String),
    #[error("card ID {text:?} is ambiguous: matches {}", matches.join(", "))]
    AmbiguousCardId { text: String, matches: Vec<String> },
    #[error("card error: {0}")]
    Card(String),
    #[error("todo list: {0}")]
    Todo(String),
    #[error("review: {0}")]
    Review(String),
    #[error("git: {0}")]
    Git(String),
    #[error("not a git repository: {}", .0.display())]
    NotAGitRepo(PathBuf),
    #[error("cannot determine the OS config/data directory; set KILN_CONFIG_DIR and KILN_DATA_DIR")]
    NoHomeDir,
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Index(e.to_string())
    }
}

impl Error {
    pub(crate) fn io(op: &'static str, path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            op,
            path: path.into(),
            source,
        }
    }
}
