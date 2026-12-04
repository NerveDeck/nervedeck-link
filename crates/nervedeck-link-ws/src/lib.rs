//! The WebSocket transport of the device link: `GET /ws` (a session per connection) and
//! `GET /discover`. A transport only moves frames: it bridges a socket to a session's [`Io`].

use std::net::SocketAddr;
use std::sync::Arc;

use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        ConnectInfo, State,
    },
    response::IntoResponse,
    routing::get,
    Router,
};
use futures_util::{SinkExt, StreamExt};
use nervedeck_link_host::{Inbound, Io, LinkBackend, Outbound};
use nervedeck_link_protocol::Discover;
use log::{info, warn};
use tokio::sync::mpsc;

#[derive(Clone)]
struct State_ {
    backend: Arc<dyn LinkBackend>,
    port: u16,
}

/// Serve the link on `std_listener` until `stop` fires (or its sender is dropped). Dropping the
/// returned future (the caller's runtime) ends every open connection.
pub async fn serve(std_listener: std::net::TcpListener, backend: Arc<dyn LinkBackend>, stop: tokio::sync::oneshot::Receiver<()>) {
    if let Err(e) = std_listener.set_nonblocking(true) {
        warn!("Control gateway: set_nonblocking failed: {e}");
    }
    let port = std_listener.local_addr().map(|a| a.port()).unwrap_or_default();
    let listener = match tokio::net::TcpListener::from_std(std_listener) {
        Ok(listener) => {
            info!("Control gateway accepting connections");
            listener
        }
        Err(e) => {
            warn!("Control gateway: failed to adopt listener: {e}");
            return;
        }
    };
    let router = Router::new()
        .route("/ws", get(ws_handler))
        .route("/discover", get(discovery_handler))
        .with_state(State_ { backend, port });
    let server = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>());
    tokio::select! {
        result = server => if let Err(e) = result {
            warn!("Control gateway server error: {e}");
        },
        _ = stop => {}
    }
}

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<State_>, ConnectInfo(peer): ConnectInfo<SocketAddr>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| bridge(socket, peer, state.backend))
}

async fn discovery_handler(State(state): State<State_>) -> impl IntoResponse {
    axum::Json(Discover {
        nervedeck: true,
        port: state.port,
        ws_path: "/ws".into(),
        name: state.backend.host_name(),
        id: state.backend.pc_id(),
        secure: 1,
    })
}

/// Pump frames between the socket and a session until either side ends.
async fn bridge(socket: WebSocket, peer: SocketAddr, backend: Arc<dyn LinkBackend>) {
    let (in_tx, in_rx) = mpsc::channel::<Inbound>(256);
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Outbound>();
    let session = tokio::spawn(nervedeck_link_host::run(Io { rx: in_rx, tx: out_tx }, peer, backend));
    let (mut sink, mut source) = socket.split();
    loop {
        tokio::select! {
            out = out_rx.recv() => match out {
                Some(Outbound::Text(text)) => {
                    if sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Some(Outbound::Binary(bytes)) => {
                    if sink.send(Message::Binary(bytes.into())).await.is_err() {
                        break;
                    }
                }
                Some(Outbound::Ping) => {
                    if sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                        break;
                    }
                }
                // The session ended and everything it queued has been sent.
                None => break,
            },
            item = source.next() => {
                let msg = match item {
                    Some(Ok(Message::Text(t))) => Inbound::Text(t.to_string()),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => Inbound::Activity,
                    Some(Ok(Message::Binary(b))) => Inbound::Binary(b.to_vec()),
                    Some(Ok(Message::Close(_))) | None => Inbound::Closed,
                    Some(Err(e)) => {
                        warn!("Control gateway: ws error from {peer}: {e}");
                        Inbound::Closed
                    }
                };
                let closed = matches!(msg, Inbound::Closed);
                if in_tx.send(msg).await.is_err() || closed {
                    break;
                }
            }
        }
    }
    drop(in_tx);
    // Let the session finish its goodbye (it may still queue frames), then close.
    let _ = session.await;
}
