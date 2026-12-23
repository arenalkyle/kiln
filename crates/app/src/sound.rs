//! Kiln's own chimes (`crates/app/sounds`), played by what each platform already has. The app
//! reaches the player through the [`Speaker`] global, which only a real run sets, so tests and
//! smoke runs never make a sound.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, Global};
use kiln_core::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    /// Claude needs permission or an answer.
    Permission,
    /// The idle alert.
    Idle,
    /// Claude finished a turn.
    Finished,
}

impl Sound {
    pub fn name(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::Idle => "idle",
            Self::Finished => "finished",
        }
    }

    pub fn wav(self) -> &'static [u8] {
        match self {
            Self::Permission => include_bytes!("../sounds/permission.wav"),
            Self::Idle => include_bytes!("../sounds/idle.wav"),
            Self::Finished => include_bytes!("../sounds/finished.wav"),
        }
    }

    /// Whether Settings has this sound on and Kiln is not muted.
    pub fn enabled(self, settings: &Settings) -> bool {
        !settings.muted
            && settings.sounds
            && match self {
                Self::Permission => settings.sound_permission,
                Self::Idle => settings.sound_idle,
                Self::Finished => settings.sound_finished,
            }
    }
}

pub trait Player: Send + Sync {
    /// Plays `sound` without blocking.
    fn play(&self, sound: Sound);
}

/// The player of this run.
pub struct Speaker(pub Arc<dyn Player>);

impl Global for Speaker {}

/// Plays `sound` if this run can make any.
pub fn play(sound: Sound, cx: &App) {
    if let Some(speaker) = cx.try_global::<Speaker>() {
        speaker.0.play(sound);
    }
}

/// The operating system's audio. A failure to play is only logged.
pub struct OsPlayer {
    /// Where the chimes are written for the programs that play files only.
    pub dir: PathBuf,
}

impl Player for OsPlayer {
    fn play(&self, sound: Sound) {
        let dir = self.dir.clone();
        let spawned = std::thread::Builder::new()
            .name("sound".into())
            .spawn(move || {
                if let Err(e) = play_now(sound, &dir) {
                    eprintln!("kiln: could not play a sound: {e}");
                }
            });
        if let Err(e) = spawned {
            eprintln!("kiln: could not play a sound: {e}");
        }
    }
}

#[cfg(windows)]
fn play_now(sound: Sound, _dir: &std::path::Path) -> Result<(), String> {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};

    let wav = sound.wav();
    // SAFETY: with `SND_MEMORY` the pointer is to a whole WAV image, which is `'static`; no
    // module handle is used.
    #[allow(unsafe_code)]
    let played = unsafe {
        PlaySoundW(
            wav.as_ptr().cast(),
            std::ptr::null_mut(),
            SND_MEMORY | SND_NODEFAULT | SND_SYNC,
        )
    };
    if played == 0 {
        return Err("PlaySoundW failed".into());
    }
    Ok(())
}

/// The programs tried in order; the first that runs and succeeds wins.
#[cfg(target_os = "macos")]
const PLAYERS: &[&str] = &["afplay"];
#[cfg(all(unix, not(target_os = "macos")))]
const PLAYERS: &[&str] = &["pw-play", "paplay", "aplay"];

#[cfg(unix)]
fn play_now(sound: Sound, dir: &std::path::Path) -> Result<(), String> {
    use std::process::{Command, Stdio};

    let file = write_file(sound, dir).map_err(|e| format!("cannot write the chime: {e}"))?;
    for player in PLAYERS {
        let status = Command::new(player)
            .arg(&file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if status.is_ok_and(|s| s.success()) {
            return Ok(());
        }
    }
    Err(format!("none of {} played it", PLAYERS.join(", ")))
}

/// The chime as a file in `dir`, written when missing or from another version.
#[cfg(any(unix, test))]
fn write_file(sound: Sound, dir: &std::path::Path) -> std::io::Result<PathBuf> {
    let file = dir.join(format!("{}.wav", sound.name()));
    if std::fs::read(&file).is_ok_and(|b| b == sound.wav()) {
        return Ok(file);
    }
    std::fs::create_dir_all(dir)?;
    std::fs::write(&file, sound.wav())?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Sound; 3] = [Sound::Permission, Sound::Idle, Sound::Finished];

    #[test]
    fn the_chimes_are_short_wav_files() {
        for sound in ALL {
            let wav = sound.wav();
            assert_eq!(&wav[..4], b"RIFF", "{}", sound.name());
            assert_eq!(&wav[8..12], b"WAVE");
            assert!(wav.len() < 64 * 1024);
        }
        assert_ne!(Sound::Permission.wav(), Sound::Idle.wav());
    }

    #[test]
    fn a_sound_needs_the_main_switch_and_its_own() {
        let mut s = Settings::default();
        assert!(Sound::Permission.enabled(&s) && Sound::Idle.enabled(&s));
        assert!(!Sound::Finished.enabled(&s), "off by default");
        s.sounds = false;
        assert!(ALL.iter().all(|x| !x.enabled(&s)));
    }

    #[test]
    fn muted_silences_every_sound() {
        let s = Settings {
            sound_finished: true,
            muted: true,
            ..Settings::default()
        };
        assert!(ALL.iter().all(|x| !x.enabled(&s)));
    }

    #[test]
    fn the_file_for_a_player_is_the_chime() {
        let dir = tempfile::tempdir().expect("dir");
        let at = dir.path().join("sounds");
        let file = write_file(Sound::Idle, &at).expect("written");
        std::fs::write(&file, b"old").expect("stale");
        let file = write_file(Sound::Idle, &at).expect("rewritten");
        assert_eq!(std::fs::read(file).expect("read"), Sound::Idle.wav());
    }
}
