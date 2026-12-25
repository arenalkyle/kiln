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

Decisions (61.1):
- `retro::Reader` takes bytes and event-log records as they come; `retro::facts` and `retro::read` are one call over it. Each transcript is judged on its own.
- Cost is at list prices from a small dated table in `retro/facts.rs` (as 56.2 sets); a model not in it has tokens and no cost. Fast mode is not priced apart.
- A stage is what `kiln stage <name>` in the main transcript named last; requests before the first have none.
- Thinking tokens are the reported count, else output minus the visible characters at 4 to a token; the rest is split by characters between text and tool input.
- A cache is stored again when a request writes cache more than its lifetime (5 minutes, or 1 hour once such a write was seen) after the one before.
- A normal form is the whole command line without `cd` and `rtk`, marked, at most 200 characters. A line that mentions a credential keeps only programs, a few subcommands and flag names.
- "Nothing changed": between two runs of the same text by the same agent, no prompt to it, and no edit or writing command by any agent (main or sub-agent), by timestamp.
- Secrets in commands err on the side of too much: attached `-p` values of MySQL-like programs, everything after `login` or `net use`, `pass:` values; a guarded line keeps only the letter of a short flag and ends at an unquoted `-----begin`.
- A pattern list for secrets is never complete: a credential given in a way it does not know is kept as typed. A `${…}` in double quotes with a single quote in it hides the rest of the line.
- The subcommand of Git, Cargo and the package managers is found past their own options, for writing commands, repairs and guarded lines.
- A `PowerShell` call is read with the backtick as its escape.
- A transcript's last line without a newline counts as skipped.
- A repair is a later command with the same program and subcommand, within 3, that succeeds with other text.
- A sequence is 3 to 6 commands between two prompts, seen twice without overlap; at most 20 are kept.
- Files are named relative to the Session's folder, else `<outside>`.
- A sub-agent's returned size is its hand-back message, else its last text. A refused call counts under `refused`, not as a run.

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

Decisions (61.2):
- The call is `claude -p --effort low` with `--tools ""`, `--strict-mcp-config`, `--setting-sources ""`, `--system-prompt-file`, an empty folder, thinking off and at most 600 output tokens. Without the low effort Haiku's thinking used up the limit.
- The account is the Session's own. One no longer in Settings is an error, and the queue passes that Session by. A first-account call drops a further account's `CLAUDE_CONFIG_DIR` and login variables that Kiln inherited.
- A path with spaces is scrubbed to its closing quote, else to the end of the line, a mark such as `:` or `&&`, or a file name with an extension that no more of the path follows. Losing text is preferred to leaking a name.
- Control characters in the model's words become spaces. Terminal escape sequences, real or written out, are removed before anything is scrubbed.
- `/home/<name>` and `/Users/<name>` count as a path after any punctuation and in an app's URL (`vscode://`), not after a `.` or a name, nor in a web URL.
- A line that gives a value to a name with `pwd` or `pass` in it is dropped, except `passed`, `bypass` and the like, and a bare `pass:` inside a sentence.
- The prompt is at most 50,000 bytes, under 20,000 tokens; lists of facts are cut first, then excerpts.
- Excerpts are the results of up to 6 failed calls and of the largest others, 400 characters each, without lines that look secret and without absolute paths.
- An answer outside the form is thrown away, but the Session counts as read and the call is recorded, so that it is not paid for again. A call that gave no answer records nothing and stops the queue.
- `retro run <session>` skips "used enough", "not read before" and the limit; it still needs the retro on and the Session ended.
- A conversation that several Sessions share is cut by time, each Session from its start to the next one's.
- A Ticket's difficulty is the mean of its Sessions', weighted by tokens used.
- Kiln does not start the queue by itself yet: `kiln retro run` does. Ghost Sessions are told apart once Session records say so (57.2).
