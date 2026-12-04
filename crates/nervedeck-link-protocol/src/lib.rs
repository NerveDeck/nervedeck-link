//! The typed device link protocol (protocol 1 = the behaviour the phone app ships today).
//!
//! No I/O lives here: frames, versions, layers, the command and event tables with their feature
//! gates, input frames, and the JSON Schema generated from these types (`schema::json`).
//! `nervedeck-link-host` routes with it, the TypeScript client is generated from it, and the
//! fixtures in `fixtures/` pin the exact bytes.

pub mod binary;
pub mod commands;
pub mod events;
pub mod features;
pub mod frames;
pub mod input;
pub mod layers;
pub mod schema;

pub use commands::Command;
pub use features::{Feature, Features};
pub use frames::*;
pub use input::InputFrame;
pub use layers::Layer;

/// The newest link protocol this crate speaks. Protocol 1 is the wire behaviour of the phone app
/// as shipped before the protocol was versioned; a `hello` without a number means 1.
pub const PROTOCOL: u32 = 1;
/// The oldest protocol a host still accepts (the support window is `PROTOCOL_MIN..=PROTOCOL`).
pub const PROTOCOL_MIN: u32 = 1;
/// `v` of the plain Noise init frame.
pub const NOISE_V: u32 = 1;

/// Refusal reasons the phone matches on (plain or sealed `denied` frames).
pub mod reason {
    pub const OTHER_PC: &str = "other-pc";
    pub const PC_KEY_CHANGED: &str = "pc-key-changed";
    pub const HANDSHAKE_FAILED: &str = "handshake-failed";
    pub const NOT_APPROVED: &str = "not-approved";
    pub const EXPECTED_HELLO: &str = "expected hello frame";
    pub const APPROVAL_TIMED_OUT: &str = "approval timed out";
    pub const REVOKED: &str = "revoked";
    pub const RECENTLY_DENIED: &str = "recently denied; try again later";
    pub const TOO_MANY_PENDING: &str = "too many pending approval requests";
    /// Shown by phone builds from before the encrypted link (they print the reason as is).
    pub const UPDATE_PHONE_APP: &str = "Update the NerveDeck phone app to connect to this PC.";
    /// The client's `hello` asked for a protocol this host does not accept.
    pub const PROTOCOL_UNSUPPORTED: &str = "protocol-unsupported";
    /// A command or input the host does not offer this device.
    pub const FORBIDDEN: &str = "forbidden";
}
