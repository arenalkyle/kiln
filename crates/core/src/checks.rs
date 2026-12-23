//! Recognising test, build and lint commands, and reading their result. The rule throughout: a
//! run is `Pass` only when its own exit or its printed counts prove it (docs/FORMATS.md,
//! "Proof of checks").

use std::time::Duration;

use time::OffsetDateTime;

use crate::shellcmd::{Op, Part, program};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CheckKind {
    Test,
    Build,
    Lint,
}

impl CheckKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Build => "build",
            Self::Lint => "lint",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "test" => Some(Self::Test),
            "build" => Some(Self::Build),
            "lint" => Some(Self::Lint),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
    Running,
    Stopped,
    /// It ran, the result was not seen.
    Unseen,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Running => "running",
            Self::Stopped => "stopped",
            Self::Unseen => "unseen",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub passed: u64,
    pub failed: u64,
    pub skipped: u64,
}

impl Counts {
    /// Passed plus failed; skipped tests did not run.
    pub fn total(self) -> u64 {
        self.passed.saturating_add(self.failed)
    }

    fn add(&mut self, other: Self) {
        self.passed = self.passed.saturating_add(other.passed);
        self.failed = self.failed.saturating_add(other.failed);
        self.skipped = self.skipped.saturating_add(other.skipped);
    }
}

/// One test, build or lint run of a Session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRun {
    pub started: OffsetDateTime,
    pub ended: Option<OffsetDateTime>,
    pub duration: Option<Duration>,
    pub command: String,
    pub kind: CheckKind,
    pub scope: String,
    pub outcome: Outcome,
    pub counts: Option<Counts>,
    /// Files edited in the repository since the run started (1 at least after a git command
    /// that changes the working tree).
    pub changed_after: u32,
    pub subagent: bool,
}

/// A `[[checks]]` entry of `.kiln/config.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckEntry {
    pub words: Vec<String>,
    pub kind: CheckKind,
}

/// Reads the `checks` key; the second value names the entries that were skipped.
pub fn entries_from(value: Option<&toml::Value>) -> (Vec<CheckEntry>, Vec<String>) {
    let (mut entries, mut skipped) = (Vec::new(), Vec::new());
    let Some(value) = value else {
        return (entries, skipped);
    };
    let Some(list) = value.as_array() else {
        skipped.push("checks: not a list of [[checks]] tables".to_owned());
        return (entries, skipped);
    };
    for (i, item) in list.iter().enumerate() {
        let text = |key: &str| item.get(key).and_then(toml::Value::as_str);
        let words: Vec<String> = text("match")
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        match (words.is_empty(), text("kind").and_then(CheckKind::parse)) {
            (false, Some(kind)) => entries.push(CheckEntry { words, kind }),
            (true, _) => skipped.push(format!("[[checks]] entry {}: no `match`", i + 1)),
            (false, None) => skipped.push(format!(
                "[[checks]] entry {} ({}): `kind` is not test, build or lint",
                i + 1,
                words.join(" ")
            )),
        }
    }
    (entries, skipped)
}

/// Which printed formats a command's output is read with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    CargoTest,
    Nextest,
    Cargo,
    Vitest,
    Jest,
    Pytest,
    Dotnet,
    DotnetBuild,
    /// A package script or a Workspace entry: any reader may apply.
    Script,
    /// Prints no counts Kiln reads.
    Other,
}

impl Tool {
    /// True when the counts arrive line by line, so an early part of the output can look like
    /// the whole.
    pub fn counts_in_pieces(self) -> bool {
        matches!(self, Self::CargoTest | Self::Dotnet | Self::Script)
    }

    fn compiles_cargo(self) -> bool {
        matches!(self, Self::CargoTest | Self::Nextest | Self::Cargo)
    }

    /// True when two checks would read each other's printed counts.
    pub fn shares_counts(self, other: Self) -> bool {
        let none = |t: Self| matches!(t, Self::Cargo | Self::DotnetBuild | Self::Other);
        !none(self)
            && !none(other)
            && (self == other || self == Self::Script || other == Self::Script)
    }
}

