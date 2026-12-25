//! Web Push to a paired phone (64.2): what to tell it about, the keys Kiln makes on this
//! computer (`push.json` in local app data), the encrypted message (RFC 8188, 8291), the
//! server's signature (RFC 8292) and the one request to the phone's push service. That request
//! goes over `https` to a public address and nowhere else. The format is in `docs/FORMATS.md`.

use std::collections::HashSet;
use std::io::{self, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aes_gcm::Aes128Gcm;
use aes_gcm::aead::{Aead, KeyInit};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hkdf::Hkdf;
use kiln_core::cards::{Card, CardKind};
use kiln_core::ghost::is_permission_request;
use kiln_core::pr_card::{self, PrFacts};
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use ureq::http::Uri;

use crate::phone::pair::{Pairing, hex, random};

/// The version of `push.json`.
const VERSION: u64 = 1;
/// The record size named in a message; a message is one record and far shorter.
const RECORD: u32 = 4096;
/// Who a push service may turn to, which Apple's asks for. An address that is nobody's, as a
/// real one would tell the service who runs this Kiln.
const SUBJECT: &str = "mailto:kiln@example.com";
/// How long a signature is good for; RFC 8292 allows 24 hours.
const SIGNED_FOR: u64 = 12 * 60 * 60;
/// How long the push service keeps a message for a phone it cannot reach.
const KEPT_FOR: &str = "86400";
/// How long one request may take.
const SEND_TIME: Duration = Duration::from_secs(15);
const ENDPOINT_LENGTH: usize = 2048;
/// How many things that still wait one message names, so that it stays one record.
pub const OPEN_NAMED: usize = 60;

/// What a phone is told of. [`Kind::key`] is its name in `[phone] notify_off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Decision,
    Permission,
    Question,
    FailedGhost,
    PullRequest,
}

impl Kind {
    pub const ALL: [Self; 5] = [
        Self::Decision,
        Self::Permission,
        Self::Question,
        Self::FailedGhost,
        Self::PullRequest,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Permission => "permission",
            Self::Question => "question",
            Self::FailedGhost => "failed_ghost",
            Self::PullRequest => "pull_request",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Decision => "Decisions",
            Self::Permission => "Permissions",
            Self::Question => "Questions",
            Self::FailedGhost => "Failed Ghosts",
            Self::PullRequest => "Pull requests ready to merge",
        }
    }

    /// The whole of what a notification says: the kind and the Ticket's ID.
    pub fn text(self, ticket: Option<&str>) -> String {
        let who = ticket.unwrap_or("Kiln");
        match self {
            Self::Decision => format!("{who} has a decision for you"),
            Self::Permission => format!("{who} asks for a permission"),
            Self::Question => format!("{who} has a question for you"),
            Self::FailedGhost => format!("{who}: a Ghost failed"),
            Self::PullRequest => format!("{who} has a pull request ready to merge"),
        }
    }
}

/// One thing that waits for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub ticket: Option<String>,
    /// Tells it from every other, also from an earlier wait of the same Session.
    pub key: String,
    /// The element of the phone's page that shows it: `card-ID`, `session-ID` or `ghost-ID`.
    pub anchor: String,
    /// Put aside: known, so that bringing it back is not news, but not told.
    pub aside: bool,
}

impl Item {
    /// The item an open Decision card is; a pull request only once it can be merged.
    pub fn of_card(card: &Card) -> Option<Self> {
        if !card.is_open() || card.kind != CardKind::Decision {
            return None;
        }
        let kind = if is_permission_request(card) {
            Kind::Permission
        } else if pr_card::is_pr(card) {
            PrFacts::of(card).filter(|f| f.merge_blocked().is_none())?;
            Kind::PullRequest
        } else {
            Kind::Decision
        };
        Some(Self {
            kind,
            ticket: card.ticket.clone(),
            key: format!("card {}", card.id),
            anchor: format!("card-{}", card.id),
            aside: card.put_aside,
        })
    }

