//! Kiln core: domain, Workspace store and Settings. No UI, no `gpui`.

pub mod dirs;
pub mod error;
pub mod settings;
pub mod workspace;

pub use dirs::Dirs;
pub use error::{Error, Result};
pub use settings::{ExternalPrefix, ReviewerCli, Settings};
pub use workspace::{Workspace, WorkspaceConfig, WorkspaceLock, validate_prefix};
