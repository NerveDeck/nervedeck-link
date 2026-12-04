use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocketError(pub String);

impl std::fmt::Display for SocketError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SocketError {}

/// One WebSocket data frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wire {
    Text(String),
    Binary(Vec<u8>),
}

/// A connection to a host. The link sends and receives text frames, and (once binary mode is
/// negotiated, `Announce::binary`) binary frames; a transport answers pings itself. A socket
/// that only has text frames implements `send` and `recv` and leaves the rest as it is: binary
/// mode is then simply not announced.
pub trait Socket: Send + 'static {
    fn send(&mut self, text: String) -> impl std::future::Future<Output = Result<(), SocketError>> + Send;
    /// The next text frame; None = the connection ended.
    fn recv(&mut self) -> impl std::future::Future<Output = Option<String>> + Send;
    /// Send one binary frame.
    fn send_binary(&mut self, _bytes: Vec<u8>) -> impl std::future::Future<Output = Result<(), SocketError>> + Send {
        async { Err(SocketError("binary frames are not supported by this socket".into())) }
    }
    /// The next frame of either kind; None = the connection ended.
    fn recv_wire(&mut self) -> impl std::future::Future<Output = Option<Wire>> + Send {
        async { self.recv().await.map(Wire::Text) }
    }
}

/// An in-process connection: two channels. Used by tests, and by a program that runs the host in
/// the same process (the other end is pumped into the host's session).
pub struct ChannelSocket {
    pub tx: mpsc::UnboundedSender<String>,
    pub rx: mpsc::UnboundedReceiver<String>,
}

/// Two connected ends: what one sends the other receives.
pub fn channel_pair() -> (ChannelSocket, ChannelSocket) {
    let (a_tx, b_rx) = mpsc::unbounded_channel();
    let (b_tx, a_rx) = mpsc::unbounded_channel();
    (ChannelSocket { tx: a_tx, rx: a_rx }, ChannelSocket { tx: b_tx, rx: b_rx })
}

impl Socket for ChannelSocket {
    async fn send(&mut self, text: String) -> Result<(), SocketError> {
        self.tx.send(text).map_err(|_| SocketError("channel closed".into()))
    }
    async fn recv(&mut self) -> Option<String> {
        self.rx.recv().await
    }
}

/// A WebSocket to a host's `/ws`.
#[cfg(feature = "ws")]
pub struct WsSocket {
    inner: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
}

#[cfg(feature = "ws")]
impl WsSocket {
    pub async fn connect(url: &str) -> Result<Self, SocketError> {
        let (inner, _) = tokio_tungstenite::connect_async(url).await.map_err(|e| SocketError(e.to_string()))?;
        Ok(Self { inner })
    }
}

#[cfg(feature = "ws")]
impl Socket for WsSocket {
    async fn send(&mut self, text: String) -> Result<(), SocketError> {
        use futures_util::SinkExt;
        self.inner
            .send(tokio_tungstenite::tungstenite::Message::Text(text.into()))
            .await
            .map_err(|e| SocketError(e.to_string()))
    }

    async fn recv(&mut self) -> Option<String> {
        loop {
            match self.recv_wire().await? {
                Wire::Text(t) => return Some(t),
                Wire::Binary(_) => continue,
            }
        }
    }

    async fn send_binary(&mut self, bytes: Vec<u8>) -> Result<(), SocketError> {
        use futures_util::SinkExt;
        self.inner
            .send(tokio_tungstenite::tungstenite::Message::Binary(bytes.into()))
            .await
            .map_err(|e| SocketError(e.to_string()))
    }

    async fn recv_wire(&mut self) -> Option<Wire> {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message;
        loop {
            match self.inner.next().await? {
                Ok(Message::Text(t)) => return Some(Wire::Text(t.to_string())),
                Ok(Message::Binary(b)) => return Some(Wire::Binary(b.to_vec())),
                Ok(Message::Close(_)) | Err(_) => return None,
                // Pings are answered by the library.
                Ok(_) => continue,
            }
        }
    }
}
