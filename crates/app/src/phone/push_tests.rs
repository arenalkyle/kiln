//! The published test vectors, the address that is gone, and who gets what and when.

use std::sync::Barrier;
use std::time::Instant;

use kiln_core::github::Checks;
use p256::ecdsa::VerifyingKey;
use p256::ecdsa::signature::Verifier;

use super::web::{PublicOnly, Web};
use super::*;

/// The endpoint, headers and body of a request.
type Request = (String, Vec<(String, String)>, Vec<u8>);

/// Records what would be sent and answers each request with `status`.
pub(crate) struct Fake {
    pub status: u16,
    pub sent: Mutex<Vec<Request>>,
}

impl Fake {
    pub(crate) fn new(status: u16) -> Arc<Self> {
        Arc::new(Self {
            status,
            sent: Mutex::default(),
        })
    }
}

impl Transport for Fake {
    fn post(&self, endpoint: &str, headers: &[(&str, String)], body: &[u8]) -> Option<u16> {
        let headers = headers
            .iter()
            .map(|(n, v)| ((*n).to_owned(), v.clone()))
            .collect();
        self.sent
            .lock()
            .unwrap()
            .push((endpoint.to_owned(), headers, body.to_vec()));
        Some(self.status)
    }
}

/// The keys of the example in RFC 8291, section 5.
const PHONE_PUBLIC: &str =
    "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
const PHONE_AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";

/// What a browser gives for `endpoint`.
pub(crate) fn browser(endpoint: &str) -> Value {
    json!({ "endpoint": endpoint, "keys": { "p256dh": PHONE_PUBLIC, "auth": PHONE_AUTH } })
}

#[test]
fn the_message_is_the_one_of_rfc_8291() {
    let from =
        SecretKey::from_slice(&decode("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw").unwrap())
            .unwrap();
    let salt = decode("DGv6ra1nlYgDCS1FRnbzlw").unwrap();
    let body = encrypt(
        &decode(PHONE_PUBLIC).unwrap(),
        &decode(PHONE_AUTH).unwrap(),
        b"When I grow up, I want to be a watermelon",
        &from,
        salt.try_into().unwrap(),
    )
    .unwrap();
    assert_eq!(
        URL_SAFE_NO_PAD.encode(body),
        "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocIn\
         mYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNW\
         QexSgSxsj_Qulcy4a-fN"
    );
}

/// Whether `token` is signed by the key `public` with ES256.
fn signed_by(token: &str, public: &str) -> bool {
    let (signed, signature) = token.rsplit_once('.').unwrap();
    let key = VerifyingKey::from_sec1_bytes(&decode(public).unwrap()).unwrap();
    let signature = Signature::from_slice(&decode(signature).unwrap()).unwrap();
    key.verify(signed.as_bytes(), &signature).is_ok()
}

