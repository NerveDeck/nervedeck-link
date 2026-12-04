//! A fake app behind the real host crates, for the client's tests.
#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use nervedeck_link_client::{channel_pair, ChannelSocket};
use nervedeck_link_host::noise::StaticKey;
use nervedeck_link_host::protocol::{Command, Features, InputFrame};
use nervedeck_link_host::{
    Caller, Device, Inbound, InputSink, Io, LinkBackend, Outbound, PairDecision, PairRequest, SessionHandle, SessionOpen,
};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, oneshot, watch, Notify};

pub struct Mock {
    key: StaticKey,
    pub devices: Mutex<Vec<(String, Device)>>,
    pub bus: broadcast::Sender<String>,
    pub perms: Mutex<Vec<watch::Sender<Features>>>,
    pub input: Arc<Mutex<Vec<InputFrame>>>,
    pub released: Arc<AtomicUsize>,
    pub commands: Mutex<Vec<(String, Option<Vec<nervedeck_link_host::protocol::Layer>>)>>,
    pub refuse: Mutex<Option<String>>,
    pub cancel: Arc<Notify>,
    pub out_bytes: Mutex<Vec<mpsc::UnboundedSender<Vec<u8>>>>,
    /// `(push, have)` of each session opened.
    pub opened: Mutex<Vec<(bool, Vec<String>)>>,
}

struct Sink {
    log: Arc<Mutex<Vec<InputFrame>>>,
    released: Arc<AtomicUsize>,
}
impl InputSink for Sink {
    fn push(&self, f: InputFrame) {
        self.log.lock().unwrap().push(f);
    }
}
impl Drop for Sink {
    fn drop(&mut self) {
        self.released.fetch_add(1, Ordering::SeqCst);
    }
}

impl Mock {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            key: StaticKey::from_private(vec![7; 32]).unwrap(),
            devices: Mutex::default(),
            bus: broadcast::channel(16).0,
            perms: Mutex::default(),
            input: Arc::default(),
            released: Arc::default(),
            commands: Mutex::default(),
            refuse: Mutex::default(),
            cancel: Arc::new(Notify::new()),
            out_bytes: Mutex::default(),
            opened: Mutex::default(),
        })
    }

    pub fn pc_public_b64(&self) -> String {
        self.key.public_b64()
    }
}

#[async_trait]
impl LinkBackend for Mock {
    fn host_name(&self) -> String {
        "mock".into()
    }
    fn pc_id(&self) -> String {
        "mockpc0000000001".into()
    }
    fn static_key(&self) -> &StaticKey {
        &self.key
    }
    fn device_by_key(&self, key_b64: &str) -> Option<Device> {
        self.devices.lock().unwrap().iter().find(|(k, _)| k == key_b64).map(|(_, d)| d.clone())
    }
    fn note_phone_id(&self, _: &str, _: &str) {}
    fn begin_pairing(&self, _: &PairRequest) -> Result<oneshot::Receiver<PairDecision>, String> {
        if let Some(why) = self.refuse.lock().unwrap().clone() {
            return Err(why);
        }
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(PairDecision::Approve);
        Ok(rx)
    }
    fn cancel_pairing(&self, _: &str) {}
    fn complete_pairing(&self, id: &str, label: &str, _: Option<&str>, key_b64: &str) -> Features {
        let f = Features { mouse: true, ..Features::default() };
        self.devices.lock().unwrap().push((key_b64.to_owned(), Device { id: id.into(), label: label.into(), features: f }));
        f
    }
    fn session_opened(&self, open: SessionOpen) -> SessionHandle {
        self.perms.lock().unwrap().push(open.perms);
        self.out_bytes.lock().unwrap().push(open.out_bytes);
        self.opened.lock().unwrap().push((open.push, open.have.clone()));
        SessionHandle { id: 1, cancel: Arc::clone(&self.cancel), events: self.bus.subscribe() }
    }
    fn session_closed(&self, _: u64) {}
    async fn command(&self, caller: &Caller, cmd: Command, _: Value) -> Result<Value, String> {
        self.commands.lock().unwrap().push((cmd.name().to_owned(), caller.layers.clone()));
        match cmd {
            Command::Ping => Ok(Value::Null),
            Command::DeckViewOpen => Ok(Value::String("[1,2]".into())),
            Command::DeckViewIntent => Err("slice failed".into()),
            _ => Ok(json!({ "cmd": cmd.name() })),
        }
    }
    fn open_input(&self, _: &Caller, _: mpsc::UnboundedSender<String>) -> Option<Box<dyn InputSink>> {
        Some(Box::new(Sink { log: Arc::clone(&self.input), released: Arc::clone(&self.released) }))
    }
}

/// A client-side socket whose other end is a session of `backend` (no network).
pub fn attach(backend: Arc<Mock>) -> ChannelSocket {
    attach_muteable(backend, Arc::new(std::sync::atomic::AtomicBool::new(false)))
}

/// Like [`attach`]; while `mute` is set the host's frames are dropped (a half-open socket).
pub fn attach_muteable(backend: Arc<Mock>, mute: Arc<std::sync::atomic::AtomicBool>) -> ChannelSocket {
    let (client, mut host) = channel_pair();
    let (in_tx, in_rx) = mpsc::channel::<Inbound>(64);
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Outbound>();
    let be: Arc<dyn LinkBackend> = backend;
    tokio::spawn(nervedeck_link_host::run(Io { rx: in_rx, tx: out_tx }, "192.168.1.9:4000".parse().unwrap(), be));
    tokio::spawn(async move {
        loop {
            tokio::select! {
                text = host.rx.recv() => match text {
                    Some(t) => { if in_tx.send(Inbound::Text(t)).await.is_err() { break; } }
                    None => { let _ = in_tx.send(Inbound::Closed).await; break; }
                },
                out = out_rx.recv() => match out {
                    Some(Outbound::Text(t)) => { if !mute.load(Ordering::SeqCst) && host.tx.send(t).is_err() { break; } }
                    Some(Outbound::Ping | Outbound::Binary(_)) => {} // the in-process pipe is text only
                    None => break, // the session ended: dropping `host` closes the client's socket
                },
            }
        }
    });
    client
}