/// A recognised check command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recognised {
    pub kind: CheckKind,
    pub tool: Tool,
    /// The arguments after the words that named the check.
    pub args: Vec<String>,
}

/// Whether `words` (past wrappers) are a test, build or lint run.
pub fn recognise(words: &[String], entries: &[CheckEntry]) -> Option<Recognised> {
    let found = |kind, tool, used: usize| {
        let args = words.get(used..).unwrap_or_default().to_vec();
        let info = ["--help", "--version", "--list", "--no-run", "-h", "-V"];
        let asks = args
            .iter()
            .take_while(|a| *a != "--")
            .chain(args.iter().filter(|a| *a == "--list"))
            .any(|a| info.contains(&a.as_str()));
        let go = words.first().is_some_and(|w| program(w) == "go");
        (!asks && !runs_nothing(tool, go, &args)).then_some(Recognised { kind, tool, args })
    };
    for entry in entries {
        if words.len() >= entry.words.len() && words[..entry.words.len()] == entry.words[..] {
            return found(entry.kind, Tool::Script, entry.words.len());
        }
    }
    let name = program(words.first()?);
    let word = |i: usize| words.get(i).map(String::as_str).unwrap_or_default();
    match name.as_str() {
        "cargo" => {
            let mut i = 1;
            while word(i).starts_with('+') || word(i).starts_with('-') {
                i += if matches!(word(i), "--color" | "--config" | "-Z" | "-C") {
                    2
                } else {
                    1
                };
            }
            match word(i) {
                "test" | "t" => found(CheckKind::Test, Tool::CargoTest, i + 1),
                "nextest" if matches!(word(i + 1), "run" | "r") => {
                    found(CheckKind::Test, Tool::Nextest, i + 2)
                }
                "build" | "b" | "check" | "c" => found(CheckKind::Build, Tool::Cargo, i + 1),
                "clippy" => found(CheckKind::Lint, Tool::Cargo, i + 1),
                "fmt" if words.iter().any(|w| w == "--check") => {
                    found(CheckKind::Lint, Tool::Other, i + 1)
                }
                _ => None,
            }
        }
        "npm" | "pnpm" | "yarn" => {
            let mut i = 1;
            let mut narrowed = Vec::new();
            while word(i).starts_with('-') {
                let value = word(i + 1).to_owned();
                match word(i) {
                    "--prefix" | "-C" | "--dir" => {
                        narrowed.push("--manifest-path".to_owned());
                        narrowed.push(format!("{value}/package.json"));
                        i += 2;
                    }
                    "--filter" | "-F" | "-w" | "--workspace" => {
                        narrowed.push("--filter".to_owned());
                        narrowed.push(value);
                        i += 2;
                    }
                    _ => i += 1,
                }
            }
            if name == "pnpm" && word(i) == "exec" {
                return runner(words, i + 1);
            }
            let (script, used) = if matches!(word(i), "run" | "run-script") {
                (word(i + 1), i + 2)
            } else if word(i).starts_with("lint")
                || (word(i).starts_with("test") && word(i) != "test")
            {
                return None;
            } else {
                (word(i), i + 1)
            };
            let kind = if script.starts_with("test") {
                CheckKind::Test
            } else if script.starts_with("build") {
                CheckKind::Build
            } else if script.starts_with("lint") {
                CheckKind::Lint
            } else {
                return None;
            };
            found(kind, Tool::Script, used).map(|mut check| {
                check.args.splice(0..0, narrowed);
                check
            })
        }
        "npx" => {
            let mut i = 1;
            while word(i).starts_with('-') {
                i += 1;
            }
            runner(words, i)
        }
        "vitest" | "jest" | "tsc" | "eslint" => runner(words, 0),
        "pytest" => found(CheckKind::Test, Tool::Pytest, 1),
        "python" | "python3" | "py" => {
            let at = words.iter().position(|w| w == "-m")?;
            (word(at + 1) == "pytest")
                .then(|| found(CheckKind::Test, Tool::Pytest, at + 2))
                .flatten()
        }
        "go" => match word(1) {
            "test" => found(CheckKind::Test, Tool::Other, 2),
            "build" => found(CheckKind::Build, Tool::Other, 2),
            "vet" => found(CheckKind::Lint, Tool::Other, 2),
            _ => None,
        },
        "dotnet" => match word(1) {
            "test" => found(CheckKind::Test, Tool::Dotnet, 2),
            "build" => found(CheckKind::Build, Tool::DotnetBuild, 2),
            _ => None,
        },
        "ruff" if word(1) == "check" => found(CheckKind::Lint, Tool::Other, 2),
        _ => None,
    }
}

