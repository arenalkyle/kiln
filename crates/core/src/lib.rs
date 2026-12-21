//! Kiln core: domain, Workspace store and Settings. No UI, no `gpui`.

pub mod dirs;
pub mod error;
pub mod events;
pub mod index;
pub mod layout;
pub mod session;
pub mod settings;
pub mod terminal;
pub mod ticket;
pub mod validate;
pub mod windows;
pub mod workspace;

pub use dirs::Dirs;
pub use error::{Error, Result};
pub use settings::{DEFAULT_ID_PREFIX, ExternalPrefix, ReviewerCli, Settings};
pub use workspace::{Workspace, WorkspaceConfig, WorkspaceLock, validate_prefix};
