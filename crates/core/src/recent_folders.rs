//! The folders Sessions and shells were started in, and the rows of the start box: pinned
//! folders first, then the latest ones. The pins and the account last used per folder are in
//! Settings; the order of use is `recent-folders.json` in local app data (`docs/FORMATS.md`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::settings::write_atomic;
use crate::{Dirs, Result, Settings};

/// The version of `recent-folders.json`.
pub const VERSION: u32 = 1;
/// How many of the latest folders the start box lists.
pub const LATEST: usize = 8;
/// How many folders the file keeps: more than are listed, since pinned ones are left out.
const KEPT: usize = 32;

/// A folder something was started in, and the account it was started with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    pub folder: PathBuf,
    /// The id of a further account; `None` for the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    version: u32,
    #[serde(default)]
    folders: Vec<Recent>,
}

fn path(dirs: &Dirs) -> PathBuf {
    dirs.data_dir().join("recent-folders.json")
}

fn read(dirs: &Dirs) -> Option<File> {
    let text = std::fs::read_to_string(path(dirs)).ok()?;
    serde_json::from_str(&text).ok()
}

/// The file's version alone, which also reads where a newer Kiln changed the rest.
fn version(dirs: &Dirs) -> Option<u32> {
    #[derive(Deserialize)]
    struct Versioned {
        version: u32,
    }
    let text = std::fs::read_to_string(path(dirs)).ok()?;
    let file: Versioned = serde_json::from_str(&text).ok()?;
    Some(file.version)
}

/// The latest starts, newest first. Empty for a missing or damaged file, and for one a newer
/// Kiln wrote.
pub fn load(dirs: &Dirs) -> Vec<Recent> {
    read(dirs)
        .filter(|f| f.version <= VERSION)
        .map(|f| f.folders)
        .unwrap_or_default()
}

/// Puts a start at the front. A file of a newer Kiln is left as it is.
pub fn record(dirs: &Dirs, folder: &Path, account: Option<&str>) -> Result<()> {
    if version(dirs).is_some_and(|v| v > VERSION) {
        return Ok(());
    }
    let mut folders = load(dirs);
    folders.retain(|r| !same_folder(&r.folder, folder));
    folders.insert(
        0,
        Recent {
            folder: folder.to_path_buf(),
            account: account.map(str::to_owned),
        },
    );
    folders.truncate(KEPT);
    let file = File {
        version: VERSION,
        folders,
    };
    let text = serde_json::to_string_pretty(&file).unwrap_or_default();
    write_atomic(&path(dirs), text.as_bytes())
}

/// Whether both name one folder. Windows ignores case and takes either separator.
pub fn same_folder(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        let fold = |p: &Path| {
            p.components()
                .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
                .collect::<Vec<_>>()
        };
        fold(a) == fold(b)
    } else {
        a == b
    }
}

/// The folders of the start box: the pinned ones, then up to [`LATEST`] others of `latest`,
/// which is newest first and may repeat itself.
pub fn listed<'a>(pinned: &[PathBuf], latest: impl IntoIterator<Item = &'a Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let add = |out: &mut Vec<PathBuf>, folder: &Path| {
        let new = !folder.as_os_str().is_empty() && !out.iter().any(|f| same_folder(f, folder));
        if new {
            out.push(folder.to_path_buf());
        }
        new
    };
    for folder in pinned {
        add(&mut out, folder);
    }
    let mut left = LATEST;
    for folder in latest {
        if left == 0 {
            break;
        }
        if add(&mut out, folder) {
            left -= 1;
        }
    }
    out
}

/// Whether a folder matches what is typed: every word is part of its path, in any case.
pub fn matches(folder: &Path, typed: &str) -> bool {
    let path = folder.to_string_lossy().to_lowercase();
    typed
        .split_whitespace()
        .all(|word| path.contains(&word.to_lowercase()))
}

/// The account last used in `folder`, or in the nearest folder above it that has one: `None`
/// when none does, `Some("")` for the first account.
pub fn account_for<'a>(used: &'a BTreeMap<String, String>, folder: &Path) -> Option<&'a str> {
    folder.ancestors().find_map(|above| {
        used.iter()
            .find(|(path, _)| same_folder(Path::new(path), above))
            .map(|(_, account)| account.as_str())
    })
}

