//! Loopback tests: the host's session engine against a scripted phone, no socket, no app.
//! Every scenario records the whole conversation (plain and sealed frames, both directions) to
//! `fixtures/v1/<name>.jsonl` with fixed keys, so the bytes are deterministic. The TypeScript
//! client replays the same files (`typescript/client/test/replay.test.mjs`).
//!
//! `UPDATE_FIXTURES=1 cargo test -p nervedeck-link-host` rewrites them; otherwise a changed byte fails.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use nervedeck_link_host::noise::{self, Link, Pattern, StaticKey};
use nervedeck_link_host::protocol::{Command, Features, InputFrame};
use nervedeck_link_host::{
    run_with, Caller, Device, Inbound, InputSink, Io, LinkBackend, Options, Outbound, PairDecision, PairRequest, SessionHandle,
    SessionOpen,
};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, oneshot, watch, Notify};

const PHONE_S: [u8; 32] = [1; 32];
const PHONE_E: [u8; 32] = [2; 32];
const PC_S: [u8; 32] = [3; 32];
const PC_E: [u8; 32] = [4; 32];
const PC_ID: &str = "pc-test-0001";
const PHONE_ID: &str = "phone-0000-0001";

fn peer() -> SocketAddr {
    "192.168.1.50:40000".parse().unwrap()
}

// ── the app, faked ───────────────────────────────────────────────────────────────────────────

struct Sink {
    log: Arc<Mutex<Vec<InputFrame>>>,
    released: Arc<AtomicUsize>,
}
impl InputSink for Sink {
    fn push(&self, frame: InputFrame) {
        self.log.lock().unwrap().push(frame);
    }
}
impl Drop for Sink {
    fn drop(&mut self) {
        self.released.fetch_add(1, Ordering::SeqCst);
    }
}

struct Mock {
    key: StaticKey,
    devices: Mutex<Vec<(String, Device)>>, // (public key b64, device)
    pairing: Mutex<Option<oneshot::Sender<PairDecision>>>,
    refuse: Mutex<Option<String>>,
    perms: Mutex<Option<watch::Sender<Features>>>,
    out: Mutex<Option<mpsc::UnboundedSender<String>>>,
    bus: broadcast::Sender<String>,
    input_log: Arc<Mutex<Vec<InputFrame>>>,
    released: Arc<AtomicUsize>,
    cancel: Arc<Notify>,
    closed: AtomicUsize,
    cancelled_pairings: AtomicUsize,
    noted_phone_ids: Mutex<Vec<String>>,
    commands: Mutex<Vec<String>>,
}

impl Mock {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            key: StaticKey::from_private(PC_S.to_vec()).unwrap(),
            devices: Mutex::default(),
            pairing: Mutex::default(),
            refuse: Mutex::default(),
            perms: Mutex::default(),
            out: Mutex::default(),
            bus: broadcast::channel(16).0,
            input_log: Arc::default(),
            released: Arc::default(),
            cancel: Arc::new(Notify::new()),
            closed: AtomicUsize::new(0),
            cancelled_pairings: AtomicUsize::new(0),
            noted_phone_ids: Mutex::default(),
            commands: Mutex::default(),
        })
    }

    fn know_phone(&self, features: Features) {
        let key = noise::encode_b64(&noise::public_of(&PHONE_S).unwrap());
        self.devices.lock().unwrap().push((key, Device { id: "dev1".into(), label: "NerveDeck".into(), features }));
    }
}

