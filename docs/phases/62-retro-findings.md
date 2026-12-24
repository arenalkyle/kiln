# Phase 62: Retro, repeated findings

Asked: only what repeats is worth a card, not a mistake made once.

## 62.1 Counting (builder)
- Files: new `crates/core/src/retro/patterns.rs`, `retro/raise.rs`, `docs/FORMATS.md`.
- A pattern is a kind and a normal form. For each, the Sessions, projects and dates it was seen in, and about what it cost. All of them are counted and can be looked at; few become cards.
- **A card** when a pattern was seen at least 3 times, in at least 2 Sessions, within 30 days (`times`, `sessions`, `days`). At most three new cards a day, the most expensive first.
- What the card is: a Script card for a command or sequence (with the detection of Phase 11, so one thing is not offered twice), a Skill or hook proposal (54.1), or a plain Decision card for a rule in `CLAUDE.md`, a model, a connector nobody uses or an oversized instruction file.
- Drafting a Skill, hook or rule needs a model: one Haiku call per card, only then, with the pattern and its evidence.
- The same pattern in several projects is offered for all projects, else for its own.
- "No" silences the pattern for good; "Later" until it was seen three more times. A pattern that comes back after its fix was saved is raised once more, saying so.
- Tests: the three limits and their edges; two spellings of one command; silence; the daily limit; the overlap with Script cards.

Decisions (62.1):
- Only a pattern that a finding named can become a card; how often it was seen comes from the facts of every record, so an unrepeated or unnamed command never does.
- "About what it cost" is in tokens: a command's output characters / 4, the model's, context or thinking tokens where the facts have them, else 1,000 per occurrence.
- The 30 days count by the Session's end. A day, for the limit of three, is a UTC day.
- "Later" is the card's own put-aside; the card returns after three more sightings. "No" and "Done" are its options.
- "Offered for all projects": a Skill or hook card seen in several projects offers all projects only; one project offers both, that one first. Script cards save to the Workspace, as before.
- A Script card holds the commands as the newest Session ran them.
- `retro::raise::raise` does the raising; nothing calls it yet.

Decisions (62.2):
- The queue looks every 30 seconds and makes a pass every 5 minutes; a pass is skipped while the switch is off.
- Nothing is read or raised while the 5-hour limit is over 80%.
- The day the outside switch went on is in local app data (`retro-outside.json`), not in Settings.
- An outside Session has ended once its transcript was quiet for 30 minutes; only conversations started on or after that day are read.
- The **Retro** tab shows while the switch is on or the Workspace has records.
- The effect of what was saved waits for 56.2.

## 62.2 In the app, and Sessions outside Kiln (builder)
- Files: new `crates/core/src/retro/outside.rs`, `settings_view/sections/retro.rs`, new `crates/app/src/retro_view.rs`, `crates/app/src/live_card.rs`, `crates/app/src/cards_panel.rs`, `e2e/retro.rs` (new), `docs/USER_GUIDE.md`.
- **Section:** the switch, with what it costs (the average of its own calls so far); the three limits; the smallest Session; **Also read Claude Sessions run outside Kiln**, its own switch, off.
- **Button** "Retro" on the card of an ended Session, for one that was too small or while the switch is off.
- **View** in the card panel: by project and time, what was spent on what, difficulty beside cost, patterns on their way to a card ("seen 2 of 3 times"), what was saved because of one, and its effect (56.2).
- **Outside:** transcripts of all accounts' config folders that belong to no Kiln Session, from the day it was switched on. Without an event log some facts are missing, and the record says which. Read only.
- Nothing of a retro leaves the PC, apart from the text Haiku reads. The section says so.
- Tests: an outside Session is not read twice, also after it is resumed in Kiln; switched off stops at once.
