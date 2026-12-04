//! Input frames (layer Control): fire-and-forget `{"input": …}` frames with no `id` and no reply.
//! A host runs them in order, one thread per connection; whatever a device holds down (buttons,
//! keys, its virtual gamepad, the laser) is released when it disconnects or loses the mode.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Features;

/// A Control-mode frame. Moves are px, scroll is notches (+dy = down).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "input", rename_all = "lowercase")]
pub enum InputFrame {
    Move { dx: f64, dy: f64 },
    Button { button: String, down: bool },
    Scroll {
        #[serde(default)]
        dx: f64,
        #[serde(default)]
        dy: f64,
    },
    Text { text: String },
    Keys { vks: Vec<u32> },
    /// One key down or up (Keyboard mode); `repeat` = the phone's auto-repeat of a held key.
    Key {
        vk: u32,
        down: bool,
        #[serde(default)]
        repeat: bool,
    },
    /// The whole gamepad state (Gamepad mode). Sticks -1..1 (+y up), triggers 0..1.
    Pad {
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        buttons: u32,
        #[serde(default)]
        lx: f32,
        #[serde(default)]
        ly: f32,
        #[serde(default)]
        rx: f32,
        #[serde(default)]
        ry: f32,
        #[serde(default)]
        lt: f32,
        #[serde(default)]
        rt: f32,
    },
    /// Unplug this phone's gamepad (it left Gamepad mode).
    Padoff,
    /// Presenter laser: move the dot by dx, dy (widths of the monitor it is on), or take it away.
    Pointer {
        #[serde(default)]
        dx: f64,
        #[serde(default)]
        dy: f64,
        on: bool,
    },
}

/// Presenter mode's keys: Page Up / Down, the arrows it may use instead, Start (F5), From here
/// (Shift+F5), Blank (B), End (Esc).
pub const PRESENTER_VKS: &[u32] = &[0x21, 0x22, 0x25, 0x27, 0x74, 0x10, 0x42, 0x1b];

impl InputFrame {
    /// Is this frame part of a mode the device may use? Letting go is always allowed
    /// (gamepad off, laser off).
    pub fn allowed(&self, p: &Features) -> bool {
        match self {
            InputFrame::Move { .. } | InputFrame::Button { .. } | InputFrame::Scroll { .. } => p.mouse,
            InputFrame::Text { .. } => p.keyboard,
            InputFrame::Keys { vks } => p.keyboard || (p.presenter && vks.iter().all(|vk| PRESENTER_VKS.contains(vk))),
            InputFrame::Key { .. } => p.keyboard,
            InputFrame::Pad { .. } => p.gamepad,
            InputFrame::Padoff => true,
            InputFrame::Pointer { on, .. } => p.presenter || !on,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::event_name;

    #[test]
    fn frames_need_their_mode() {
        let f = |s: &str| serde_json::from_str::<InputFrame>(s).unwrap();
        let none = Features { deck: false, mouse: false, keyboard: false, gamepad: false, presenter: false };
        let presenter = Features { presenter: true, ..none };
        assert!(f(r#"{"input":"keys","vks":[34]}"#).allowed(&presenter));
        assert!(f(r#"{"input":"keys","vks":[16,116]}"#).allowed(&presenter));
        assert!(!f(r#"{"input":"keys","vks":[17,67]}"#).allowed(&presenter), "Ctrl+C is Keyboard's");
        assert!(!f(r#"{"input":"key","vk":34,"down":true}"#).allowed(&presenter));
        assert!(f(r#"{"input":"pointer","dx":0.01,"dy":0,"on":true}"#).allowed(&presenter));
        assert!(!f(r#"{"input":"pointer","dx":0.01,"dy":0,"on":true}"#).allowed(&none));
        assert!(f(r#"{"input":"pointer","on":false}"#).allowed(&none), "letting go always works");
        assert!(f(r#"{"input":"padoff"}"#).allowed(&none));
        assert!(!f(r#"{"input":"pad","type":"ds4"}"#).allowed(&presenter));
        assert!(f(r#"{"input":"text","text":"hi"}"#).allowed(&Features { keyboard: true, ..none }));
        assert!(!f(r#"{"input":"text","text":"hi"}"#).allowed(&presenter));
        assert!(f(r#"{"input":"move","dx":1,"dy":1}"#).allowed(&Features { mouse: true, ..none }));
        assert!(!f(r#"{"input":"scroll","dy":1}"#).allowed(&Features { keyboard: true, ..none }));
    }

    #[test]
    fn bus_messages_are_named() {
        let json = serde_json::json!({ "event": "deck-tiles", "payload": { "title": "x\"y" } }).to_string();
        assert_eq!(event_name(&json).as_deref(), Some("deck-tiles"));
        assert_eq!(event_name(r#"{"payload":1,"event":"deck-view"}"#).as_deref(), Some("deck-view"));
        assert_eq!(event_name("nonsense"), None);
    }

    #[test]
    fn input_frames_parse_and_commands_do_not() {
        let f = |s: &str| serde_json::from_str::<InputFrame>(s).ok();
        assert_eq!(f(r#"{"input":"move","dx":1.5,"dy":-2}"#), Some(InputFrame::Move { dx: 1.5, dy: -2.0 }));
        assert_eq!(f(r#"{"input":"scroll","dy":0.5}"#), Some(InputFrame::Scroll { dx: 0.0, dy: 0.5 }));
        assert_eq!(
            f(r#"{"input":"button","button":"left","down":true}"#),
            Some(InputFrame::Button { button: "left".into(), down: true })
        );
        assert_eq!(f(r#"{"input":"keys","vks":[17,67]}"#), Some(InputFrame::Keys { vks: vec![17, 67] }));
        assert_eq!(f(r#"{"input":"text","text":"hi"}"#), Some(InputFrame::Text { text: "hi".into() }));
        assert_eq!(
            f(r#"{"input":"key","vk":160,"down":true}"#),
            Some(InputFrame::Key { vk: 160, down: true, repeat: false })
        );
        assert_eq!(
            f(r#"{"input":"pad","type":"ds4","buttons":3,"lx":-0.5,"rt":1}"#),
            Some(InputFrame::Pad { kind: "ds4".into(), buttons: 3, lx: -0.5, ly: 0.0, rx: 0.0, ry: 0.0, lt: 0.0, rt: 1.0 })
        );
        assert_eq!(f(r#"{"input":"padoff"}"#), Some(InputFrame::Padoff));
        assert_eq!(f(r#"{"input":"pointer","dx":0.25,"dy":-0.5,"on":true}"#), Some(InputFrame::Pointer { dx: 0.25, dy: -0.5, on: true }));
        assert_eq!(f(r#"{"input":"pointer","on":false}"#), Some(InputFrame::Pointer { dx: 0.0, dy: 0.0, on: false }));
        assert_eq!(f(r#"{"id":"1","cmd":"ping","params":{}}"#), None, "commands keep their own path");
        assert_eq!(f(r#"{"input":"teleport"}"#), None);
    }
}