    /// The Ghost of `ticket`, which failed.
    pub fn of_ghost(ticket: &str) -> Self {
        Self {
            kind: Kind::FailedGhost,
            ticket: Some(ticket.to_owned()),
            key: format!("ghost {ticket}"),
            anchor: format!("ghost-{ticket}"),
            aside: false,
        }
    }
}

/// Where [`Item`]s come from; each is read on its own.
#[derive(Debug, Clone, Copy)]
pub enum Source {
    Cards,
    Waits,
    Ghosts,
}

/// Which items are new since the last look.
#[derive(Debug, Default)]
pub struct Watch {
    workspace: String,
    told: HashSet<String>,
    /// The sources that have been read once; what they held then is old.
    primed: [bool; 3],
}

impl Watch {
    /// The items of `source` not seen before in `workspace`.
    pub fn news(&mut self, workspace: &str, source: Source, items: &[Item]) -> Vec<Item> {
        if self.workspace != workspace {
            *self = Self {
                workspace: workspace.to_owned(),
                ..Self::default()
            };
        }
        // A Ghost that runs again may fail again.
        if let Source::Ghosts = source {
            self.told
                .retain(|k| !k.starts_with("ghost ") || items.iter().any(|i| &i.key == k));
        }
        let primed = std::mem::replace(&mut self.primed[source as usize], true);
        items
            .iter()
            .filter(|i| self.told.insert(i.key.clone()) && primed && !i.aside)
            .cloned()
            .collect()
    }
}

/// What of `news` is sent: nothing while Kiln is muted or the user is on it at the computer,
/// and no kind that is switched off. What is held back is not sent later.
pub fn due(news: Vec<Item>, muted: bool, at_computer: bool, off: &[String]) -> Vec<Item> {
    if muted || at_computer {
        return Vec::new();
    }
    news.into_iter()
        .filter(|i| !off.iter().any(|o| o == i.kind.key()))
        .collect()
}

/// What a phone's browser gave to be reached by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    pub endpoint: String,
    /// Its public key, base64url.
    pub p256dh: String,
    /// Its authentication secret, base64url.
    pub auth: String,
}

fn decode(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok()
}

impl Subscription {
    /// From a browser's `PushSubscription` as JSON, when it can be used.
    pub fn from_browser(body: &Value) -> Option<Self> {
        let text = |v: &Value| v.as_str().map(str::to_owned);
        let found = Self {
            endpoint: text(&body["endpoint"])?,
            p256dh: text(&body["keys"]["p256dh"])?,
            auth: text(&body["keys"]["auth"])?,
        };
        let key = decode(&found.p256dh)?;
        let usable = origin(&found.endpoint).is_some()
            && key.len() == 65
            && PublicKey::from_sec1_bytes(&key).is_ok()
            && decode(&found.auth)?.len() == 16;
        usable.then_some(found)
    }
}

/// `https://host[:port]` of an endpoint a message may be sent to: `https`, no user name, and
/// not an address or name of this computer or its network. A name that turns out to lead there
/// is refused when it is looked up.
fn origin(endpoint: &str) -> Option<String> {
    if endpoint.len() > ENDPOINT_LENGTH {
        return None;
    }
    let uri: Uri = endpoint.parse().ok()?;
    let authority = uri.authority()?.as_str();
    let host = uri.host()?.trim_start_matches('[').trim_end_matches(']');
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    let local = match host.parse::<IpAddr>() {
        Ok(ip) => !is_public(ip),
        Err(_) => !name.contains('.') || name.ends_with(".localhost") || name.ends_with(".local"),
    };
    (uri.scheme_str() == Some("https") && !authority.contains('@') && !local)
        .then(|| format!("https://{authority}"))
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0
        || a >= 224
        || ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        // Carrier-grade NAT, which Tailscale uses; protocol assignments; benchmarking.
        || a == 100 && (64..128).contains(&b)
        || a == 192 && b == 0 && c == 0
        || a == 198 && (18..20).contains(&b))
}

