use std::fmt::Write as _;

use serde_json::{Value, json};

use super::*;
use crate::events::parse_line;

const MAIN: &[u8] = include_bytes!("fixtures/main.jsonl");
const SUB: &[u8] = include_bytes!("fixtures/sub.jsonl");
const EVENTS: &str = include_str!("fixtures/events.jsonl");

fn log() -> Vec<Record> {
    EVENTS.lines().map(|l| parse_line(l).unwrap()).collect()
}

fn session() -> Facts {
    facts(MAIN, &[("agent-1", SUB)], &log())
}

fn line(kind: &str, sec: u32, message: &Value) -> String {
    let ts = format!("2026-01-05T10:{:02}:{:02}Z", sec / 60, sec % 60);
    format!(
        "{}\n",
        json!({"type": kind, "timestamp": ts, "cwd": "/work/shop", "message": message})
    )
}

/// A transcript that runs `commands` one after another; `true` means it failed.
fn ran(commands: &[(&str, bool)]) -> String {
    ran_in("Bash", commands)
}

fn ran_in(tool: &str, commands: &[(&str, bool)]) -> String {
    let mut out = String::new();
    for (i, (command, failed)) in commands.iter().enumerate() {
        let id = format!("t{i}");
        out += &line(
            "assistant",
            i as u32,
            &json!({"id": id, "role": "assistant", "content":
                [{"type": "tool_use", "id": id, "name": tool, "input": {"command": command}}]}),
        );
        out += &line(
            "user",
            i as u32,
            &json!({"role": "user", "content":
                [{"type": "tool_result", "tool_use_id": id, "content": "out", "is_error": failed}]}),
        );
    }
    out
}

fn run_facts(commands: &[(&str, bool)]) -> Facts {
    facts(ran(commands).as_bytes(), &[], &[])
}

#[test]
fn tokens_and_cost_by_model_agent_and_stage() {
    let f = session();
    let rows: Vec<_> = f
        .usage
        .iter()
        .map(|r| (r.model.as_str(), r.agent, r.stage.as_deref()))
        .collect();
    assert_eq!(
        rows,
        [
            ("claude-haiku-5-5", Role::Sub, None),
            ("claude-haiku-5-5", Role::Sub, Some("implementing")),
            ("claude-sonnet-5-6", Role::Main, None),
            ("claude-sonnet-5-6", Role::Main, Some("implementing")),
        ]
    );
    let before = &f.usage[2];
    assert_eq!(
        before.tokens,
        TokenCounts {
            input: 25,
            cache_write: 2200,
            cache_read: 6300,
            output: 240
        }
    );
    assert_eq!(before.cost_micros, Some(8580));
}

#[test]
fn a_long_haiku_prompt_costs_five_times_and_an_unknown_model_nothing() {
    let asst = |id: &str, model: &str, input: u64| {
        line(
            "assistant",
            0,
            &json!({"id": id, "role": "assistant", "model": model, "content": [],
                "usage": {"input_tokens": input, "output_tokens": 0}}),
        )
    };
    let cost = |text: String| facts(text.as_bytes(), &[], &[]).usage[0].cost_micros;
    assert_eq!(cost(asst("a", "claude-haiku-5-5", 100_000)), Some(10_000));
    assert_eq!(cost(asst("a", "claude-haiku-5-5", 200_000)), Some(100_000));
    assert_eq!(cost(asst("a", "claude-new-9", 100)), None);
}

#[test]
fn output_is_split_and_streamed_lines_count_once() {
    let usage = json!({"output_tokens": 100, "output_tokens_details": {"thinking_tokens": 40}});
    let part = |block: Value, usage: &Value| {
        line(
            "assistant",
            0,
            &json!({"id": "m", "role": "assistant", "model": "claude-sonnet-5-6",
                "content": [block], "usage": usage}),
        )
    };
    // The tool input is `{"a":"bbbbbbbbbbbb"}`: 20 characters.
    let text = part(json!({"type": "text", "text": "x".repeat(40)}), &usage)
        + &part(
            json!({"type": "tool_use", "id": "t", "name": "Glob", "input": {"a": "b".repeat(12)}}),
            &usage,
        );
    let f = facts(text.as_bytes(), &[], &[]);
    assert_eq!(f.usage[0].tokens.output, 100);
    let split = OutputSplit {
        thinking: 40,
        text: 40,
        tool_input: 20,
    };
    assert_eq!(f.output, split);

    // Without a count, thinking is what the visible characters do not explain.
    let usage = json!({"output_tokens": 100});
    let text = part(json!({"type": "thinking", "thinking": ""}), &usage)
        + &part(json!({"type": "text", "text": "x".repeat(40)}), &usage);
    let split = OutputSplit {
        thinking: 90,
        text: 10,
        tool_input: 0,
    };
    assert_eq!(facts(text.as_bytes(), &[], &[]).output, split);
}

