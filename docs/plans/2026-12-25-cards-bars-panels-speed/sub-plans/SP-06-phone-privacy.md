---
id: SP-06
title: "What reaches the phone: rows 54, 55, 58, 61"
kind: code
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: done
---
## Goal
Nothing a paired phone reads names a folder of this computer or of a network share, reads a network picture, or shows another Workspace's Ghosts, while a command waiting for approval stays exactly as written.

## Read first
Read only these sections.
- `docs/plans/2026-12-25-cards-bars-panels-speed/SPEC.md` R-M1 and R-M2; `docs/plans/2026-12-25-cards-bars-panels-speed/decisions/018-minors.md`; rows 54, 55, 58, 61 in `docs/plans/2026-12-25-cards-bars-panels-speed/findings/06c-phone-server.md`.
- `crates/app/src/phone/redact.rs` (whole, short): the pattern to follow, table-like asserts in its test.
Each citation below is where a section starts: read that whole function or block, no more.
- stop_ghost: `crates/app/src/phone/api.rs:L348-348`
> fn stop_ghost(hub: &Hub, phone: &Device, body: &Value) -> Result<Reply, Reply> {
- short_path and without_paths, then card_json: `crates/app/src/phone/api.rs:L438-438`
> fn short_path(path: &str) -> String {
- sections: `crates/app/src/phone/api.rs:L547-548`
> /// Everything a phone reads, by section. A section that cannot be read is left out.
> pub fn sections(view: &PhoneView) -> Vec<(&'static str, Value)> {
- read_picture and picture: `crates/app/src/phone/api.rs:L634-635`
> fn read_picture(path: &Path) -> Option<Reply> {
>     if !path.is_absolute() || !std::fs::metadata(path).ok()?.is_file() {
- a run with an empty `workspace` belongs to the open one: `crates/core/src/ghost/director.rs:L543-544`
>     let key = workspace_key_of(ws);
>     let mut own = load_state(dirs)?;

## Files
- Modify: `crates/app/src/phone/redact.rs`, `crates/app/src/phone/api.rs`, `docs/FORMATS.md` (section "Phone server": what is taken out, which pictures are not read, Ghosts of the open Workspace only).
- Test: the `mod tests` of `redact.rs` and of `api.rs`.

## Interfaces
- Consumes: `Roots::scrub(&self, text: &str, keep: &[&str]) -> String`, `Run::workspace: String`.
- Produces: `pub(crate) fn Roots::new(folders: Vec<PathBuf>, home: Option<PathBuf>) -> Roots` (was private; SP-46 tests with it).
- Private: `fn unknown_path(chars: &[char], at: usize) -> Option<(usize, String)>` (length and what stands for it), `fn is_network_path(path: &str) -> bool`, `fn of_workspace(run: &str, open: &str) -> bool`.

Redaction rules, run by `scrub` at each position after `keep` and the known folders fail (same on every platform):
1. A path starts only at the start of the text or after whitespace, a quote, a backtick, `(`, `[`, `{`, `<`, `=`, `,`, `;` or `:`. A drive letter may also follow `/` (`file:///C:/`).
2. Drive: a letter, `:`, then `\` or `/`. UNC: `\\` plus a server name, separator and share; `\\?\` and `\\?\UNC\` count as its prefix. Unix: `/` whose first segment is `Users`, `home`, `root`, `var`, `tmp`, `private`, `etc`, `opt`, `usr`, `srv`, `mnt`, `media`, `Volumes`, `Library`, `Applications`, `data`, `workspaces` or `nix`, followed by at least one more segment. Doubled separators count as one.
3. The path ends at whitespace or `"` `'` backtick `<` `>` `|`; trailing `.,;:!?)]}` stay outside it. For a drive, UNC, `/Users`, `/Volumes`, `/Library` or `/Applications` path, a space continues it when the next word contains a separator and does not itself start a path.
4. It becomes its last segment. A bare home folder (`Users/<name>` or `home/<name>`) becomes `~`.

## Tests
- `an_unknown_absolute_path_keeps_only_its_name` (row 54), `redact.rs`, no roots: `read C:\Clients\Acme\plan.md now` gives `read plan.md now`; `in \\nas\finance\2026\q4.xlsx.` gives `in q4.xlsx.`; `see /Users/ana/Secret/notes.txt:12` gives `see notes.txt:12`; `at /srv/acme/db.sql, then` gives `at db.sql, then`; `cd /home/bo` gives `cd ~`; `C:\Users\Ana Maria\x\a.txt` gives `a.txt`; `C:\Program Files\Tool\run.exe -v` gives `run.exe -v`; `file:///C:/Clients/a.html` gives `file:///a.html`.
- `what_is_not_a_folder_stays` (row 54), `redact.rs`: each of `https://example.com/home/a/b`, `GET /api/cards/1`, `run /help`, `src/app/main.rs`, `a // b`, `~/notes/x`, `match \d+` comes out unchanged.
- `a_command_asked_about_keeps_its_paths` (row 54), `redact.rs`: text `Run rm /home/bo/x.txt in /home/bo/proj/y` with keep `rm /home/bo/x.txt` gives `Run rm /home/bo/x.txt in y`.
- `options_waiting_and_titles_are_scrubbed` (row 55), `api.rs`: a card whose option has label `Delete /srv/acme/old`, `gives` `C:\Clients\Acme\a`, `effect` `/tmp/job/out` is sent as `Delete old`, `a`, `out`; a permission card with `meta.asked` `["rm /home/bo/x"]` and that command in title and body keeps it unchanged.
- `a_network_picture_is_not_read` (row 58), `api.rs`: `is_network_path` is true for `\\nas\share\a.png`, `//nas/share/a.png`, `\\?\UNC\nas\share\a.png`, `\\.\pipe\x` and false for `\\?\C:\a.png`, `C:\a.png`, `/home/a.png`.
- `only_the_open_workspaces_ghosts_are_the_phones` (row 61), `api.rs`: `of_workspace("a", "a")` true, `("", "a")` true, `("b", "a")` false.

## Steps
- [ ] Root cause of row 54: `scrub` only cuts folders Kiln knows. Write the first test and see it fail on the first assert.
- [ ] Add `unknown_path` and call it from `scrub`; the existing test of `redact.rs` still passes.
- [ ] Row 55: pass option `label`, `gives`, `gets`, `effect` through `told` (never `key`), the waiting row's `label` (and keep `asks` scrubbed), the Ghost's `title` and a `pr` that is not an `https://` address, and `files` and `script` after `short_path`. Todo text stays as is: `POST /api/todos/tick` finds a todo by it.
- [ ] Row 58: `read_picture` returns `None` before touching the file system when `is_network_path` holds for the path or for the target of a symbolic link at it.
- [ ] Row 61: filter the runs in `sections`, and answer `404` in `stop_ghost` and `start_ghost` for a run of another Workspace.
- [ ] Update `docs/FORMATS.md`.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
Starts, the log and streams (SP-07), the page (SP-09), result cards (SP-46), how Ghost runs are stored (SP-03).

## Stop and report when
Standard.
