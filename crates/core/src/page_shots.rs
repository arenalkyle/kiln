//! Before and after pictures of the pages a Session opened in its browser (42.1): the files in
//! local app data, their limits and which two make a pair. See `docs/FORMATS.md`, "Page
//! screenshots". The pictures are taken by [`crate::cdp::PageCapture`].

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::activity::ActivityEntry;
use crate::settings::write_atomic;

/// Most addresses kept for one Session.
pub const MAX_PAGES: usize = 20;
/// Most bytes of pictures kept for one Session.
pub const MAX_BYTES: u64 = 100 * 1024 * 1024;

const VERSION: u32 = 1;
const INDEX: &str = "index.json";
const PNG_HEAD: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct File {
    version: u32,
    pages: Vec<Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    url: String,
    width: u32,
    height: u32,
    first: Picture,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    latest: Option<Picture>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Picture {
    file: String,
    ts: String,
    bytes: u64,
}

/// One picture on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    pub path: PathBuf,
    pub taken: OffsetDateTime,
}

/// The pictures of one address at one size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    pub url: String,
    pub width: u32,
    pub height: u32,
    /// The Session's first picture, only when it edited a file between it and `after`.
    pub before: Option<Shot>,
    /// The latest picture.
    pub after: Shot,
}

/// The address a picture is filed under: no query, fragment or user name. `None` for anything
/// but `http`, `https` and `file`.
pub fn page_address(url: &str) -> Option<String> {
    let url = url.split(['?', '#']).next().unwrap_or_default();
    let (scheme, rest) = url.split_once("://")?;
    if !["http", "https", "file"].contains(&scheme) {
        return None;
    }
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = host.rsplit('@').next().unwrap_or_default();
    Some(
        format!("{scheme}://{host}{path}")
            .chars()
            .take(300)
            .collect(),
    )
}

/// When the Session changed a file, from its File activity.
pub fn edit_times(entries: &[ActivityEntry]) -> Vec<OffsetDateTime> {
    entries
        .iter()
        .filter(|e| e.kind.is_change())
        .flat_map(|e| [e.ts, e.last_ts])
        .collect()
}

/// The pages of the Session folder `dir`, in the order first seen. Pictures whose files are
/// gone are left out; `edits` are the times of [`edit_times`].
pub fn compare(dir: &Path, edits: &[OffsetDateTime]) -> Vec<Comparison> {
    let Some(file) = read(dir) else {
        return Vec::new();
    };
    let shot = |p: &Picture| {
        let path = dir.join(&p.file);
        let taken = OffsetDateTime::parse(&p.ts, &Rfc3339).ok()?;
        path.is_file().then_some(Shot { path, taken })
    };
    file.pages
        .iter()
        .filter_map(|e| {
            let first = shot(&e.first);
            let latest = e.latest.as_ref().and_then(shot);
            let (before, after) = match (first, latest) {
                (Some(first), Some(latest)) => {
                    let edited = edits.iter().any(|t| *t > first.taken && *t <= latest.taken);
                    (edited.then_some(first), latest)
                }
                (first, latest) => (None, latest.or(first)?),
            };
            Some(Comparison {
                url: e.url.clone(),
                width: e.width,
                height: e.height,
                before,
                after,
            })
        })
        .collect()
}

/// Removes the Session folders under `root` in which nothing was written for `max_age`.
/// The Sessions in `keep` are left alone.
pub fn prune(root: &Path, max_age: Duration, now: SystemTime, keep: &[&str]) {
    let Ok(folders) = fs::read_dir(root) else {
        return;
    };
    for folder in folders.flatten() {
        if keep.iter().any(|k| folder.file_name() == *k)
            || !folder.file_type().is_ok_and(|t| t.is_dir())
        {
            continue;
        }
        let path = folder.path();
        let written = fs::metadata(path.join(INDEX))
            .or_else(|_| fs::metadata(&path))
            .and_then(|m| m.modified());
        if written.is_ok_and(|w| now.duration_since(w).is_ok_and(|age| age > max_age)) {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

/// `None` for a missing, damaged or newer index.
fn read(dir: &Path) -> Option<File> {
    let text = fs::read(dir.join(INDEX)).ok()?;
    let file: File = serde_json::from_slice(&text).ok()?;
    (file.version == VERSION).then_some(file)
}

/// Width and height from a PNG's header.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let size = png.strip_prefix(PNG_HEAD)?;
    let number = |at: usize| Some(u32::from_be_bytes(size.get(at..at + 4)?.try_into().ok()?));
    Some((number(0)?, number(4)?))
}

/// Writes the pictures of one Session.
#[derive(Debug)]
pub(crate) struct Store {
    dir: PathBuf,
    max_bytes: u64,
}

impl Store {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            max_bytes: MAX_BYTES,
        }
    }

    /// Keeps `png` as the first or latest picture of `url` at its size. `false` when it is not
    /// kept: equal to the last one, over a limit, not a PNG, or it cannot be written.
    pub(crate) fn add(&self, url: &str, png: &[u8], now: OffsetDateTime) -> bool {
        let (Some(url), Some((width, height))) = (page_address(url), png_size(png)) else {
            return false;
        };
        let mut file = match read(&self.dir) {
            Some(file) => file,
            None if self.dir.join(INDEX).exists() => return false,
            None => File {
                version: VERSION,
                pages: Vec::new(),
            },
        };
        let found = file
            .pages
            .iter()
            .position(|e| e.url == url && e.width == width && e.height == height);
        let used: u64 = file
            .pages
            .iter()
            .map(|e| e.first.bytes + e.latest.as_ref().map_or(0, |p| p.bytes))
            .sum();
        let mut freed = 0;
        let name = if let Some(at) = found {
            let entry = &file.pages[at];
            let last = entry.latest.as_ref().unwrap_or(&entry.first);
            if fs::read(self.dir.join(&last.file)).is_ok_and(|old| old == png) {
                return false;
            }
            freed = entry.latest.as_ref().map_or(0, |p| p.bytes);
            format!("{at}-latest.png")
        } else {
            let mut urls: Vec<&str> = file.pages.iter().map(|e| e.url.as_str()).collect();
            urls.sort_unstable();
            urls.dedup();
            if urls.len() >= MAX_PAGES && !urls.contains(&url.as_str()) {
                return false;
            }
            format!("{}-first.png", file.pages.len())
        };
        let bytes = png.len() as u64;
        if used - freed + bytes > self.max_bytes {
            return false;
        }
        let Ok(ts) = now.format(&Rfc3339) else {
            return false;
        };
        if write_atomic(&self.dir.join(&name), png).is_err() {
            return false;
        }
        let picture = Picture {
            file: name,
            ts,
            bytes,
        };
        match found {
            Some(at) => file.pages[at].latest = Some(picture),
            None => file.pages.push(Entry {
                url,
                width,
                height,
                first: picture,
                latest: None,
            }),
        }
        serde_json::to_vec(&file)
            .is_ok_and(|json| write_atomic(&self.dir.join(INDEX), &json).is_ok())
    }
}

