//! A host with a fake app behind the real WebSocket transport, for cross-language end-to-end
//! runs without the NerveDeck app (`scripts/e2e.sh`): pairing is approved at once, commands answer
//! canned data, input frames are printed. Never run it on a LAN you do not trust.
//!
//!   cargo run -p nervedeck-link-ws --example mock_host -- 127.0.0.1:7979

use std::sync::Arc;

use async_trait::async_trait;
use nervedeck_link_host::noise::StaticKey;
use nervedeck_link_host::protocol::{Command, Features, InputFrame};
use nervedeck_link_host::{Caller, Device, InputSink, LinkBackend, PairDecision, PairRequest, SessionHandle, SessionOpen};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, oneshot, Notify};

struct Mock {
    key: StaticKey,
    devices: std::sync::Mutex<Vec<(String, Device)>>,
    bus: broadcast::Sender<String>,
    // The session ends if its permissions sender is dropped: keep it, as the real app does.
    perms: std::sync::Mutex<Vec<tokio::sync::watch::Sender<Features>>>,
}

struct Print;
impl InputSink for Print {
    fn push(&self, frame: InputFrame) {
        println!("INPUT {frame:?}");
    }
}
impl Drop for Print {
    fn drop(&mut self) {
        println!("INPUT released");
    }
}

#[async_trait]
impl LinkBackend for Mock {
    fn host_name(&self) -> String {
        "mock-host".into()
    }
    fn pc_id(&self) -> String {
        "mockhost00000001".into()
    }
    fn static_key(&self) -> &StaticKey {
        &self.key
    }
    fn device_by_key(&self, key_b64: &str) -> Option<Device> {
        self.devices.lock().unwrap().iter().find(|(k, _)| k == key_b64).map(|(_, d)| d.clone())
    }
    fn note_phone_id(&self, _: &str, _: &str) {}
    fn begin_pairing(&self, req: &PairRequest) -> Result<oneshot::Receiver<PairDecision>, String> {
        println!("PAIR {} code={:?}", req.label, req.code);
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(PairDecision::Approve);
        Ok(rx)
    }
    fn cancel_pairing(&self, _: &str) {}
    fn complete_pairing(&self, id: &str, label: &str, _: Option<&str>, key_b64: &str) -> Features {
        // Like a real host: a new device gets the deck only; the mouse is on so the example can show that
        // a deck-only client never reaches it.
        let f = Features { mouse: true, ..Features::default() };
        self.devices.lock().unwrap().push((key_b64.to_owned(), Device { id: id.into(), label: label.into(), features: f }));
        f
    }
    fn session_opened(&self, open: SessionOpen) -> SessionHandle {
        println!("OPEN {}", open.device_id);
        self.perms.lock().unwrap().push(open.perms);
        SessionHandle { id: 1, cancel: Arc::new(Notify::new()), events: self.bus.subscribe() }
    }
    fn session_closed(&self, _: u64) {
        println!("CLOSED");
    }
    async fn command(&self, caller: &Caller, cmd: Command, _params: Value) -> Result<Value, String> {
        println!("CMD {} layers={:?}", cmd.name(), caller.layers);
        Ok(match cmd {
            Command::DeckViewOpen => json!({ "rev": 1, "tiles": [{ "id": "a" }, { "id": "b" }] }),
            _ => Value::Null,
        })
    }
    fn open_input(&self, _: &Caller, _: mpsc::UnboundedSender<String>) -> Option<Box<dyn InputSink>> {
        Some(Box::new(Print))
    }
}

#[tokio::main]
async fn main() {
    let addr = std::env::args().nth(1).unwrap_or_else(|| "127.0.0.1:7979".into());
    let listener = std::net::TcpListener::bind(&addr).expect("bind");
    println!("LISTENING {}", listener.local_addr().unwrap());
    let backend: Arc<dyn LinkBackend> = Arc::new(Mock {
        key: StaticKey::generate(),
        devices: Default::default(),
        bus: broadcast::channel(16).0,
        perms: Default::default(),
    });
    let (_stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    nervedeck_link_ws::serve(listener, backend, stop_rx).await;
}