#[test]
fn context_and_expired_caches() {
    let f = session();
    assert_eq!(
        f.context,
        Context {
            start: 2010,
            highest: 2415
        }
    );
    assert_eq!(
        f.expired_caches,
        Expired {
            count: 1,
            tokens: 2205
        }
    );
}

#[test]
fn commands_in_normal_form_with_failures_and_output() {
    let f = session();
    let first = &f.commands[0];
    assert_eq!(first.form, "cargo test -p shop 2>&1 | tail -<n>");
    assert_eq!((first.runs, first.failed, first.output_chars), (1, 1, 500));
    let log = f
        .commands
        .iter()
        .find(|c| c.form == "git log --oneline -<n>")
        .unwrap();
    assert_eq!((log.runs, log.failed, log.output_chars), (2, 0, 6));
    // The refused call never ran.
    assert!(f.commands.iter().all(|c| !c.form.starts_with("rm")));
}

#[test]
fn repeats_and_repairs() {
    let f = session();
    assert_eq!(
        f.repeats,
        [Counted {
            form: "git log --oneline -<n>".into(),
            count: 1
        }]
    );
    assert_eq!(
        f.repairs,
        [Repair {
            failed: "cargo test -p shop 2>&1 | tail -<n>".into(),
            fixed: "cargo test -p shop --lib 2>&1 | tail -<n>".into(),
            count: 1
        }]
    );
    // Something changed in between.
    let f = run_facts(&[("ls", false), ("git pull", false), ("ls", false)]);
    assert!(f.repeats.is_empty());
}

#[test]
fn writing_commands_end_a_repeat() {
    for writer in [
        "git add -A",
        "git commit -m x",
        "git push",
        "git fetch",
        "git worktree prune",
        "Remove-Item a",
        "New-Item a",
        "out-file a",
        "npm install",
        "python -m pip install x",
        "sed -E -i s/a/b/ f",
        "perl -w -pi -e s/a/b/ f",
    ] {
        let f = run_facts(&[("ls", false), (writer, false), ("ls", false)]);
        assert!(f.repeats.is_empty(), "{writer}");
    }
    let f = run_facts(&[("ls", false), ("sed -E -n 1p f", false), ("ls", false)]);
    assert_eq!(f.repeats.len(), 1);
}

#[test]
fn options_before_the_subcommand_are_skipped() {
    for writer in [
        "git -C x commit -m y",
        "git -c a=b commit",
        "git --no-pager commit",
        "cargo +nightly fmt",
        "npm --prefix x install",
    ] {
        let f = run_facts(&[("ls", false), (writer, false), ("ls", false)]);
        assert!(f.repeats.is_empty(), "{writer}");
    }
    // Another subcommand is not the repair of a failed one, also on a guarded line.
    for (failed, next) in [
        ("git -C x push", "git -C x status"),
        (
            "git --no-pager log --grep token",
            "git --no-pager show token",
        ),
    ] {
        let f = run_facts(&[(failed, true), (next, false)]);
        assert!(f.repairs.is_empty(), "{failed}");
    }
    let f = run_facts(&[("git -C x push", true), ("git -C y push", false)]);
    assert_eq!(f.repairs.len(), 1);
}

