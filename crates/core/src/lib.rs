//! Kiln core: domain, Workspace store and Settings. No UI, no `gpui`.

pub mod activity;
pub mod attach;
pub mod attention;
pub mod browser;
pub mod cards;
pub mod catchup;
pub mod dirs;
pub mod drift;
pub mod error;
pub mod events;
pub mod git;
pub mod gitinfo;
pub mod index;
pub mod layout;
pub mod md;
pub mod primer;
pub mod proc;
pub mod result;
pub mod review;
pub mod scripts;
pub mod session;
pub mod settings;
pub mod terminal;
pub mod ticket;
pub mod ticket_prefs;
pub mod ui_state;
pub mod usage;
pub mod validate;
pub mod windows;
pub mod workdoc;
pub mod workspace;

pub use dirs::Dirs;
pub use error::{Error, Result};
pub use settings::{DEFAULT_ID_PREFIX, ExternalPrefix, ReviewerCli, Settings};
pub use time;
pub use workspace::{Workspace, WorkspaceConfig, WorkspaceLock, validate_prefix};
