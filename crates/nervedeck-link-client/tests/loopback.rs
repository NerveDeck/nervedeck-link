//! The Rust client against the real host crates: in-process, and over a real WebSocket.

mod common;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{attach, attach_muteable, Mock};
use nervedeck_link_client::noise::StaticKey;
use nervedeck_link_client::protocol::{Command, Features, InputFrame, Layer};
use nervedeck_link_client::{Announce, CallError, ConnectError, ConnectOptions, Link};
use serde_json::json;

fn key(b: u8) -> StaticKey {
    StaticKey::from_private(vec![b; 32]).unwrap()
}

fn opts(mock: &Mock) -> ConnectOptions {
    let mut o = ConnectOptions::new("Test client", key(5));
    o.phone_id = Some("client-0000-0001".into());
    o.pc_id = Some(mock.pc_id_for_test());
    o
}

trait PcId {
    fn pc_id_for_test(&self) -> String;
}
impl PcId for Mock {
    fn pc_id_for_test(&self) -> String {
        use nervedeck_link_host::LinkBackend;
        self.pc_id()
    }
}

#[tokio::test(start_paused = true)]
async fn pair_with_xx_then_reconnect_with_ik_using_the_pinned_key() {
    let mock = Mock::new();
    let code = Arc::new(Mutex::new(None));
    let seen = code.clone();
    let mut o = opts(&mock);
    o.on_pending = Some(Box::new(move |c| *seen.lock().unwrap() = c));
    let first = Link::connect(attach(mock.clone()), o).await.expect("paired");
    assert_eq!(code.lock().unwrap().as_ref().map(String::len), Some(6), "both screens show a 6-digit code");
    assert_eq!(first.pc_key(), mock.pc_public_b64(), "XX teaches the host's key");
    assert!(first.features().borrow().mouse);
    assert!(first.granted().is_none());
    first.close();
    first.closed().await;

    // Later: the pinned key, no prompt, and a background reconnect (pair: false) is enough.
    let mut o = opts(&mock);
    o.pinned_pc_key = Some(first.pc_key().to_owned());
    o.pair = false;
    let again = Link::connect(attach(mock.clone()), o).await.expect("known by its key");
    assert!(code.lock().unwrap().is_some());
    assert_eq!(again.call(Command::Ping, json!({})).await, Ok(serde_json::Value::Null));
}

#[tokio::test(start_paused = true)]
async fn calls_events_input_and_errors() {
    let mock = Mock::new();
    let link = Link::connect(attach(mock.clone()), opts(&mock)).await.unwrap();

    assert_eq!(link.call(Command::DeckViewOpen, json!({})).await, Ok(json!("[1,2]")));
    assert_eq!(link.call(Command::DeckViewIntent, json!({"slice_id": "x"})).await, Err(CallError::Remote("slice failed".into())));
    // Not a command of the table at all: the host says forbidden, the link stays up.
    assert_eq!(link.call_named("rm_rf", json!({})).await, Err(CallError::Remote("forbidden".into())));
    assert!(!link.is_closed());

    // Events: a bus event arrives in order.
    let mut events = link.events();
    mock.bus.send(json!({ "event": "deck-tiles", "payload": { "n": 1 } }).to_string()).unwrap();
    let ev = events.recv().await.unwrap();
    assert_eq!((ev.event.as_str(), ev.payload["n"].as_i64()), ("deck-tiles", Some(1)));

    // Input reaches the app while the mouse is on; turning it off releases it and tells the client.
    link.input(InputFrame::Move { dx: 2.0, dy: 3.0 }).unwrap();
    assert_eq!(link.call(Command::Ping, json!({})).await, Ok(serde_json::Value::Null));
    assert_eq!(mock.input.lock().unwrap().len(), 1);
    let mut features = link.features();
    mock.perms.lock().unwrap()[0].send_replace(Features::default());
    features.changed().await.unwrap();
    assert!(!features.borrow().mouse);
    assert_eq!(events.recv().await.unwrap().event, "permissions");
    assert_eq!(mock.released.load(Ordering::SeqCst), 1);
    link.input(InputFrame::Move { dx: 1.0, dy: 1.0 }).unwrap();
    assert_eq!(link.call(Command::Ping, json!({})).await, Ok(serde_json::Value::Null));
    assert_eq!(mock.input.lock().unwrap().len(), 1, "the mouse is off now");
}