/// True for the options that list, configure or compile without running the check.
fn runs_nothing(tool: Tool, go: bool, args: &[String]) -> bool {
    args.iter().any(|arg| {
        let flag = arg.split_once('=').map_or(arg.as_str(), |(f, _)| f);
        let pytest = matches!(
            flag,
            "--collect-only"
                | "--collectonly"
                | "--co"
                | "--fixtures"
                | "--markers"
                | "--setup-plan"
        );
        let node = matches!(
            flag,
            "--showConfig" | "--clearCache" | "--listTests" | "--init" | "--print-config"
        );
        match tool {
            Tool::Pytest => pytest,
            Tool::Vitest | Tool::Jest => node,
            Tool::Script => pytest || node,
            Tool::Dotnet => matches!(flag, "--list-tests" | "-t"),
            Tool::Other if go => matches!(flag, "-c" | "-list"),
            Tool::Other => node,
            Tool::CargoTest | Tool::Nextest | Tool::Cargo | Tool::DotnetBuild => false,
        }
    })
}

/// `vitest`, `jest`, `tsc` or `eslint` at `words[at]`.
fn runner(words: &[String], at: usize) -> Option<Recognised> {
    let (kind, tool) = match program(words.get(at)?).as_str() {
        "vitest" => (CheckKind::Test, Tool::Vitest),
        "jest" => (CheckKind::Test, Tool::Jest),
        "tsc" => (CheckKind::Build, Tool::Other),
        "eslint" => (CheckKind::Lint, Tool::Other),
        _ => return None,
    };
    let mut args = words[at + 1..].to_vec();
    if args
        .iter()
        .any(|a| matches!(a.as_str(), "--help" | "--version" | "--list"))
        || runs_nothing(tool, false, &args)
        || (tool == Tool::Vitest && args.first().is_some_and(|a| a == "list"))
    {
        return None;
    }
    if tool == Tool::Vitest && args.first().is_some_and(|a| a == "run") {
        args.remove(0);
    }
    Some(Recognised { kind, tool, args })
}

/// What a check looked at: `repo/*`, `repo/path`, `repo: package` or `repo: "filter"`. `below`
/// is the command's folder inside the repository (empty at its root).
pub fn scope(repo: &str, below: &str, check: &Recognised) -> String {
    let cargo = check.tool.compiles_cargo();
    let (mut packages, mut filters, mut paths) = (Vec::new(), Vec::new(), Vec::new());
    let mut whole = false;
    let mut args = check.args.iter().map(String::as_str);
    let mut after_dashes = false;
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with('-') => (f, Some(v)),
            _ => (arg, None),
        };
        let mut value = || {
            inline
                .or_else(|| args.next())
                .unwrap_or_default()
                .to_owned()
        };
        match flag {
            "--" => after_dashes = true,
            "-p" | "--package" if cargo => packages.push(value()),
            "--workspace" | "--all" if cargo => whole = true,
            "--lib" | "--bins" | "--doc" | "--tests" | "--examples" if cargo => {
                filters.push(flag.to_owned());
            }
            "--test" | "--bin" | "--example" if cargo => {
                filters.push(format!("{flag} {}", value()));
            }
            "--manifest-path" => {
                let path = value().replace('\\', "/");
                if let Some((folder, _)) = path.rsplit_once('/') {
                    paths.push(folder.to_owned());
                }
            }
            "-k" | "-t" | "-run" | "--testNamePattern" | "--filter" | "-E" | "--filter-expr" => {
                filters.push(value());
            }
            "-j" | "--jobs" | "--features" | "-F" | "--target" | "--target-dir" | "--profile"
            | "--color" | "--exclude" | "--message-format" | "--test-threads" | "--config"
            | "--reporter" | "-c" | "-m" | "-o" | "-n" | "--maxfail" | "--dir" | "--root"
            | "--rootDir" => {
                value();
            }
            f if f.starts_with('-') => {}
            _ if arg == "./..." || arg == "." => {}
            _ => {
                let path = arg.replace('\\', "/");
                let written_as_path = path.contains('/') || path.contains('.');
                let path = path.strip_prefix("./").unwrap_or(&path);
                let path = path.strip_suffix("/...").unwrap_or(path);
                if (!cargo || (check.tool == Tool::Script && !after_dashes)) && written_as_path {
                    paths.push(path.to_owned());
                } else {
                    filters.push(path.to_owned());
                }
            }
        }
    }
    let here = if below.is_empty() || whole {
        repo.to_owned()
    } else {
        format!("{repo}/{below}")
    };
    let quoted = filters
        .iter()
        .map(|f| format!("\"{f}\""))
        .collect::<Vec<_>>()
        .join(" ");
    let named = [packages.join(" "), quoted]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !named.is_empty() {
        format!("{here}: {named}")
    } else if !paths.is_empty() {
        format!("{here}/{}", paths.join(" "))
    } else {
        format!("{here}/*")
    }
}

