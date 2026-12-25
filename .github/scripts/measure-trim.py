import argparse
import datetime
import json
import os
import pathlib
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

LIMIT = 8000
BUILDS = [
    "cargo clippy -p kiln-core --all-targets -j 4",
    "cargo nextest run -p kiln-core -j 4",
]
REFUSALS = [
    "Permission for this action was denied",
    "Permission for this command was denied",
    "Permission to use",
    "requires approval",
    "The user doesn't want to proceed with this tool use",
    "a hook changed this call's input after auto mode reviewed it",
    "auto mode classifier gave no verdict",
]
VARIANTS = ["raw", "rtk", "kiln", "both"]


def commands(rev):
    return [
        "git status",
        f"git log -n 200 {rev}",
        f"git log --stat -n 40 {rev}",
        f"git diff {rev}~20 {rev}",
        "ls -R crates",
        'find crates -name "*.rs"',
        'grep -rn "pub fn " crates/core/src',
        "cat crates/core/src/settings.rs",
        *BUILDS,
    ]


def tokens(chars):
    return chars // 4


def kiln_chars(hook, command, stdout, stderr, code, data):
    raw = len(stdout) + len(stderr)
    if code != 0:
        return raw
    event = {
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
        "tool_response": {"stdout": stdout, "stderr": stderr, "interrupted": False, "isImage": False},
    }
    env = dict(os.environ, KILN_SESSION="measure", KILN_DATA_DIR=data, KILN_TRIM_OUTPUT_CHARS=str(LIMIT))
    done = subprocess.run([hook], input=json.dumps(event).encode(), capture_output=True, env=env, check=True)
    if not done.stdout.strip():
        return raw
    trimmed = json.loads(done.stdout)["hookSpecificOutput"]["updatedToolOutput"]
    return len(trimmed["stdout"]) + len(trimmed["stderr"])


def stamp(entry):
    return datetime.datetime.fromisoformat(entry["timestamp"].replace("Z", "+00:00"))


def blocks(path):
    with open(path, encoding="utf-8", errors="replace") as lines:
        for line in lines:
            if '"tool_' not in line:
                continue
            try:
                entry = json.loads(line)
                content = entry["message"]["content"]
            except (ValueError, KeyError, TypeError):
                continue
            if isinstance(content, list):
                for block in content:
                    if isinstance(block, dict):
                        yield entry, block


def result_text(block):
    content = block.get("content")
    if isinstance(content, list):
        content = " ".join(part.get("text", "") for part in content if isinstance(part, dict))
    return str(content)


def transcript_totals(dirs):
    totals = {side: {"calls": 0, "refused": 0, "failed": 0, "repeated": 0} for side in ("with", "without")}
    seconds = {"with": [], "without": []}
    strings = dict.fromkeys(REFUSALS, 0)
    rtk_later = 0
    files = sorted({path for folder in dirs for path in pathlib.Path(folder).rglob("*.jsonl")})
    for path in files:
        open_calls, ids, seen = {}, set(), set()
        for entry, block in blocks(path):
            if block.get("type") == "tool_use" and block.get("name") in ("Bash", "PowerShell"):
                command = str(block.get("input", {}).get("command", "")).strip()
                if block["id"] in ids:
                    continue
                ids.add(block["id"])
                side = "with" if command == "rtk" or command.startswith("rtk ") else "without"
                totals[side]["calls"] += 1
                totals[side]["repeated"] += command in seen
                seen.add(command)
                rtk_later += side == "without" and bool(re.search(r"(?<![\w./-])rtk ", command))
                open_calls[block["id"]] = (side, stamp(entry))
            elif block.get("type") == "tool_result" and block.get("tool_use_id") in open_calls:
                side, started = open_calls.pop(block["tool_use_id"])
                seconds[side].append((stamp(entry) - started).total_seconds())
                if not block.get("is_error"):
                    continue
                text = result_text(block)
                found = None
                if not text.startswith("Exit code"):
                    found = next((known for known in REFUSALS if known in text[:300]), None)
                if found:
                    strings[found] += 1
                    totals[side]["refused"] += 1
                else:
                    totals[side]["failed"] += 1
    for side, values in seconds.items():
        totals[side]["median_seconds"] = round(statistics.median(values), 2) if values else None
    return {**totals, "files": len(files), "rtk_later": rtk_later, "strings": strings}


def run_shell(bash, command):
    start = time.monotonic()
    done = subprocess.run([bash, "-c", command], capture_output=True, stdin=subprocess.DEVNULL)
    seconds = time.monotonic() - start
    out, err = (s.decode("utf-8", "replace") for s in (done.stdout, done.stderr))
    return out, err, done.returncode, seconds


def measure(hook, rev):
    bash = shutil.which("bash")
    for command in BUILDS:
        run_shell(bash, command)
    rows = []
    with tempfile.TemporaryDirectory() as data:
        for command in commands(rev):
            row = {"command": command}
            for name, shown, hooked in (("raw", command, "kiln"), ("rtk", f"rtk {command}", "both")):
                out, err, code, seconds = run_shell(bash, shown)
                row[name] = {"tokens": tokens(len(out) + len(err)), "seconds": seconds, "exit": code}
                start = time.monotonic()
                chars = kiln_chars(hook, shown, out, err, code, data)
                added = time.monotonic() - start
                row[hooked] = {"tokens": tokens(chars), "seconds": seconds + added, "exit": code}
            rows.append(row)
    return rows