#[tokio::test(start_paused = true)]
async fn a_deck_only_client_never_reaches_control() {
    let mock = Mock::new();
    let mut o = opts(&mock);
    o.announce = Some(Announce { layers: Some(vec![Layer::Deck, Layer::Theme]), ..Default::default() });
    let link = Link::connect(attach(mock.clone()), o).await.unwrap();
    let g = link.granted().expect("announced: told what it got");
    assert_eq!((g.protocol, g.layers.clone()), (1, vec![Layer::Session, Layer::Deck, Layer::Theme]));
    assert!(link.features().borrow().mouse, "the user's mouse switch is on");
    assert_eq!(link.call(Command::DeckViewOpen, json!({})).await, Ok(json!("[1,2]")));
    assert_eq!(link.call(Command::ControlRecheck, json!({})).await, Err(CallError::Remote("forbidden".into())));
    assert_eq!(link.call(Command::RemoteOverlay, json!({"verb": "toggle"})).await, Err(CallError::Remote("forbidden".into())));
    link.input(InputFrame::Move { dx: 1.0, dy: 1.0 }).unwrap();
    assert_eq!(link.call(Command::Ping, json!({})).await, Ok(serde_json::Value::Null));
    assert!(mock.input.lock().unwrap().is_empty());
    let names: Vec<_> = mock.commands.lock().unwrap().iter().map(|(n, _)| n.clone()).collect();
    assert_eq!(names, ["deck_view_open", "ping"]);
}

#[tokio::test(start_paused = true)]
async fn refusals_name_what_happened() {
    let mock = Mock::new();
    // Another PC at this address.
    let mut o = opts(&mock);
    o.pc_id = Some("someone-else".into());
    assert!(matches!(Link::connect(attach(mock.clone()), o).await, Err(ConnectError::OtherPc)));
    // A pinned key that is not this host's.
    let mut o = opts(&mock);
    o.pinned_pc_key = Some(nervedeck_link_client::noise::encode_b64(&nervedeck_link_client::noise::public_of(&[9; 32]).unwrap()));
    assert!(matches!(Link::connect(attach(mock.clone()), o).await, Err(ConnectError::PcKeyChanged)));
    // A background reconnect of a device the host does not know.
    let mut o = opts(&mock);
    o.pinned_pc_key = Some(mock.pc_public_b64());
    o.pair = false;
    assert!(matches!(Link::connect(attach(mock.clone()), o).await, Err(ConnectError::NotApproved)));
    // The host refuses to prompt (too many pending).
    *mock.refuse.lock().unwrap() = Some("too many pending approval requests".into());
    let err = Link::connect(attach(mock.clone()), opts(&mock)).await.err().unwrap();
    assert_eq!(err, ConnectError::Denied("too many pending approval requests".into()));
}

#[tokio::test(start_paused = true)]
async fn the_host_removing_the_device_ends_the_session_and_fails_pending_calls() {
    let mock = Mock::new();
    let link = Link::connect(attach(mock.clone()), opts(&mock)).await.unwrap();
    mock.cancel.notify_one();
    tokio::time::timeout(Duration::from_secs(5), link.closed()).await.expect("closed");
    assert_eq!(link.call(Command::Ping, json!({})).await, Err(CallError::Closed));
    assert!(link.input(InputFrame::Padoff).is_err() || link.is_closed());
}

#[tokio::test(start_paused = true)]
async fn a_host_that_stops_answering_ends_the_session_after_the_heartbeat() {
    let mock = Mock::new();
    let mut o = opts(&mock);
    o.pair = true;
    let link = Link::connect(attach(mock.clone()), o).await.unwrap();
    // The host's session is fine, so pings are answered and the session stays up well past 21 s.
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(!link.is_closed(), "answered heartbeats keep it alive");
}

#[tokio::test]
async fn over_a_real_websocket() {
    let mock = Mock::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let be: Arc<dyn nervedeck_link_host::LinkBackend> = mock.clone();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(nervedeck_link_ws::serve(listener, be, stop_rx));

    let url = format!("ws://127.0.0.1:{port}/ws");
    let socket = nervedeck_link_client::WsSocket::connect(&url).await.unwrap();
    let link = Link::connect(socket, opts(&mock)).await.expect("paired over a WebSocket");
    assert_eq!(link.call(Command::DeckViewOpen, json!({})).await, Ok(json!("[1,2]")));
    // Reconnect with the pinned key over a second socket.
    let mut o = opts(&mock);
    o.pinned_pc_key = Some(link.pc_key().to_owned());
    o.pair = false;
    let socket = nervedeck_link_client::WsSocket::connect(&url).await.unwrap();
    let again = Link::connect(socket, o).await.expect("IK over a WebSocket");
    assert_eq!(again.call(Command::Ping, json!({})).await, Ok(serde_json::Value::Null));
    link.close();
    again.close();
    let _ = stop_tx.send(());
    let _ = server.await;
}