/// Removes ANSI escape sequences.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => {
                if chars.next() == Some('[') {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
            }
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// The number written right before `word`, as in `3 passed` or `Passed: 3`.
fn before(line: &str, word: &str) -> Option<u64> {
    let words: Vec<&str> = line
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '|' | '(' | ')' | '='))
        .filter(|w| !w.is_empty())
        .collect();
    words
        .windows(2)
        .find(|w| w[1].trim_end_matches(['.', ':']) == word)
        .and_then(|w| w[0].parse().ok())
}

fn after(line: &str, label: &str) -> Option<u64> {
    let rest = line.split_once(label)?.1.trim_start();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn counts_of(line: &str) -> Counts {
    let n = |word| before(line, word).unwrap_or(0);
    Counts {
        passed: n("passed"),
        failed: n("failed"),
        skipped: n("skipped").saturating_add(n("ignored")),
    }
}

/// The counts on one line in `tool`'s format.
fn line_counts(tool: Tool, line: &str) -> Option<Counts> {
    let t = line.trim();
    let paren = || {
        let n = |label: &str| after(t, label);
        Some(Counts {
            passed: n("PASS (")?,
            failed: n("FAIL (")?,
            skipped: n("skipped (").unwrap_or(0),
        })
    };
    match tool {
        Tool::CargoTest => ((t.starts_with("test result: ") && t.contains(" passed;"))
            || (t.starts_with("cargo test: ") && t.contains(" passed")))
        .then(|| counts_of(t)),
        Tool::Nextest => {
            let summary = t.starts_with("Summary [") && t.contains(" run:");
            let rtk = t.starts_with("cargo nextest: ") && t.contains(" passed");
            (summary || rtk).then(|| {
                let mut c = counts_of(t);
                c.failed = c
                    .failed
                    .saturating_add(before(t, "timed").unwrap_or(0))
                    .saturating_add(before(t, "exec").unwrap_or(0));
                c
            })
        }
        Tool::Vitest => {
            if t.starts_with("Tests ") && (t.ends_with(')') || t == "Tests  no tests") {
                Some(counts_of(t))
            } else if t.starts_with("PASS (") {
                paren()
            } else {
                None
            }
        }
        Tool::Jest => {
            if t.starts_with("Tests:") && t.ends_with("total") {
                Some(counts_of(t))
            } else if t.starts_with("PASS (") {
                paren()
            } else {
                None
            }
        }
        Tool::Pytest => {
            let rtk = t.starts_with("Pytest: ");
            if rtk && t.contains("No tests collected") {
                return Some(Counts::default());
            }
            let timed = t
                .rsplit_once(" in ")
                .is_some_and(|(_, d)| d.starts_with(|c: char| c.is_ascii_digit()));
            let words = [
                "passed",
                "failed",
                "skipped",
                "error",
                "errors",
                "deselected",
            ];
            let counted = words.iter().any(|w| before(t, w).is_some());
            if rtk || (timed && (counted || t.contains("no tests ran"))) {
                let mut c = counts_of(t);
                c.failed = c
                    .failed
                    .saturating_add(before(t, "error").unwrap_or(0))
                    .saturating_add(before(t, "errors").unwrap_or(0));
                Some(c)
            } else {
                None
            }
        }
        Tool::Dotnet => {
            if (t.starts_with("Passed!") || t.starts_with("Failed!")) && t.contains("Total:") {
                let n = |label| after(t, label).unwrap_or(0);
                Some(Counts {
                    passed: n("Passed:"),
                    failed: n("Failed:"),
                    skipped: n("Skipped:"),
                })
            } else if t.starts_with("ok dotnet test: ") {
                Some(Counts {
                    passed: before(t, "tests")?,
                    ..Counts::default()
                })
            } else {
                t.starts_with("fail dotnet test: ").then(|| counts_of(t))
            }
        }
        Tool::Cargo | Tool::DotnetBuild | Tool::Script | Tool::Other => None,
    }
}

const READERS: [Tool; 6] = [
    Tool::Nextest,
    Tool::Vitest,
    Tool::Jest,
    Tool::Pytest,
    Tool::Dotnet,
    Tool::CargoTest,
];

/// The counts printed in `output` (all matching lines added up).
pub fn counts(tool: Tool, output: &str) -> Option<Counts> {
    if tool == Tool::Script {
        return READERS.iter().find_map(|t| counts(*t, output));
    }
    let mut total: Option<Counts> = None;
    for line in output.lines() {
        if let Some(c) = line_counts(tool, line) {
            total.get_or_insert_with(Counts::default).add(c);
        }
    }
    total
}

/// A printed failure of this tool's own tests (not of a compile step).
pub fn printed_test_failure(tool: Tool, output: &str) -> bool {
    if tool == Tool::Script {
        return READERS.iter().any(|t| printed_test_failure(*t, output));
    }
    if counts(tool, output).is_some_and(|c| c.failed > 0) {
        return true;
    }
    output.lines().map(str::trim).any(|t| {
        let suites = |label| t.starts_with(label) && before(t, "failed").is_some_and(|n| n > 0);
        match tool {
            Tool::CargoTest => {
                t.starts_with("test result: FAILED") || t.starts_with("error: test failed")
            }
            Tool::Nextest => t.starts_with("error: test run failed"),
            Tool::Vitest => suites("Test Files "),
            Tool::Jest => suites("Test Suites:"),
            Tool::Pytest => t.starts_with("FAILED ") && t.contains("::"),
            Tool::Dotnet => t.starts_with("Failed!") || t.starts_with("fail dotnet test"),
            Tool::Script | Tool::Cargo | Tool::DotnetBuild | Tool::Other => false,
        }
    })
}

fn rtk_errors(line: &str) -> bool {
    line.starts_with("cargo ") && (before(line, "errors").is_some_and(|n| n > 0))
}

/// A printed compile failure.
pub fn printed_compile_failure(tool: Tool, output: &str) -> bool {
    output.lines().map(str::trim).any(|t| match tool {
        Tool::CargoTest | Tool::Nextest | Tool::Cargo => {
            t.starts_with("error: could not compile") || rtk_errors(t)
        }
        Tool::Dotnet | Tool::DotnetBuild => t == "Build FAILED.",
        Tool::Script => t.starts_with("error: could not compile"),
        _ => false,
    })
}

/// Any line that looks like an error, which keeps counts from proving a pass.
pub fn error_line(output: &str) -> bool {
    output.lines().map(str::trim).any(|t| {
        t.starts_with("error:")
            || t.starts_with("error[")
            || t.starts_with("Error:")
            || t.starts_with("ERROR ")
            || t.starts_with("FAIL ")
            || t.contains(": error ")
            || t.contains("Unhandled Error")
            || t.contains("Interrupted:")
            || (t.starts_with("Errors ") && t.contains("error"))
            || rtk_errors(t)
    })
}

/// How the exit status of a whole command relates to one check in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Success,
    Failure,
    /// Another command decided it, or it was not seen.
    NotOwn,
}

