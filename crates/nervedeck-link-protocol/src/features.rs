use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One phone mode the user can switch on or off per device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Feature {
    Deck,
    Mouse,
    Keyboard,
    Gamepad,
    Presenter,
}

/// The phone modes one paired phone may use (Devices → the phone). A new phone gets Deck only.
/// The host refuses the commands, input frames and events of a mode that is off. A field missing
/// in a stored file reads as a new phone's value; unknown keys of removed features are ignored.
/// This is the *user's* switch per device, not a capability of the device (see `caps`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Features {
    /// Deck mode: the deck profiles and their actions.
    pub deck: bool,
    /// Mouse mode: pointer, clicks, scroll, and its overlay button.
    pub mouse: bool,
    /// Keyboard mode: keys and typed text.
    pub keyboard: bool,
    /// Gamepad mode: a virtual controller.
    pub gamepad: bool,
    /// Presenter mode: slide keys and the laser dot.
    pub presenter: bool,
}

impl Default for Features {
    /// A new phone: the deck, nothing else.
    fn default() -> Self {
        Self { deck: true, mouse: false, keyboard: false, gamepad: false, presenter: false }
    }
}

impl Features {
    pub fn has(&self, f: Feature) -> bool {
        match f {
            Feature::Deck => self.deck,
            Feature::Mouse => self.mouse,
            Feature::Keyboard => self.keyboard,
            Feature::Gamepad => self.gamepad,
            Feature::Presenter => self.presenter,
        }
    }

    /// Any mode that drives the host's input (the `control_recheck` `allowed` flag).
    pub fn any_control(&self) -> bool {
        self.mouse || self.keyboard || self.gamepad || self.presenter
    }

    /// May the event named `event` go to this device? Events not in the table are not gated.
    pub fn allows_event(&self, event: &str) -> bool {
        crate::events::spec(event).and_then(|e| e.gate).map_or(true, |f| self.has(f))
    }
}