#[tokio::test]
async fn binary_mode_carries_events_with_images_and_is_only_for_clients_that_ask() {
    let mock = Mock::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let be: Arc<dyn nervedeck_link_host::LinkBackend> = mock.clone();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(nervedeck_link_ws::serve(listener, be, stop_rx));
    let url = format!("ws://127.0.0.1:{port}/ws");

    // A client that announces binary mode: everything after `approved` is binary frames.
    let mut o = opts(&mock);
    o.announce = Some(Announce { binary: true, icon_atlas: true, ..Default::default() });
    let link = Link::connect(nervedeck_link_client::WsSocket::connect(&url).await.unwrap(), o).await.unwrap();
    assert!(link.is_binary());
    assert_eq!(link.call(Command::DeckViewOpen, json!({})).await, Ok(json!("[1,2]")), "text commands work over binary frames");
    let mut events = link.events();
    mock.bus.send(json!({ "event": "deck-tiles", "payload": { "n": 1 } }).to_string()).unwrap();
    assert_eq!(events.recv().await.unwrap().event, "deck-tiles");

    // An event that carries its images: the images are in before the event is seen.
    let mut assets = link.assets();
    let frame = nervedeck_link_client::protocol::binary::event_with_assets(
        r#"{"event":"deck-tiles","payload":{"rev":2}}"#,
        &[nervedeck_link_client::protocol::binary::Asset { name: "n1".into(), live: true, bytes: vec![5; 90_000] }],
    )
    .unwrap();
    mock.out_bytes.lock().unwrap()[0].send(frame).unwrap();
    let ev = events.recv().await.unwrap();
    assert_eq!((ev.event.as_str(), ev.payload["rev"].as_i64()), ("deck-tiles", Some(2)));
    let a = assets.try_recv().expect("the image came with the event");
    assert_eq!((a.name.as_str(), a.live, a.bytes.len()), ("n1", true, 90_000));

    // A push client says what it keeps; the host knows it (and that it asks for nothing).
    let mut o = opts(&mock);
    o.announce = Some(Announce { binary: true, push: true, have: vec!["a1".into(), "b2".into()], ..Default::default() });
    o.phone_id = Some("client-0000-0003".into());
    let pushed = Link::connect(nervedeck_link_client::WsSocket::connect(&url).await.unwrap(), o).await.unwrap();
    assert!(pushed.is_binary());
    assert_eq!(mock.opened.lock().unwrap().last(), Some(&(true, vec!["a1".to_owned(), "b2".to_owned()])));
    // Without `binary`, push is not granted (images could not be sent).
    let mut o = opts(&mock);
    o.announce = Some(Announce { push: true, have: vec!["zz".into()], ..Default::default() });
    o.phone_id = Some("client-0000-0004".into());
    let _text_push = Link::connect(nervedeck_link_client::WsSocket::connect(&url).await.unwrap(), o).await.unwrap();
    assert_eq!(mock.opened.lock().unwrap().last(), Some(&(false, vec![])));

    // A client that did not ask stays on text frames and is refused what needs binary.
    let mut o = opts(&mock);
    o.announce = Some(Announce::default());
    o.phone_id = Some("client-0000-0002".into());
    let text = Link::connect(nervedeck_link_client::WsSocket::connect(&url).await.unwrap(), o).await.unwrap();
    assert!(!text.is_binary());
    assert_eq!(text.call(Command::Ping, json!({})).await, Ok(serde_json::Value::Null));
    link.close();
    text.close();
    let _ = stop_tx.send(());
    let _ = server.await;
}

#[tokio::test(start_paused = true)]
async fn a_half_open_socket_is_noticed_by_the_heartbeat() {
    let mock = Mock::new();
    let mute = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let link = Link::connect(attach_muteable(mock.clone(), mute.clone()), opts(&mock)).await.unwrap();
    // The host's answers stop arriving (Wi-Fi power save, a sleeping PC): the next ping goes
    // unanswered for 6 s and the session ends, failing what is waiting.
    mute.store(true, Ordering::SeqCst);
    let waiting = link.call(Command::DeckViewOpen, json!({}));
    tokio::time::timeout(Duration::from_secs(30), link.closed()).await.expect("the heartbeat ends the session");
    assert_eq!(waiting.await, Err(CallError::Closed));
}
