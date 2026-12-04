//! Every command a device may call, with its layer and the mode that gates it.
//! One table, default deny: a name not here is `forbidden`. The host app matches on [`Command`]
//! without a wildcard, so a command added here and not handled there does not compile.

use crate::{Feature, Layer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// Any approved device.
    Open,
    /// Only while this mode is on for the device.
    Feature(Feature),
}

macro_rules! commands {
    ($($variant:ident => $name:literal, $layer:ident, $gate:expr;)*) => {
        /// A command of the device link.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Command { $($variant),* }

        impl Command {
            pub const ALL: &'static [Command] = &[$(Command::$variant),*];

            /// The wire name (`cmd` in a command frame).
            pub fn name(self) -> &'static str {
                match self { $(Command::$variant => $name),* }
            }

            pub fn from_name(name: &str) -> Option<Command> {
                match name { $($name => Some(Command::$variant),)* _ => None }
            }

            pub fn layer(self) -> Layer {
                match self { $(Command::$variant => Layer::$layer),* }
            }

            pub fn gate(self) -> Gate {
                match self { $(Command::$variant => $gate),* }
            }
        }
    };
}

commands! {
    // L1 session
    Ping => "ping", Session, Gate::Open;
    // What the device is: its screen size, so the host can draw it true to shape. Informational only.
    SetDeviceInfo => "set_device_info", Session, Gate::Open;
    // L2 deck: the deck is the host's (plans/DUMB_TERMINAL_PLAN.md). A client attaches with
    // the grid it shows, then sends what the user did; the host pushes `deck-view` / `deck-tiles`
    // (with the images they name). Nothing is read from the host with a command.
    ClearError => "clear_error", Deck, Gate::Feature(Feature::Deck);
    ReportInstanceError => "report_instance_error", Deck, Gate::Feature(Feature::Deck);
    DeckViewOpen => "deck_view_open", Deck, Gate::Feature(Feature::Deck);
    DeckViewIntent => "deck_view_intent", Deck, Gate::Feature(Feature::Deck);
    // L4 control
    // The user tapped Retry in a control mode: the host looks again and pushes `control-status`.
    ControlRecheck => "control_recheck", Control, Gate::Open;
    RemoteOverlay => "remote_overlay", Control, Gate::Feature(Feature::Mouse);
}

impl Command {
    /// May a device with `features` that declared `layers` (None = all) call this?
    pub fn allowed(self, features: &crate::Features, layers: Option<&[Layer]>) -> bool {
        let gate = match self.gate() {
            Gate::Open => true,
            Gate::Feature(f) => features.has(f),
        };
        gate && crate::layers::open(layers, self.layer())
    }
}