/// The exit of `parts[at]` given that the whole command succeeded or failed. `only` says it is
/// the only check in the command.
pub fn exit_of(parts: &[Part], at: usize, succeeded: bool, only: bool) -> Exit {
    if parts.get(at).is_none_or(|p| p.negated) {
        return Exit::NotOwn;
    }
    let after = || parts[at..].iter().filter_map(|p| p.next);
    if succeeded {
        let skipped = parts[..at].iter().any(|p| p.next == Some(Op::Or));
        let lenient = at + 1 < parts.len()
            && parts.last().and_then(|p| p.words.first()).is_some_and(|w| {
                let name = program(w);
                ["grep", "rg", "find", "diff", "test", "[", "findstr"].contains(&name.as_str())
            });
        if !skipped && !lenient && after().all(|op| op == Op::And) {
            return Exit::Success;
        }
    } else if only
        && at + 1 == parts.len()
        && after().all(|op| !matches!(op, Op::Pipe | Op::Background))
    {
        return Exit::Failure;
    }
    Exit::NotOwn
}

/// Whether the output still shows enough of `parts[at]` to prove a pass: not sent to a file or
/// the background, and piped only through commands that cannot hide a failure.
pub fn output_shows(parts: &[Part], at: usize, tool: Tool) -> bool {
    let Some(part) = parts.get(at) else {
        return false;
    };
    if part.redirected || part.next == Some(Op::Background) {
        return false;
    }
    let pieces = tool.counts_in_pieces();
    if pieces && (part.timed || part.stderr_lost) {
        return false;
    }
    let mut i = at;
    while parts.get(i).and_then(|p| p.next) == Some(Op::Pipe) {
        i += 1;
        let Some(filter) = parts.get(i) else {
            return false;
        };
        if filter.redirected || part.words.iter().any(|w| w == "--no-fail-fast") {
            return false;
        }
        if !keeps_failures(&filter.words, pieces && part.merged) {
            return false;
        }
    }
    true
}

