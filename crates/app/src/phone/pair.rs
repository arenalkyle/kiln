//! Pairing and the paired phones (ADR-0023). A phone holds a random token; Kiln keeps only its
//! hash, in `<local app data>/phones.json`.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Version of `phones.json`.
const VERSION: u32 = 1;
/// How long a pairing code is valid.
pub const CODE_LIFE: Duration = Duration::from_secs(5 * 60);
/// Wrong codes after which pairing ends.
pub const WRONG_CODES: u32 = 10;
/// Characters of a code; none that reads like another.
const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTVWXYZ23456789";
const CODE_LENGTH: usize = 8;
/// How stale `last_seen` may be on disk.
const SEEN_EVERY: u64 = 60;
const NAME_LENGTH: usize = 40;

/// One paired phone.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// SHA-256 of the token, in hex.
    pub token_hash: String,
    /// Unix seconds.
    pub paired_at: u64,
    pub last_seen: u64,
    /// The Tailscale user the pairing request named. Shown, never trusted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    version: u32,
    #[serde(default)]
    phones: Vec<Device>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

struct Code {
    text: String,
    since: Instant,
    /// The wall clock too: `Instant` may stand still while the computer sleeps.
    at: SystemTime,
    wrong: u32,
}

impl Code {
    fn live(&self, now: Instant, clock: SystemTime) -> bool {
        now.saturating_duration_since(self.since) < CODE_LIFE
            && clock.duration_since(self.at).unwrap_or_default() < CODE_LIFE
    }
}

/// Why a pairing request was turned down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Wrong, used, too late, or no pairing is running. One answer for all of them.
    Code,
    /// The phone could not be saved.
    Store,
}

pub struct Pairing {
    path: PathBuf,
    file: File,
    /// A file of a newer Kiln is never overwritten.
    frozen: bool,
    code: Option<Code>,
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

fn seconds(clock: SystemTime) -> u64 {
    clock
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// A name as typed, without control characters and not too long.
pub fn clean_name(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_LENGTH)
        .collect();
    match name.trim() {
        "" => "Phone".into(),
        name => name.into(),
    }
}

fn new_code() -> io::Result<String> {
    let mut code = String::with_capacity(CODE_LENGTH);
    let fair = 256 - 256 % ALPHABET.len();
    while code.len() < CODE_LENGTH {
        for byte in random::<CODE_LENGTH>()? {
            if usize::from(byte) < fair && code.len() < CODE_LENGTH {
                code.push(char::from(ALPHABET[usize::from(byte) % ALPHABET.len()]));
            }
        }
    }
    Ok(code)
}

impl Pairing {
    /// A missing or unreadable file means no phones.
    pub fn load(path: &Path) -> Self {
        let value = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
        let frozen = value
            .as_ref()
            .and_then(|v| v.get("version")?.as_u64())
            .is_some_and(|v| v > u64::from(VERSION));
        let mut file: File = value
            .filter(|_| !frozen)
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        file.version = VERSION;
        Self {
            path: path.to_path_buf(),
            file,
            frozen,
            code: None,
        }
    }

    pub fn phones(&self) -> &[Device] {
        &self.file.phones
    }

    /// Starts pairing with a new code; the one before it ends.
    pub fn begin(&mut self, now: Instant, clock: SystemTime) -> io::Result<()> {
        self.code = Some(Code {
            text: new_code()?,
            since: now,
            at: clock,
            wrong: 0,
        });
        Ok(())
    }

    pub fn cancel(&mut self) {
        self.code = None;
    }

    /// The code while it is valid.
    pub fn code(&self, now: Instant, clock: SystemTime) -> Option<&str> {
        self.code
            .as_ref()
            .filter(|c| c.live(now, clock))
            .map(|c| c.text.as_str())
    }

    /// Takes the code once and returns the new phone's token.
    pub fn redeem(
        &mut self,
        typed: &str,
        name: &str,
        user: Option<String>,
        now: Instant,
        clock: SystemTime,
    ) -> Result<String, Refused> {
        let typed: String = typed
            .chars()
            .filter(|c| !matches!(c, '-' | ' '))
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let Some(code) = self.code.as_mut().filter(|c| c.live(now, clock)) else {
            self.code = None;
            return Err(Refused::Code);
        };
        if code.text != typed {
            code.wrong += 1;
            if code.wrong >= WRONG_CODES {
                self.code = None;
            }
            return Err(Refused::Code);
        }
        self.code = None;
        let token = hex(&random::<32>().map_err(|_| Refused::Store)?);
        let id = hex(&random::<8>().map_err(|_| Refused::Store)?);
        self.file.phones.push(Device {
            id,
            name: clean_name(name),
            token_hash: hash(&token),
            paired_at: seconds(clock),
            last_seen: seconds(clock),
            user,
            extra: Default::default(),
        });
        if self.save().is_err() {
            self.file.phones.pop();
            return Err(Refused::Store);
        }
        Ok(token)
    }

