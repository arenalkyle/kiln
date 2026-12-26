use std::collections::BTreeMap;
use std::io;
use std::process::{Child, ExitStatus};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

type Kill = Box<dyn FnMut() + Send>;

static TREES: Mutex<BTreeMap<(u32, u64), Kill>> = Mutex::new(BTreeMap::new());
static SERIAL: AtomicU64 = AtomicU64::new(0);
static ENDING: AtomicBool = AtomicBool::new(false);

pub(crate) fn ending() -> bool {
    ENDING.load(Ordering::SeqCst)
}

fn trees() -> MutexGuard<'static, BTreeMap<(u32, u64), Kill>> {
    TREES.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) struct Live((u32, u64));

impl Live {
    pub(crate) fn add(pid: u32, mut kill: impl FnMut() + Send + 'static) -> Self {
        let key = (pid, SERIAL.fetch_add(1, Ordering::Relaxed));
        let mut trees = trees();
        if ending() {
            drop(trees);
            kill();
        } else {
            trees.insert(key, Box::new(kill));
        }
        Live(key)
    }

    pub(crate) fn end(&self, kill: impl FnOnce()) {
        let mut trees = trees();
        kill();
        trees.remove(&self.0);
    }

    pub(crate) fn reap(&self, child: &mut Child) -> io::Result<Option<ExitStatus>> {
        let mut trees = trees();
        let status = child.try_wait();
        if matches!(status, Ok(Some(_))) {
            trees.remove(&self.0);
        }
        status
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        trees().remove(&self.0);
    }
}

const END_LIMIT: Duration = Duration::from_secs(5);

pub fn end_all() {
    let (done, ended) = mpsc::channel();
    let started = std::thread::Builder::new().spawn(move || {
        let mut trees = trees();
        ENDING.store(true, Ordering::SeqCst);
        for kill in trees.values_mut() {
            kill();
        }
        drop(trees);
        let _ = done.send(());
    });
    if started.is_ok() {
        let _ = ended.recv_timeout(END_LIMIT);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::Instant;

    use super::{Duration, Live, end_all, mpsc};

    pub(crate) fn holds(pid: u32) -> bool {
        super::trees().keys().any(|key| key.0 == pid)
    }

    #[test]
    fn a_tree_added_after_ending_is_ended_at_once() {
        end_all();
        let (killed, kills) = mpsc::channel();

        let live = Live::add(1, move || {
            let _ = killed.send(super::TREES.try_lock().is_ok());
        });

        assert_eq!(kills.try_recv(), Ok(true));
        assert!(!holds(1));
        drop(live);
    }

    #[test]
    fn a_tree_added_while_ending_is_ended() {
        let (killed, kills) = mpsc::channel();
        let (started, adding) = mpsc::channel();
        let first = Live::add(1, move || {
            let killed = killed.clone();
            let _ = started.send(std::thread::spawn(move || {
                drop(Live::add(2, move || {
                    let _ = killed.send(());
                }));
            }));
        });

        end_all();

        adding.recv().unwrap().join().unwrap();
        assert_eq!(kills.try_recv(), Ok(()));
        drop(first);
    }

    pub(crate) fn beating(dir: &Path) -> (String, Vec<String>) {
        if cfg!(windows) {
            fs::write(
                dir.join("beat.cmd"),
                "@echo off\r\nfor /l %%i in (1,1,60) do (\r\n  echo x>>\"%~dp0beat.txt\"\r\n  \
                 ping -n 2 127.0.0.1 >nul\r\n)\r\n",
            )
            .unwrap();
            let parent = dir.join("parent.cmd");
            fs::write(
                &parent,
                "@echo off\r\nstart /b cmd /c \"%~dp0beat.cmd\"\r\nping -n 60 127.0.0.1 >nul\r\n",
            )
            .unwrap();
            (
                "cmd.exe".into(),
                vec!["/c".into(), parent.display().to_string()],
            )
        } else {
            let beat = "i=0; while [ $i -lt 60 ]; do echo x >>\"$0/beat.txt\"; sleep 1; \
                        i=$((i+1)); done";
            (
                "sh".into(),
                vec![
                    "-c".into(),
                    "sh -c \"$0\" \"$1\" & sleep 60".into(),
                    beat.into(),
                    dir.display().to_string(),
                ],
            )
        }
    }

    pub(crate) fn wait_for_beat(dir: &Path) {
        let since = Instant::now();
        while fs::metadata(dir.join("beat.txt")).map_or(0, |m| m.len()) == 0 {
            assert!(since.elapsed() < Duration::from_secs(10), "no beat");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub(crate) fn beat_has_stopped(dir: &Path) -> bool {
        let size = || fs::metadata(dir.join("beat.txt")).unwrap().len();
        let before = size();
        std::thread::sleep(Duration::from_secs(3));
        size() == before
    }
}
