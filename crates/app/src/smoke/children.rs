use super::*;

/// Child process for the multi-window smoke (`kiln-desktop --smoke-stream`): prints a marker
/// and 400 lines, waits for Enter, then streams 12000 more lines and stays alive until killed.
pub fn stream_child() -> ! {
    use std::io::{BufRead, Write};
    let out = std::io::stdout();
    let mut out = out.lock();
    let _ = writeln!(out, "kiln-smoke-marker");
    for i in 0..400 {
        let _ = writeln!(out, "stream {i}");
    }
    let _ = out.flush();
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    for i in 400..12_400 {
        let _ = writeln!(out, "stream {i}");
        if i % 200 == 0 {
            let _ = out.flush();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let _ = writeln!(out, "stream done");
    let _ = out.flush();
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Child process for the Session smoke (`kiln-desktop --smoke-agent [other-ticket] [--smoke-hold]`): a fake agent
/// that runs the real `kiln-hook` with Claude Code style payloads, under the env Kiln set. In a
/// Ticket Session (`KILN_TICKET`) it checks that the hook printed the Primer at `SessionStart`
/// (exit code 3 when it did not) and then prompts about `other-ticket`.
///
/// At `let edit = || -> std::io::Result<()>`: Like an agent working in its checkout: change a
/// tracked file and create a new one.
///
/// At `let edit = || -> std::io::Result<()>`: Like an agent that reads a.txt, edits b.txt, writes a
/// new c.txt and searches.
///
/// At `std::thread::sleep(Duration::from_secs(25));`: Stay alive (Session running) until Kiln
/// closes the terminal.
///
/// At `code = 4;`: only SessionStart may print
pub fn agent_child() -> ! {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let hook = default_hook_path().unwrap_or_else(|e| fail(&e.to_string()));
    let args: Vec<String> = std::env::args().collect();
    let other = args
        .iter()
        .position(|a| a == "--smoke-agent")
        .and_then(|i| args.get(i + 1))
        .filter(|a| !a.starts_with("--"))
        .cloned();
    let hold = args.iter().any(|a| a == "--smoke-hold");
    let stay = args.iter().position(|a| a == "--smoke-stay").and_then(|i| {
        let scenario = args.get(i + 1)?.parse::<u32>().ok()?;
        Some((scenario, args.get(i + 2)?.clone()))
    });
    if let Some(dir) = args
        .iter()
        .position(|a| a == "--smoke-ticker")
        .and_then(|i| args.get(i + 1))
    {
        ticker_agent(&hook, Path::new(dir));
    }
    if let Some(dir) = args
        .iter()
        .position(|a| a == "--smoke-echo")
        .and_then(|i| args.get(i + 1))
    {
        echo_agent(&hook, Path::new(dir));
    }
    if args.iter().any(|a| a == "--smoke-edit") {
        let edit = || -> std::io::Result<()> {
            let mut f = fs::OpenOptions::new().append(true).open("tracked.txt")?;
            f.write_all(b"edited by the agent\n")?;
            fs::write("created.txt", "new file\n")
        };
        if let Err(e) = edit() {
            fail(&format!("fake agent cannot edit files: {e}"));
        }
    }
    let tools = args.iter().any(|a| a == "--smoke-tools");
    let result = args.iter().any(|a| a == "--smoke-result");
    let work_dir = std::env::current_dir().unwrap_or_default();
    if tools {
        let edit = || -> std::io::Result<()> {
            let mut f = fs::OpenOptions::new().append(true).open("b.txt")?;
            f.write_all(b"edited by tool\n")?;
            fs::write("c.txt", "brand new\n")
        };
        if let Err(e) = edit() {
            fail(&format!("fake agent cannot use its tools: {e}"));
        }
    }
    let ticket = std::env::var("KILN_TICKET").ok();
    let base = r#""session_id":"smoke-agent","transcript_path":"/t.jsonl","cwd":"/w""#;
    let prompt = match &other {
        Some(id) => format!("also do {id}"),
        None => "fix UX-12".to_owned(),
    };
    let mut payloads = vec![
        format!(r#"{{{base},"hook_event_name":"SessionStart","source":"startup"}}"#),
        format!(r#"{{{base},"hook_event_name":"UserPromptSubmit","prompt":"{prompt}"}}"#),
    ];
    if tools {
        let quoted = |name: &str| {
            let p = work_dir.join(name).to_string_lossy().into_owned();
            format!("\"{}\"", p.replace('\\', "\\\\").replace('"', "\\\""))
        };
        let mut call = |tool: &str, input: String, response: &str| {
            for event in ["PreToolUse", "PostToolUse"] {
                let extra = if event == "PostToolUse" {
                    format!(r#","tool_response":{response}"#)
                } else {
                    String::new()
                };
                payloads.push(format!(
                    r#"{{{base},"hook_event_name":"{event}","tool_name":"{tool}","tool_input":{input}{extra}}}"#
                ));
            }
        };
        call(
            "Read",
            format!(r#"{{"file_path":{}}}"#, quoted("a.txt")),
            r#"{"type":"text"}"#,
        );
        call(
            "Edit",
            format!(r#"{{"file_path":{}}}"#, quoted("b.txt")),
            "{}",
        );
        call(
            "Write",
            format!(
                r#"{{"file_path":{},"content":"brand new"}}"#,
                quoted("c.txt")
            ),
            r#"{"type":"create"}"#,
        );
        call("Grep", r#"{"pattern":"needle"}"#.to_owned(), "{}");
    }
    if result {
        payloads.push(format!(
            r#"{{{base},"hook_event_name":"Stop","last_assistant_message":"{SMOKE_RESULT}"}}"#
        ));
    } else {
        payloads.push(format!(r#"{{{base},"hook_event_name":"Stop"}}"#));
    }
    if stay.is_none() {
        payloads.push(format!(
            r#"{{{base},"hook_event_name":"SessionEnd","reason":"other"}}"#
        ));
    }
    let mut code = 0;
    for (n, payload) in payloads.iter().enumerate() {
        if hold && n > 0 {
            std::thread::sleep(Duration::from_secs(25));
            std::process::exit(code);
        }
        let mut child = Command::new(&hook)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| fail(&format!("cannot run kiln-hook: {e}")));
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(payload.as_bytes());
        }
        let out = child
            .wait_with_output()
            .map(|o| o.stdout)
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&out);
        if n == 0
            && let Some(id) = &ticket
            && !(text.contains("additionalContext") && text.contains(id.as_str()))
        {
            code = 3;
        }
        if n > 0 && !text.is_empty() {
            code = 4;
        }
    }
    if let Some((scenario, marker)) = stay
        && code == 0
    {
        fs::write(marker, "").unwrap_or_else(|e| fail(&e.to_string()));
        let started = std::time::Instant::now();
        while kiln_core::proc::is_alive(scenario) && started.elapsed() < SCENARIO_TIMEOUT {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    std::process::exit(code);
}

/// Runs the real `kiln-hook` with `payload` on stdin.
pub(super) fn run_hook(hook: &Path, payload: &str) {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(hook)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| fail(&format!("cannot run kiln-hook: {e}")));
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload.as_bytes());
    }
    let _ = child.wait_with_output();
}

/// A Claude Code transcript line of an assistant message (`usage` is the JSON inside).
pub(super) fn transcript_line(ts: &str, id: &str, usage: &str) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"{ts}","requestId":"req_{id}","message":{{"id":"{id}","role":"assistant","usage":{{{usage}}}}}}}"#
    )
}

/// The fake agent of the Ticker step (`--smoke-ticker <dir>`): writes a transcript with two
/// assistant messages (one of them twice), asks for permission to run `ls` (a `PreToolUse` and a
/// permission `Notification`), waits for `<dir>/proceed`, completes the call, then stays alive.
pub(super) fn ticker_agent(hook: &Path, dir: &Path) -> ! {
    let transcript = dir.join("transcript.jsonl");
    let ts = kiln_core::events::format_ts(kiln_core::time::OffsetDateTime::now_utc());
    let m1 = transcript_line(
        &ts,
        "msg_1",
        r#""input_tokens":100,"output_tokens":20,"cache_read_input_tokens":1000"#,
    );
    let m2 = transcript_line(&ts, "msg_2", r#""input_tokens":50,"output_tokens":30"#);
    if let Err(e) = fs::write(&transcript, format!("{m1}\n{m1}\n{m2}\n")) {
        fail(&format!("fake agent cannot write its transcript: {e}"));
    }
    let path = transcript
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let base = format!(r#""session_id":"smoke-agent","transcript_path":"{path}","cwd":"/w""#);
    let tool = r#""tool_name":"Bash","tool_input":{"command":"ls"}"#;
    run_hook(
        hook,
        &format!(r#"{{{base},"hook_event_name":"SessionStart","source":"startup"}}"#),
    );
    run_hook(
        hook,
        &format!(r#"{{{base},"hook_event_name":"PreToolUse",{tool}}}"#),
    );
    run_hook(
        hook,
        &format!(
            r#"{{{base},"hook_event_name":"Notification","message":"Claude needs your permission to use Bash","notification_type":"permission_prompt"}}"#
        ),
    );
    for _ in 0..250 {
        if dir.join("proceed").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    run_hook(
        hook,
        &format!(
            r#"{{{base},"hook_event_name":"PostToolUse",{tool},"tool_response":{{"stdout":"a.txt"}}}}"#
        ),
    );
    std::thread::sleep(Duration::from_secs(25));
    std::process::exit(0);
}

/// The fake agent of the accept step (`--smoke-echo <dir>`): idle after `SessionStart` and `Stop`,
/// bracketed paste enabled, everything typed into it appended to `<dir>/received.txt` (and answered
/// with `UserPromptSubmit` + `Stop`, like an agent that took a prompt). `<dir>/prompt` makes it ask
/// for permission, `<dir>/proceed` completes the call, `<dir>/quit` ends the Session.
pub(super) fn echo_agent(hook: &Path, dir: &Path) -> ! {
    use std::io::{Read, Write};
    let fire = |hook: &Path, name: &str, extra: &str| {
        let base = r#""session_id":"smoke-echo","transcript_path":"/t.jsonl","cwd":"/w""#;
        run_hook(
            hook,
            &format!(r#"{{{base},"hook_event_name":"{name}"{extra}}}"#),
        );
    };
    let tool = r#","tool_name":"Bash","tool_input":{"command":"ls"}"#;
    fire(hook, "SessionStart", r#","source":"startup""#);
    fire(hook, "Stop", "");
    print!("\x1b[?2004h");
    let _ = std::io::stdout().flush();
    let (reader_hook, received) = (hook.to_path_buf(), dir.join("received.txt"));
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut stdin = std::io::stdin();
        while let Ok(n) = stdin.read(&mut buf) {
            if n == 0 {
                break;
            }
            if let Ok(mut f) = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&received)
            {
                let _ = f.write_all(&buf[..n]);
            }
            let base = r#""session_id":"smoke-echo","transcript_path":"/t.jsonl","cwd":"/w""#;
            for payload in [
                format!(r#"{{{base},"hook_event_name":"UserPromptSubmit","prompt":"input"}}"#),
                format!(r#"{{{base},"hook_event_name":"Stop"}}"#),
            ] {
                run_hook(&reader_hook, &payload);
            }
        }
    });
    let (mut asked, mut proceeded) = (false, false);
    for _ in 0..1200 {
        if dir.join("quit").exists() {
            fire(hook, "SessionEnd", r#","reason":"other""#);
            std::process::exit(0);
        }
        if !asked && dir.join("prompt").exists() {
            asked = true;
            fire(hook, "PreToolUse", tool);
            fire(
                hook,
                "Notification",
                r#","message":"Claude needs your permission to use Bash","notification_type":"permission_prompt""#,
            );
        }
        if asked && !proceeded && dir.join("proceed").exists() {
            proceeded = true;
            fire(
                hook,
                "PostToolUse",
                &format!(r#"{tool},"tool_response":{{"stdout":"a.txt"}}"#),
            );
            fire(hook, "Stop", "");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    std::process::exit(0);
}