#[test]
fn quoted_substitutions_keep_quote_parity() {
    for command in [
        r#"git commit -m "`printf '"'` hunter2""#,
        r#"echo "${X:-" hunter2 "}""#,
        r#"echo "$(echo `echo ")"` " hunter2")""#,
        r#"echo "\`" 'hunter2'"#,
        r#"echo "${X:-'}" hunter2"#,
    ] {
        let form = normal_form(command, false);
        assert!(!form.contains("hunter2"), "{command}: {form}");
    }
    assert_eq!(
        normal_form(r#"echo "a `b` ${C:-"d"}" e"#, false),
        "echo <str> e"
    );
}

#[test]
fn a_write_by_any_agent_ends_a_repeat() {
    let main = ran(&[("ls", false), ("ls", false)]);
    let edit = |sec| {
        line(
            "assistant",
            sec,
            &json!({"id": "e", "role": "assistant", "content": [{"type": "tool_use", "id": "e",
                "name": "Edit", "input": {"file_path": "a"}}]}),
        )
    };
    let during = ran(&[("cat a", false), ("true", false), ("cat a", false)]);
    // An edit by the sub-agent between the two runs, and one after them.
    let f = facts(main.as_bytes(), &[("a", edit(0).as_bytes())], &[]);
    assert_eq!(f.repeats.len(), 1, "same time as the first run");
    let later = main.replace("10:00:01", "10:00:09");
    let f = facts(later.as_bytes(), &[("a", edit(5).as_bytes())], &[]);
    assert!(f.repeats.is_empty());
    let f = facts(later.as_bytes(), &[("a", edit(20).as_bytes())], &[]);
    assert_eq!(f.repeats.len(), 1);
    // And the other way round: the main agent's edit ends the sub-agent's.
    let f = facts(edit(1).as_bytes(), &[("a", during.as_bytes())], &[]);
    assert!(f.repeats.is_empty());
}

#[test]
fn huge_counts_do_not_overflow() {
    let usage = json!({"input_tokens": u64::MAX, "cache_creation_input_tokens": u64::MAX,
        "cache_read_input_tokens": u64::MAX, "output_tokens": u64::MAX});
    let text: String = ["a", "b"]
        .map(|id| {
            line(
                "assistant",
                0,
                &json!({"id": id, "role": "assistant", "model": "claude-haiku-5-5",
                    "usage": usage, "content": [{"type": "text", "text": "x"}]}),
            )
        })
        .concat();
    let f = facts(text.as_bytes(), &[], &[]);
    assert_eq!(f.usage[0].tokens.input, u64::MAX);
    assert_eq!(f.context.start, u64::MAX);
}

#[test]
fn paths_outside_share_a_row_and_drive_paths_ignore_case() {
    let read = |id: &str, path: &str| {
        line(
            "assistant",
            0,
            &json!({"id": id, "role": "assistant", "content": [{"type": "tool_use", "id": id,
                "name": "Read", "input": {"file_path": path}}]}),
        )
        .replace("/work/shop", "C:/work/shop")
    };
    let text: String = [
        ("a", "/one/x"),
        ("b", "/one/x"),
        ("c", "/two/y"),
        ("d", "/two/y"),
        ("e", r"c:\Work\Shop\src\a.rs"),
        ("f", r"c:\Work\Shop\src\a.rs"),
    ]
    .map(|(id, path)| read(id, path))
    .concat();
    let f = facts(text.as_bytes(), &[], &[]);
    let rows: Vec<_> = f.reads.iter().map(|r| (r.file.as_str(), r.count)).collect();
    assert_eq!(rows, [("<outside>", 4), ("src/a.rs", 2)]);
}

#[test]
fn a_last_line_without_a_newline_is_counted() {
    let text = ran(&[("ls", false)]);
    let f = facts(text.trim_end().as_bytes(), &[], &[]);
    assert_eq!(f.skipped_lines, 1);
    assert_eq!(facts(text.as_bytes(), &[], &[]).skipped_lines, 0);
}

#[test]
fn files_read_again_and_rewritten() {
    let f = session();
    assert_eq!(
        f.reads,
        [FileCount {
            file: "src/list.rs".into(),
            count: 3
        }]
    );
    assert_eq!(
        f.rewrites,
        [Rewrite {
            file: "src/list.rs".into(),
            whole: 1,
            script: 1
        }]
    );
}

#[test]
fn a_file_outside_the_folder_has_no_path() {
    let read = |id: &str| {
        line(
            "assistant",
            0,
            &json!({"id": id, "role": "assistant", "content": [{"type": "tool_use", "id": id,
                "name": "Read", "input": {"file_path": "/elsewhere/private/notes.md"}}]}),
        )
    };
    let text = read("a") + &read("b");
    let f = facts(text.as_bytes(), &[], &[]);
    assert_eq!(f.reads[0].file, "<outside>");
}

#[test]
fn sequences_that_come_back() {
    let once = ["git fetch", "cargo build", "cargo nextest run", "git push"];
    let commands: Vec<(&str, bool)> = once.iter().chain(&once).map(|c| (*c, false)).collect();
    let f = run_facts(&commands);
    assert_eq!(
        f.sequences,
        [Sequence {
            commands: once.map(String::from).to_vec(),
            count: 2
        }]
    );
    assert!(run_facts(&commands[..6]).sequences.is_empty());
    let same: Vec<(&str, bool)> = vec![("ls", false); 9];
    assert!(run_facts(&same).sequences.is_empty());
}

#[test]
fn subagents_permissions_and_corrections() {
    let f = session();
    assert_eq!(
        f.subagents,
        [SubAgent {
            kind: Some("finder".into()),
            model: Some("claude-haiku-5-5".into()),
            start_context: 6100,
            returned_chars: 14,
        }]
    );
    assert_eq!(f.asked.get("Bash"), Some(&1));
    assert_eq!(f.refused.get("Bash"), Some(&1));
    assert_eq!(f.corrections, 1);
    assert_eq!(f.skipped_lines, 1);
}

#[test]
fn same_bytes_same_facts_and_two_parts_equal_one() {
    let whole = session();
    assert_eq!(whole, session());
    for cut in [0, 1, 250, MAIN.len() / 2, MAIN.len() - 1] {
        let mut reader = Reader::default();
        reader.transcript(None, &MAIN[..cut]);
        reader.events(&log()[..1]);
        reader.transcript(Some("agent-1"), &SUB[..cut.min(SUB.len())]);
        reader.facts();
        reader.transcript(None, &MAIN[cut..]);
        reader.transcript(Some("agent-1"), &SUB[cut.min(SUB.len())..]);
        reader.events(&log()[1..]);
        assert_eq!(reader.facts(), whole, "cut at {cut}");
    }
}

#[test]
fn files_of_a_transcript_are_read_with_their_subagents() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("c.jsonl");
    std::fs::write(&main, MAIN).unwrap();
    std::fs::create_dir_all(dir.path().join("c/subagents")).unwrap();
    std::fs::write(dir.path().join("c/subagents/agent-1.jsonl"), SUB).unwrap();
    assert_eq!(read(&main, &log()).unwrap(), session());
    assert!(read(&dir.path().join("none.jsonl"), &[]).is_err());
}

