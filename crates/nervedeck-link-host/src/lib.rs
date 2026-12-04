//! The host side of the device link: everything about talking to a device, none of the effects.
//!
//! The crate owns the session engine (Noise handshake, pairing, permissions, ping/idle timers,
//! command and event routing, input forwarding) and the policy (which command or input needs
//! which mode: `nervedeck-link-protocol`'s tables). The app owns the effects and implements
//! [`LinkBackend`]: run a command, open an input sink, store paired devices, ask the user.
//!
//! Nothing here knows Tauri, a socket, an OS or a device kind. A transport hands a session an
//! [`Io`] (a pair of channels); `nervedeck-link-ws` is the WebSocket one.

mod backend;
mod io;
mod session;

pub use backend::{Caller, Device, InputSink, LinkBackend, PairDecision, PairRequest, SessionHandle, SessionOpen};
pub use io::{Inbound, Io, Outbound};
pub use session::{run, run_with, Options, APPROVAL_TIMEOUT, HANDSHAKE_WAIT, IDLE_TIMEOUT, PING_EVERY};

pub use nervedeck_link_noise as noise;
pub use nervedeck_link_protocol as protocol;
