//! A stand-in reviewer for tests and the GUI smoke run: it mimics the output format of each real
//! CLI (as documented, see `docs/FORMATS.md`) and answers with canned findings. Reachable as
//! `kiln-desktop --smoke-reviewer <codex|copilot> [--canned two|none|invalid|slow|tree|fail] [...]`, so a
//! Settings `reviewer_command` override can point at it.

use std::io::{Read, Write};

use serde_json::{Value, json};

/// The canned answers.
pub fn canned(kind: &str) -> String {
    match kind {
        "none" => json!({"version":1,"summary":"The change is sound.","findings":[]}).to_string(),
        "invalid" => "I looked at the change but could not produce the JSON you asked for.".into(),
        _ => json!({
            "version": 1,
            "summary": "Two problems in the changed code.",
            "findings": [
                {"id":"f1","severity":"high","file":"src/lib.rs","line":3,
                 "title":"Unchecked index can panic","detail":"`items[idx]` panics when idx is past the end.",
                 "suggestion":"Use `items.get(idx)` and return an error."},
                {"id":"f2","severity":"low","file":"src/main.rs","line":null,
                 "title":"Result of write is ignored","detail":"A failed write is silently lost.",
                 "suggestion":null}
            ]
        })
        .to_string(),
    }
}

/// What the fake Codex prints on stdout with `--json`: JSONL events ending in the final message.
pub fn codex_stdout(message: &str) -> String {
    let events: Vec<Value> = vec![
        json!({"type":"thread.started","thread_id":"0199a213-81c0-7800-8aa1-bbab2a035a53"}),
        json!({"type":"turn.started"}),
        json!({"type":"item.completed","item":{"id":"item_0","type":"reasoning","text":"Reading the diff"}}),
        json!({"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":message}}),
        json!({"type":"turn.completed","usage":{"input_tokens":100,"cached_input_tokens":0,"output_tokens":50}}),
    ];
    events
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// What the fake Copilot prints with `-s`: the answer text only, here in a code fence.
pub fn copilot_stdout(message: &str) -> String {
    if message.trim_start().starts_with('{') {
        format!("Here is my review.\n\n```json\n{message}\n```\n")
    } else {
        format!("{message}\n")
    }
}

/// `--flag value`, or `key=value` where `key` is the flag without dashes (the test harness cannot
/// pass unknown flags, so tests use the second form).
fn flag_value(args: &[String], flag: &str) -> Option<String> {
    if let Some(i) = args.iter().position(|a| a == flag) {
        return args.get(i + 1).cloned();
    }
    let key = format!("{}=", flag.trim_start_matches('-'));
    args.iter()
        .find_map(|a| a.strip_prefix(&key).map(str::to_owned))
}

/// Runs the fake. `args` are the arguments after the program name (and after `--smoke-reviewer`):
/// the format first, then flags. Returns the exit code.
///
/// At `let argv: Vec<String> = …`: Starts a grandchild (this same command, `slow`) and records its
/// PID in `pidfile=`.
pub fn run(args: &[String]) -> i32 {
    let Some(kind) = args.first().map(String::as_str) else {
        eprintln!(
            "usage: --smoke-reviewer <codex|copilot> [--canned two|none|invalid|slow|tree|fail]"
        );
        return 2;
    };
    let mut prompt = String::new();
    let _ = std::io::stdin().read_to_string(&mut prompt);
    let canned_kind = flag_value(args, "--canned").unwrap_or_else(|| "two".into());
    if canned_kind == "fail" {
        eprintln!("the reviewer failed: not logged in");
        return 3;
    }
    if canned_kind == "tree" {
        let argv: Vec<String> = std::env::args().skip(1).collect();
        let argv: Vec<String> = argv
            .iter()
            .map(|a| a.replace("canned=tree", "canned=slow"))
            .collect();
        if let (Ok(exe), Some(file)) = (std::env::current_exe(), flag_value(args, "pidfile")) {
            let child = std::process::Command::new(exe)
                .args(&argv)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            if let Ok(c) = child {
                let _ = std::fs::write(file, c.id().to_string());
            }
        }
    }
    if canned_kind == "slow" || canned_kind == "tree" {
        std::thread::sleep(std::time::Duration::from_secs(120));
    }
    let message = canned(&canned_kind);
    let stdout = match kind {
        "codex" => codex_stdout(&message),
        "copilot" => copilot_stdout(&message),
        other => {
            eprintln!("unknown reviewer format {other:?}");
            return 2;
        }
    };
    if kind == "codex"
        && let Some(path) =
            flag_value(args, "--output-last-message").or_else(|| flag_value(args, "out"))
    {
        let _ = std::fs::write(path, &message);
    }
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(stdout.as_bytes());
    let _ = out.flush();
    0
}
