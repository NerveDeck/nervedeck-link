use std::collections::HashMap;
use std::time::Duration;

use nervedeck_link_noise::Link as NoiseLink;
use nervedeck_link_protocol::{Command, EventFrame, Features, InputFrame, Layer};
use serde_json::Value;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::connect::{connect, ConnectError, ConnectOptions};
use crate::socket::{Socket, Wire};
use nervedeck_link_noise::Frame;

/// Heartbeat: Wi-Fi power save, a sleeping PC or a router change can leave a socket that never
/// closes. Every `HEARTBEAT` the client sends `ping`; any reply (even `forbidden`) proves the link;
/// none within `HEARTBEAT_TIMEOUT` ends the session.
const HEARTBEAT: Duration = Duration::from_secs(15);
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(6);

/// What a host granted a client that announced itself (`hello.protocol` / `caps`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Granted {
    pub protocol: u32,
    pub layers: Vec<Layer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
    /// The host answered `ok: false` (the link itself is fine): its error text.
    Remote(String),
    /// The session ended before an answer.
    Closed,
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::Remote(e) => f.write_str(e),
            CallError::Closed => f.write_str("connection closed"),
        }
    }
}

impl std::error::Error for CallError {}

/// A raw-bytes frame the host sent (binary mode): an asset the device asked for by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    /// Shown once (a gauge redrawn every second): not worth keeping.
    pub live: bool,
    pub bytes: Vec<u8>,
}

enum Req {
    Call { cmd: String, params: Value, reply: oneshot::Sender<Result<Value, CallError>> },
    Input(InputFrame),
    Close,
}

/// An approved session with a host. Cheap to clone-share by reference; dropping it ends the session.
pub struct Link {
    req: mpsc::UnboundedSender<Req>,
    events: broadcast::Sender<EventFrame>,
    assets: broadcast::Sender<Asset>,
    binary: bool,
    features: watch::Receiver<Features>,
    closed: watch::Receiver<bool>,
    granted: Option<Granted>,
    pc_key: String,
}

impl Link {
    /// Connect over `socket`: the Noise handshake, `hello`, and the host's answer. Returns once
    /// approved. See [`ConnectOptions`]; the error says why not.
    pub async fn connect<S: Socket>(socket: S, opts: ConnectOptions) -> Result<Link, ConnectError> {
        connect(socket, opts).await
    }

    pub(crate) fn start<S: Socket>(socket: S, noise: NoiseLink, features: Features, granted: Option<Granted>, pc_key: String, binary: bool) -> Link {
        let (req_tx, req_rx) = mpsc::unbounded_channel();
        let (events, _) = broadcast::channel(256);
        let (assets, _) = broadcast::channel(64);
        let (features_tx, features_rx) = watch::channel(features);
        let (closed_tx, closed_rx) = watch::channel(false);
        tokio::spawn(run(socket, noise, binary, req_rx, events.clone(), assets.clone(), features_tx, closed_tx));
        Link { req: req_tx, events, assets, binary, features: features_rx, closed: closed_rx, granted, pc_key }
    }

    /// Call a command and wait for its answer. The host refuses (`CallError::Remote("forbidden")`)
    /// what the user's modes or this client's declared layers do not allow.
    pub async fn call(&self, cmd: Command, params: Value) -> Result<Value, CallError> {
        self.call_named(cmd.name(), params).await
    }

    /// Like [`call`](Self::call) with a command name as text: for tools and tests (a name the
    /// host does not know is answered `forbidden`).
    pub async fn call_named(&self, cmd: &str, params: Value) -> Result<Value, CallError> {
        let (reply, answer) = oneshot::channel();
        self.req.send(Req::Call { cmd: cmd.to_owned(), params, reply }).map_err(|_| CallError::Closed)?;
        answer.await.map_err(|_| CallError::Closed)?
    }

    /// Fire-and-forget input (layer Control). No reply; failures come back as a `control-error`
    /// event. A host drops frames of a mode that is off.
    pub fn input(&self, frame: InputFrame) -> Result<(), CallError> {
        self.req.send(Req::Input(frame)).map_err(|_| CallError::Closed)
    }

    /// The events the host pushes (`deck-tiles`, `permissions`, …). A receiver that falls behind
    /// by more than 256 events skips the oldest.
    pub fn events(&self) -> broadcast::Receiver<EventFrame> {
        self.events.subscribe()
    }

    /// The raw-bytes frames the host sends (binary mode). Subscribe before the call that asks for
    /// them: they arrive just before its answer.
    pub fn assets(&self) -> broadcast::Receiver<Asset> {
        self.assets.subscribe()
    }

    /// Is the link in binary mode (the host agreed to `Announce::binary`)?
    pub fn is_binary(&self) -> bool {
        self.binary
    }

    /// The modes the user allows this client (from `approved`, kept current by `permissions` events).
    pub fn features(&self) -> watch::Receiver<Features> {
        self.features.clone()
    }

    /// What the host granted: only for a client that announced itself.
    pub fn granted(&self) -> Option<&Granted> {
        self.granted.as_ref()
    }

    /// The host's public key (base64): keep it and pass it as `pinned_pc_key` next time (IK, no
    /// pairing prompt).
    pub fn pc_key(&self) -> &str {
        &self.pc_key
    }

    /// Resolves when the session has ended (the host closed it, the heartbeat failed, or
    /// [`close`](Self::close)): connect again then.
    pub async fn closed(&self) {
        let mut rx = self.closed.clone();
        let _ = rx.wait_for(|c| *c).await;
    }