#[async_trait]
impl LinkBackend for Mock {
    fn host_name(&self) -> String {
        "test-pc".into()
    }
    fn pc_id(&self) -> String {
        PC_ID.into()
    }
    fn static_key(&self) -> &StaticKey {
        &self.key
    }
    fn device_by_key(&self, key_b64: &str) -> Option<Device> {
        self.devices.lock().unwrap().iter().find(|(k, _)| k == key_b64).map(|(_, d)| d.clone())
    }
    fn note_phone_id(&self, _device_id: &str, phone_id: &str) {
        self.noted_phone_ids.lock().unwrap().push(phone_id.to_owned());
    }
    fn begin_pairing(&self, _req: &PairRequest) -> Result<oneshot::Receiver<PairDecision>, String> {
        if let Some(why) = self.refuse.lock().unwrap().clone() {
            return Err(why);
        }
        let (tx, rx) = oneshot::channel();
        *self.pairing.lock().unwrap() = Some(tx);
        Ok(rx)
    }
    fn cancel_pairing(&self, _client_id: &str) {
        self.cancelled_pairings.fetch_add(1, Ordering::SeqCst);
    }
    fn complete_pairing(&self, client_id: &str, label: &str, _phone_id: Option<&str>, key_b64: &str) -> Features {
        let f = Features::default();
        self.devices.lock().unwrap().push((key_b64.to_owned(), Device { id: client_id.into(), label: label.into(), features: f }));
        f
    }
    fn session_opened(&self, open: SessionOpen) -> SessionHandle {
        *self.perms.lock().unwrap() = Some(open.perms);
        *self.out.lock().unwrap() = Some(open.out);
        SessionHandle { id: 7, cancel: Arc::clone(&self.cancel), events: self.bus.subscribe() }
    }
    fn session_closed(&self, id: u64) {
        assert_eq!(id, 7);
        self.closed.fetch_add(1, Ordering::SeqCst);
    }
    async fn command(&self, _caller: &Caller, cmd: Command, params: Value) -> Result<Value, String> {
        self.commands.lock().unwrap().push(cmd.name().to_owned());
        match cmd {
            Command::Ping => Ok(Value::Null),
            Command::DeckViewOpen => Ok(Value::String("[]".into())),
            Command::DeckViewIntent if params["slice_id"] == "boom" => Err("slice failed".into()),
            _ => Ok(json!({ "cmd": cmd.name() })),
        }
    }
    fn open_input(&self, _caller: &Caller, _out: mpsc::UnboundedSender<String>) -> Option<Box<dyn InputSink>> {
        Some(Box::new(Sink { log: Arc::clone(&self.input_log), released: Arc::clone(&self.released) }))
    }
}

// ── the phone, scripted ──────────────────────────────────────────────────────────────────────

struct Phone {
    to_host: mpsc::Sender<Inbound>,
    from_host: mpsc::UnboundedReceiver<Outbound>,
    link: Option<Link>,
    hs: Option<noise::HandshakeState>,
    // One JSON object per line, keys in a fixed order (not at the mercy of serde_json's `preserve_order`,
    // which another crate's tests may switch on).
    lines: Vec<String>,
    seq: u32,
}

