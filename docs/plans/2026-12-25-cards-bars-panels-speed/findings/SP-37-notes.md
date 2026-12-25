# SP-37 notes

- Part state from outcome: done = Done, partial = Open, failed = Failed. The sub-plan does not say it.
- `plain_text` writes no `Parts` list: `Content` has no parts. SP-39 decides how a card's `body_md` names them.
- `prune_pictures` has no caller; it carries `expect(dead_code)`, so its first caller must remove that line.
- `CheckedResult.draft` holds the cleaned draft, `ticket` included; it is private to `result_record`.
- `append_result` writes `result: null` for a card without one.