/// Whether a filter lets every sign of failure through. `errors_piped` says a crash message of
/// a run that prints its counts in pieces would have to pass it too.
fn keeps_failures(words: &[String], errors_piped: bool) -> bool {
    let Some(first) = words.first() else {
        return false;
    };
    let args = &words[1..];
    match program(first).as_str() {
        "cat" | "tee" | "tail" | "out-string" | "out-host" => true,
        "select-object" | "select" => args.iter().any(|a| a.eq_ignore_ascii_case("-last")),
        "grep" | "rg" | "egrep" | "select-string" => {
            let hides = args.iter().any(|a| {
                (a.starts_with('-') && !a.starts_with("--") && a.contains(['v', 'm', 'q']))
                    || a.eq_ignore_ascii_case("-notmatch")
            });
            !hides
                && (!errors_piped || args.iter().any(|a| a.contains("error")))
                && args.iter().any(|a| {
                    a.contains("test result") && !a.contains("ok")
                        || a.starts_with("Summary")
                        || a.starts_with("Tests")
                })
        }
        _ => false,
    }
}

/// What the output of one check showed.
#[derive(Debug, Clone, Copy)]
pub struct Evidence {
    pub exit: Exit,
    pub interrupted: bool,
    /// Printed counts that belong to this check alone.
    pub counts: Option<Counts>,
    pub printed_failure: bool,
    /// The output is complete enough, and free enough of errors, for counts to prove a pass.
    pub counts_prove: bool,
}

pub fn judge(e: Evidence) -> Outcome {
    if e.printed_failure || e.counts.is_some_and(|c| c.failed > 0) || e.exit == Exit::Failure {
        Outcome::Fail
    } else if e.interrupted {
        Outcome::Stopped
    } else if e.exit == Exit::Success || (e.counts.is_some() && e.counts_prove) {
        Outcome::Pass
    } else {
        Outcome::Unseen
    }
}

#[cfg(test)]
mod tests;