/// A PNG header of this size followed by `mark`, enough for the store.
#[cfg(test)]
pub(crate) fn test_png(width: u32, height: u32, mark: &str) -> Vec<u8> {
    let mut png = PNG_HEAD.to_vec();
    png.extend(width.to_be_bytes());
    png.extend(height.to_be_bytes());
    png.extend(mark.as_bytes());
    png
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000 + second).unwrap()
    }

    fn read_shot(shot: &Shot) -> Vec<u8> {
        fs::read(&shot.path).unwrap()
    }

    #[test]
    fn a_page_edited_and_seen_again_is_one_pair() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path().join("s"));
        let (a, b) = (test_png(800, 600, "a"), test_png(800, 600, "b"));
        assert!(store.add("http://u:pw@h:1/p?q=1#f", &a, at(0)));
        assert!(!store.add("http://h:1/p", &a, at(1)), "equal");
        assert!(store.add("http://h:1/p#x", &b, at(10)));
        assert!(!store.add("http://h:1/p", &b, at(11)), "equal to latest");
        let pairs = compare(&store.dir, &[at(5)]);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].url, "http://h:1/p");
        assert_eq!(read_shot(pairs[0].before.as_ref().unwrap()), a);
        assert_eq!(read_shot(&pairs[0].after), b);
        for edits in [&[][..], &[at(-1)], &[at(11)]] {
            let only = compare(&store.dir, edits);
            assert_eq!(only[0].before, None);
            assert_eq!(read_shot(&only[0].after), b);
        }
    }

    #[test]
    fn sizes_and_addresses_are_apart_and_gone_files_are_left_out() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path().join("s"));
        assert!(store.add("http://h/", &test_png(800, 600, "a"), at(0)));
        assert!(store.add("http://h/", &test_png(400, 600, "a"), at(1)));
        assert!(store.add("file:///x.html", &test_png(800, 600, "a"), at(2)));
        assert!(!store.add("data:text/html,x", &test_png(800, 600, "a"), at(3)));
        assert!(!store.add("http://h/", b"not a png", at(3)));
        let pages = compare(&store.dir, &[]);
        assert_eq!(pages.len(), 3);
        assert_eq!((pages[1].width, pages[1].height), (400, 600));
        fs::remove_file(&pages[0].after.path).unwrap();
        assert_eq!(compare(&store.dir, &[]).len(), 2);
    }

    #[test]
    fn pages_and_bytes_are_limited() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::new(tmp.path().join("s"));
        let png = test_png(8, 8, "a");
        for n in 0..MAX_PAGES {
            assert!(store.add(&format!("http://h/{n}"), &png, at(0)));
        }
        assert!(!store.add("http://h/more", &png, at(0)));
        assert!(store.add("http://h/0", &test_png(9, 9, "a"), at(0)));
        store.max_bytes = (MAX_PAGES as u64 + 2) * png.len() as u64;
        assert!(store.add("http://h/1", &test_png(8, 8, "b"), at(1)));
        assert!(!store.add("http://h/2", &test_png(8, 8, "b"), at(1)));
        assert!(
            store.add("http://h/1", &test_png(8, 8, "c"), at(2)),
            "replaces"
        );
    }

    #[test]
    fn a_newer_index_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let newer = r#"{"version":2,"pages":[]}"#;
        fs::write(tmp.path().join(INDEX), newer).unwrap();
        let store = Store::new(tmp.path().to_path_buf());
        assert!(!store.add("http://h/", &test_png(8, 8, "a"), at(0)));
        assert_eq!(fs::read_to_string(tmp.path().join(INDEX)).unwrap(), newer);
    }

    #[test]
    fn old_session_folders_are_removed() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["old", "kept"] {
            let store = Store::new(tmp.path().join(name));
            assert!(store.add("http://h/", &test_png(8, 8, "a"), at(0)));
        }
        let day = Duration::from_secs(86_400);
        prune(tmp.path(), day, SystemTime::now(), &["kept"]);
        assert!(tmp.path().join("old").exists());
        prune(tmp.path(), day, SystemTime::now() + day * 2, &["kept"]);
        assert!(!tmp.path().join("old").exists());
        assert!(tmp.path().join("kept").exists());
    }
}