/// A change the start box makes to Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderChange {
    /// Keep the folder at the top of the box, or let it go.
    Pin { folder: PathBuf, pinned: bool },
    /// The account a folder was started with; `None` for the first.
    Used {
        folder: PathBuf,
        account: Option<String>,
    },
}

impl FolderChange {
    pub fn apply(&self, settings: &mut Settings) {
        match self {
            Self::Pin { folder, pinned } => {
                settings.pinned_folders.retain(|f| !same_folder(f, folder));
                if *pinned {
                    settings.pinned_folders.push(folder.clone());
                }
            }
            Self::Used { folder, account } => {
                settings
                    .folder_accounts
                    .retain(|path, _| !same_folder(Path::new(path), folder));
                settings.folder_accounts.insert(
                    folder.to_string_lossy().into_owned(),
                    account.clone().unwrap_or_default(),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(root: &Path) -> Dirs {
        Dirs::new(root.join("config"), root.join("data"))
    }

    #[test]
    fn the_nearest_folder_above_gives_the_account() {
        let root = Path::new("work");
        let used: BTreeMap<String, String> = [
            (root.to_string_lossy().into_owned(), "a".to_owned()),
            (
                root.join("app").to_string_lossy().into_owned(),
                String::new(),
            ),
        ]
        .into();
        assert_eq!(account_for(&used, &root.join("lib").join("x")), Some("a"));
        assert_eq!(account_for(&used, &root.join("app").join("x")), Some(""));
        assert_eq!(account_for(&used, Path::new("elsewhere")), None);
    }

    #[test]
    fn typing_filters_by_every_word_in_any_case() {
        let folder = Path::new("work").join("Kiln-App");
        assert!(matches(&folder, ""));
        assert!(matches(&folder, "kiln"));
        assert!(matches(&folder, "app WORK"));
        assert!(!matches(&folder, "kiln other"));
    }

    #[test]
    fn pinned_come_first_then_the_eight_latest_others() {
        let pinned = vec![PathBuf::from("pin")];
        let latest: Vec<PathBuf> = ["a", "pin", "a"]
            .into_iter()
            .map(PathBuf::from)
            .chain((0..12).map(|n| PathBuf::from(n.to_string())))
            .collect();
        let rows = listed(&pinned, latest.iter().map(PathBuf::as_path));
        assert_eq!(rows.len(), 1 + LATEST);
        assert_eq!(rows[0], PathBuf::from("pin"));
        assert_eq!(rows[1], PathBuf::from("a"));
        assert_eq!(rows[8], PathBuf::from("6"));
    }

    #[test]
    fn a_start_goes_to_the_front_and_a_newer_file_is_left() {
        let temp = tempfile::tempdir().expect("temp");
        let dirs = dirs(temp.path());
        assert!(load(&dirs).is_empty());
        record(&dirs, Path::new("a"), None).expect("record");
        record(&dirs, Path::new("b"), Some("work")).expect("record");
        record(&dirs, Path::new("a"), Some("work")).expect("record");
        let folders: Vec<_> = load(&dirs).into_iter().map(|r| r.folder).collect();
        assert_eq!(folders, [PathBuf::from("a"), PathBuf::from("b")]);
        let newer = r#"{"version":2,"folders":{"changed":"shape"}}"#;
        std::fs::write(path(&dirs), newer).expect("write");
        record(&dirs, Path::new("c"), None).expect("record");
        assert_eq!(std::fs::read_to_string(path(&dirs)).expect("read"), newer);
    }

    #[test]
    fn pins_and_used_accounts_change_settings_only_for_their_folder() {
        let mut settings = Settings::default();
        let pin = |pinned| FolderChange::Pin {
            folder: "a".into(),
            pinned,
        };
        pin(true).apply(&mut settings);
        pin(true).apply(&mut settings);
        assert_eq!(settings.pinned_folders, [PathBuf::from("a")]);
        pin(false).apply(&mut settings);
        assert!(settings.pinned_folders.is_empty());
        FolderChange::Used {
            folder: "a".into(),
            account: None,
        }
        .apply(&mut settings);
        assert_eq!(
            account_for(&settings.folder_accounts, Path::new("a")),
            Some("")
        );
    }
}
