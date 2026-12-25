# SP-31 notes

- Removed accounts are filtered only by a store from `UsageStore::open`; `UsageStore::load` has no `Dirs` and keeps everything (its callers read the first account's 5h limit).
- `UsageReport::statuses` is not filtered by account.
- `usage_groups` returns no rows with no usage in 7 days; `label` is final text, costs are list prices (`retro::PRICES_DATE`).
- Two checkouts with the same folder and parent names get the same `parent/name` label.
- A `Binding::Ticket` ID that does not parse is in no Ticket row.