fn public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return public_v4(v4);
    }
    let s = ip.segments();
    // NAT64 carries an IPv4 address.
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        let [a, b] = s[6].to_be_bytes();
        let [c, d] = s[7].to_be_bytes();
        return public_v4(Ipv4Addr::new(a, b, c, d));
    }
    // Global unicast, without Teredo, documentation and 6to4.
    s[0] & 0xe000 == 0x2000 && !(s[0] == 0x2001 && (s[1] == 0 || s[1] == 0xdb8)) && s[0] != 0x2002
}

/// Whether `ip` is an address of the public internet.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

fn new_secret() -> io::Result<SecretKey> {
    loop {
        // Nearly every 32 bytes are a key.
        if let Ok(key) = SecretKey::from_slice(&random::<32>()?) {
            return Ok(key);
        }
    }
}

/// The key pair by which a push service knows this Kiln (VAPID).
pub struct Vapid(SigningKey);

impl Vapid {
    /// The keys in `path`, made and saved there the first time. A file that cannot be read, or
    /// is from a newer Kiln, is left as it is.
    pub fn load(path: &Path) -> io::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => Self::saved(&bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let secret = new_secret()?;
                let dir = path.parent().ok_or_else(Self::unreadable)?;
                std::fs::create_dir_all(dir)?;
                let file = json!({
                    "version": VERSION,
                    "key": URL_SAFE_NO_PAD.encode(secret.to_bytes()),
                });
                // A temporary file is the user's alone, and stays so under its final name.
                let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
                tmp.write_all(file.to_string().as_bytes())?;
                tmp.as_file().sync_all()?;
                match tmp.persist_noclobber(path) {
                    Ok(_) => Ok(Self(SigningKey::from(secret))),
                    Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                        Self::saved(&std::fs::read(path)?)
                    }
                    Err(e) => Err(e.error),
                }
            }
            Err(e) => Err(e),
        }
    }

    fn unreadable() -> io::Error {
        io::Error::other("push.json cannot be read and is left as it is.")
    }

    fn saved(bytes: &[u8]) -> io::Result<Self> {
        let file: Value = serde_json::from_slice(bytes).map_err(|_| Self::unreadable())?;
        if file["version"].as_u64().is_none_or(|v| v > VERSION) {
            return Err(Self::unreadable());
        }
        let key = file["key"].as_str().and_then(decode);
        let key = key.and_then(|k| SecretKey::from_slice(&k).ok());
        Ok(Self(SigningKey::from(key.ok_or_else(Self::unreadable)?)))
    }

    /// The public key, as a browser takes it: base64url of the uncompressed point.
    pub fn public(&self) -> String {
        let public = PublicKey::from(self.0.verifying_key());
        URL_SAFE_NO_PAD.encode(public.to_sec1_point(false).as_bytes())
    }

    /// The `Authorization` header for a request to `audience` at `now` (RFC 8292).
    fn authorization(&self, audience: &str, now: SystemTime) -> String {
        let now = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let part = |v: &Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let signed = format!(
            "{}.{}",
            part(&json!({ "typ": "JWT", "alg": "ES256" })),
            part(&json!({ "aud": audience, "exp": now + SIGNED_FOR, "sub": SUBJECT })),
        );
        let signature: Signature = self.0.sign(signed.as_bytes());
        let signature = URL_SAFE_NO_PAD.encode(signature.to_bytes());
        format!("vapid t={signed}.{signature}, k={}", self.public())
    }
}

/// HKDF-SHA-256 of one step: extract with `salt`, then expand to `N` bytes.
fn derive<const N: usize>(salt: &[u8], secret: &[u8], info: &[&[u8]]) -> Option<[u8; N]> {
    let mut out = [0u8; N];
    Hkdf::<Sha256>::new(Some(salt), secret)
        .expand(&info.concat(), &mut out)
        .ok()?;
    Some(out)
}

