//! The JSON Schema of the link, generated from the Rust types. `schema/link.schema.json` is
//! checked against this by a test; the TypeScript types are generated from that file.

use schemars::JsonSchema;
use serde::Serialize;

use crate::{Caps, CommandFrame, Discover, EventFrame, Features, HandshakeOut, Hello, InputFrame, Layer, NoiseInit, NoiseNext, NoiseOut, ResponseFrame};

/// Root of the schema: every frame of the link by name.
#[derive(Serialize, JsonSchema)]
#[allow(dead_code)]
struct Link {
    noise_init: NoiseInit,
    noise_next: NoiseNext,
    noise_out: NoiseOut,
    hello: Hello,
    caps: Caps,
    handshake_out: HandshakeOut,
    command: CommandFrame,
    response: ResponseFrame,
    event: EventFrame,
    input: InputFrame,
    features: Features,
    layer: Layer,
    discover: Discover,
}

pub fn json() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(Link)).expect("schema is JSON")
}

/// The command and event tables as data (for the generated TypeScript and the written reference).
pub fn tables() -> serde_json::Value {
    use crate::commands::Gate;
    let layer = |l: Layer| serde_json::to_value(l).unwrap();
    let commands: Vec<_> = crate::Command::ALL
        .iter()
        .map(|c| {
            serde_json::json!({
                "name": c.name(),
                "layer": layer(c.layer()),
                "feature": match c.gate() {
                    Gate::Open => serde_json::Value::Null,
                    Gate::Feature(f) => serde_json::json!(format!("{f:?}").to_lowercase()),
                },
            })
        })
        .collect();
    let events: Vec<_> = crate::events::EVENTS
        .iter()
        .map(|e| {
            serde_json::json!({
                "name": e.name,
                "layer": layer(e.layer),
                "feature": e.gate.map(|f| format!("{f:?}").to_lowercase()),
                "bus": e.bus,
            })
        })
        .collect();
    serde_json::json!({ "protocol": crate::PROTOCOL, "protocol_min": crate::PROTOCOL_MIN, "commands": commands, "events": events })
}

#[cfg(test)]
mod tests {
    /// Keys in sorted order, whatever serde_json's `preserve_order` says (another crate in the same
    /// build may switch it on): the files on disk must not depend on which crates are built with them.
    fn sorted(v: &serde_json::Value) -> serde_json::Value {
        match v {
            serde_json::Value::Object(m) => {
                let mut keys: Vec<_> = m.keys().collect();
                keys.sort();
                serde_json::Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&m[k]))).collect())
            }
            serde_json::Value::Array(a) => serde_json::Value::Array(a.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }

    fn pretty(v: &serde_json::Value) -> String {
        serde_json::to_string_pretty(&sorted(v)).unwrap() + "\n"
    }

    /// `UPDATE_SCHEMA=1 cargo test -p nervedeck-link-protocol` rewrites the files.
    fn check(file: &str, v: serde_json::Value) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema").join(file);
        if std::env::var_os("UPDATE_SCHEMA").is_some() {
            std::fs::write(&path, pretty(&v)).unwrap();
            return;
        }
        let have: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_default()).unwrap_or_default();
        assert_eq!(sorted(&have), sorted(&v), "{file} is out of date: run `UPDATE_SCHEMA=1 cargo test -p nervedeck-link-protocol`");
    }

    #[test]
    fn schema_files_are_current() {
        check("link.schema.json", super::json());
        check("tables.json", super::tables());
    }

    #[test]
    fn every_command_has_a_unique_name_that_round_trips() {
        let mut seen = std::collections::HashSet::new();
        for c in crate::Command::ALL {
            assert!(seen.insert(c.name()));
            assert_eq!(crate::Command::from_name(c.name()), Some(*c));
        }
        assert_eq!(crate::Command::from_name("rm_rf"), None);
    }

    #[test]
    fn the_gates_are_what_the_app_shipped() {
        use crate::{Command::*, Features};
        let deck_off = Features { deck: false, ..Features::default() };
        assert!(!DeckViewOpen.allowed(&deck_off, None));
        assert!(!DeckViewIntent.allowed(&deck_off, None));
        assert!(Ping.allowed(&deck_off, None) && SetDeviceInfo.allowed(&deck_off, None) && ControlRecheck.allowed(&deck_off, None));
        assert!(!RemoteOverlay.allowed(&Features::default(), None));
        assert!(RemoteOverlay.allowed(&Features { mouse: true, ..Features::default() }, None));
        // A client that declared only deck + theme never reaches control.
        let l = [crate::Layer::Deck, crate::Layer::Theme];
        assert!(!ControlRecheck.allowed(&Features::default(), Some(&l)));
        assert!(DeckViewOpen.allowed(&Features::default(), Some(&l)));
        assert!(Ping.allowed(&Features::default(), Some(&[])), "session is always open");
    }
}
