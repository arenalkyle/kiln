//! One Kiln per data folder (ADR-0016). The first process holds `<data>/instance.lock` and
//! listens on loopback; a second start reads `<data>/instance.json`, asks the first to show its
//! window and leaves. The operating system drops the lock of a process that died, so a stale one
//! never blocks a start. See `docs/FORMATS.md`, "Instance file".

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::Dirs;

/// How long a second start waits for the first before it starts by itself.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

const VERSION: u32 = 1;
/// How long a connection may take to send its line.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
/// Longer than `show <token>`; anything beyond it is not the one command.
const MAX_LINE: usize = 64;
/// Connections read at once; more are dropped, and their asker tries again.
const MAX_CONNECTIONS: usize = 16;
const RETRY: Duration = Duration::from_millis(50);

#[derive(Serialize, Deserialize)]
struct InstanceFile {
    version: u32,
    pid: u32,
    port: u16,
    token: String,
}

/// What a start found.
#[derive(Debug)]
pub enum Claim {
    /// This process is the Kiln of its data folder.
    Primary(Primary),
    /// Another one is, and it has shown its window: exit.
    Shown,
    /// The channel cannot be used, or the holder did not answer in time: start all the same.
    Unavailable(String),
}

/// The held lock and the bound port. The lock lasts as long as this value.
#[derive(Debug)]
pub struct Primary {
    _lock: File,
    listener: TcpListener,
    token: String,
}

/// Keeps the lock while the listener runs.
#[derive(Debug)]
pub struct Held {
    _lock: File,
}

/// Becomes the data folder's Kiln, or asks the one that is to show itself. `before_show` gets
/// that process's id before it is asked.
///
/// At `if let Some(info) = read_file(dirs)`: Missing, broken or stale while the holder is still
/// starting or just leaving.
pub fn claim(dirs: &Dirs, timeout: Duration, before_show: impl Fn(u32)) -> Claim {
    let lock = match open_lock(dirs) {
        Ok(f) => f,
        Err(e) => return Claim::Unavailable(format!("instance lock: {e}")),
    };
    let deadline = Instant::now() + timeout;
    loop {
        match lock.try_lock() {
            Ok(()) => {
                return match listen(dirs) {
                    Ok((listener, token)) => Claim::Primary(Primary {
                        _lock: lock,
                        listener,
                        token,
                    }),
                    Err(e) => Claim::Unavailable(format!("instance channel: {e}")),
                };
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(e)) => {
                return Claim::Unavailable(format!("instance lock: {e}"));
            }
        }
        if let Some(info) = read_file(dirs) {
            before_show(info.pid);
            if ask_to_show(&info, deadline).is_ok() {
                return Claim::Shown;
            }
        }
        if Instant::now() >= deadline {
            return Claim::Unavailable("the running Kiln did not answer".to_owned());
        }
        thread::sleep(RETRY);
    }
}

fn open_lock(dirs: &Dirs) -> io::Result<File> {
    fs::create_dir_all(dirs.data_dir())?;
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(dirs.instance_lock_file())
}

/// A file that is not there is as good as removed.
fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Binds the port and writes the file. Only the holder of the lock calls this.
///
/// At `remove_if_present(&path)?;`: The last holder's port means nothing now.
///
/// At `remove_if_present(&tmp)?;`: A leftover would keep its old permissions.
fn listen(dirs: &Dirs) -> io::Result<(TcpListener, String)> {
    let path = dirs.instance_file();
    remove_if_present(&path)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|e| io::Error::other(e.to_string()))?;
    let token: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let info = InstanceFile {
        version: VERSION,
        pid: std::process::id(),
        port: listener.local_addr()?.port(),
        token: token.clone(),
    };
    let tmp = path.with_extension("json.tmp");
    remove_if_present(&tmp)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&tmp)?.write_all(&serde_json::to_vec(&info)?)?;
    fs::rename(&tmp, &path)?;
    Ok((listener, token))
}

fn read_file(dirs: &Dirs) -> Option<InstanceFile> {
    let bytes = fs::read(dirs.instance_file()).ok()?;
    let info: InstanceFile = serde_json::from_slice(&bytes).ok()?;
    (info.version == VERSION).then_some(info)
}

/// The time left until `deadline`, or a timeout error.
fn left(deadline: Instant) -> io::Result<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(left)
}

/// One line without its newline, within [`MAX_LINE`] bytes and `deadline`.
fn read_line(stream: &mut TcpStream, deadline: Instant) -> io::Result<Vec<u8>> {
    let mut line = Vec::new();
    let mut byte = [0u8];
    while line.len() < MAX_LINE {
        stream.set_read_timeout(Some(left(deadline)?))?;
        if stream.read(&mut byte)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if byte[0] == b'\n' {
            return Ok(line);
        }
        line.push(byte[0]);
    }
    Err(io::ErrorKind::InvalidData.into())
}

