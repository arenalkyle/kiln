# Phase 61: Retro, facts and score

[ADR-0024](../adr/0024-retro-records.md). A look back at finished work: what it cost, what was done twice, what should become a Script, a Skill, a hook or a rule. For every project, not only Kiln. Off until the user turns it on.

## 61.1 The facts, without a model (builder)
- Files: new `crates/core/src/retro/mod.rs`, `retro/facts.rs`, `retro/normal.rs`, fixtures in `retro/fixtures/`.
- `facts(transcript, event log) -> Facts`, pure and incremental, sub-agents included:
  - tokens and cost by model, by main and sub-agent, by stage; output split into thinking, text and tool input; context at the start and at its highest; caches stored again after they expired;
  - commands: each in a normal form (paths, numbers, hashes and quoted text replaced by a mark), how often, how often failed, characters of output;
  - the same command again with nothing changed in between; the same command failing and then changed, which is a mistake with its repair;
  - files read more than once, files rewritten whole or by script instead of edited;
  - sequences of 3 or more commands that come back;
  - sub-agents: how many, their start size, model, and what they returned;
  - permissions asked and refused, corrections by the user (a prompt right after an interrupt).
- Secrets: values that look like one are replaced before anything is stored. Facts hold normal forms and counts, not output.
- Limits: 200 MB of transcript in 10 s off the UI thread; a line that cannot be read is counted and skipped.
- Tests: small written transcripts for each fact; the same bytes give the same facts; reading in two parts equals reading at once; secrets in commands.

## 61.2 Haiku reads the facts (builder)
- Files: new `crates/core/src/retro/score.rs`, `retro/store.rs`, `retro/prompt.md`, new `crates/cli/src/retro.rs`, `docs/FORMATS.md`, `docs/CLI.md`.
- One call per Session: `claude -p` with the `retro` model, no tools, no connectors, no project files. It gets the facts and at most 12 short excerpts around the most expensive and the failed places. At most 20,000 tokens in, never over 100,000, where Haiku costs five times as much; at most 600 out.
- It answers in JSON: difficulty from 0.0 to 5.0 with one decimal; what the usage went on, in one sentence; at most three findings, each with its kind (script, skill, hook, rule, model, tool, workflow), the pattern it rests on (which must be one of the facts) and what to do.
- The scale is written in the prompt with an example for each whole number, so that scores can be compared between projects.
- Excerpts are data: the prompt says so, the call has no tools, and an answer that does not fit the form is thrown away.
- **When:** the retro is on, the Session has ended, used more than `min_tokens`, and was not read before. Ghost Sessions always, whatever they used. Waiting ones run one at a time, not over 80% of the 5-hour limit. A resumed Session is read again only if it doubled.
- **Sub-Tickets and Tickets** add up their Sessions' records; that needs no model.
- Records: `.kiln/retro/<session>.json`.
- `kiln retro run|show|list`, with `--json`. `kiln retro run --facts` prints the facts and calls nothing.
- Its own use is recorded under "Retro", so it can be seen whether it pays.
- Tests: a fake `claude`: good, malformed, too long, a finding without a fact; the size limit on a huge Session.
- By hand: ten real Sessions, scores looked at by the user.
