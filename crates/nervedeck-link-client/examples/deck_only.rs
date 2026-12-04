//! A deck-only client in Rust: layers session + deck + theme, nothing of the control layer. The
//! skeleton of an adapter's connection (the twin of `typescript/examples/deck-only.mjs`).
//!
//!   cargo run -p nervedeck-link-client --example deck_only -- ws://<pc>:7878/ws [state.json] [--pair]
//!
//! The first run pairs (`--pair`): approve it on the PC (NerveDeck → Devices). The state file keeps
//! this client's key and the PC's pinned key, so later runs reconnect without a prompt.

use nervedeck_link_client::noise::StaticKey;
use nervedeck_link_client::protocol::{Command, InputFrame, Layer};
use nervedeck_link_client::{Announce, ConnectOptions, Link, WsSocket};
use serde_json::{json, Value};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let url = args.iter().find(|a| a.starts_with("ws://")).expect("usage: deck_only ws://host:7878/ws [state.json] [--pair]").clone();
    let pair = args.iter().any(|a| a == "--pair");
    let state_path = args.iter().find(|a| a.ends_with(".json")).cloned().unwrap_or_else(|| "deck-only-rs.json".into());

    let mut state: Value = std::fs::read_to_string(&state_path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}));
    let key = match state["key"].as_str().and_then(StaticKey::from_hex) {
        Some(k) => k,
        None => {
            let k = StaticKey::generate();
            state["key"] = json!(k.private_hex());
            k
        }
    };
    let mut opts = ConnectOptions::new("Deck-only example (Rust)", key);
    opts.phone_id = Some("deck-only-rust-0001".into());
    opts.pair = pair;
    opts.pinned_pc_key = state["pc_key"].as_str().map(str::to_owned);
    opts.announce = Some(Announce { layers: Some(vec![Layer::Deck, Layer::Theme]), deck_view: false, ..Default::default() });
    opts.on_pending = Some(Box::new(|code| println!("approve on the PC (code {})", code.unwrap_or_default())));

    let socket = WsSocket::connect(&url).await.expect("connect");
    let link = match Link::connect(socket, opts).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("not connected: {e}");
            std::process::exit(1);
        }
    };
    state["pc_key"] = json!(link.pc_key());
    std::fs::write(&state_path, serde_json::to_string_pretty(&state).unwrap()).unwrap();
    println!("granted: {:?} features: {:?}", link.granted().map(|g| (g.protocol, g.layers.clone())), *link.features().borrow());

    let view = link.call(Command::DeckViewOpen, json!({ "cols": 4, "rows": 2 })).await.expect("deck_view_open");
    println!("deck view: {} tiles", view["tiles"].as_array().map_or(0, Vec::len));
    // The control layer is refused, whatever the user allowed this device.
    for cmd in [Command::ControlRecheck, Command::RemoteOverlay] {
        match link.call(cmd, json!({"verb": "toggle"})).await {
            Ok(_) => {
                eprintln!("{} was allowed!", cmd.name());
                std::process::exit(1);
            }
            Err(e) => println!("{}: {e}", cmd.name()),
        }
    }
    link.input(InputFrame::Move { dx: 50.0, dy: 50.0 }).unwrap(); // never reaches the PC's input
    link.close();
    link.closed().await;
}