#[test]
fn normal_forms() {
    for (command, form) in [
        ("cd /work/shop && rtk cargo test -j 4", "cargo test -j <n>"),
        ("sed -n '1,20p' src/a.rs", "sed -n <str> <path>"),
        (r"Get-Content C:\work\a.txt", "Get-Content <path>"),
        ("git show 1a2b3c4d5e", "git show <hash>"),
        ("git reset --hard HEAD~3", "git reset --hard HEAD~<n>"),
        (
            "python3 -c \"print(1)\" > out.txt",
            "python3 -c <str> > <path>",
        ),
        (
            "cat > a.py <<'EOF'\nprint('it')\nEOF\npython a.py",
            "cat > <path> <doc>; python <path>",
        ),
        ("curl https://example.com/x?q=1", "curl <url>"),
        ("ssh me@host.invalid ls", "ssh <addr> ls"),
    ] {
        assert_eq!(normal_form(command, false), form, "{command}");
    }
    // One thing written two ways.
    assert_eq!(
        normal_form("head -20 a.rs", false),
        normal_form("head  -5  src/b.rs", false)
    );
    assert!(normal_form(&"word ".repeat(200), false).chars().count() <= 201);
}

#[test]
fn secrets_in_commands_are_not_kept() {
    let key = format!("ghp_{}", "a1B2".repeat(8));
    let commands = [
        format!("gh auth login {key}"),
        "mysql --password hunter2 shop".to_owned(),
        "echo hunter2 | docker login --password-stdin".to_owned(),
        "API_KEY=hunter2 ./deploy.sh".to_owned(),
        "curl -u bob:hunter2 https://example.com".to_owned(),
        "curl -H 'Authorization: Bearer hunter2' host".to_owned(),
        "git clone https://bob:hunter2@example.com/r.git".to_owned(),
        "export TOKEN=hunter2".to_owned(),
        "tool hunter2 --token=hunter2".to_owned(),
        format!("echo {key}"),
        format!("./{key}"),
        "cat <<EOF > .env\nPASSWORD=hunter2\nEOF".to_owned(),
        "sshpass -p hunter2 ssh box ls".to_owned(),
        "sshpass -phunter2 ssh box ls".to_owned(),
        "mysql -uroot -phunterpass shop".to_owned(),
        "docker exec db mariadb-dump -phunterpass shop".to_owned(),
        "openssl enc -d -passin pass:hunter2".to_owned(),
        "openssl enc -d -k x -pass pass:hunter2".to_owned(),
        "net use z: share hunter2 /user:bob".to_owned(),
        "vault login hunter2".to_owned(),
        "az login -u bob -phunter2".to_owned(),
        "curl -ubob:hunter2 host".to_owned(),
        "curl --user=bob:hunter2 host".to_owned(),
        "curl -su bob:hunter2 host".to_owned(),
        "curl -sSu bob:hunter2 host".to_owned(),
        "curl -sSubob:hunter2 host".to_owned(),
        "sudo curl.exe --proxy-user=bob:hunter2 host".to_owned(),
        "redis-cli -a hunter2 ping".to_owned(),
        "zip -P hunter2 a.zip f".to_owned(),
        "7z a -phunter2 a.7z f".to_owned(),
        "openssl enc -aes-256-cbc -k hunter2 -in f".to_owned(),
        "keytool -list -storepass hunter2".to_owned(),
        "smbclient //box/share -U bob%hunter2".to_owned(),
        "echo hunter2 | sudo -S ls".to_owned(),
        "ConvertTo-SecureString -String hunter2 -AsPlainText".to_owned(),
        "ConvertTo-SecureString -String:hunter2".to_owned(),
        // Guarded: the line mentions a secret.
        "mysql -psecretpw shop".to_owned(),
        r#"git commit -m "$(echo "hunter2 words")""#.to_owned(),
        r#"git commit -m "$(printf '%s)' "$(echo "hunter2")")""#.to_owned(),
        "echo -----BEGIN RSA PRIVATE KEY-----\nhunter2\nbob".to_owned(),
    ];
    let powershell = [
        "echo \"a `\" hunter2 `\" b\"",
        "echo a`\"b \"x `\"; hunter2\"",
        "Write-Output \"C:\\dir\\\"; mysql -phunterpass",
    ];
    let mut kept = String::new();
    for c in powershell {
        let t = ran_in("PowerShell", &[(c, true), (c, false)]);
        let f = facts(t.as_bytes(), &[], &[]);
        let _ = write!(kept, "{}", serde_json::to_string(&f).unwrap());
    }
    for c in &commands {
        let f = run_facts(&[(c, true), (c, false)]);
        let _ = write!(kept, "{}", serde_json::to_string(&f).unwrap());
    }
    assert!(!kept.contains("hunter2"), "{kept}");
    assert!(!kept.contains("hunterpass"), "{kept}");
    assert!(!kept.contains("secretpw"), "{kept}");
    assert!(!kept.contains("a1B2"), "{kept}");
    assert!(!kept.contains("bob"), "{kept}");
}

/// Run by hand, optimized: `cargo test -p kiln-core --release retro -- --ignored`.
#[test]
#[ignore = "timing"]
fn two_hundred_megabytes_in_ten_seconds() {
    let commands = vec![("cargo test -p shop 2>&1 | tail -5", false); 110_000];
    let text = ran(&commands).replace("\"out\"", &format!("\"{}\"", "o".repeat(1500)));
    assert!(text.len() > 200 << 20);
    let start = std::time::Instant::now();
    let f = facts(text.as_bytes(), &[], &[]);
    println!("{} bytes in {:?}", text.len(), start.elapsed());
    assert!(f.commands[0].runs > 10_000);
    assert!(start.elapsed().as_secs() < 10);
}
