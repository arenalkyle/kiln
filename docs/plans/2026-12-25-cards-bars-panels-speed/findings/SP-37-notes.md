# SP-37 notes

- Part state from outcome: done = Done, partial = Open, failed = Failed. The sub-plan does not say it.
- `plain_text(content, parts)` writes the `Parts` list from the parts the caller passes.
- `prune_pictures` has no caller yet and carries `expect(dead_code)`, which SP-38 must remove.
- `CheckedResult.draft` holds the cleaned draft, `ticket` included; it is private to `result_record`.
- `append_result` writes `result: null` for a card without one.
- `Measure` denies unknown fields and is also the stored type, so a later added key would make this build skip the line.
