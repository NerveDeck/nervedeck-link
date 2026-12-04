use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What part of the protocol a message belongs to. A client lists the layers it speaks in
/// `hello.caps.layers`; the host answers with what it allows in `approved.layers`. Missing =
/// everything (what phones do today), then narrowed by the user's feature switches.
///
/// L0 (the Noise link and `/discover`) belongs to the transport and is not a layer here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Layer {
    /// L1: hello, approval, ping, permissions. Always on.
    Session,
    /// L2: the deck (states, overlays, icons, slices).
    Deck,
    /// L3: theme, background, power info.
    Theme,
    /// L4: control (input frames, overlay button, control status).
    Control,
}

impl Layer {
    pub const ALL: [Layer; 4] = [Layer::Session, Layer::Deck, Layer::Theme, Layer::Control];
}

/// Is `layer` open to a client that declared `declared` (None = declared nothing = all)?
/// Session is always open.
pub fn open(declared: Option<&[Layer]>, layer: Layer) -> bool {
    layer == Layer::Session || declared.map_or(true, |d| d.contains(&layer))
}
