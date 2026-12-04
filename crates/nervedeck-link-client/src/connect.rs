use std::time::Duration;

use nervedeck_link_noise::{self as noise, Link as NoiseLink, Pattern, StaticKey};
use nervedeck_link_protocol::{reason, HandshakeOut, Layer, NOISE_V, PROTOCOL};
use serde_json::Value;

use crate::link::{Granted, Link};
use crate::socket::Socket;

/// One handshake frame within this long (the host waits 10 s too).
const STEP_TIMEOUT: Duration = Duration::from_secs(10);
/// How long to wait for the user to approve on the PC (the host gives up after 120 s).
const APPROVAL_WAIT: Duration = Duration::from_secs(130);

/// Speak a versioned hello: `protocol`, and `caps.layers` when given. For clients that speak less
/// than the whole protocol (a deck-only adapter). Without it the hello is the shipped phone's.
#[derive(Debug, Clone, Default)]
pub struct Announce {
    pub layers: Option<Vec<Layer>>,
    /// It renders the host's deck view (`caps.deck_view`): no raw deck events.
    pub deck_view: bool,
    /// Run the link in binary mode when the host agrees (`caps.binary`): raw Noise messages in
    /// binary frames, and raw-bytes frames from the host ([`Link::assets`]). The socket must
    /// implement `send_binary` / `recv_wire`.
    pub binary: bool,
    /// It draws the host's processed icon images (`caps.icon_atlas`, needs `binary`).
    pub icon_atlas: bool,
    /// Ask for nothing (`caps.push`): the host pushes its state and a `heartbeat`. Needs `binary`.
    pub push: bool,
    /// What this client keeps (`caps.have`): image ids the host need not send again.
    pub have: Vec<String>,
}

pub struct ConnectOptions {
    pub label: String,
    /// This client's stable id (8-64 chars of `[A-Za-z0-9-]`); the host keeps one entry per id.
    pub phone_id: Option<String>,
    /// May this connect ask the user to approve the device? False for background reconnects.
    pub pair: bool,
    /// The host's id (from `/discover`): another host at this address refuses with `OtherPc`.
    pub pc_id: Option<String>,
    /// This client's Noise static key (its identity on the host). Keep it between runs.
    pub static_key: StaticKey,
    /// The host's public key (base64) pinned by an earlier pairing: connect with IK. None = XX,
    /// which pairs (both screens show a 6-digit code) and teaches the key: see [`Link::pc_key`].
    pub pinned_pc_key: Option<String>,
    pub announce: Option<Announce>,
    /// Called with the pairing code (XX only) while the host waits for the user's approval.
    pub on_pending: Option<Box<dyn Fn(Option<String>) + Send + Sync>>,
    /// A fixed ephemeral key, so the bytes are repeatable. **Tests and fixtures only.**
    pub ephemeral: Option<Vec<u8>>,
}

impl ConnectOptions {
    pub fn new(label: &str, static_key: StaticKey) -> Self {
        Self {
            label: label.to_owned(),
            phone_id: None,
            pair: true,
            pc_id: None,
            static_key,
            pinned_pc_key: None,
            announce: None,
            on_pending: None,
            ephemeral: None,
        }
    }
}

/// Why a connect did not end in an approved link. The same names the TypeScript client gives its
/// `denied` phase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectError {
    /// Another host took this address: try the host's next address.
    OtherPc,
    /// The pinned key is not this host's (reset or impersonated): the user decides, never re-pair silently.
    PcKeyChanged,
    /// A host from before the encrypted link.
    UpdatePc,
    /// A background reconnect to a host that no longer knows this device.
    NotApproved,
    /// The handshake did not complete (XX).
    HandshakeFailed,
    /// The host's own reason (the user's text, "approval timed out", "protocol-unsupported", …).
    Denied(String),
    /// The connection ended or the host went quiet.
    Closed,
    Io(String),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::Denied(r) => write!(f, "denied: {r}"),
            other => write!(f, "{other:?}"),
        }
    }
}

impl std::error::Error for ConnectError {}

fn plain_reason(why: &str) -> ConnectError {
    match why {
        reason::OTHER_PC => ConnectError::OtherPc,
        reason::PC_KEY_CHANGED => ConnectError::PcKeyChanged,
        reason::EXPECTED_HELLO | "token not recognized" => ConnectError::UpdatePc,
        other => ConnectError::Denied(other.to_owned()),
    }
}

async fn recv<S: Socket>(socket: &mut S, wait: Duration) -> Result<String, ConnectError> {
    match tokio::time::timeout(wait, socket.recv()).await {
        Ok(Some(text)) => Ok(text),
        _ => Err(ConnectError::Closed),
    }
}

async fn send<S: Socket>(socket: &mut S, text: String) -> Result<(), ConnectError> {
    socket.send(text).await.map_err(|e| ConnectError::Io(e.0))
}

async fn send_sealed<S: Socket>(socket: &mut S, link: &mut NoiseLink, text: &str) -> Result<(), ConnectError> {
    for frame in link.seal(text).map_err(|e| ConnectError::Io(e.to_string()))? {
        send(socket, frame).await?;
    }
    Ok(())
}

async fn recv_sealed<S: Socket>(socket: &mut S, link: &mut NoiseLink, wait: Duration) -> Result<Value, ConnectError> {
    loop {
        let frame = recv(socket, wait).await?;
        match link.open(&frame) {
            Ok(Some(text)) => return serde_json::from_str(&text).map_err(|e| ConnectError::Io(e.to_string())),
            Ok(None) => continue,
            Err(_) => return Err(ConnectError::Closed),
        }
    }
}