#[test]
fn the_signature_is_that_of_rfc_8292() {
    // The example of section 2.4, which says how a token and its key are written.
    assert!(signed_by(
        "eyJ0eXAiOiJKV1QiLCJhbGciOiJFUzI1NiJ9.eyJhdWQiOiJodHRwczovL3B1c2guZXhhbXBsZS5uZXQiLCJle\
         HAiOjE0NTM1MjM3NjgsInN1YiI6Im1haWx0bzpwdXNoQGV4YW1wbGUuY29tIn0.i3CYb7t4xfxCDquptFOepC9\
         GAu_HLGkMlMuCGSK2rpiUfnK9ojFwDXb1JrErtmysazNjjvW2L9OkSSHzvoD1oA",
        "BA1Hxzyi1RUM1b5wjxsn7nGxAszw2u61m164i3MrAIxHF6YK5h4SDYic-dRuU_RCPCfA5aq9ojSwk5Y2EmClBPs",
    ));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("push.json");
    let vapid = Vapid::load(&path).unwrap();
    let header = vapid.authorization("https://push.example.net", SystemTime::UNIX_EPOCH);
    let (token, key) = header
        .strip_prefix("vapid t=")
        .and_then(|h| h.split_once(", k="))
        .unwrap();
    assert_eq!(key, vapid.public());
    assert!(signed_by(token, key));
    let claims: Value =
        serde_json::from_slice(&decode(token.split('.').nth(1).unwrap()).unwrap()).unwrap();
    assert_eq!(claims["aud"], "https://push.example.net");
    assert_eq!(claims["exp"], SIGNED_FOR);
    // The same keys from then on, and a file of a newer Kiln is left alone.
    assert_eq!(Vapid::load(&path).unwrap().public(), key);
    std::fs::write(&path, r#"{"version":2}"#).unwrap();
    assert!(Vapid::load(&path).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), r#"{"version":2}"#);
}

#[test]
fn only_https_to_the_public_internet() {
    let usable = |e: &str| Subscription::from_browser(&browser(e)).is_some();
    assert!(usable("https://push.example.net/send/abc"));
    assert!(usable("https://8.8.8.8:8443/a"));
    for endpoint in [
        "http://push.example.net/a",
        "https://user@push.example.net/a",
        "https://localhost/a",
        "https://printer/a",
        "https://box.local./a",
        "https://127.0.0.1/a",
        "https://10.1.2.3/a",
        "https://192.168.1.1/a",
        "https://169.254.169.254/a",
        "https://100.100.100.100/a",
        "https://0.0.0.0/a",
        "https://[::1]/a",
        "https://[fe80::1]/a",
        "https://[fd7a:115c:a1e0::1]/a",
        "https://[::ffff:127.0.0.1]/a",
        "https://[64:ff9b::a00:1]/a",
        "not an address",
    ] {
        assert!(!usable(endpoint), "{endpoint}");
    }
    assert!(is_public("2606:4700::1111".parse().unwrap()));
}

/// A name, or a number that only looks up as one, is checked when it is looked up.
#[test]
fn a_name_that_leads_here_is_not_connected_to() {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let web = Web::new();
    for host in ["127.0.0.1", "localhost", "2130706433"] {
        let status = web.post(&format!("https://{host}:{port}/a"), &[], b"x");
        assert_eq!(status, None, "{host}");
    }
    assert!(listener.accept().is_err(), "a connection was made");
    // The same is refused by the resolver itself, not only by a failed handshake.
    let agent = ureq::Agent::with_parts(
        ureq::Agent::config_builder().build(),
        ureq::unversioned::transport::DefaultConnector::default(),
        PublicOnly::default(),
    );
    let refused = agent.get(format!("http://127.0.0.1:{port}/")).call();
    assert!(matches!(refused, Err(ureq::Error::HostNotFound)));
}

fn item(anchor: &str) -> Item {
    Item {
        kind: Kind::Question,
        ticket: Some("TIX-4".to_owned()),
        key: anchor.to_owned(),
        anchor: anchor.to_owned(),
        aside: false,
    }
}

/// Pairs a phone that asked for notifications at `endpoint`.
fn subscribed(pairing: &mut Pairing, endpoint: &str) -> String {
    let (now, clock) = (Instant::now(), SystemTime::now());
    pairing.begin(now, clock).unwrap();
    let code = pairing.code(now, clock).unwrap().to_string();
    pairing.redeem(&code, "p", None, now, clock).unwrap();
    let id = pairing.phones().last().unwrap().id.clone();
    let subscription = Subscription::from_browser(&browser(endpoint)).unwrap();
    pairing.subscribe(&id, subscription).unwrap();
    id
}

#[test]
fn an_address_that_is_gone_is_forgotten_and_the_phone_stays_paired() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("phones.json");
    let pairing = Mutex::new(Pairing::load(&path));
    let id = subscribed(&mut pairing.lock().unwrap(), "https://push.example.net/a");
    let to = Subscription::from_browser(&browser("https://push.example.net/a")).unwrap();
    let vapid = Vapid::load(&dir.path().join("push.json")).unwrap();
    let items = [item("session-1"), item("session-2")];
    let failing = Fake::new(500);
    deliver(&items, &[], &pairing, &vapid, failing.as_ref());
    assert_eq!(failing.sent.lock().unwrap().len(), 2);
    assert_eq!(Pairing::load(&path).subscriptions().len(), 1);
    for gone in [404, 410] {
        let fake = Fake::new(gone);
        deliver(&items, &[], &pairing, &vapid, fake.as_ref());
        assert_eq!(fake.sent.lock().unwrap().len(), 1, "{gone}");
        let saved = Pairing::load(&path);
        assert!(saved.subscriptions().is_empty());
        assert_eq!(saved.phones().len(), 1);
        pairing.lock().unwrap().subscribe(&id, to.clone()).unwrap();
    }
    // Paired again, the phone's browser gives the same address: it is not told twice.
    let again = subscribed(&mut pairing.lock().unwrap(), "https://push.example.net/a");
    assert_eq!(pairing.lock().unwrap().subscriptions(), [(again, to)]);
}