/// `plain` for the phone with the public key `to` and the secret `auth`, in the `aes128gcm`
/// encoding (RFC 8291). `from` and `salt` are new for every message.
fn encrypt(
    to: &[u8],
    auth: &[u8],
    plain: &[u8],
    from: &SecretKey,
    salt: [u8; 16],
) -> Option<Vec<u8>> {
    let phone = PublicKey::from_sec1_bytes(to).ok()?;
    let public = from.public_key().to_sec1_point(false);
    let public = public.as_bytes();
    let shared = p256::ecdh::diffie_hellman(from.to_nonzero_scalar(), phone.as_affine());
    let keyed: [u8; 32] = derive(
        auth,
        shared.raw_secret_bytes().as_slice(),
        &[b"WebPush: info\0", to, public],
    )?;
    let key: [u8; 16] = derive(&salt, &keyed, &[b"Content-Encoding: aes128gcm\0"])?;
    let nonce: [u8; 12] = derive(&salt, &keyed, &[b"Content-Encoding: nonce\0"])?;
    // 2 marks the last record.
    let record = [plain, &[2]].concat();
    let sealed = Aes128Gcm::new(&key.into())
        .encrypt(&nonce.into(), record.as_slice())
        .ok()?;
    let length = u8::try_from(public.len()).ok()?;
    let head = [&salt[..], &RECORD.to_be_bytes(), &[length], public].concat();
    Some([head, sealed].concat())
}

/// The request to a push service.
pub trait Transport: Send + Sync {
    /// The status it answered with; `None` when it was not reached.
    fn post(&self, endpoint: &str, headers: &[(&str, String)], body: &[u8]) -> Option<u16>;
}

mod web {
    use std::sync::Arc;

    use ureq::config::Config;
    use ureq::http::Uri;
    use ureq::tls::TlsConfig;
    use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
    use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

    use super::{SEND_TIME, Transport, is_public};

    /// Looks a host up and drops every address that is not of the public internet, so that no
    /// name leads a request to this computer or its network.
    #[derive(Debug, Default)]
    pub(super) struct PublicOnly(DefaultResolver);

    impl Resolver for PublicOnly {
        fn resolve(
            &self,
            uri: &Uri,
            config: &Config,
            timeout: NextTimeout,
        ) -> Result<ResolvedSocketAddrs, ureq::Error> {
            let all = self.0.resolve(uri, config, timeout)?;
            let mut public = self.empty();
            for address in all.iter().filter(|a| is_public(a.ip())) {
                public.push(*address);
            }
            if public.is_empty() {
                return Err(ureq::Error::HostNotFound);
            }
            Ok(public)
        }
    }

    pub(super) struct Web(pub(super) ureq::Agent);

    impl Web {
        /// `https` only, straight to the address (a proxy would look the name up itself), and
        /// no redirect is followed.
        #[expect(
            deprecated,
            reason = "warns that `ring` has no post-quantum exchange; `aws-lc-rs` needs a C build"
        )]
        pub(super) fn new() -> Self {
            let tls = TlsConfig::builder()
                .unversioned_rustls_crypto_provider(Arc::new(
                    rustls::crypto::ring::default_provider(),
                ))
                .build();
            let config = ureq::Agent::config_builder()
                .https_only(true)
                .proxy(None)
                .max_redirects(0)
                .max_redirects_will_error(false)
                .http_status_as_error(false)
                .timeout_global(Some(SEND_TIME))
                .tls_config(tls)
                .build();
            Self(ureq::Agent::with_parts(
                config,
                DefaultConnector::default(),
                PublicOnly::default(),
            ))
        }
    }

    impl Transport for Web {
        fn post(&self, endpoint: &str, headers: &[(&str, String)], body: &[u8]) -> Option<u16> {
            let request = headers
                .iter()
                .fold(self.0.post(endpoint), |r, (name, value)| {
                    r.header(*name, value)
                });
            request.send(body).ok().map(|a| a.status().as_u16())
        }
    }
}

