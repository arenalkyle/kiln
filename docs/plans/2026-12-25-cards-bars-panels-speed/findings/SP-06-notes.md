# SP-06 notes
- `Roots::new(folders, home)` is `pub(crate)`; `Roots::scrub` now also shortens unknown absolute paths (`unknown_path` in `phone/redact.rs`); `keep` strings stay as written.
- `phone/api.rs`: `of_workspace` filters Ghost runs in `sections`, `stop_ghost` and `start_ghost`; a new route that names a Ghost run uses it too.
- `card_json` sends every free text through `told`; new text fields on a card or a run need it as well.
- `offered` keeps only Merge and Discard on a pull request card: a test of option text needs another card type.
- Minor: a path that ends in a name with a space keeps its tail (another user's home `C:\Users\Ana Maria` gives `~ Maria`); `//nas/share/a` is not scrubbed.
- A drive or `/Users` path takes up to 5 words on its line into itself when one has a separator (`and/or` after it too); a URL stops it.
- Minor: `read_picture` checks one level of symbolic link and no mapped drive; a linked parent folder is still read.
- Untested: waiting label, Ghost title and pr, card files and script scrubbing, the stop/start 404, the `read_picture` call.
- Minor: the 5-word lookahead after an unknown path can eat words (`C:\logs\x.txt shows 3/4 tests fail` gives `4 tests fail`) and a sixth word still leaks; globs (`src/*/data/x.json`) are mangled; paths right after an en dash, `«`, `…` or `~~` stay whole.