fn ask_to_show(info: &InstanceFile, deadline: Instant) -> io::Result<()> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, info.port));
    let connect = left(deadline)?.min(Duration::from_millis(500));
    let mut stream = TcpStream::connect_timeout(&address, connect)?;
    stream.set_write_timeout(Some(left(deadline)?))?;
    stream.write_all(format!("show {}\n", info.token).as_bytes())?;
    if read_line(&mut stream, deadline)? == b"ok" {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

/// Answers `ok` to `show <token>` once `on_show` says the window is shown; closes on all else.
///
/// At `let same = line.len() == expected.len()`: Takes the same time wherever the first difference
/// is.
///
/// At `let _ = stream.write_all(b"ok\n");`: The asker may have given up.
fn answer(mut stream: TcpStream, token: &str, on_show: &dyn Fn() -> bool) {
    let Ok(line) = read_line(&mut stream, Instant::now() + REQUEST_TIMEOUT) else {
        return;
    };
    let expected = format!("show {token}");
    let same = line.len() == expected.len()
        && line
            .iter()
            .zip(expected.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0;
    if same && on_show() {
        let _ = stream.write_all(b"ok\n");
    }
}

impl Primary {
    /// Listens on a thread of its own for as long as the process lives. `on_show` returns
    /// whether the window was shown, so a Kiln that hangs does not answer.
    ///
    /// At `let open = Arc::new(());`: One count for this loop and one for each connection still
    /// being read.
    ///
    /// At `let _ = thread::Builder::new().spawn(move ||`: A silent connection must not keep others
    /// waiting. A failed spawn drops it.
    pub fn serve(self, on_show: impl Fn() -> bool + Send + Sync + 'static) -> io::Result<Held> {
        let Self {
            _lock,
            listener,
            token,
        } = self;
        let on_show = Arc::new(on_show);
        thread::Builder::new()
            .name("kiln-instance".to_owned())
            .spawn(move || {
                let open = Arc::new(());
                for stream in listener.incoming() {
                    let Ok(stream) = stream else {
                        thread::sleep(RETRY);
                        continue;
                    };
                    if Arc::strong_count(&open) > MAX_CONNECTIONS {
                        continue;
                    }
                    let (token, on_show, open) = (token.clone(), on_show.clone(), open.clone());
                    let _ = thread::Builder::new().spawn(move || {
                        let _open = open;
                        answer(stream, &token, on_show.as_ref());
                    });
                }
            })?;
        Ok(Held { _lock })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const HOLD_ENV: &str = "KILN_TEST_INSTANCE_HOLD";
    const SHORT: Duration = Duration::from_millis(300);

    fn scratch() -> (tempfile::TempDir, Dirs) {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        (tmp, dirs)
    }

    fn primary(dirs: &Dirs) -> Primary {
        match claim(dirs, ANSWER_TIMEOUT, |_| {}) {
            Claim::Primary(p) => p,
            other => panic!("not the primary: {other:?}"),
        }
    }

    fn serve_counting(dirs: &Dirs) -> (Held, Arc<AtomicUsize>) {
        let shown = Arc::new(AtomicUsize::new(0));
        let count = shown.clone();
        let held = primary(dirs)
            .serve(move || {
                count.fetch_add(1, Ordering::SeqCst);
                true
            })
            .unwrap();
        (held, shown)
    }

    fn write_info(dirs: &Dirs, port: u16) {
        let info = InstanceFile {
            version: VERSION,
            pid: 1,
            port,
            token: "0".repeat(32),
        };
        fs::write(dirs.instance_file(), serde_json::to_vec(&info).unwrap()).unwrap();
    }

    #[test]
    fn a_second_start_has_the_first_show_itself() {
        let (_tmp, dirs) = scratch();
        let (_held, shown) = serve_counting(&dirs);
        let info = read_file(&dirs).unwrap();
        assert_eq!(info.pid, std::process::id());
        assert_eq!(info.token.len(), 32);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dirs.instance_file())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let allowed = Cell::new(0);
        let second = claim(&dirs, ANSWER_TIMEOUT, |pid| allowed.set(pid));
        assert!(matches!(second, Claim::Shown), "{second:?}");
        assert_eq!(allowed.get(), std::process::id());
        assert_eq!(shown.load(Ordering::SeqCst), 1);
    }

    /// At `let _ = stream.read_to_end(&mut reply);`: Closed: the end of the stream, or a reset.
    #[test]
    fn a_wrong_token_or_another_line_is_closed_unanswered() {
        let (_tmp, dirs) = scratch();
        let (_held, shown) = serve_counting(&dirs);
        let info = read_file(&dirs).unwrap();
        for line in [
            format!("show {}\n", "f".repeat(32)),
            format!("quit {}\n", info.token),
            format!("show {}x\n", info.token),
            "x".repeat(MAX_LINE),
        ] {
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, info.port)).unwrap();
            stream.write_all(line.as_bytes()).unwrap();
            stream.set_read_timeout(Some(ANSWER_TIMEOUT)).unwrap();
            let mut reply = Vec::new();
            let _ = stream.read_to_end(&mut reply);
            assert!(reply.is_empty(), "{line}");
        }
        assert_eq!(shown.load(Ordering::SeqCst), 0);
    }

    /// At `fs::write(dirs.instance_file(), "not …`: Broken under a holder: the second gives up and
    /// starts.
    #[test]
    fn a_broken_file_is_replaced_by_a_new_holder() {
        let (_tmp, dirs) = scratch();
        fs::create_dir_all(dirs.data_dir()).unwrap();
        fs::write(dirs.instance_file(), "not json").unwrap();
        fs::write(dirs.instance_file().with_extension("json.tmp"), "left over").unwrap();
        let _held = primary(&dirs);
        assert!(read_file(&dirs).is_some());
        fs::write(dirs.instance_file(), "not json").unwrap();
        let second = claim(&dirs, SHORT, |_| {});
        assert!(matches!(second, Claim::Unavailable(_)), "{second:?}");
    }

    #[test]
    fn a_holder_that_does_not_answer_is_given_up_on() {
        let (_tmp, dirs) = scratch();
        let silent = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let lock = open_lock(&dirs).unwrap();
        lock.try_lock().unwrap();
        write_info(&dirs, silent.local_addr().unwrap().port());
        let start = Instant::now();
        let second = claim(&dirs, SHORT, |_| {});
        assert!(matches!(second, Claim::Unavailable(_)), "{second:?}");
        assert!(start.elapsed() >= SHORT);
    }

    #[test]
    fn a_window_that_is_not_shown_is_not_confirmed() {
        let (_tmp, dirs) = scratch();
        let _held = primary(&dirs).serve(|| false).unwrap();
        let second = claim(&dirs, SHORT, |_| {});
        assert!(matches!(second, Claim::Unavailable(_)), "{second:?}");
    }

    #[test]
    fn a_holder_that_leaves_while_asked_hands_over() {
        let (_tmp, dirs) = scratch();
        let first = primary(&dirs);
        let leaving = thread::spawn(move || {
            thread::sleep(SHORT);
            drop(first);
        });
        let second = claim(&dirs, ANSWER_TIMEOUT, |_| {});
        assert!(matches!(second, Claim::Primary(_)), "{second:?}");
        leaving.join().unwrap();
    }

    #[test]
    fn two_data_folders_run_side_by_side() {
        let (_a_tmp, a) = scratch();
        let (_b_tmp, b) = scratch();
        let (_first, shown_a) = serve_counting(&a);
        let (_second, shown_b) = serve_counting(&b);
        assert!(matches!(claim(&b, ANSWER_TIMEOUT, |_| {}), Claim::Shown));
        assert_eq!(shown_a.load(Ordering::SeqCst), 0);
        assert_eq!(shown_b.load(Ordering::SeqCst), 1);
    }

    /// Not a test by itself: the process that `a_holder_that_died_blocks_nothing` kills.
    ///
    /// At `thread::sleep(Duration::from_secs(30));`: Ends by itself should the parent fail to kill
    /// it.
    #[test]
    #[ignore = "started by another test"]
    fn hold_until_killed() {
        let Some(data) = std::env::var_os(HOLD_ENV) else {
            return;
        };
        let dirs = Dirs::new(&data, &data);
        let _primary = primary(&dirs);
        thread::sleep(Duration::from_secs(30));
    }

    /// At `let _primary = primary(&dirs);`: Its file is still there, naming a port nobody listens
    /// on.
    #[test]
    fn a_holder_that_died_blocks_nothing() {
        let (_tmp, dirs) = scratch();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "instance::tests::hold_until_killed", "--ignored"])
            .env(HOLD_ENV, dirs.data_dir())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while read_file(&dirs).is_none() && start.elapsed() < Duration::from_secs(20) {
            thread::sleep(RETRY);
        }
        let ready = read_file(&dirs).is_some();
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(ready, "the child never took the lock");
        let _primary = primary(&dirs);
        assert_eq!(read_file(&dirs).unwrap().pid, std::process::id());
    }
}