/// The way to the push services; in test builds one that reaches nothing.
pub fn network() -> Arc<dyn Transport> {
    let network: Arc<dyn Transport> = Arc::new(web::Web::new());
    #[cfg(test)]
    let network: Arc<dyn Transport> = {
        drop(network);
        struct Deaf;
        impl Transport for Deaf {
            fn post(&self, _: &str, _: &[(&str, String)], _: &[u8]) -> Option<u16> {
                None
            }
        }
        Arc::new(Deaf)
    };
    network
}

/// What one message holds: its text, the element it is about and all that still waits, so that
/// the phone can take back what does not.
fn payload(item: &Item, open: &[String]) -> Vec<u8> {
    json!({
        "title": item.kind.text(item.ticket.as_deref()),
        "anchor": item.anchor,
        "open": &open[..open.len().min(OPEN_NAMED)],
    })
    .to_string()
    .into_bytes()
}

fn send(
    to: &Subscription,
    item: &Item,
    open: &[String],
    vapid: &Vapid,
    via: &dyn Transport,
) -> Option<u16> {
    let audience = origin(&to.endpoint)?;
    let body = encrypt(
        &decode(&to.p256dh)?,
        &decode(&to.auth)?,
        &payload(item, open),
        &new_secret().ok()?,
        random::<16>().ok()?,
    )?;
    // One per thing: a later message about it replaces one not yet delivered.
    let topic = hex(&Sha256::digest(item.anchor.as_bytes())[..16]);
    let headers = [
        ("TTL", KEPT_FOR.to_owned()),
        ("Urgency", "high".to_owned()),
        ("Topic", topic),
        ("Content-Encoding", "aes128gcm".to_owned()),
        ("Content-Type", "application/octet-stream".to_owned()),
        (
            "Authorization",
            vapid.authorization(&audience, SystemTime::now()),
        ),
    ];
    via.post(&to.endpoint, &headers, &body)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub phone: String,
    pub status: Option<u16>,
}

pub fn failure_note(failed: &[Failure], names: &dyn Fn(&str) -> String) -> Option<String> {
    let (first, rest) = failed.split_first()?;
    let name = names(&first.phone);
    let why = match first.status {
        Some(status) => format!("answered {status}"),
        None => "did not answer".to_owned(),
    };
    let more = match rest.len() {
        0 => String::new(),
        1 => " 1 more phone was not notified either.".to_owned(),
        n => format!(" {n} more phones were not notified either."),
    };
    Some(format!(
        "Could not notify {name}: the push service {why}.{more}"
    ))
}

/// Sends `items` to every phone that asked for notifications. An address the push service says
/// is gone is forgotten; any other failure is not tried again. Blocks: not for the UI thread.
pub fn deliver(
    items: &[Item],
    open: &[String],
    pairing: &Mutex<Pairing>,
    vapid: &Vapid,
    via: &dyn Transport,
) -> Vec<Failure> {
    let lock = || pairing.lock().unwrap_or_else(PoisonError::into_inner);
    let phones = lock().subscriptions();
    let turn = |id: String, to: Subscription| {
        for item in items {
            // Unpaired, or subscribed anew, since.
            if !lock().subscriptions().contains(&(id.clone(), to.clone())) {
                break;
            }
            match send(&to, item, open, vapid, via) {
                Some(200..=299) => {}
                Some(404 | 410) => {
                    // Forgotten now even if the file cannot be written.
                    let _ = lock().unsubscribe(&id, &to.endpoint);
                    break;
                }
                status => return Some(Failure { phone: id, status }),
            }
        }
        None
    };
    std::thread::scope(|scope| {
        let turn = &turn;
        let turns: Vec<_> = phones
            .into_iter()
            .map(|(id, to)| scope.spawn(move || turn(id, to)))
            .collect();
        turns
            .into_iter()
            .filter_map(|t| t.join().ok().flatten())
            .collect()
    })
}

#[cfg(test)]
#[path = "push_tests.rs"]
pub(crate) mod tests;
