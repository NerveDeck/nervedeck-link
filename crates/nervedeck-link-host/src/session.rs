//! One device connection, start to finish: handshake, pairing, then the command / event / input
//! loop. The behaviour is the phone link as shipped (protocol 1); see `plans/DEVICE_LINK_SPEC_V1.md`.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use nervedeck_link_noise::{self as noise, Frame, Link, Pattern};
use nervedeck_link_protocol::{
    events::{event_name, layer_of},
    layers, reason, CommandFrame, Command, Features, HandshakeOut, Hello, InputFrame, Layer, NoiseInit, NoiseNext, NoiseOut,
    ResponseFrame, NOISE_V, PROTOCOL, PROTOCOL_MIN,
};
use log::{info, warn};
use serde::Serialize;
use tokio::sync::{broadcast, mpsc, watch};

use crate::backend::{Caller, InputSink, LinkBackend, PairDecision, PairRequest, SessionOpen};
use crate::io::{Inbound, Io, Outbound};

pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(120);
pub const PING_EVERY: Duration = Duration::from_secs(20);
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
pub const HANDSHAKE_WAIT: Duration = Duration::from_secs(10);

/// Knobs for tests; production uses `Options::default()` via [`run`].
#[derive(Default, Clone)]
pub struct Options {
    /// A fixed Noise ephemeral key for the host, so a recorded conversation has fixed bytes.
    /// **Tests and fixtures only.**
    pub ephemeral: Option<Vec<u8>>,
}

/// Run one connection until it ends.
pub async fn run(io: Io, peer: SocketAddr, backend: Arc<dyn LinkBackend>) {
    run_with(io, peer, backend, Options::default()).await
}

pub async fn run_with(io: Io, peer: SocketAddr, backend: Arc<dyn LinkBackend>, opts: Options) {
    let mut conn = Conn { rx: io.rx, tx: io.tx, binary: false };
    let Some(admitted) = handshake(&mut conn, &peer, backend.as_ref(), &opts).await else { return };
    serve(conn, peer, backend, admitted).await;
}

struct Conn {
    rx: mpsc::Receiver<Inbound>,
    tx: mpsc::UnboundedSender<Outbound>,
    /// Binary mode (negotiated in `hello`/`approved`): Noise messages go out as binary frames.
    binary: bool,
}

impl Conn {
    /// The next text frame within [`HANDSHAKE_WAIT`] (pings are skipped).
    async fn recv_text(&mut self) -> Option<String> {
        let deadline = tokio::time::Instant::now() + HANDSHAKE_WAIT;
        loop {
            match tokio::time::timeout_at(deadline, self.rx.recv()).await {
                Ok(Some(Inbound::Text(text))) => return Some(text),
                Ok(Some(Inbound::Activity)) => continue,
                _ => return None,
            }
        }
    }

    fn send_plain(&self, msg: &impl Serialize) -> Result<(), ()> {
        let text = serde_json::to_string(msg).map_err(|_| ())?;
        self.tx.send(Outbound::Text(text)).map_err(|_| ())
    }

    fn send_sealed(&self, link: &mut Link, text: &str) -> Result<(), ()> {
        if self.binary {
            for frame in link.seal_text_raw(text).map_err(|_| ())? {
                self.tx.send(Outbound::Binary(frame)).map_err(|_| ())?;
            }
            return Ok(());
        }
        for frame in link.seal(text).map_err(|_| ())? {
            self.tx.send(Outbound::Text(frame)).map_err(|_| ())?;
        }
        Ok(())
    }

    /// A raw-bytes frame (binary mode only).
    fn send_bytes(&self, link: &mut Link, bytes: &[u8]) -> Result<(), ()> {
        if !self.binary {
            return Err(());
        }
        for frame in link.seal_bytes(bytes).map_err(|_| ())? {
            self.tx.send(Outbound::Binary(frame)).map_err(|_| ())?;
        }
        Ok(())
    }

    fn send_sealed_json(&self, link: &mut Link, msg: &impl Serialize) -> Result<(), ()> {
        let text = serde_json::to_string(msg).map_err(|_| ())?;
        self.send_sealed(link, &text)
    }
}

