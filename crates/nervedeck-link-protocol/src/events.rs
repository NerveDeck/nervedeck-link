//! The events a host pushes to a device (`{"event": "...", "payload": ...}`).

use crate::{Feature, Layer};

pub struct EventSpec {
    pub name: &'static str,
    pub layer: Layer,
    /// The mode that must be on for the device to get it (None = any device).
    pub gate: Option<Feature>,
    /// True if it travels the host's shared event bus (the app's `GATEWAY_EVENTS`); the rest the
    /// session sends to one device directly.
    pub bus: bool,
}

pub const EVENTS: &[EventSpec] = &[
    // The deck view this device opened (`deck_view_open`): the whole view, or only the tiles
    // that changed since view `base` (`{ rev, base, tiles }`).
    EventSpec { name: "deck-view", layer: Layer::Deck, gate: Some(Feature::Deck), bus: false },
    EventSpec { name: "deck-tiles", layer: Layer::Deck, gate: Some(Feature::Deck), bus: false },
    // The user changed this device's modes (sent after its input is let go).
    EventSpec { name: "permissions", layer: Layer::Session, gate: None, bus: false },
    // The host's theme for this device, when it changes.
    EventSpec { name: "theme", layer: Layer::Theme, gate: None, bus: false },
    // Push clients (`caps.push`): what the client would otherwise ask for. `theme` above also carries
    // the theme's phone spec and its images (as assets); `control-status` is the answer of the
    // the control modes' status and `power-info` the PC's adapters, each sent on connect
    // and again when it changes.
    EventSpec { name: "control-status", layer: Layer::Control, gate: None, bus: false },
    EventSpec { name: "power-info", layer: Layer::Theme, gate: None, bus: false },
    // Push clients: this host's own name and id (`{ name, id }`), once after `approved`, in place of
    // the `/discover` request the client would make to learn them.
    EventSpec { name: "host-info", layer: Layer::Session, gate: None, bus: false },
    // Every few seconds to a push client, in place of its `ping`: a link that goes quiet is dead.
    EventSpec { name: "heartbeat", layer: Layer::Session, gate: None, bus: false },
    // Input injection failed on the host (at most one per 5 s).
    EventSpec { name: "control-error", layer: Layer::Control, gate: None, bus: false },
    // Rumble of the device's virtual gamepad.
    EventSpec { name: "pad-rumble", layer: Layer::Control, gate: None, bus: false },
];

pub fn spec(name: &str) -> Option<&'static EventSpec> {
    EVENTS.iter().find(|e| e.name == name)
}

/// The layer of an event; events not in the table are Session.
pub fn layer_of(name: &str) -> Layer {
    spec(name).map_or(Layer::Session, |e| e.layer)
}

/// The event name of a bus message (`{"event":"…","payload":…}`).
pub fn event_name(json: &str) -> Option<String> {
    if let Some(rest) = json.strip_prefix("{\"event\":\"") {
        if let Some(end) = rest.find('"') {
            return Some(rest[..end].to_owned());
        }
    }
    #[derive(serde::Deserialize)]
    struct Named {
        event: String,
    }
    serde_json::from_str::<Named>(json).ok().map(|n| n.event)
}
