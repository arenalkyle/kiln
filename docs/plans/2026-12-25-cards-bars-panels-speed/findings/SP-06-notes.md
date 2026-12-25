# SP-06 notes
- `Roots::new(folders, home)` is `pub(crate)`; `Roots::scrub` now also shortens unknown absolute paths (`unknown_path` in `phone/redact.rs`); `keep` strings stay as written.
- `phone/api.rs`: `of_workspace` filters Ghost runs in `sections`, `stop_ghost` and `start_ghost`; a new route that names a Ghost run uses it too.
- `card_json` sends every free text through `told`; new text fields on a card or a run need it as well.
- `offered` keeps only Merge and Discard on a pull request card: a test of option text needs another card type.
- Left open (rule 3 as written): an unknown path whose last name has a space keeps the rest (`C:\Users\Ana Maria` gives `~ Maria`); a URL right after a drive or `/Users` path is taken into it.
- Left open: `read_picture` checks one level of symbolic link; a linked parent folder or a mapped drive is still read.
