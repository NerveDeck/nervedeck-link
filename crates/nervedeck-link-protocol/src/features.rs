use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One phone mode the user can switch on or off per device. The phone is a deck: Deck is the only
/// mode (Mouse, Keyboard, Gamepad and Presenter were removed with the old phone app).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Feature {
    Deck,
}

/// The modes one paired phone may use (Devices → the phone). A new phone gets the deck.
/// The host refuses the commands and events of a mode that is off. A field missing in a stored
/// file reads as a new phone's value; keys of removed modes (`mouse`, `keyboard`, `gamepad`,
/// `presenter`) are ignored when read and no longer sent.
/// This is the *user's* switch per device, not a capability of the device (see `caps`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Features {
    /// Deck mode: the deck profiles and their actions.
    pub deck: bool,
}

impl Default for Features {
    /// A new phone: the deck.
    fn default() -> Self {
        Self { deck: true }
    }
}

impl Features {
    pub fn has(&self, f: Feature) -> bool {
        match f {
            Feature::Deck => self.deck,
        }
    }

    /// May the event named `event` go to this device? Events not in the table are not gated.
    pub fn allows_event(&self, event: &str) -> bool {
        crate::events::spec(event).and_then(|e| e.gate).map_or(true, |f| self.has(f))
    }
}
