//! The frames of the link. Everything here is byte-compatible with the phone app as shipped:
//! optional fields are skipped when absent, unknown fields are ignored when read.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Features, Layer};

/// The first (plain) frame: the start of the Noise handshake. `msg` = base64 Noise message.
/// `pc_id` = the PC the phone means to reach (another PC refuses with `other-pc`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NoiseInit {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub v: u32,
    #[serde(default)]
    pub pattern: String,
    #[serde(default)]
    pub pc_id: Option<String>,
    #[serde(default)]
    pub msg: String,
}

/// XX only: the phone's last handshake message (plain).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NoiseNext {
    #[serde(rename = "type")]
    pub kind: String,
    pub msg: String,
}

/// The host's handshake reply (plain).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NoiseOut {
    #[serde(rename = "type")]
    pub kind: String,
    pub msg: String,
}

impl NoiseOut {
    pub fn new(msg: String) -> Self {
        Self { kind: "noise".into(), msg }
    }
}

/// What a client says about itself in `hello`. Additive and optional: an old phone sends none.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Caps {
    /// The layers the client speaks. Missing = all (what phones do today). The host never gives
    /// a client more than it asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<Vec<Layer>>,
    /// The client renders the host's deck view (`deck_view_open`) instead of resolving the deck
    /// itself: the host leaves out the raw deck events (`slice-state`, `profiles-changed`,
    /// `deck-auto-profile`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deck_view: bool,
    /// The client can run the link in binary mode: after `approved` carries `binary: true`, every
    /// Noise message travels as one WebSocket binary frame (no base64), and the host may send
    /// raw-bytes frames ([`crate::binary`]). Without it the link stays text, as before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub binary: bool,
    /// The client draws icons from the host's processed images: the deck view's tiles carry an icon
    /// descriptor `{ id, w, h, frames, delays_ms?, mode?, fill?, live?, image? }` instead of an icon
    /// ref, and the host sends the image with the event that names it. Needs `binary`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub icon_atlas: bool,
    /// **A client that only shows what the host sends:** it asks for nothing. After `approved` the
    /// host pushes the session's state as events (`theme` with its spec and images,
    /// `control-status`, `power-info`) and again when it changes, and a `heartbeat` event every few
    /// seconds in place of the client's `ping`. Needs `binary`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub push: bool,
    /// What the client already keeps (ids of images on its disk: icon ids, theme image hashes); the
    /// host sends only what is not listed. Only read with `push`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub have: Vec<String>,
}

/// The first sealed frame.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Hello {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub phone_id: Option<String>,
    /// May this connect ask the user to approve the phone? False for background reconnects.
    #[serde(default)]
    pub pair: bool,
    /// The protocol the client speaks. Missing = 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caps: Option<Caps>,
}

impl Hello {
    pub fn new(label: &str, phone_id: Option<&str>, pair: bool) -> Self {
        Self {
            kind: "hello".into(),
            label: Some(label.to_owned()),
            phone_id: phone_id.map(str::to_owned),
            pair,
            protocol: None,
            caps: None,
        }
    }
}

/// The host's sealed answers to `hello`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HandshakeOut {
    ApprovalPending {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
    },
    /// `features`: the modes this phone may use. `protocol` and `layers` are only sent to a
    /// client whose `hello` carried a `protocol` or `caps` (old phones get exactly the old frame).
    Approved {
        features: Features,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        protocol: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layers: Option<Vec<Layer>>,
        /// Binary mode is on: this frame is the last text one, everything after is binary.
        /// Only sent to a client whose `hello.caps.binary` asked for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        binary: Option<bool>,
        /// Push mode is on (`hello.caps.push` with binary mode): the host pushes, the client asks nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        push: Option<bool>,
    },
    Denied { reason: String },
}

impl HandshakeOut {
    pub fn denied(reason: &str) -> Self {
        HandshakeOut::Denied { reason: reason.to_owned() }
    }
}

/// A command from the device. Handlers run concurrently: replies come back in any order.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CommandFrame {
    pub id: String,
    pub cmd: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

/// The reply to a [`CommandFrame`].
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ResponseFrame {
    pub id: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A pushed event.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EventFrame {
    pub event: String,
    #[serde(default)]
    pub payload: serde_json::Value,
}

/// `GET /discover`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Discover {
    pub nervedeck: bool,
    pub port: u16,
    pub ws_path: String,
    pub name: String,
    /// Lets a phone find this PC again after its LAN address changes.
    pub id: String,
    /// The encrypted link (phones refuse PCs without it).
    pub secure: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approved_for_an_old_phone_is_the_old_frame() {
        let out = HandshakeOut::Approved { features: Features::default(), protocol: None, layers: None, binary: None, push: None };
        assert_eq!(
            serde_json::to_string(&out).unwrap(),
            r#"{"type":"approved","features":{"deck":true,"mouse":false,"keyboard":false,"gamepad":false,"presenter":false}}"#
        );
        assert_eq!(serde_json::to_string(&HandshakeOut::denied("not-approved")).unwrap(), r#"{"type":"denied","reason":"not-approved"}"#);
        assert_eq!(serde_json::to_string(&HandshakeOut::ApprovalPending { code: None }).unwrap(), r#"{"type":"approval_pending"}"#);
    }

    #[test]
    fn hello_ignores_what_it_does_not_know_and_defaults_the_rest() {
        let h: Hello = serde_json::from_str(r#"{"type":"hello","label":"P","phone_id":null,"pair":true,"future":1}"#).unwrap();
        assert!(h.pair && h.protocol.is_none() && h.caps.is_none() && h.phone_id.is_none());
    }
}