struct Admitted {
    link: Link,
    device_id: String,
    features: Features,
    /// What the client declared in `hello.caps.layers` (None = all).
    layers: Option<Vec<Layer>>,
    /// `hello.caps.deck_view`: it renders the host's deck view, not the raw deck events.
    deck_view: bool,
    icon_atlas: bool,
    /// `hello.caps.push` (with binary mode): the app pushes this client's state; it asks nothing.
    push: bool,
    have: Vec<String>,
}

fn valid_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn client_id() -> String {
    let mut buf = [0u8; 8];
    getrandom::getrandom(&mut buf).expect("getrandom failed");
    noise::hex_encode(&buf)
}

/// The layers this client gets: what it asked for, minus what its modes rule out.
fn granted_layers(declared: Option<&[Layer]>, f: &Features) -> Vec<Layer> {
    Layer::ALL
        .into_iter()
        .filter(|l| layers::open(declared, *l))
        .filter(|l| match l {
            Layer::Deck => f.deck,
            Layer::Control => f.any_control(),
            _ => true,
        })
        .collect()
}

/// Noise handshake, then the sealed hello + approval.
async fn handshake(conn: &mut Conn, peer: &SocketAddr, backend: &dyn LinkBackend, opts: &Options) -> Option<Admitted> {
    let deny_plain = |why: &str| HandshakeOut::denied(why);
    let Some(raw) = conn.recv_text().await else {
        let _ = conn.send_plain(&deny_plain(reason::EXPECTED_HELLO));
        return None;
    };
    let init = match serde_json::from_str::<NoiseInit>(&raw) {
        Ok(init) if init.kind == "noise" && init.v == NOISE_V => init,
        Ok(init) if init.kind == "hello" => {
            info!("Control gateway: {peer} runs a phone app from before the encrypted link");
            // Those builds forget a PC that refuses their saved token. Reconnecting with one:
            // just close (it keeps retrying and keeps the PC until it is updated). Pairing
            // anew (no token): say why it can't.
            let has_token = serde_json::from_str::<serde_json::Value>(&raw)
                .ok()
                .and_then(|v| v.get("token").and_then(|t| t.as_str()).map(|t| !t.is_empty()))
                .unwrap_or(false);
            if !has_token {
                let _ = conn.send_plain(&deny_plain(reason::UPDATE_PHONE_APP));
            }
            return None;
        }
        _ => {
            let _ = conn.send_plain(&deny_plain(reason::UPDATE_PHONE_APP));
            return None;
        }
    };
    // The phone remembered another PC at this address (its DHCP lease moved on).
    if init.pc_id.as_deref().is_some_and(|id| !id.is_empty() && id != backend.pc_id()) {
        let _ = conn.send_plain(&deny_plain(reason::OTHER_PC));
        return None;
    }
    let Some(pattern) = Pattern::parse(&init.pattern) else {
        let _ = conn.send_plain(&deny_plain(reason::HANDSHAKE_FAILED));
        return None;
    };
    let key = backend.static_key();
    let built = match &opts.ephemeral {
        Some(e) => noise::responder_with_ephemeral(pattern, key, e),
        None => noise::responder(pattern, key),
    };
    let mut hs = match built {
        Ok(hs) => hs,
        Err(e) => {
            warn!("Control gateway: no Noise responder: {e}");
            return None;
        }
    };
    let mut buf = vec![0u8; 65535];
    let first = noise::decode_b64(&init.msg);
    if first.as_deref().map_or(true, |m| hs.read_message(m, &mut buf).is_err()) {
        // IK: the phone used a key that isn't this PC's (reset, new install — or not this PC).
        let why = if pattern == Pattern::Ik { reason::PC_KEY_CHANGED } else { reason::HANDSHAKE_FAILED };
        info!("Control gateway: handshake with {peer} failed ({why})");
        let _ = conn.send_plain(&deny_plain(why));
        return None;
    }
    let n = hs.write_message(&[], &mut buf).ok()?;
    conn.send_plain(&NoiseOut::new(noise::encode_b64(&buf[..n]))).ok()?;
    if pattern == Pattern::Xx {
        let next = conn.recv_text().await?;
        let next = serde_json::from_str::<NoiseNext>(&next).ok().filter(|f| f.kind == "noise")?;
        let msg = noise::decode_b64(&next.msg)?;
        if hs.read_message(&msg, &mut buf).is_err() {
            info!("Control gateway: handshake with {peer} failed");
            return None;
        }
    }
    let code = (pattern == Pattern::Xx).then(|| noise::pairing_code(hs.get_handshake_hash()));
    let mut link = Link::new(hs.into_transport_mode().ok()?);
    let phone_key = noise::encode_b64(&link.remote_static()?);

    let hello = loop {
        let frame = conn.recv_text().await?;
        match link.open(&frame) {
            Ok(Some(text)) => break text,
            Ok(None) => continue,
            Err(_) => return None,
        }
    };
    let Some(hello) = serde_json::from_str::<Hello>(&hello).ok().filter(|h| h.kind == "hello") else {
        let _ = conn.send_sealed_json(&mut link, &deny_plain(reason::EXPECTED_HELLO));
        return None;
    };
    // Protocol window: a missing number is 1. Old phones never send one.
    if !(PROTOCOL_MIN..=PROTOCOL).contains(&hello.protocol.unwrap_or(1)) {
        let _ = conn.send_sealed_json(&mut link, &deny_plain(reason::PROTOCOL_UNSUPPORTED));
        return None;
    }
    let declared: Option<Vec<Layer>> = hello.caps.as_ref().and_then(|c| c.layers.clone());
    let deck_view = hello.caps.as_ref().is_some_and(|c| c.deck_view);
    let icon_atlas = hello.caps.as_ref().is_some_and(|c| c.binary && c.icon_atlas);
    let binary = hello.caps.as_ref().is_some_and(|c| c.binary);
    let push = binary && hello.caps.as_ref().is_some_and(|c| c.push);
    // What the client keeps; bounded, ids only.
    let have: Vec<String> = hello.caps.as_ref().filter(|_| push).map(|c| c.have.iter().filter(|h| h.len() <= 128).take(4000).cloned().collect()).unwrap_or_default();
    // `protocol`/`layers` in `approved` only for clients that speak the versioned hello.
    let versioned = hello.protocol.is_some() || hello.caps.is_some();
    let approved = |features: Features| HandshakeOut::Approved {
        features,
        protocol: versioned.then_some(PROTOCOL),
        layers: versioned.then(|| granted_layers(declared.as_deref(), &features)),
        binary: binary.then_some(true),
        push: push.then_some(true),
    };
    let label = hello.label.unwrap_or_else(|| "Android device".to_owned());
    // Ids are short hex/uuid strings; anything else is ignored rather than stored.
    let phone_id = hello.phone_id.filter(|id| valid_id(id));

    if let Some(device) = backend.device_by_key(&phone_key) {
        info!("Control gateway: client {peer} admitted by its key ({})", device.label);
        if let Some(phone_id) = phone_id.as_deref() {
            backend.note_phone_id(&device.id, phone_id);
        }
        conn.send_sealed_json(&mut link, &approved(device.features)).ok()?;
        conn.binary = binary; // `approved` was the last text frame
        return Some(Admitted { link, device_id: device.id, features: device.features, layers: declared, deck_view, icon_atlas, push, have });
    }
    if !hello.pair {
        let _ = conn.send_sealed_json(&mut link, &deny_plain(reason::NOT_APPROVED));
        return None;
    }

    let id = client_id();
    let req = PairRequest { client_id: id.clone(), label: label.clone(), peer: *peer, code: code.clone() };
    let rx = match backend.begin_pairing(&req) {
        Ok(rx) => rx,
        Err(why) => {
            let _ = conn.send_sealed_json(&mut link, &deny_plain(&why));
            return None;
        }
    };
    let _ = conn.send_sealed_json(&mut link, &HandshakeOut::ApprovalPending { code });

    let decision = match tokio::time::timeout(APPROVAL_TIMEOUT, rx).await {
        Ok(Ok(decision)) => decision,
        _ => {
            backend.cancel_pairing(&id);
            let _ = conn.send_sealed_json(&mut link, &deny_plain(reason::APPROVAL_TIMED_OUT));
            return None;
        }
    };
    match decision {
        PairDecision::Approve => {
            let features = backend.complete_pairing(&id, &label, phone_id.as_deref(), &phone_key);
            info!("Control gateway: client {peer} approved ({label})");
            conn.send_sealed_json(&mut link, &approved(features)).ok()?;
            conn.binary = binary;
            Some(Admitted { link, device_id: id, features, layers: declared, deck_view, icon_atlas, push, have })
        }
        PairDecision::Deny(why) => {
            let _ = conn.send_sealed_json(&mut link, &HandshakeOut::Denied { reason: why });
            None
        }
    }
}

