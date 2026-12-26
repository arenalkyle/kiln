# SP-10 notes

- `terminal_area/launch.rs`: `account_shell(folder, id, cx, then)` returns a `Task<()>`; `open_account_shell` awaits it to clear `shell_starting`, split and new tab detach it.
- Its parts `account_share(id)` and `spawn_account_shell(folder, own, cx)` are also used by restore (`Job::AccountShell`).
- New helpers there: `account_in_front(window)`, `place_tab`, `place_split`. SP-13 and SP-20 edit this file next.
- A Session is marked continued only after `paste_fresh` succeeds (`type_fresh_messages`).
- The New Tab key already kept the account (it goes through `start`); `new_tab` itself did not.
- `SavedTab` has `account`; `RESTORE_VERSION` is still 1.
- Minor (SP-22 or owner): the Claude button still drops a removed account of the front shell and starts under your own login. Minor: a pty write error during the paste is not seen, so "Continued" can still be marked.
- Minor: an older Kiln restores an account shell under your own login (version stays 1). Minor: `e2e::warnings::two_sessions_on_one_file_name_each_other` timed out once at 90 s under load.