fn json_str(s: &str) -> String {
    serde_json::to_string(s).expect("a string is JSON")
}

pub(crate) async fn connect<S: Socket>(mut socket: S, opts: ConnectOptions) -> Result<Link, ConnectError> {
    let pattern = if opts.pinned_pc_key.is_some() { Pattern::Ik } else { Pattern::Xx };
    let remote = match &opts.pinned_pc_key {
        Some(k) => Some(noise::decode_b64(k).ok_or_else(|| ConnectError::Io("the pinned PC key is not base64".into()))?),
        None => None,
    };
    let mut hs = noise::initiator(pattern, &opts.static_key, remote.as_deref(), opts.ephemeral.as_deref())
        .map_err(|e| ConnectError::Io(e.to_string()))?;
    let mut buf = vec![0u8; 65535];
    let n = hs.write_message(&[], &mut buf).map_err(|e| ConnectError::Io(e.to_string()))?;
    let name = if pattern == Pattern::Xx { "XX" } else { "IK" };
    let pc_id = opts.pc_id.as_deref().map_or("null".to_owned(), json_str);
    send(
        &mut socket,
        format!(r#"{{"type":"noise","v":{NOISE_V},"pattern":"{name}","pc_id":{pc_id},"msg":"{}"}}"#, noise::encode_b64(&buf[..n])),
    )
    .await?;

    // The host's plain reply, or a plain refusal.
    let reply = recv(&mut socket, STEP_TIMEOUT).await?;
    let reply: Value = serde_json::from_str(&reply).map_err(|_| ConnectError::HandshakeFailed)?;
    if reply["type"] == "denied" {
        return Err(plain_reason(reply["reason"].as_str().unwrap_or("")));
    }
    let failed = if pattern == Pattern::Ik { ConnectError::PcKeyChanged } else { ConnectError::HandshakeFailed };
    let msg = reply["msg"].as_str().and_then(noise::decode_b64).filter(|_| reply["type"] == "noise").ok_or(ConnectError::HandshakeFailed)?;
    let mut scratch = vec![0u8; 65535];
    hs.read_message(&msg, &mut scratch).map_err(|_| failed)?;
    if pattern == Pattern::Xx {
        let n = hs.write_message(&[], &mut buf).map_err(|e| ConnectError::Io(e.to_string()))?;
        send(&mut socket, format!(r#"{{"type":"noise","msg":"{}"}}"#, noise::encode_b64(&buf[..n]))).await?;
    }
    let code = (pattern == Pattern::Xx).then(|| noise::pairing_code(hs.get_handshake_hash()));
    let mut link = NoiseLink::new(hs.into_transport_mode().map_err(|e| ConnectError::Io(e.to_string()))?);
    let pc_key = noise::encode_b64(&link.remote_static().ok_or(ConnectError::HandshakeFailed)?);

    // Sealed from here on: hello (the key order is the phone's, byte for byte).
    let phone_id = opts.phone_id.as_deref().map_or("null".to_owned(), json_str);
    let mut hello = format!(r#"{{"type":"hello","label":{},"phone_id":{phone_id},"pair":{}"#, json_str(&opts.label), opts.pair);
    if let Some(a) = &opts.announce {
        hello += &format!(r#","protocol":{PROTOCOL}"#);
        let mut caps = Vec::new();
        if let Some(layers) = &a.layers {
            caps.push(format!(r#""layers":{}"#, serde_json::to_string(layers).expect("layers are JSON")));
        }
        if a.deck_view {
            caps.push(r#""deck_view":true"#.to_owned());
        }
        if a.binary {
            caps.push(r#""binary":true"#.to_owned());
        }
        if a.icon_atlas {
            caps.push(r#""icon_atlas":true"#.to_owned());
        }
        if a.push {
            caps.push(r#""push":true"#.to_owned());
            if !a.have.is_empty() {
                caps.push(format!(r#""have":{}"#, serde_json::to_string(&a.have).expect("ids are JSON")));
            }
        }
        if !caps.is_empty() {
            hello += &format!(r#","caps":{{{}}}"#, caps.join(","));
        }
    }
    hello.push('}');
    send_sealed(&mut socket, &mut link, &hello).await?;

    let mut wait = STEP_TIMEOUT;
    loop {
        let frame = recv_sealed(&mut socket, &mut link, wait).await?;
        match serde_json::from_value::<HandshakeOut>(frame.clone()) {
            Ok(HandshakeOut::ApprovalPending { code: host_code }) => {
                if let Some(cb) = &opts.on_pending {
                    cb(host_code.or_else(|| code.clone()));
                }
                wait = APPROVAL_WAIT;
            }
            Ok(HandshakeOut::Approved { features, protocol, layers, binary, .. }) => {
                let granted = protocol.map(|p| Granted { protocol: p, layers: layers.unwrap_or_default() });
                // `approved` was the last text frame when the host says binary.
                return Ok(Link::start(socket, link, features, granted, pc_key, binary == Some(true)));
            }
            Ok(HandshakeOut::Denied { reason: why }) => {
                return Err(if why == reason::NOT_APPROVED { ConnectError::NotApproved } else { ConnectError::Denied(why) });
            }
            Err(_) => continue, // an unknown frame before approval: ignore, as the phone does
        }
    }
}