struct Stuck {
    first: String,
    second: String,
    gate: Barrier,
    posted: Mutex<Vec<String>>,
}

impl Transport for Stuck {
    fn post(&self, endpoint: &str, _: &[(&str, String)], _: &[u8]) -> Option<u16> {
        self.posted.lock().unwrap().push(endpoint.to_owned());
        if endpoint == self.first || endpoint == self.second {
            self.gate.wait();
        }
        Some(201)
    }
}

#[test]
fn a_slow_address_holds_up_no_other_phone() {
    let (first, second) = (
        "https://push.example.net/a".to_owned(),
        "https://other.example.net/b".to_owned(),
    );
    let dir = tempfile::tempdir().unwrap();
    let pairing = Arc::new(Mutex::new(Pairing::load(&dir.path().join("phones.json"))));
    subscribed(&mut pairing.lock().unwrap(), &first);
    subscribed(&mut pairing.lock().unwrap(), &second);
    let vapid = Vapid::load(&dir.path().join("push.json")).unwrap();
    let via = Arc::new(Stuck {
        first: first.clone(),
        second: second.clone(),
        gate: Barrier::new(2),
        posted: Mutex::default(),
    });
    let (done, ended) = std::sync::mpsc::channel();
    let stuck = via.clone();
    std::thread::spawn(move || {
        deliver(&[item("session-1")], &[], &pairing, &vapid, stuck.as_ref());
        done.send(()).unwrap();
    });
    assert!(ended.recv_timeout(Duration::from_secs(10)).is_ok());
    let mut posted = via.posted.lock().unwrap().clone();
    posted.sort();
    assert_eq!(posted, [second, first]);
}

#[test]
fn a_failed_send_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let pairing = Mutex::new(Pairing::load(&dir.path().join("phones.json")));
    let id = subscribed(&mut pairing.lock().unwrap(), "https://push.example.net/a");
    let vapid = Vapid::load(&dir.path().join("push.json")).unwrap();
    let send = |via: &dyn Transport| deliver(&[item("session-1")], &[], &pairing, &vapid, via);
    let note = |failed: &[Failure]| failure_note(failed, &|_| "Pixel".to_owned());

    let failed = send(Fake::new(413).as_ref());
    assert_eq!(
        failed,
        [Failure {
            phone: id,
            status: Some(413)
        }]
    );
    assert_eq!(
        note(&failed).as_deref(),
        Some("Could not notify Pixel: the push service answered 413.")
    );
    assert_eq!(
        note(&send(network().as_ref())).as_deref(),
        Some("Could not notify Pixel: the push service did not answer.")
    );
    assert_eq!(note(&send(Fake::new(201).as_ref())), None);
    assert_eq!(note(&send(Fake::new(410).as_ref())), None);
    assert!(pairing.lock().unwrap().subscriptions().is_empty());

    for endpoint in ["a", "b", "c"] {
        let endpoint = format!("https://push.example.net/{endpoint}");
        subscribed(&mut pairing.lock().unwrap(), &endpoint);
    }
    assert_eq!(
        note(&send(Fake::new(413).as_ref())).as_deref(),
        Some(
            "Could not notify Pixel: the push service answered 413. \
             2 more phones were not notified either."
        )
    );
}