    pub fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    /// End the session.
    pub fn close(&self) {
        let _ = self.req.send(Req::Close);
    }
}

async fn run<S: Socket>(
    mut socket: S,
    mut noise: NoiseLink,
    binary: bool,
    mut req_rx: mpsc::UnboundedReceiver<Req>,
    events: broadcast::Sender<EventFrame>,
    assets: broadcast::Sender<Asset>,
    features: watch::Sender<Features>,
    closed: watch::Sender<bool>,
) {
    let mut pending: HashMap<String, oneshot::Sender<Result<Value, CallError>>> = HashMap::new();
    let mut seq = 1u64;
    let mut beat = tokio::time::interval(HEARTBEAT);
    beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    beat.reset(); // the first ping is a full interval away
    let mut ping_due: Option<(String, Instant)> = None;

    macro_rules! send_text {
        ($text:expr) => {{
            let text: String = $text;
            let mut ok = true;
            if binary {
                match noise.seal_text_raw(&text) {
                    Ok(frames) => {
                        for f in frames {
                            if socket.send_binary(f).await.is_err() {
                                ok = false;
                                break;
                            }
                        }
                    }
                    Err(_) => ok = false,
                }
            } else {
                match noise.seal(&text) {
                    Ok(frames) => {
                        for f in frames {
                            if socket.send(f).await.is_err() {
                                ok = false;
                                break;
                            }
                        }
                    }
                    Err(_) => ok = false,
                }
            }
            ok
        }};
    }

    'session: loop {
        let deadline = ping_due.as_ref().map(|(_, at)| *at + HEARTBEAT_TIMEOUT);
        tokio::select! {
            _ = beat.tick() => {
                if ping_due.is_none() {
                    let id = seq.to_string();
                    seq += 1;
                    if !send_text!(format!(r#"{{"id":"{id}","cmd":"ping","params":{{}}}}"#)) {
                        break 'session;
                    }
                    ping_due = Some((id, Instant::now()));
                }
            }
            _ = async { tokio::time::sleep_until(deadline.unwrap()).await }, if deadline.is_some() => {
                // No answer to the heartbeat: a half-open socket.
                break 'session;
            }
            req = req_rx.recv() => match req {
                None | Some(Req::Close) => break 'session,
                Some(Req::Input(frame)) => {
                    let text = serde_json::to_string(&frame).expect("an input frame is JSON");
                    if !send_text!(text) {
                        break 'session;
                    }
                }
                Some(Req::Call { cmd, params, reply }) => {
                    let id = seq.to_string();
                    seq += 1;
                    let text = format!(r#"{{"id":"{id}","cmd":{},"params":{}}}"#, serde_json::to_string(&cmd).expect("a string is JSON"), serde_json::to_string(&params).expect("params are JSON"));
                    pending.insert(id, reply);
                    if !send_text!(text) {
                        break 'session;
                    }
                }
            },
            frame = socket.recv_wire() => {
                let Some(frame) = frame else { break 'session };
                let opened = match (&frame, binary) {
                    (Wire::Text(t), false) => noise.open(t).map(|o| o.map(Frame::Text)),
                    (Wire::Binary(b), true) => noise.open_raw(b),
                    // A frame of the other mode: the host is not following what was agreed.
                    _ => break 'session,
                };
                let text = match opened {
                    Ok(Some(Frame::Text(text))) => text,
                    Ok(Some(Frame::Bytes(bytes))) => {
                        use nervedeck_link_protocol::binary as bin;
                        match bytes.first().copied() {
                            Some(bin::KIND_ASSET) => {
                                if let Some(a) = bin::parse_asset(&bytes) {
                                    let _ = assets.send(Asset { name: a.name, live: a.live, bytes: a.bytes });
                                }
                                continue;
                            }
                            // An event and the images it names, as one frame: the images first, then the event.
                            Some(bin::KIND_EVENT_ASSETS) => match bin::parse_event_assets(&bytes) {
                                Some((json, list)) => {
                                    for a in list {
                                        let _ = assets.send(Asset { name: a.name, live: a.live, bytes: a.bytes });
                                    }
                                    json
                                }
                                None => continue,
                            },
                            _ => continue,
                        }
                    }
                    Ok(None) => continue,
                    // Tampered or garbled: this link cannot be trusted any more.
                    Err(_) => break 'session,
                };
                let Ok(value) = serde_json::from_str::<Value>(&text) else { continue };
                if let (Some(id), Some(ok)) = (value.get("id").and_then(Value::as_str), value.get("ok").and_then(Value::as_bool)) {
                    if ping_due.as_ref().is_some_and(|(p, _)| p == id) {
                        ping_due = None;
                    }
                    if let Some(reply) = pending.remove(id) {
                        let _ = reply.send(if ok {
                            Ok(value.get("result").cloned().unwrap_or(Value::Null))
                        } else {
                            Err(CallError::Remote(value.get("error").and_then(Value::as_str).unwrap_or("command failed").to_owned()))
                        });
                    }
                    continue;
                }
                if let Ok(event) = serde_json::from_value::<EventFrame>(value) {
                    if event.event == "permissions" {
                        if let Ok(f) = serde_json::from_value::<Features>(event.payload.clone()) {
                            let _ = features.send(f);
                        }
                    }
                    let _ = events.send(event);
                }
            }
        }
    }

    for (_, reply) in pending.drain() {
        let _ = reply.send(Err(CallError::Closed));
    }
    let _ = closed.send(true);
}
