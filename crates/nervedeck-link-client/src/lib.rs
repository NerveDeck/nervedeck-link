//! The Rust client of the device link: what a device-side program uses to talk to a NerveDeck
//! host. The twin of `@nervedeck/link-client` (TypeScript): same handshake, same frames, same
//! behaviour, proven against the same recorded conversations (`fixtures/v1`).
//!
//! ```ignore
//! let socket = WsSocket::connect("ws://192.168.1.20:7878/ws").await?;
//! let link = Link::connect(socket, ConnectOptions::new("My adapter", my_key)).await?;
//! let states = link.call(Command::DeckViewOpen, json!({})).await?;
//! let mut events = link.events();
//! ```
//!
//! No I/O of its own beyond the [`Socket`] it is given, and no storage: the caller keeps its
//! static key and the host's key ([`Link::pc_key`]) to pin for the next connect. No device, no
//! rendering: those belong to whoever builds on this. Not (yet) here: automatic reconnect (the
//! TypeScript client has it); [`Link::closed`] tells the caller when to connect again.

mod connect;
mod link;
mod socket;

pub use connect::{Announce, ConnectError, ConnectOptions};
pub use link::{Asset, CallError, Granted, Link};
pub use socket::{channel_pair, ChannelSocket, Socket, SocketError, Wire};
#[cfg(feature = "ws")]
pub use socket::WsSocket;

pub use nervedeck_link_noise as noise;
pub use nervedeck_link_protocol as protocol;
