//! Workspace: any markdown folder with a `.kiln/` marker (see docs/FORMATS.md).

use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::checks::{CheckEntry, entries_from};
use crate::error::{Error, Result};
use crate::settings::write_atomic;

pub const FORMAT_VERSION: u32 = 1;
pub const KILN_DIR: &str = ".kiln";
/// Folders created by `init` (the `.kiln/` folder is handled separately).
pub const LAYOUT_DIRS: [&str; 5] = ["tickets", "external", "scripts", "conventions", "brain"];

/// Prefix rule: ASCII letters and digits, starting with a letter; case is preserved.
pub fn validate_prefix(prefix: &str) -> Result<()> {
    let mut chars = prefix.chars();
    let ok = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric());
    if ok {
        Ok(())
    } else {
        Err(Error::InvalidPrefix(prefix.to_string()))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceConfig {
    pub prefix: String,
    pub format_version: u32,
    #[serde(flatten)]
    pub extra: toml::Table,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
    config: WorkspaceConfig,
}

impl Workspace {
    /// Whether `path` already has a `.kiln/` marker folder.
    pub fn has_marker(path: impl AsRef<Path>) -> bool {
        path.as_ref().join(KILN_DIR).is_dir()
    }

    /// Open an existing Workspace; errors clearly when `.kiln/` is missing.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let root = path.as_ref().to_path_buf();
        let cfg_path = root.join(KILN_DIR).join("config.toml");
        if !root.join(KILN_DIR).is_dir() {
            return Err(Error::NotAWorkspace(root));
        }
        let text = match fs::read_to_string(&cfg_path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::NotAWorkspace(root));
            }
            Err(e) => return Err(Error::io("read", &cfg_path, e)),
        };
        let config: WorkspaceConfig = toml::from_str(&text).map_err(|e| Error::Parse {
            path: cfg_path.clone(),
            message: e.to_string(),
        })?;
        validate_prefix(&config.prefix)?;
        if config.format_version != FORMAT_VERSION {
            return Err(Error::UnsupportedFormat {
                found: config.format_version,
                supported: FORMAT_VERSION,
            });
        }
        Ok(Self { root, config })
    }

    /// Create the layout in `path` (created if missing). Existing files are never modified.
    pub fn init(path: impl AsRef<Path>, prefix: &str) -> Result<Self> {
        validate_prefix(prefix)?;
        let root = path.as_ref().to_path_buf();
        let kiln = root.join(KILN_DIR);
        let cfg_path = kiln.join("config.toml");
        if cfg_path.exists() {
            return Err(Error::AlreadyAWorkspace(root));
        }
        for dir in LAYOUT_DIRS.iter().copied().chain([KILN_DIR]) {
            let p = root.join(dir);
            fs::create_dir_all(&p).map_err(|e| Error::io("create", p, e))?;
        }
        let config = WorkspaceConfig {
            prefix: prefix.to_string(),
            format_version: FORMAT_VERSION,
            extra: toml::Table::new(),
        };
        let text = toml::to_string_pretty(&config).map_err(|e| Error::Serialize {
            what: "workspace config",
            message: e.to_string(),
        })?;
        write_atomic(&cfg_path, text.as_bytes())?;
        let counter = kiln.join("counter");
        if !counter.exists() {
            write_atomic(&counter, b"1\n")?;
        }
        Ok(Self { root, config })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The `[[checks]]` entries, and the ones that were skipped.
    pub fn checks(&self) -> (Vec<CheckEntry>, Vec<String>) {
        entries_from(self.config.extra.get("checks"))
    }

    pub fn config(&self) -> &WorkspaceConfig {
        &self.config
    }

    pub fn prefix(&self) -> &str {
        &self.config.prefix
    }

    pub fn tickets_dir(&self) -> PathBuf {
        self.root.join("tickets")
    }

    pub fn external_dir(&self) -> PathBuf {
        self.root.join("external")
    }

    /// Where the Sessions' usage records are (made with the first one).
    pub fn usage_dir(&self) -> PathBuf {
        self.root.join(KILN_DIR).join("usage")
    }

    pub fn counter_path(&self) -> PathBuf {
        self.root.join(KILN_DIR).join("counter")
    }

    pub fn lock_path(&self) -> PathBuf {
        self.root.join(KILN_DIR).join("lock")
    }

    /// Layout entries that are missing (empty means the layout is complete).
    pub fn missing_layout(&self) -> Vec<String> {
        let dirs = LAYOUT_DIRS.iter().copied().chain([KILN_DIR]);
        let files = [".kiln/config.toml", ".kiln/counter"];
        dirs.filter(|d| !self.root.join(d).is_dir())
            .map(str::to_string)
            .chain(
                files
                    .iter()
                    .filter(|f| !self.root.join(f).is_file())
                    .map(|f| (*f).to_string()),
            )
            .collect()
    }

    /// Take the exclusive Workspace lock, waiting up to `timeout`.
    pub fn lock(&self, timeout: Duration) -> Result<WorkspaceLock> {
        WorkspaceLock::acquire(&self.lock_path(), timeout)
    }
}

