//! Paste round trips through a real pty: a child in raw mode writes the bytes it got to a file.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use kiln_core::terminal::{GridSize, SpawnSpec, TermMode, TerminalHandle, TerminalService};

const WAIT: Duration = Duration::from_secs(120);
/// Typed right after a paste: the child has everything once the file ends with it.
const END: &str = "~kiln-end~";

/// Raw mode as Node (Claude Code) sets it: virtual terminal input, read as UTF-16.
const WINDOWS_CHILD: &str = r#"
Add-Type -Name K -Namespace W -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern IntPtr GetStdHandle(int n);
[DllImport("kernel32.dll")] public static extern bool SetConsoleMode(IntPtr h, uint mode);
[DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
public static extern bool ReadConsoleW(IntPtr h, [Out] char[] buf, uint len, out uint read, IntPtr ctl);
'@
$in = [W.K]::GetStdHandle(-10)
[void][W.K]::SetConsoleMode($in, 0x200)
$out = [IO.File]::Open($env:KILN_PASTE_FILE, 'Create', 'Write', 'ReadWrite')
$utf8 = (New-Object Text.UTF8Encoding $false).GetEncoder()
$chars = New-Object char[] 4096
$bytes = New-Object byte[] 16384
if ($env:KILN_PASTE_BRACKETED -eq '1') { [Console]::Write("$([char]27)[?2004h") }
[Console]::Write('paste-ready')
while ($true) {
    $n = [uint32]0
    if (-not [W.K]::ReadConsoleW($in, $chars, $chars.Length, [ref]$n, [IntPtr]::Zero)) { break }
    $len = $utf8.GetBytes($chars, 0, [int]$n, $bytes, 0, $false)
    $out.Write($bytes, 0, $len)
    $out.Flush()
}
"#;

const UNIX_CHILD: &str = r#"stty raw -echo
[ "$KILN_PASTE_BRACKETED" = 1 ] && printf '\033[?2004h'
printf paste-ready
exec cat > "$KILN_PASTE_FILE""#;

struct Child {
    terminal: TerminalHandle,
    file: PathBuf,
    _service: TerminalService,
    _dir: tempfile::TempDir,
}

fn child(bracketed: bool) -> Child {
    spawn(bracketed, WINDOWS_CHILD, UNIX_CHILD)
}

fn child_that_never_reads() -> Child {
    spawn(
        false,
        "[Console]::Write('paste-ready'); Start-Sleep 30",
        "stty raw -echo; printf paste-ready; exec sleep 30",
    )
}

fn spawn(bracketed: bool, windows: &str, unix: &str) -> Child {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("got.bin");
    let (program, args) = if cfg!(windows) {
        let script = dir.path().join("child.ps1");
        std::fs::write(&script, windows).unwrap();
        let args = ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"];
        let mut args: Vec<String> = args.map(String::from).to_vec();
        args.push(script.display().to_string());
        ("powershell.exe", args)
    } else {
        ("sh", vec!["-c".to_owned(), unix.to_owned()])
    };
    let service = TerminalService::with_scrollback(100);
    let id = service
        .spawn(SpawnSpec {
            program: Some(program.into()),
            args,
            cwd: Some(dir.path().to_path_buf()),
            env: vec![
                ("KILN_PASTE_FILE".into(), file.display().to_string()),
                (
                    "KILN_PASTE_BRACKETED".into(),
                    u8::from(bracketed).to_string(),
                ),
            ],
            env_remove: Vec::new(),
            size: GridSize {
                cols: 100,
                lines: 30,
            },
        })
        .unwrap();
    let terminal = service.get(id).unwrap();
    assert!(
        terminal.wait_for(WAIT, |m| m.screen_has_line("paste-ready")
            && m.mode().contains(TermMode::BRACKETED_PASTE) == bracketed),
        "the child did not start"
    );
    Child {
        terminal,
        file,
        _service: service,
        _dir: dir,
    }
}

impl Child {
    fn received(&self) -> Vec<u8> {
        let start = Instant::now();
        loop {
            let got = std::fs::read(&self.file).unwrap_or_default();
            if got.ends_with(END.as_bytes()) || start.elapsed() > WAIT {
                return got;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// What the child must read for a paste of `text` followed by the typed [`END`].
fn expected(text: &str, bracketed: bool) -> Vec<u8> {
    let body = text.replace("\r\n", "\n").replace('\n', "\r");
    let body: String = body
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\r'))
        .collect();
    let body = if bracketed {
        format!("\x1b[200~{body}\x1b[201~")
    } else {
        body
    };
    format!("{body}{END}").into_bytes()
}

#[track_caller]
fn assert_round_trip(what: &str, text: &str, bracketed: bool) {
    let c = child(bracketed);
    c.terminal.paste(text);
    c.terminal.write_user(END.as_bytes());
    let (got, want) = (c.received(), expected(text, bracketed));
    if got != want {
        let at = got.iter().zip(&want).take_while(|(a, b)| a == b).count();
        let near = |b: &[u8]| {
            String::from_utf8_lossy(&b[at.saturating_sub(20)..b.len().min(at + 40)]).into_owned()
        };
        panic!(
            "{what}, bracketed {bracketed}: got {} bytes, want {}, first difference at {at}: {:?} instead of {:?}",
            got.len(),
            want.len(),
            near(&got),
            near(&want)
        );
    }
}

/// The table of the copy tests (29.1).
const TABLE: &[&str] = &[
    "caf\u{e9} cafe\u{301}",
    "漢字かな한글",
    "👨‍👩‍👧‍👦 👍🏽 🇳🇴 𝔘𝔫𝔦 😀",
    "┌─┐│└┘",
    "a\tb\t\tc",
    "one\ntwo\r\nthree\n",
    "trailing   \n  leading",
    "quotes \"'`$ \\ %PATH% ^ & | < > ; [ ] { } ~",
];

/// The table over and over, at least `len` bytes. Lines differ, so a lost chunk shows.
fn text_of(len: usize) -> String {
    let mut text = String::new();
    for i in 0.. {
        if text.len() >= len {
            break;
        }
        text.push_str(&format!("{i} {}\n", TABLE[i % TABLE.len()]));
    }
    text
}

#[test]
fn the_table_arrives_exactly() {
    for bracketed in [false, true] {
        assert_round_trip("table", &TABLE.join("\n"), bracketed);
    }
}

#[test]
fn a_1_kb_paste_arrives_exactly() {
    for bracketed in [false, true] {
        assert_round_trip("1 KB", &text_of(1024), bracketed);
    }
}

#[test]
fn a_64_kb_paste_arrives_exactly() {
    for bracketed in [false, true] {
        assert_round_trip("64 KB", &text_of(64 * 1024), bracketed);
    }
}

#[test]
fn a_1_mb_paste_arrives_exactly() {
    for bracketed in [false, true] {
        assert_round_trip("1 MB", &text_of(1024 * 1024), bracketed);
    }
}

#[test]
fn control_characters_never_reach_the_program() {
    let text = "a\x1b[201~b\x1b\x03\x04\x07\x08\x0b\x0c\x15\x1a\x7f\u{9b}c\0d\te";
    for bracketed in [false, true] {
        assert_round_trip("controls", text, bracketed);
    }
}

#[test]
fn a_large_paste_returns_before_the_program_has_read_it() {
    let c = child_that_never_reads();
    let started = Instant::now();
    c.terminal.paste(&text_of(1024 * 1024));
    c.terminal.write_user(END.as_bytes());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the caller was held for {:?}",
        started.elapsed()
    );
}
