use tokio::sync::mpsc;

/// What a transport delivers to a session.
#[derive(Debug)]
pub enum Inbound {
    /// A text frame (a plain handshake frame or one base64 Noise message).
    Text(String),
    /// Any other sign of life (a transport ping or pong).
    Activity,
    /// A binary frame: one raw Noise message of a link in binary mode (`hello.caps.binary`).
    /// Refused during the handshake, ignored on a link that did not negotiate the mode.
    Binary(Vec<u8>),
    /// The peer is gone.
    Closed,
}

/// What a session asks a transport to send.
#[derive(Debug, PartialEq, Eq)]
pub enum Outbound {
    Text(String),
    /// A binary frame: one raw Noise message (binary mode).
    Binary(Vec<u8>),
    /// A transport-level keep-alive (a WebSocket ping).
    Ping,
}

/// The two ends a transport gives a session. When the session returns it drops `tx`, after
/// everything queued before; the transport then closes the connection.
pub struct Io {
    pub rx: mpsc::Receiver<Inbound>,
    pub tx: mpsc::UnboundedSender<Outbound>,
}