def table(rows):
    lines = [
        "| Command | " + " | ".join(f"{v} tokens | {v} s" for v in VARIANTS) + " | exit raw/rtk |",
        "|---" * (len(VARIANTS) * 2 + 2) + "|",
    ]
    for row in rows:
        cells = " | ".join(f"{row[v]['tokens']} | {row[v]['seconds']:.2f}" for v in VARIANTS)
        command = row["command"].replace("|", "\\|")
        lines.append(f"| `{command}` | {cells} | {row['raw']['exit']}/{row['rtk']['exit']} |")
    cells = " | ".join(
        f"{sum(r[v]['tokens'] for r in rows)} | {sum(r[v]['seconds'] for r in rows):.2f}" for v in VARIANTS
    )
    lines.append(f"| Total | {cells} | |")
    return "\n".join(lines)


def transcript_table(totals):
    lines = [
        "| Calls | with rtk | without rtk |",
        "|---|---|---|",
    ]
    for label, key in (
        ("Calls", "calls"),
        ("Refused", "refused"),
        ("Failed", "failed"),
        ("Repeated", "repeated"),
        ("Median seconds", "median_seconds"),
    ):
        lines.append(f"| {label} | {totals['with'][key]} | {totals['without'][key]} |")
    lines.append("")
    lines.append(f"Transcript files: {totals['files']}. Calls without rtk at the start that name it later: {totals['rtk_later']}.")
    lines.append("")
    lines.append("| Refusal string | Found |")
    lines.append("|---|---|")
    lines.extend(f"| {text} | {count} |" for text, count in totals["strings"].items())
    return "\n".join(lines)


def made_up_transcript(folder):
    calls = [
        ("rtk git status", None),
        ("git push zzmarker", "Permission for this action was denied zzmarker"),
        ("cargo build zzmarker", "Exit code 101\nzzmarker"),
        ("cargo build zzmarker", None),
        ("rtk git status", None),
    ]
    lines = []
    for n, (command, error) in enumerate(calls):
        use = {"type": "tool_use", "id": f"t{n}", "name": "Bash", "input": {"command": command}}
        result = {"type": "tool_result", "tool_use_id": f"t{n}", "content": error or "zzmarker", "is_error": bool(error)}
        for kind, block, second in (("assistant", use, 0), ("user", result, n + 1)):
            stamp = f"2026-01-01T00:{n:02}:{second:02}.000Z"
            lines.append(json.dumps({"type": kind, "timestamp": stamp, "message": {"content": [block]}}))
    nested = folder / "session" / "subagents"
    nested.mkdir(parents=True)
    (nested / "agent.jsonl").write_text("\n".join(lines) + "\n", encoding="utf-8")


def tokens_are_characters_by_four():
    assert tokens(len("x" * 4001)) == 1000


def a_failed_command_is_not_trimmed_by_kiln():
    raw = "x" * 20000
    with tempfile.TemporaryDirectory() as data:
        chars = kiln_chars("no-such-hook", "cargo build", raw, "", 1, data)
    assert tokens(chars) == 5000 == tokens(len(raw))


def transcript_totals_of_five_calls():
    with tempfile.TemporaryDirectory() as folder:
        made_up_transcript(pathlib.Path(folder))
        totals = transcript_totals([folder])
    with_rtk, without = totals["with"], totals["without"]
    assert (with_rtk["calls"], without["calls"]) == (2, 3)
    for key, expected in (("refused", 1), ("failed", 1), ("repeated", 2)):
        assert with_rtk[key] + without[key] == expected, key


def no_text_leaves_the_transcripts():
    with tempfile.TemporaryDirectory() as folder:
        made_up_transcript(pathlib.Path(folder))
        done = subprocess.run(
            [sys.executable, __file__, "--transcripts", folder], capture_output=True, text=True
        )
    assert done.returncode == 0, "exit"
    assert "Refused" in done.stdout, "no totals printed"
    assert "zzmarker" not in done.stdout + done.stderr


def self_test():
    failed = 0
    for test in (
        tokens_are_characters_by_four,
        a_failed_command_is_not_trimmed_by_kiln,
        transcript_totals_of_five_calls,
        no_text_leaves_the_transcripts,
    ):
        try:
            test()
            print(f"pass {test.__name__}")
        except (AssertionError, KeyError) as error:
            failed += 1
            print(f"FAIL {test.__name__}: {type(error).__name__} {error}")
    if failed:
        sys.exit(1)
    print("ok")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--hook")
    parser.add_argument("--rev")
    parser.add_argument("--transcripts", action="append", default=[])
    parser.add_argument("--out")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return
    if bool(args.hook) != bool(args.rev) or not (args.hook or args.transcripts):
        parser.error("--hook and --rev go together; give them, --transcripts, or both")
    report = {}
    if args.hook:
        report["commands"] = measure(os.path.abspath(args.hook), args.rev)
        print(table(report["commands"]))
    if args.transcripts:
        report["transcripts"] = transcript_totals(args.transcripts)
        print()
        print(transcript_table(report["transcripts"]))
    if args.out:
        pathlib.Path(args.out).write_text(json.dumps(report, indent=1) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
