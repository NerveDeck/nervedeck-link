//! Replays every recorded conversation (`fixtures/v1/*.jsonl`, written by the host's loopback
//! tests with fixed keys) against the Rust client: each frame the client sends must equal the
//! recorded phone frame byte for byte, and the host's frames drive it to the recorded end. The
//! TypeScript client does the same (`typescript/client/test/replay.test.mjs`), so the two clients
//! cannot drift apart.

use std::sync::Arc;

use nervedeck_link_client::noise::{self, StaticKey};
use nervedeck_link_client::protocol::InputFrame;
use nervedeck_link_client::{channel_pair, Announce, ChannelSocket, ConnectError, ConnectOptions, Link};
use serde_json::Value;

const PHONE_S: [u8; 32] = [1; 32];
const PHONE_E: [u8; 32] = [2; 32];

enum End {
    Approved,
    Err(ConnectError),
    /// Approved, then the host closes the connection.
    Revoked,
}

fn ends(name: &str) -> Option<End> {
    Some(match name {
        "xx-pair-approve" | "ik-known-device" | "input-released-on-disconnect" | "versioned-deck-only" => End::Approved,
        "denied-other-pc" => End::Err(ConnectError::OtherPc),
        "denied-pc-key-changed" => End::Err(ConnectError::PcKeyChanged),
        "denied-not-approved" => End::Err(ConnectError::NotApproved),
        "pair-denied-by-user" => End::Err(ConnectError::Denied("denied by user".into())),
        "pair-timeout" => End::Err(ConnectError::Denied("approval timed out".into())),
        "pair-refused" => End::Err(ConnectError::Denied("too many pending approval requests".into())),
        "revoked-while-connected" => End::Revoked,
        // Fixtures the client cannot produce: a plain hello of an old phone, a pattern that does
        // not exist, a protocol it never announces, a non-hello first frame. They are the host's.
        _ => return None,
    })
}

#[tokio::test(start_paused = true)]
async fn every_recorded_conversation_replays_byte_for_byte() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/v1");
    let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "jsonl")).collect();
    names.sort();
    let mut replayed = 0;
    for path in names {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let Some(end) = ends(&name) else { continue };
        replay(&name, &path, end).await;
        replayed += 1;
    }
    assert!(replayed >= 11, "only {replayed} fixtures replayed");
}

async fn replay(name: &str, path: &std::path::Path, end: End) {
    let lines: Vec<Value> = std::fs::read_to_string(path).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let text = |l: &Value| l["text"].as_str().unwrap().to_owned();
    let init: Value = serde_json::from_str(&text(&lines[0])).unwrap();
    let hello_line = lines.iter().find(|l| l["kind"] == "sealed" && l["dir"] == "phone->pc");
    let hello: Value = hello_line.map_or_else(
        // Refused before any hello: the client's defaults.
        || serde_json::json!({ "label": "NerveDeck", "phone_id": "phone-0000-0001", "pair": true }),
        |l| serde_json::from_str(&text(l)).unwrap(),
    );

    let pinned = (init["pattern"] == "IK").then(|| {
        let who = if name == "denied-pc-key-changed" { 9u8 } else { 3u8 };
        noise::encode_b64(&noise::public_of(&[who; 32]).unwrap())
    });
    let mut opts = ConnectOptions::new(hello["label"].as_str().unwrap(), StaticKey::from_private(PHONE_S.to_vec()).unwrap());
    opts.phone_id = hello["phone_id"].as_str().map(str::to_owned);
    opts.pair = hello["pair"].as_bool().unwrap();
    opts.pc_id = init["pc_id"].as_str().map(str::to_owned);
    opts.pinned_pc_key = pinned;
    opts.ephemeral = Some(PHONE_E.to_vec());
    if hello.get("protocol").is_some() {
        opts.announce = Some(Announce {
            layers: serde_json::from_value(hello["caps"]["layers"].clone()).ok(),
            deck_view: hello["caps"]["deck_view"].as_bool().unwrap_or(false),
            ..Default::default()
        });
    }

    let (client_side, host_side) = channel_pair();
    let ChannelSocket { tx: to_client, rx: mut from_client } = host_side;
    let mut to_client = Some(to_client);
    let connecting = tokio::spawn(Link::connect(client_side, opts));
    let mut connecting = Some(connecting);
    let mut link: Option<Arc<Link>> = None;
    let mut calls = Vec::new();
    let mut result: Option<Result<Arc<Link>, ConnectError>> = None;
    let mut saw_hello = false;

    for line in &lines {
        if line["dir"] == "pc->phone" {
            if line["kind"] == "closed" {
                to_client = None; // the host hangs up
            } else if let Some(tx) = &to_client {
                tx.send(line["wire"].as_str().unwrap().to_owned()).unwrap();
            }
            continue;
        }
        // A phone frame. After the handshake it is a call or an input frame the test makes.
        if line["kind"] == "sealed" && saw_hello {
            if link.is_none() {
                let joined = connecting.take().expect("connect task").await.unwrap();
                match joined {
                    Ok(l) => {
                        let l = Arc::new(l);
                        link = Some(l.clone());
                        result = Some(Ok(l));
                    }
                    Err(e) => panic!("{name}: connect failed before a call: {e}"),
                }
            }
            let l = link.clone().unwrap();
            let frame: Value = serde_json::from_str(&text(line)).unwrap();
            if let Some(cmd) = frame["cmd"].as_str() {
                let (cmd, params) = (cmd.to_owned(), frame["params"].clone());
                calls.push(tokio::spawn(async move { l.call_named(&cmd, params).await }));
            } else if frame.get("input").is_some() {
                l.input(serde_json::from_value::<InputFrame>(frame).unwrap()).unwrap();
            } else {
                panic!("{name}: cannot drive {frame}");
            }
        }
        if line["kind"] == "sealed" && serde_json::from_str::<Value>(&text(line)).unwrap()["type"] == "hello" {
            saw_hello = true;
        }
        let sent = from_client.recv().await.unwrap_or_else(|| panic!("{name}: the client stopped sending"));
        // An input frame is re-serialized from its typed form: serde writes an integral f64 as `1.0`
        // where the recording has `1` (the same JSON number, other bytes). It must still go out, in
        // order; every other frame is compared byte for byte (later messages do not depend on it).
        let is_input = line["kind"] == "sealed" && saw_hello && serde_json::from_str::<Value>(&text(line)).unwrap().get("input").is_some();
        if !is_input {
            assert_eq!(sent, line["wire"].as_str().unwrap(), "{name}: a phone frame differs from the recording");
        }
    }

    if let Some(handle) = connecting.take() {
        result = Some(handle.await.unwrap().map(Arc::new));
    }
    match (end, result.expect("a connect result")) {
        (End::Approved, Ok(l)) => {
            if name == "versioned-deck-only" {
                let g = l.granted().expect("granted");
                assert_eq!(g.protocol, 1);
                assert_eq!(format!("{:?}", g.layers), "[Session, Deck, Theme]");
            } else {
                assert!(l.granted().is_none(), "{name}: an unannounced client is not told layers");
            }
            for c in calls {
                let _ = c.await;
            }
            l.close();
        }
        (End::Revoked, Ok(l)) => {
            tokio::time::timeout(std::time::Duration::from_secs(5), l.closed()).await.expect("closed after the host hung up");
        }
        (End::Err(want), Err(got)) => assert_eq!(got, want, "{name}"),
        (_, other) => panic!("{name}: unexpected end: {:?}", other.map(|_| "approved")),
    }
}