    /// The phone that holds `token`, noted as seen.
    pub fn authorise(&mut self, token: &str, clock: SystemTime) -> Option<Device> {
        let hash = hash(token);
        let phone = self.file.phones.iter_mut().find(|p| p.token_hash == hash)?;
        let now = seconds(clock);
        let stale = now.abs_diff(phone.last_seen) >= SEEN_EVERY;
        if stale {
            phone.last_seen = now;
        }
        let phone = phone.clone();
        if stale {
            let _ = self.save();
        }
        Some(phone)
    }

    /// Ends the phone's access at once, also when the file cannot be written.
    pub fn unpair(&mut self, id: &str) -> io::Result<()> {
        self.file.phones.retain(|p| p.id != id);
        self.save()
    }

    fn save(&self) -> io::Result<()> {
        if self.frozen {
            return Err(io::Error::other("phones.json is from a newer Kiln"));
        }
        let dir = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("no folder"))?;
        std::fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&serde_json::to_vec_pretty(&self.file)?)?;
        tmp.persist(&self.path).map_err(|e| e.error)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(dir: &tempfile::TempDir) -> Pairing {
        Pairing::load(&dir.path().join("phones.json"))
    }

    fn begin(pairing: &mut Pairing) -> (String, Instant, SystemTime) {
        let (now, clock) = (Instant::now(), SystemTime::now());
        pairing.begin(now, clock).unwrap();
        (pairing.code(now, clock).unwrap().to_string(), now, clock)
    }

    #[test]
    fn a_code_works_once_and_only_the_hash_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut pairing = store(&dir);
        let (code, now, clock) = begin(&mut pairing);
        assert_eq!(code.len(), CODE_LENGTH);
        let typed = format!("{}-{}", &code[..4], &code[4..]).to_lowercase();
        let token = pairing
            .redeem(&typed, " Pixel\n ", None, now, clock)
            .unwrap();
        assert_eq!(
            pairing.redeem(&code, "Again", None, now, clock),
            Err(Refused::Code)
        );
        assert_eq!(pairing.authorise(&token, clock).unwrap().name, "Pixel");
        let text = std::fs::read_to_string(dir.path().join("phones.json")).unwrap();
        assert!(!text.contains(&token) && text.contains(&hash(&token)));
        let mut again = store(&dir);
        let id = again.authorise(&token, clock).unwrap().id;
        again.unpair(&id).unwrap();
        assert!(again.authorise(&token, clock).is_none());
        assert!(store(&dir).authorise(&token, clock).is_none());
    }

    #[test]
    fn a_late_code_is_refused_by_either_clock() {
        let dir = tempfile::tempdir().unwrap();
        let mut pairing = store(&dir);
        for (later, later_clock) in [(CODE_LIFE, Duration::ZERO), (Duration::ZERO, CODE_LIFE)] {
            let (code, now, clock) = begin(&mut pairing);
            assert_eq!(
                pairing.redeem(&code, "p", None, now + later, clock + later_clock),
                Err(Refused::Code)
            );
        }
        assert!(pairing.phones().is_empty());
    }

    #[test]
    fn ten_wrong_codes_end_pairing() {
        let dir = tempfile::tempdir().unwrap();
        let mut pairing = store(&dir);
        let (code, now, clock) = begin(&mut pairing);
        for _ in 0..WRONG_CODES - 1 {
            assert!(pairing.redeem("0", "p", None, now, clock).is_err());
        }
        assert!(pairing.code(now, clock).is_some());
        assert!(pairing.redeem("0", "p", None, now, clock).is_err());
        assert_eq!(
            pairing.redeem(&code, "p", None, now, clock),
            Err(Refused::Code)
        );
    }

    #[test]
    fn a_newer_file_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("phones.json");
        std::fs::write(&path, r#"{"version":2,"phones":"?"}"#).unwrap();
        let mut pairing = store(&dir);
        let (code, now, clock) = begin(&mut pairing);
        assert_eq!(
            pairing.redeem(&code, "p", None, now, clock),
            Err(Refused::Store)
        );
        assert!(std::fs::read_to_string(path).unwrap().contains("\"?\""));
    }
}