/// What goes to the device, in order.
enum Lane {
    Text(String),
    Bytes(Vec<u8>),
}

#[derive(Serialize)]
struct EventOut<T: Serialize> {
    event: &'static str,
    payload: T,
}

/// `{"event":"…` frames only: the cheap check used on frames bound for a device that declared layers.
/// Who this host is, pushed on connect so the client need not ask (`/discover`). `urls` (only
/// when the app has any) are the addresses a paired phone may also try, such as a Tailscale one.
fn host_info(backend: &dyn LinkBackend) -> String {
    let mut payload = serde_json::json!({ "name": backend.host_name(), "id": backend.pc_id() });
    let urls = backend.reach_urls();
    if !urls.is_empty() {
        payload["urls"] = serde_json::json!(urls);
    }
    serde_json::json!({ "event": "host-info", "payload": payload }).to_string()
}

fn event_of(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("{\"event\":\"")?;
    Some(&rest[..rest.find('"')?])
}

async fn serve(mut conn: Conn, peer: SocketAddr, backend: Arc<dyn LinkBackend>, admitted: Admitted) {
    let Admitted { mut link, device_id, features, layers, deck_view, icon_atlas, push, have } = admitted;

    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    // Everything bound for the device, in order: the app's text frames and the raw-bytes frames
    // a command answers with (sent just before its reply).
    let (lane_tx, mut lane_rx) = mpsc::unbounded_channel::<Lane>();
    let (bytes_tx, mut bytes_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    {
        // One task for both, so the app's text frames and raw frames keep the order it sent them in.
        let lane_tx = lane_tx.clone();
        tokio::spawn(async move {
            loop {
                let lane = tokio::select! {
                    biased;
                    Some(text) = out_rx.recv() => Lane::Text(text),
                    Some(bytes) = bytes_rx.recv() => Lane::Bytes(bytes),
                    else => break,
                };
                if lane_tx.send(lane).is_err() {
                    break;
                }
            }
        });
    }
    let (perm_tx, mut perm_rx) = watch::channel(features);
    let handle = backend.session_opened(SessionOpen {
        device_id: device_id.clone(),
        peer,
        features,
        perms: perm_tx,
        out: out_tx.clone(),
        out_bytes: bytes_tx,
        deck_view,
        icon_atlas,
        push,
        have,
    });
    if push {
        // Who this host is, so the client need not ask (`/discover`).
        let _ = lane_tx.send(Lane::Text(host_info(backend.as_ref())));
    }
    let session_id = handle.id;
    let cancel = handle.cancel;
    let mut bus_rx = handle.events;

    let out_tx_bus = out_tx.clone();
    let bus_perms = perm_rx.clone();
    let bus_layers = layers.clone();
    tokio::spawn(async move {
        loop {
            match bus_rx.recv().await {
                Ok(json) => {
                    // Events of what this phone may not use stay here.
                    if let Some(name) = event_name(&json) {
                        if !bus_perms.borrow().allows_event(&name) || !layers::open(bus_layers.as_deref(), layer_of(&name)) {
                            continue;
                        }
                    }
                    if out_tx_bus.send(json).is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    warn!("Control gateway: bus lagged by {n} messages for {peer}");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let binary = conn.binary;
    let caller = |features: Features| Caller { device_id: device_id.clone(), peer, features, layers: layers.clone(), binary };
    // Started by the first Control-mode frame; dropped (keys let go) with the loop or on a mode change.
    let mut input: Option<Box<dyn InputSink>> = None;

    let mut ping = tokio::time::interval(PING_EVERY);
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_seen = tokio::time::Instant::now();

    loop {
        tokio::select! {
            _ = ping.tick() => {
                if last_seen.elapsed() > IDLE_TIMEOUT {
                    info!("Control gateway: client {peer} silent for {}s; closing", IDLE_TIMEOUT.as_secs());
                    break;
                }
                if conn.tx.send(Outbound::Ping).is_err() {
                    break;
                }
                // A push client asks nothing, not even `ping`: it watches for this instead.
                if push {
                    let _ = lane_tx.send(Lane::Text(r#"{"event":"heartbeat","payload":null}"#.to_owned()));
                }
            }
            _ = cancel.notified() => {
                info!("Control gateway: client {peer} revoked; closing");
                break;
            }
            changed = perm_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                let now = *perm_rx.borrow_and_update();
                info!("Control gateway: permissions of {peer} changed");
                // Let go of everything it held (keys, buttons, the virtual pad, the laser).
                input = None;
                // A struct, not `json!`: the key order must not depend on serde_json's `preserve_order`
                // (another crate in the build may switch it on).
                let frame = serde_json::to_string(&EventOut { event: "permissions", payload: now }).unwrap_or_default();
                if conn.send_sealed(&mut link, &frame).is_err() {
                    break;
                }
            }
            msg = lane_rx.recv() => {
                match msg {
                    Some(Lane::Bytes(bytes)) => {
                        // An event with images is filtered like any event: layers, then modes.
                        if let Some(name) = nervedeck_link_protocol::binary::event_json(&bytes).and_then(event_of) {
                            if !layers::open(layers.as_deref(), layer_of(name)) || !perm_rx.borrow().allows_event(name) {
                                continue;
                            }
                        }
                        if conn.binary && conn.send_bytes(&mut link, &bytes).is_err() {
                            break;
                        }
                    }
                    Some(Lane::Text(text)) => {
                        // A device that declared layers only gets the events of those layers.
                        if layers.is_some() && event_of(&text).is_some_and(|e| !layers::open(layers.as_deref(), layer_of(e))) {
                            continue;
                        }
                        // A view pushed just before the user turned the deck off stays here.
                        if event_of(&text).is_some_and(|e| !perm_rx.borrow().allows_event(e)) {
                            continue;
                        }
                        if conn.send_sealed(&mut link, &text).is_err() {
                            break;
                        }
                    }
                    None => break,
                }
            }
            item = conn.rx.recv() => {
                let Some(item) = item else { break };
                if !matches!(item, Inbound::Closed) {
                    last_seen = tokio::time::Instant::now();
                }
                // A text frame (text link) or a binary one (binary link) is one Noise message.
                let opened = match &item {
                    Inbound::Text(sealed) if !conn.binary => Some(link.open(sealed).map(|t| t.map(Frame::Text))),
                    Inbound::Binary(message) if conn.binary => Some(link.open_raw(message)),
                    _ => None,
                };
                match item {
                    Inbound::Text(_) | Inbound::Binary(_) if opened.is_some() => {
                        let raw = match opened {
                            Some(Ok(Some(Frame::Text(text)))) => text,
                            Some(Ok(None)) => continue, // more chunks to come
                            // The device never sends raw bytes (no command takes them).
                            Some(Ok(Some(Frame::Bytes(_)))) => continue,
                            Some(Err(e)) => {
                                warn!("Control gateway: unreadable frame from {peer} ({e:?}); closing");
                                break;
                            }
                            None => continue,
                        };
                        let perms_now = *perm_rx.borrow();
                        if let Ok(frame) = serde_json::from_str::<InputFrame>(&raw) {
                            if !frame.allowed(&perms_now) || !layers::open(layers.as_deref(), Layer::Control) {
                                continue;
                            }
                            if input.is_none() {
                                input = backend.open_input(&caller(perms_now), out_tx.clone());
                            }
                            if let Some(sink) = &input {
                                sink.push(frame);
                            }
                            continue;
                        }
                        let frame: CommandFrame = match serde_json::from_str(&raw) {
                            Ok(frame) => frame,
                            Err(e) => {
                                let resp = serde_json::to_string(&ResponseFrame {
                                    id: "?".into(),
                                    ok: false,
                                    result: None,
                                    error: Some(format!("invalid frame: {e}")),
                                }).unwrap_or_default();
                                let _ = out_tx.send(resp);
                                continue;
                            }
                        };
                        let lane = lane_tx.clone();
                        let backend = Arc::clone(&backend);
                        let who = caller(perms_now);
                        tokio::spawn(async move {
                            let result = match Command::from_name(&frame.cmd) {
                                Some(cmd) if cmd.allowed(&who.features, who.layers.as_deref()) => {
                                    backend.command_bytes(&who, cmd, frame.params).await
                                }
                                _ => Err(reason::FORBIDDEN.to_owned()),
                            };
                            let (resp, frames) = match result {
                                Ok((v, frames)) => (ResponseFrame { id: frame.id, ok: true, result: Some(v), error: None }, frames),
                                Err(e) => (ResponseFrame { id: frame.id, ok: false, result: None, error: Some(e) }, Vec::new()),
                            };
                            // Raw-bytes frames first, then the reply that names them.
                            for bytes in frames {
                                let _ = lane.send(Lane::Bytes(bytes));
                            }
                            if let Ok(json) = serde_json::to_string(&resp) {
                                let _ = lane.send(Lane::Text(json));
                            }
                        });
                    }
                    Inbound::Closed => break,
                    Inbound::Activity | Inbound::Text(_) | Inbound::Binary(_) => {}
                }
            }
        }
    }

    drop(input);
    backend.session_closed(session_id);
    info!("Control gateway: client {peer} disconnected");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{Device, SessionHandle};
    use async_trait::async_trait;
    use nervedeck_link_noise::StaticKey;
    use serde_json::{json, Value};
    use tokio::sync::oneshot;

    struct Host(Vec<String>, StaticKey);

    #[async_trait]
    impl LinkBackend for Host {
        fn host_name(&self) -> String {
            "pc".into()
        }
        fn pc_id(&self) -> String {
            "0123456789abcdef".into()
        }
        fn static_key(&self) -> &StaticKey {
            &self.1
        }
        fn reach_urls(&self) -> Vec<String> {
            self.0.clone()
        }
        fn device_by_key(&self, _: &str) -> Option<Device> {
            None
        }
        fn note_phone_id(&self, _: &str, _: &str) {}
        fn begin_pairing(&self, _: &PairRequest) -> Result<oneshot::Receiver<PairDecision>, String> {
            Err("no".into())
        }
        fn cancel_pairing(&self, _: &str) {}
        fn complete_pairing(&self, _: &str, _: &str, _: Option<&str>, _: &str) -> Features {
            Features::default()
        }
        fn session_opened(&self, _: SessionOpen) -> SessionHandle {
            unreachable!()
        }
        fn session_closed(&self, _: u64) {}
        async fn command(&self, _: &Caller, _: Command, _: Value) -> Result<Value, String> {
            Ok(Value::Null)
        }
        fn open_input(&self, _: &Caller, _: mpsc::UnboundedSender<String>) -> Option<Box<dyn InputSink>> {
            None
        }
    }

    fn info(urls: &[&str]) -> Value {
        let host = Host(urls.iter().map(|u| u.to_string()).collect(), StaticKey::generate());
        serde_json::from_str(&host_info(&host)).unwrap()
    }

    #[test]
    fn host_info_without_other_addresses_is_unchanged() {
        assert_eq!(info(&[]), json!({ "event": "host-info", "payload": { "name": "pc", "id": "0123456789abcdef" } }));
    }

    #[test]
    fn host_info_carries_the_addresses_a_phone_may_try() {
        let urls = ["ws://192.168.1.5:7878/ws", "ws://100.101.102.103:7878/ws"];
        assert_eq!(info(&urls)["payload"]["urls"], json!(urls));
    }
}