/// Exclusive advisory lock on `.kiln/lock`; released on drop.
#[derive(Debug)]
pub struct WorkspaceLock {
    file: File,
}

impl WorkspaceLock {
    pub fn acquire(path: &Path, timeout: Duration) -> Result<Self> {
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .map_err(|e| Error::io("open", path, e))?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { file }),
                Err(TryLockError::WouldBlock) => {
                    if start.elapsed() >= timeout {
                        return Err(Error::Locked(path.to_path_buf()));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(TryLockError::Error(e)) => return Err(Error::io("lock", path, e)),
            }
        }
    }
}

impl Drop for WorkspaceLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_rules() {
        for ok in ["KLN", "TIX", "a", "kln2", "Ux9"] {
            assert!(validate_prefix(ok).is_ok(), "{ok}");
        }
        for bad in ["", "1abc", "a-b", "a_b", "a b", "é", "KLN-"] {
            assert!(validate_prefix(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn init_creates_layout_and_open_reads_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ws");
        let ws = Workspace::init(&root, "TIX").unwrap();
        assert_eq!(ws.prefix(), "TIX");
        for d in LAYOUT_DIRS {
            assert!(root.join(d).is_dir(), "{d}");
        }
        assert_eq!(fs::read_to_string(ws.counter_path()).unwrap().trim(), "1");
        assert!(ws.missing_layout().is_empty());
        let opened = Workspace::open(&root).unwrap();
        assert_eq!(opened.config(), ws.config());
        assert!(matches!(
            Workspace::init(&root, "TIX"),
            Err(Error::AlreadyAWorkspace(_))
        ));
    }

    #[test]
    fn init_leaves_existing_files_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("tickets")).unwrap();
        fs::write(
            root.join("tickets").join("TIX-1.md"),
            "---\nid: TIX-1\n---\nbody\n",
        )
        .unwrap();
        fs::write(root.join("notes.md"), "# notes\n").unwrap();
        Workspace::init(root, "TIX").unwrap();
        assert_eq!(
            fs::read_to_string(root.join("tickets").join("TIX-1.md")).unwrap(),
            "---\nid: TIX-1\n---\nbody\n"
        );
        assert_eq!(
            fs::read_to_string(root.join("notes.md")).unwrap(),
            "# notes\n"
        );
    }

    #[test]
    fn open_fails_without_kiln_dir() {
        let dir = tempfile::tempdir().unwrap();
        let err = Workspace::open(dir.path()).unwrap_err();
        assert!(matches!(err, Error::NotAWorkspace(_)));
        assert!(err.to_string().contains(".kiln"));
    }

    #[test]
    fn init_rejects_bad_prefix_without_creating_anything() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Workspace::init(dir.path().join("ws"), "1x").is_err());
        assert!(!dir.path().join("ws").exists());
    }

    #[test]
    fn open_rejects_unknown_format_version() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::init(dir.path(), "KLN").unwrap();
        fs::write(
            ws.root().join(".kiln/config.toml"),
            "prefix = \"KLN\"\nformat_version = 2\n",
        )
        .unwrap();
        assert!(matches!(
            Workspace::open(dir.path()),
            Err(Error::UnsupportedFormat { found: 2, .. })
        ));
    }

    #[test]
    fn lock_is_exclusive_and_released_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::init(dir.path(), "KLN").unwrap();
        let first = ws.lock(Duration::from_secs(1)).unwrap();
        let err = ws.lock(Duration::from_millis(100)).unwrap_err();
        assert!(matches!(err, Error::Locked(_)));
        drop(first);
        assert!(ws.lock(Duration::from_secs(1)).is_ok());
    }
}