impl Phone {
    fn line(&mut self, dir: &str, kind: &str, wire: &str, text: &str) {
        let js = |s: &str| serde_json::to_string(s).unwrap();
        self.lines.push(format!(r#"{{"dir":{},"kind":{},"text":{},"wire":{}}}"#, js(dir), js(kind), js(text), js(wire)));
    }

    async fn send_plain(&mut self, text: &str) {
        self.line("phone->pc", "plain", text, text);
        self.to_host.send(Inbound::Text(text.to_owned())).await.unwrap();
    }

    /// The phone's first frame. `pc_key`: the key it pins for IK (None = XX).
    async fn noise_init(&mut self, pattern: Pattern, pc_id: Option<&str>, pc_key: Option<Vec<u8>>) {
        let own = StaticKey::from_private(PHONE_S.to_vec()).unwrap();
        let mut hs = noise::initiator(pattern, &own, pc_key.as_deref(), Some(&PHONE_E)).unwrap();
        let mut buf = [0u8; 1024];
        let n = hs.write_message(&[], &mut buf).unwrap();
        let name = if pattern == Pattern::Xx { "XX" } else { "IK" };
        let pc_id = pc_id.map_or("null".to_owned(), |p| format!("\"{p}\""));
        let text = format!(r#"{{"type":"noise","v":1,"pattern":"{name}","pc_id":{pc_id},"msg":"{}"}}"#, noise::encode_b64(&buf[..n]));
        self.hs = Some(hs);
        self.send_plain(&text).await;
    }

    /// The host's plain reply; XX then answers with the third message. Finishes the link.
    async fn finish_handshake(&mut self, pattern: Pattern) {
        let reply = self.recv_plain().await.expect("a noise reply");
        let v: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(v["type"], "noise", "{reply}");
        let mut hs = self.hs.take().unwrap();
        let mut buf = [0u8; 1024];
        hs.read_message(&noise::decode_b64(v["msg"].as_str().unwrap()).unwrap(), &mut buf).unwrap();
        if pattern == Pattern::Xx {
            let n = hs.write_message(&[], &mut buf).unwrap();
            let text = format!(r#"{{"type":"noise","msg":"{}"}}"#, noise::encode_b64(&buf[..n]));
            self.send_plain(&text).await;
        }
        self.link = Some(Link::new(hs.into_transport_mode().unwrap()));
    }

    async fn send(&mut self, text: &str) {
        let frames = self.link.as_mut().unwrap().seal(text).unwrap();
        for f in &frames {
            self.line("phone->pc", "sealed", f, text);
            self.to_host.send(Inbound::Text(f.clone())).await.unwrap();
        }
    }

    async fn hello(&mut self, pair: bool) {
        self.send(&format!(r#"{{"type":"hello","label":"NerveDeck","phone_id":"{PHONE_ID}","pair":{pair}}}"#)).await;
    }

    async fn cmd(&mut self, cmd: &str, params: &str) -> Value {
        self.seq += 1;
        let id = self.seq;
        self.send(&format!(r#"{{"id":"{id}","cmd":"{cmd}","params":{params}}}"#)).await;
        let reply = self.recv().await.expect("a reply");
        let v: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(v["id"], id.to_string(), "{reply}");
        v
    }

    /// Next frame from the host, skipping transport pings; None = the host closed.
    async fn next_out(&mut self) -> Option<String> {
        loop {
            match tokio::time::timeout(Duration::from_secs(300), self.from_host.recv()).await.expect("host went quiet") {
                Some(Outbound::Text(t)) => return Some(t),
                Some(Outbound::Ping) => continue,
                Some(Outbound::Binary(_)) => panic!("a binary frame to a client that did not ask for binary mode"),
                None => return None,
            }
        }
    }

    async fn recv_plain(&mut self) -> Option<String> {
        match self.next_out().await {
            Some(t) => {
                self.line("pc->phone", "plain", &t, &t);
                Some(t)
            }
            None => {
                self.line("pc->phone", "closed", "", "");
                None
            }
        }
    }

    /// The next sealed frame, decrypted; None = the host closed.
    async fn recv(&mut self) -> Option<String> {
        match self.next_out().await {
            Some(wire) => {
                let text = self.link.as_mut().unwrap().open(&wire).unwrap().expect("one-chunk frame");
                self.line("pc->phone", "sealed", &wire, &text);
                Some(text)
            }
            None => {
                self.line("pc->phone", "closed", "", "");
                None
            }
        }
    }

    async fn recv_json(&mut self) -> Value {
        serde_json::from_str(&self.recv().await.expect("a frame")).unwrap()
    }
}

/// Run `script` against a fresh session and check (or rewrite) its fixture.
async fn scenario<F, Fut>(name: &str, backend: Arc<Mock>, script: F)
where
    F: FnOnce(Phone, Arc<Mock>) -> Fut,
    Fut: std::future::Future<Output = Phone>,
{
    let (to_host, rx) = mpsc::channel(64);
    let (tx, from_host) = mpsc::unbounded_channel();
    let be: Arc<dyn LinkBackend> = backend.clone();
    let session = tokio::spawn(run_with(Io { rx, tx }, peer(), be, Options { ephemeral: Some(PC_E.to_vec()) }));
    let phone = Phone { to_host, from_host, link: None, hs: None, lines: vec![], seq: 0 };
    let phone = script(phone, backend).await;
    let Phone { to_host, lines, .. } = phone;
    drop(to_host);
    // The host ends the session once the phone is gone.
    tokio::time::timeout(Duration::from_secs(300), session).await.expect("session ends").unwrap();
    record(name, &lines);
}

fn record(name: &str, lines: &[String]) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/v1").join(format!("{name}.jsonl"));
    let want: String = lines.iter().map(|l| l.clone() + "\n").collect();
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, &want).unwrap();
        return;
    }
    // A Windows checkout with core.autocrlf gives the fixture CRLF line ends (.gitattributes pins LF
    // too); the recorded lines are LF on every OS.
    let have = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    assert_eq!(have, want, "fixture {name} changed: UPDATE_FIXTURES=1 cargo test -p nervedeck-link-host");
}

fn pc_public() -> Vec<u8> {
    noise::public_of(&PC_S).unwrap()
}

// ── scenarios ────────────────────────────────────────────────────────────────────────────────

#[tokio::test(start_paused = true)]
async fn xx_pair_approve_then_commands() {
    let mock = Mock::new();
    scenario("xx-pair-approve", mock.clone(), |mut p, m| async move {
        p.noise_init(Pattern::Xx, Some(PC_ID), None).await;
        p.finish_handshake(Pattern::Xx).await;
        p.hello(true).await;
        let pending = p.recv_json().await;
        assert_eq!(pending["type"], "approval_pending");
        assert_eq!(pending["code"].as_str().unwrap().len(), 6);
        m.pairing.lock().unwrap().take().unwrap().send(PairDecision::Approve).unwrap();
        let approved = p.recv_json().await;
        assert_eq!(approved, json!({ "type": "approved", "features": { "deck": true, "mouse": false, "keyboard": false, "gamepad": false, "presenter": false } }));

        assert_eq!(p.cmd("ping", "{}").await["ok"], true);
        assert_eq!(p.cmd("deck_view_open", "{}").await["result"], "[]");
        let slice = p.cmd("deck_view_intent", r#"{"menu_id":"m","slice_id":"boom","trigger":"press","auto_close":false}"#).await;
        assert_eq!((slice["ok"].as_bool(), slice["error"].as_str()), (Some(false), Some("slice failed")));
        // Modes that are off, names that don't exist: forbidden, and the app never hears of them.
        assert_eq!(p.cmd("remote_overlay", r#"{"verb":"toggle"}"#).await["error"], "forbidden");
        assert_eq!(p.cmd("rm_rf", "{}").await["error"], "forbidden");
        // An input frame of a mode that is off is dropped silently; the next command still answers.
        p.send(r#"{"input":"move","dx":3,"dy":4}"#).await;
        assert_eq!(p.cmd("set_device_info", "{}").await["ok"], true);
        let _ = m;
        p
    })
    .await;
    assert_eq!(mock.commands.lock().unwrap().as_slice(), ["ping", "deck_view_open", "deck_view_intent", "set_device_info"]);
    assert!(mock.input_log.lock().unwrap().is_empty(), "mouse is off");
    assert_eq!(mock.closed.load(Ordering::SeqCst), 1);
    assert_eq!(mock.noted_phone_ids.lock().unwrap().len(), 0, "a new phone is stored by complete_pairing");
}

#[tokio::test(start_paused = true)]
async fn ik_known_device_input_events_and_permission_changes() {
    let mock = Mock::new();
    mock.know_phone(Features { mouse: true, ..Features::default() });
    scenario("ik-known-device", mock.clone(), |mut p, m| async move {
        p.noise_init(Pattern::Ik, Some(PC_ID), Some(pc_public())).await;
        p.finish_handshake(Pattern::Ik).await;
        p.hello(false).await;
        let approved = p.recv_json().await;
        assert_eq!(approved["features"]["mouse"], true);
        assert_eq!(m.noted_phone_ids.lock().unwrap().as_slice(), [PHONE_ID]);

        // Mouse input reaches the app, in order.
        p.send(r#"{"input":"move","dx":1,"dy":2}"#).await;
        p.send(r#"{"input":"button","button":"left","down":true}"#).await;
        assert_eq!(p.cmd("ping", "{}").await["ok"], true);
        assert_eq!(m.input_log.lock().unwrap().len(), 2);
        assert_eq!(m.released.load(Ordering::SeqCst), 0);

        // A bus event of the deck reaches a phone with the deck on.
        m.bus.send(json!({ "event": "deck-tiles", "payload": { "n": 1 } }).to_string()).unwrap();
        let ev = p.recv_json().await;
        assert_eq!((ev["event"].as_str(), ev["payload"]["n"].as_i64()), (Some("deck-tiles"), Some(1)));

        // The user turns the mouse off: its input is let go and the phone is told.
        let tx = m.perms.lock().unwrap().clone().unwrap();
        tx.send_replace(Features::default());
        let ev = p.recv_json().await;
        assert_eq!(ev["event"], "permissions");
        assert_eq!(ev["payload"]["mouse"], false);
        assert_eq!(m.released.load(Ordering::SeqCst), 1, "held input released on a permission change");
        p.send(r#"{"input":"move","dx":1,"dy":2}"#).await;
        assert_eq!(p.cmd("ping", "{}").await["ok"], true);
        assert_eq!(m.input_log.lock().unwrap().len(), 2, "mouse is off now");
        p
    })
    .await;
    assert_eq!(mock.closed.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn disconnect_releases_held_input() {
    let mock = Mock::new();
    mock.know_phone(Features { keyboard: true, ..Features::default() });
    scenario("input-released-on-disconnect", mock.clone(), |mut p, _m| async move {
        p.noise_init(Pattern::Ik, Some(PC_ID), Some(pc_public())).await;
        p.finish_handshake(Pattern::Ik).await;
        p.hello(false).await;
        p.recv_json().await;
        p.send(r#"{"input":"key","vk":160,"down":true}"#).await;
        assert_eq!(p.cmd("ping", "{}").await["ok"], true);
        p
    })
    .await;
    assert_eq!(mock.input_log.lock().unwrap().len(), 1);
    assert_eq!(mock.released.load(Ordering::SeqCst), 1, "a held key is let go when the phone leaves");
}

#[tokio::test(start_paused = true)]
async fn bus_events_follow_the_deck_switch() {
    let mock = Mock::new();
    mock.know_phone(Features { deck: false, mouse: true, ..Features::default() });
    // Not a fixture: a quiet phone is hard to record deterministically.
    let (to_host, rx) = mpsc::channel(64);
    let (tx, from_host) = mpsc::unbounded_channel();
    let be: Arc<dyn LinkBackend> = mock.clone();
    let session = tokio::spawn(run_with(Io { rx, tx }, peer(), be, Options::default()));
    let mut p = Phone { to_host, from_host, link: None, hs: None, lines: vec![], seq: 0 };
    p.noise_init(Pattern::Ik, None, Some(pc_public())).await;
    p.finish_handshake(Pattern::Ik).await;
    p.hello(false).await;
    p.recv_json().await;
    mock.bus.send(json!({ "event": "deck-tiles", "payload": 1 }).to_string()).unwrap();
    mock.bus.send(json!({ "event": "deck-view", "payload": 1 }).to_string()).unwrap();
    // `pad-rumble` is not gated by the deck switch: it comes through, and nothing came before it.
    mock.out.lock().unwrap().clone().unwrap().send(json!({ "event": "pad-rumble", "payload": {} }).to_string()).unwrap();
    assert_eq!(p.recv_json().await["event"], "pad-rumble");
    // Deck commands are refused while the deck is off.
    assert_eq!(p.cmd("deck_view_open", "{}").await["error"], "forbidden");
    drop(p);
    session.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn refusals_before_the_link_exists() {
    // another PC took this address
    scenario("denied-other-pc", Mock::new(), |mut p, _| async move {
        p.noise_init(Pattern::Xx, Some("some-other-pc"), None).await;
        assert_eq!(p.recv_plain().await.as_deref(), Some(r#"{"type":"denied","reason":"other-pc"}"#));
        assert_eq!(p.recv_plain().await, None);
        p
    })
    .await;
    // IK with a key that is not this PC's
    scenario("denied-pc-key-changed", Mock::new(), |mut p, _| async move {
        p.noise_init(Pattern::Ik, Some(PC_ID), Some(noise::public_of(&[9; 32]).unwrap())).await;
        assert_eq!(p.recv_plain().await.as_deref(), Some(r#"{"type":"denied","reason":"pc-key-changed"}"#));
        assert_eq!(p.recv_plain().await, None);
        p
    })
    .await;
    // a pattern that does not exist
    scenario("denied-bad-pattern", Mock::new(), |mut p, _| async move {
        p.send_plain(r#"{"type":"noise","v":1,"pattern":"NN","pc_id":null,"msg":"AAAA"}"#).await;
        assert_eq!(p.recv_plain().await.as_deref(), Some(r#"{"type":"denied","reason":"handshake-failed"}"#));
        assert_eq!(p.recv_plain().await, None);
        p
    })
    .await;
    // a phone from before the encrypted link: told to update; with a saved token it is just closed
    scenario("denied-old-hello", Mock::new(), |mut p, _| async move {
        p.send_plain(r#"{"type":"hello","label":"NerveDeck"}"#).await;
        let r = p.recv_plain().await.unwrap();
        assert!(r.contains("Update the NerveDeck phone app"), "{r}");
        assert_eq!(p.recv_plain().await, None);
        p
    })
    .await;
    scenario("denied-old-hello-with-token", Mock::new(), |mut p, _| async move {
        p.send_plain(r#"{"type":"hello","label":"NerveDeck","token":"abc"}"#).await;
        assert_eq!(p.recv_plain().await, None, "closed without a word");
        p
    })
    .await;
    scenario("denied-garbage", Mock::new(), |mut p, _| async move {
        p.send_plain("not json").await;
        let r = p.recv_plain().await.unwrap();
        assert!(r.contains("Update the NerveDeck phone app"), "{r}");
        assert_eq!(p.recv_plain().await, None);
        p
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn refusals_after_the_link_exists() {
    // unknown phone, background reconnect (pair:false): a quiet "not-approved"
    scenario("denied-not-approved", Mock::new(), |mut p, _| async move {
        p.noise_init(Pattern::Ik, Some(PC_ID), Some(pc_public())).await;
        p.finish_handshake(Pattern::Ik).await;
        p.hello(false).await;
        assert_eq!(p.recv_json().await, json!({ "type": "denied", "reason": "not-approved" }));
        assert_eq!(p.recv().await, None);
        p
    })
    .await;
    // the user says no
    let mock = Mock::new();
    scenario("pair-denied-by-user", mock.clone(), |mut p, m| async move {
        p.noise_init(Pattern::Xx, Some(PC_ID), None).await;
        p.finish_handshake(Pattern::Xx).await;
        p.hello(true).await;
        assert_eq!(p.recv_json().await["type"], "approval_pending");
        m.pairing.lock().unwrap().take().unwrap().send(PairDecision::Deny("denied by user".into())).unwrap();
        assert_eq!(p.recv_json().await, json!({ "type": "denied", "reason": "denied by user" }));
        assert_eq!(p.recv().await, None);
        p
    })
    .await;
    assert!(mock.devices.lock().unwrap().is_empty());
    // nobody answers for 120 s
    let mock = Mock::new();
    scenario("pair-timeout", mock.clone(), |mut p, _| async move {
        p.noise_init(Pattern::Xx, Some(PC_ID), None).await;
        p.finish_handshake(Pattern::Xx).await;
        p.hello(true).await;
        assert_eq!(p.recv_json().await["type"], "approval_pending");
        assert_eq!(p.recv_json().await, json!({ "type": "denied", "reason": "approval timed out" }));
        assert_eq!(p.recv().await, None);
        p
    })
    .await;
    assert_eq!(mock.cancelled_pairings.load(Ordering::SeqCst), 1);
    // the app refuses at once (too many pending / recently denied)
    let mock = Mock::new();
    *mock.refuse.lock().unwrap() = Some("too many pending approval requests".into());
    scenario("pair-refused", mock, |mut p, _| async move {
        p.noise_init(Pattern::Xx, Some(PC_ID), None).await;
        p.finish_handshake(Pattern::Xx).await;
        p.hello(true).await;
        assert_eq!(p.recv_json().await, json!({ "type": "denied", "reason": "too many pending approval requests" }));
        assert_eq!(p.recv().await, None);
        p
    })
    .await;
    // a sealed first frame that is not hello
    scenario("denied-not-hello", Mock::new(), |mut p, _| async move {
        p.noise_init(Pattern::Ik, Some(PC_ID), Some(pc_public())).await;
        p.finish_handshake(Pattern::Ik).await;
        p.send(r#"{"id":"1","cmd":"ping","params":{}}"#).await;
        assert_eq!(p.recv_json().await, json!({ "type": "denied", "reason": "expected hello frame" }));
        assert_eq!(p.recv().await, None);
        p
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn the_user_removing_a_device_closes_it() {
    let mock = Mock::new();
    mock.know_phone(Features::default());
    scenario("revoked-while-connected", mock.clone(), |mut p, m| async move {
        p.noise_init(Pattern::Ik, Some(PC_ID), Some(pc_public())).await;
        p.finish_handshake(Pattern::Ik).await;
        p.hello(false).await;
        p.recv_json().await;
        m.cancel.notify_one();
        assert_eq!(p.recv().await, None);
        p
    })
    .await;
    assert_eq!(mock.closed.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn a_silent_phone_is_dropped_after_the_idle_timeout() {
    let mock = Mock::new();
    mock.know_phone(Features::default());
    let (to_host, rx) = mpsc::channel(64);
    let (tx, from_host) = mpsc::unbounded_channel();
    let be: Arc<dyn LinkBackend> = mock.clone();
    let session = tokio::spawn(run_with(Io { rx, tx }, peer(), be, Options::default()));
    let mut p = Phone { to_host, from_host, link: None, hs: None, lines: vec![], seq: 0 };
    p.noise_init(Pattern::Ik, None, Some(pc_public())).await;
    p.finish_handshake(Pattern::Ik).await;
    p.hello(false).await;
    p.recv_json().await;
    // Say nothing: pings go out every 20 s, then the host gives up (60 s of silence).
    let mut pings = 0;
    loop {
        match tokio::time::timeout(Duration::from_secs(300), p.from_host.recv()).await.unwrap() {
            Some(Outbound::Ping) => pings += 1,
            Some(Outbound::Text(_)) => {}
            Some(Outbound::Binary(_)) => panic!("a binary frame to a client that did not ask for binary mode"),
            None => break,
        }
    }
    // Ticks at 0, 20, 40, 60 s; at 80 s the phone has been silent for more than 60 s.
    assert_eq!(pings, 4);
    session.await.unwrap();
    assert_eq!(mock.closed.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn a_client_that_declares_layers_gets_only_those() {
    let mock = Mock::new();
    mock.know_phone(Features { mouse: true, ..Features::default() });
    scenario("versioned-deck-only", mock.clone(), |mut p, m| async move {
        p.noise_init(Pattern::Ik, Some(PC_ID), Some(pc_public())).await;
        p.finish_handshake(Pattern::Ik).await;
        p.send(&format!(r#"{{"type":"hello","label":"Deck page","phone_id":"{PHONE_ID}","pair":false,"protocol":1,"caps":{{"layers":["deck","theme"]}}}}"#)).await;
        let approved = p.recv_json().await;
        assert_eq!(approved["protocol"], 1);
        assert_eq!(approved["layers"], json!(["session", "deck", "theme"]), "no control, though the mouse is on");
        assert_eq!(p.cmd("deck_view_open", "{}").await["ok"], true);
        assert_eq!(p.cmd("set_device_info", "{}").await["ok"], true);
        assert_eq!(p.cmd("control_recheck", "{}").await["error"], "forbidden");
        assert_eq!(p.cmd("remote_overlay", r#"{"verb":"toggle"}"#).await["error"], "forbidden");
        // Input of a layer it never declared never starts an input thread.
        p.send(r#"{"input":"move","dx":1,"dy":2}"#).await;
        assert_eq!(p.cmd("ping", "{}").await["ok"], true);
        assert!(m.input_log.lock().unwrap().is_empty());
        // Control-layer events are not sent to it either.
        m.out.lock().unwrap().clone().unwrap().send(json!({ "event": "control-error", "payload": {} }).to_string()).unwrap();
        m.out.lock().unwrap().clone().unwrap().send(json!({ "event": "theme", "payload": { "id": "t" } }).to_string()).unwrap();
        assert_eq!(p.recv_json().await["event"], "theme");
        p
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_deck_view_client_gets_its_view() {
    let mock = Mock::new();
    mock.know_phone(Features::default());
    scenario("versioned-deck-view", mock.clone(), |mut p, m| async move {
        p.noise_init(Pattern::Ik, Some(PC_ID), Some(pc_public())).await;
        p.finish_handshake(Pattern::Ik).await;
        p.send(&format!(r#"{{"type":"hello","label":"Phone","phone_id":"{PHONE_ID}","pair":false,"protocol":1,"caps":{{"deck_view":true}}}}"#)).await;
        let approved = p.recv_json().await;
        assert_eq!(approved["protocol"], 1);
        assert_eq!(p.cmd("deck_view_open", r#"{"cols":4,"rows":4}"#).await["ok"], true);
        // The per-device view goes out.
        m.out.lock().unwrap().clone().unwrap().send(json!({ "event": "deck-view", "payload": { "rev": 1 } }).to_string()).unwrap();
        assert_eq!(p.recv_json().await["event"], "deck-view");
        p
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_deck_view_is_not_sent_once_the_deck_is_off() {
    let mock = Mock::new();
    mock.know_phone(Features { deck: false, mouse: true, ..Features::default() });
    scenario("deck-view-deck-off", mock.clone(), |mut p, m| async move {
        p.noise_init(Pattern::Ik, Some(PC_ID), Some(pc_public())).await;
        p.finish_handshake(Pattern::Ik).await;
        p.send(&format!(r#"{{"type":"hello","label":"Phone","phone_id":"{PHONE_ID}","pair":false}}"#)).await;
        p.recv_json().await;
        assert_eq!(p.cmd("deck_view_intent", r#"{"intent":"back"}"#).await["error"], "forbidden");
        let out = m.out.lock().unwrap().clone().unwrap();
        out.send(json!({ "event": "deck-view", "payload": { "rev": 1 } }).to_string()).unwrap();
        out.send(json!({ "event": "theme", "payload": { "id": "t" } }).to_string()).unwrap();
        assert_eq!(p.recv_json().await["event"], "theme");
        p
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_protocol_outside_the_window_is_refused() {
    let mock = Mock::new();
    mock.know_phone(Features::default());
    scenario("denied-protocol-unsupported", mock, |mut p, _| async move {
        p.noise_init(Pattern::Ik, Some(PC_ID), Some(pc_public())).await;
        p.finish_handshake(Pattern::Ik).await;
        p.send(r#"{"type":"hello","label":"Future","phone_id":null,"pair":false,"protocol":99}"#).await;
        assert_eq!(p.recv_json().await, json!({ "type": "denied", "reason": "protocol-unsupported" }));
        assert_eq!(p.recv().await, None);
        p
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn big_command_results_are_chunked_and_reassembled() {
    // 200 KB result: sealed in several Noise messages, one text frame once reopened.
    struct Big(Arc<Mock>);
    #[async_trait]
    impl LinkBackend for Big {
        fn host_name(&self) -> String { self.0.host_name() }
        fn pc_id(&self) -> String { self.0.pc_id() }
        fn static_key(&self) -> &StaticKey { self.0.static_key() }
        fn device_by_key(&self, k: &str) -> Option<Device> { self.0.device_by_key(k) }
        fn note_phone_id(&self, a: &str, b: &str) { self.0.note_phone_id(a, b) }
        fn begin_pairing(&self, r: &PairRequest) -> Result<oneshot::Receiver<PairDecision>, String> { self.0.begin_pairing(r) }
        fn cancel_pairing(&self, c: &str) { self.0.cancel_pairing(c) }
        fn complete_pairing(&self, a: &str, b: &str, c: Option<&str>, d: &str) -> Features { self.0.complete_pairing(a, b, c, d) }
        fn session_opened(&self, o: SessionOpen) -> SessionHandle { self.0.session_opened(o) }
        fn session_closed(&self, id: u64) { self.0.session_closed(id) }
        async fn command(&self, _: &Caller, _: Command, _: Value) -> Result<Value, String> { Ok(Value::String("é".repeat(100_000))) }
        fn open_input(&self, c: &Caller, o: mpsc::UnboundedSender<String>) -> Option<Box<dyn InputSink>> { self.0.open_input(c, o) }
    }
    let mock = Mock::new();
    mock.know_phone(Features::default());
    let (to_host, rx) = mpsc::channel(64);
    let (tx, from_host) = mpsc::unbounded_channel();
    let be: Arc<dyn LinkBackend> = Arc::new(Big(mock));
    let session = tokio::spawn(run_with(Io { rx, tx }, peer(), be, Options::default()));
    let mut p = Phone { to_host, from_host, link: None, hs: None, lines: vec![], seq: 0 };
    p.noise_init(Pattern::Ik, None, Some(pc_public())).await;
    p.finish_handshake(Pattern::Ik).await;
    p.hello(false).await;
    p.recv_json().await;
    p.send(r#"{"id":"1","cmd":"deck_view_open","params":{}}"#).await;
    // several wire frames, one logical frame
    let mut text = None;
    while text.is_none() {
        let wire = p.next_out().await.unwrap();
        text = p.link.as_mut().unwrap().open(&wire).unwrap();
    }
    let v: Value = serde_json::from_str(&text.unwrap()).unwrap();
    assert_eq!(v["result"].as_str().unwrap().chars().count(), 100_000);
    drop(p);
    session.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_frame_that_is_not_json_gets_an_error_with_id_question_mark() {
    let mock = Mock::new();
    mock.know_phone(Features::default());
    let (to_host, rx) = mpsc::channel(64);
    let (tx, from_host) = mpsc::unbounded_channel();
    let be: Arc<dyn LinkBackend> = mock.clone();
    let session = tokio::spawn(run_with(Io { rx, tx }, peer(), be, Options::default()));
    let mut p = Phone { to_host, from_host, link: None, hs: None, lines: vec![], seq: 0 };
    p.noise_init(Pattern::Ik, None, Some(pc_public())).await;
    p.finish_handshake(Pattern::Ik).await;
    p.hello(false).await;
    p.recv_json().await;
    p.send("nonsense").await;
    let bad = p.recv_json().await;
    assert_eq!((bad["id"].as_str(), bad["ok"].as_bool()), (Some("?"), Some(false)));
    assert!(bad["error"].as_str().unwrap().starts_with("invalid frame: "));
    drop(p);
    session.await.unwrap();
}
