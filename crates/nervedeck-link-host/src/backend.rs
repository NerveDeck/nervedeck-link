use std::net::SocketAddr;
use std::sync::Arc;

use async_trait::async_trait;
use nervedeck_link_noise::StaticKey;
use nervedeck_link_protocol::{Command, Features, InputFrame, Layer};
use serde_json::Value;
use tokio::sync::{broadcast, mpsc, oneshot, watch, Notify};

/// A paired device as the app stores it.
#[derive(Debug, Clone)]
pub struct Device {
    pub id: String,
    pub label: String,
    pub features: Features,
}

/// A device asks to pair; the app shows the prompt (with the 6-digit `code` for XX pairing).
#[derive(Debug, Clone)]
pub struct PairRequest {
    pub client_id: String,
    pub label: String,
    pub peer: SocketAddr,
    pub code: Option<String>,
}

#[derive(Debug, Clone)]
pub enum PairDecision {
    Approve,
    Deny(String),
}

/// A device was admitted: the app registers the live connection.
pub struct SessionOpen {
    pub device_id: String,
    pub peer: SocketAddr,
    pub features: Features,
    /// The app changes the device's modes through this; the session follows (and lets go of
    /// everything the device held).
    pub perms: watch::Sender<Features>,
    /// Frames for this device only (a `theme` event, a `control-error`, …).
    pub out: mpsc::UnboundedSender<String>,
    /// Raw frames for this device (`nervedeck_link_protocol::binary`), in order with `out`'s: an
    /// event with the images it names. Dropped while the link is not in binary mode.
    pub out_bytes: mpsc::UnboundedSender<Vec<u8>>,
    /// The client renders the host's deck view (`hello.caps.deck_view`): it needs none of the
    /// raw deck events.
    pub deck_view: bool,
    /// The client draws the host's processed icon images (`hello.caps.icon_atlas`).
    pub icon_atlas: bool,
    /// The client only shows what is pushed (`hello.caps.push`): the app sends it its state
    /// (theme, control status, power info) now and when they change.
    pub push: bool,
    /// What the client keeps (`hello.caps.have`): the app does not send these again.
    pub have: Vec<String>,
}

pub struct SessionHandle {
    /// Echoed to [`LinkBackend::session_closed`].
    pub id: u64,
    /// Notified when the user removes the device: the session closes.
    pub cancel: Arc<Notify>,
    /// The host's shared event bus (`{"event":…,"payload":…}` strings).
    pub events: broadcast::Receiver<String>,
}

/// Who is calling: handed to every command and input sink.
#[derive(Debug, Clone)]
pub struct Caller {
    pub device_id: String,
    pub peer: SocketAddr,
    pub features: Features,
    /// The layers the client declared in `hello` (None = all).
    pub layers: Option<Vec<Layer>>,
    /// The link runs in binary mode: raw-bytes frames can be sent to this device.
    pub binary: bool,
}

/// One device's input, in order. Dropping it releases whatever the device holds down (buttons,
/// keys, its virtual gamepad, the laser dot): the session drops it when the device disconnects
/// or loses a mode.
pub trait InputSink: Send {
    /// Queue a frame. Never blocks: if the injector is stuck the frame is dropped.
    fn push(&self, frame: InputFrame);
}

/// What the app provides. The crate decides *whether* something may happen; the app does it.
#[async_trait]
pub trait LinkBackend: Send + Sync + 'static {
    /// This host's name (`/discover`).
    fn host_name(&self) -> String;
    /// This host's stable id: a phone finds it again after its address changes.
    fn pc_id(&self) -> String;
    /// This host's Noise static key.
    fn static_key(&self) -> &StaticKey;
    /// Every WebSocket address a device can reach this host at (`ws://host:port/ws`): the LAN one
    /// first, then any other network it is on (a VPN or overlay: Tailscale, ZeroTier, Hamachi, …).
    /// Sent only to an approved device, in `host-info` (`urls`), so a phone paired at home can still
    /// connect over the VPN (it knows the host by `pc_id`, whatever the address); never in the
    /// unauthenticated `/discover`. The default sends none (the payload is then unchanged).
    fn reach_urls(&self) -> Vec<String> {
        Vec::new()
    }

    /// The paired device with this Noise static key (base64).
    fn device_by_key(&self, key_b64: &str) -> Option<Device>;
    /// The device connected reporting its own stable id (one entry per phone).
    fn note_phone_id(&self, device_id: &str, phone_id: &str);
    /// A device wants to pair. `Err(reason)` refuses at once (too many pending, recently denied).
    /// The app shows its prompt; the decision arrives on the returned channel.
    fn begin_pairing(&self, req: &PairRequest) -> Result<oneshot::Receiver<PairDecision>, String>;
    /// The wait ended (timeout, the device left) without a decision.
    fn cancel_pairing(&self, client_id: &str);
    /// The user approved: store the device, return its first modes (Deck only).
    fn complete_pairing(&self, client_id: &str, label: &str, phone_id: Option<&str>, key_b64: &str) -> Features;

    fn session_opened(&self, open: SessionOpen) -> SessionHandle;
    fn session_closed(&self, id: u64);

    /// Run an allowed command. The session has already checked the device's modes and layers.
    async fn command(&self, caller: &Caller, cmd: Command, params: Value) -> Result<Value, String>;
    /// Like [`command`](Self::command), for commands that also answer with raw-bytes frames (the
    /// images a deck view names): the frames are sent before the answer, in order. Only called for a
    /// device whose link is in binary mode (`caller.binary`); the default answers without any.
    async fn command_bytes(&self, caller: &Caller, cmd: Command, params: Value) -> Result<(Value, Vec<Vec<u8>>), String> {
        self.command(caller, cmd, params).await.map(|v| (v, Vec::new()))
    }
    /// Start this device's input (on its first allowed input frame).
    fn open_input(&self, caller: &Caller, out: mpsc::UnboundedSender<String>) -> Option<Box<dyn InputSink>>;
}
