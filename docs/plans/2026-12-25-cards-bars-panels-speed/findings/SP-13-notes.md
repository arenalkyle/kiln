# SP-13 notes

- `fresh::CONTINUES` is the first sentence of the continuation message; binding searches only the prompt text before it.
- `fresh::message` sizes Claude's last message from what the other parts leave of 6000 characters.
- Per-model limits look up `status.model_arg`, then `usage::model_id` of it.
- Terminal snapshots drop all-blank segments, so `e2e::sessions::screen_rows` can lose spaces between coloured words (PSReadLine). `e2e/fresh.rs` `spaced_screen` fills the gaps by `Seg::col`.
- In a full local run, `e2e::warnings::two_sessions_on_one_file_name_each_other`, `e2e::waiting::a_session_that_waits_is_marked_until_it_is_answered` and two `phone::server` tests failed or timed out under load; all four passed run alone.