#[test]
fn a_message_says_the_kind_and_the_ticket_and_is_sent_to_each_phone() {
    let dir = tempfile::tempdir().unwrap();
    let pairing = Mutex::new(Pairing::load(&dir.path().join("phones.json")));
    subscribed(&mut pairing.lock().unwrap(), "https://push.example.net/a");
    subscribed(&mut pairing.lock().unwrap(), "https://other.example.net/b");
    let vapid = Vapid::load(&dir.path().join("push.json")).unwrap();
    let fake = Fake::new(201);
    deliver(&[item("session-1")], &[], &pairing, &vapid, fake.as_ref());
    let sent = fake.sent.lock().unwrap();
    assert_eq!(sent.len(), 2);
    assert!(sent[0].1.iter().any(|(n, v)| n == "TTL" && v == KEPT_FOR));
    let text: Value = serde_json::from_slice(&payload(&item("session-1"), &[])).unwrap();
    assert_eq!(text["title"], "TIX-4 has a question for you");
    assert_eq!(Kind::Decision.text(None), "Kiln has a decision for you");
    let many = vec!["card-0123456789012345678901234567".to_owned(); 500];
    assert!(payload(&item("session-1"), &many).len() < 3000);
}

#[test]
fn only_what_is_new_is_told_once() {
    let mut watch = Watch::default();
    let (one, two) = (item("session-1"), item("session-2"));
    assert!(
        watch
            .news("a", Source::Waits, std::slice::from_ref(&one))
            .is_empty()
    );
    let both = [one.clone(), two.clone()];
    assert_eq!(
        watch.news("a", Source::Waits, &both),
        std::slice::from_ref(&two)
    );
    assert!(watch.news("a", Source::Waits, &both).is_empty());
    // Another source is old at its own first read.
    let ghost = Item::of_ghost("TIX-9");
    assert!(watch.news("a", Source::Ghosts, &[]).is_empty());
    let failed = [ghost.clone()];
    assert_eq!(
        watch.news("a", Source::Ghosts, &failed),
        std::slice::from_ref(&ghost)
    );
    assert!(watch.news("a", Source::Ghosts, &[]).is_empty());
    assert_eq!(watch.news("a", Source::Ghosts, &failed), [ghost]);
    // Another Workspace starts over.
    assert!(watch.news("b", Source::Waits, &both).is_empty());
    let aside = Item {
        aside: true,
        ..item("card-1")
    };
    assert!(watch.news("b", Source::Waits, &[aside]).is_empty());
    assert!(watch.news("b", Source::Waits, &[item("card-1")]).is_empty());
}

#[test]
fn nothing_while_muted_or_at_the_computer_and_no_kind_switched_off() {
    let news = || vec![item("session-1"), Item::of_ghost("TIX-9")];
    assert_eq!(due(news(), false, false, &[]).len(), 2);
    assert!(due(news(), true, false, &[]).is_empty());
    assert!(due(news(), false, true, &[]).is_empty());
    let off = ["question".to_owned()];
    assert_eq!(due(news(), false, false, &off), [Item::of_ghost("TIX-9")]);
}

#[test]
fn which_cards_are_told_of() {
    let pr = |failed| {
        let facts = PrFacts {
            repo: "o/r".to_owned(),
            number: 1,
            checks: Checks {
                failed,
                ..Checks::default()
            },
            ..PrFacts::default()
        };
        pr_card::new_card("ws", &facts)
    };
    assert_eq!(Item::of_card(&pr(0)).unwrap().kind, Kind::PullRequest);
    assert_eq!(Item::of_card(&pr(1)), None);
    let mut card = Card::new(CardKind::Decision, "t", "ws");
    assert_eq!(Item::of_card(&card).unwrap().kind, Kind::Decision);
    card.meta = json!({ "type": kiln_core::ghost::PERMISSION_META });
    assert_eq!(Item::of_card(&card).unwrap().kind, Kind::Permission);
    assert_eq!(Item::of_card(&Card::new(CardKind::Info, "t", "ws")), None);
}
