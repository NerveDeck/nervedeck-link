# Device link reference (protocol 1)

The authoritative sources are the Rust types (`crates/nervedeck-link-protocol`), the generated
`schema/link.schema.json` and `schema/tables.json`, and the recorded conversations in `fixtures/v1/`.
This page says how the pieces fit.

## Layers

| Layer | Contents |
|---|---|
| L0 link | plain `noise` init, then sealed frames; `GET /discover`. Transport-specific (`nervedeck-link-ws`). |
| L1 session | `hello`, `approval_pending`, `approved`, `denied`, `ping`, `set_device_info`, the `permissions` event |
| L2 deck | `deck_view_open`, `deck_view_intent`, `clear_error`, `report_instance_error`; events `deck-view`, `deck-tiles` |
| L3 theme | events `theme`, `power-info` (pushed; no command) |
| L4 control | `control_recheck`, `remote_overlay`, `{"input": …}` frames; events `control-status`, `control-error`, `pad-rumble` |

A client lists the layers it speaks in `hello.caps.layers`; missing = all (what phones do).
The host never gives more than asked, and never more than the user's per-device modes allow.
`features` (deck, mouse, keyboard, gamepad, presenter) are the user's switches per device;
`caps`/`layers` say what a client speaks. A command needs both: its layer open, its mode on.

## Deck view

The host resolves the deck; a client only draws it and sends back what the user did
(workspace `plans/DUMB_TERMINAL_PLAN.md`). A client that does so says `caps.deck_view: true` in its
hello, and the host then leaves out the raw deck events.

- `deck_view_open {cols, rows}` → the view: `{rev, profiles[{id,name,icon?}], profile, index, locked,
  page: "grid"|"wheel", folder?, back, cols, rows, tiles[]}`. A tile is `{id, col, row, cols, rows, kind,
  title?, icon?, badge?, error?, slider?{value,min,max,vertical}, busy?}`: `title` is absent when hidden,
  `icon` absent when not shown, `kind` the slice's type or `empty`. The host keeps where the device is
  (profile, folder, open dynamic page, the lock) for as long as it runs; the lock is kept on disk.
- `deck_view_intent {intent, …}`: `press|hold_start|hold_end {tile}`, `slider_set {tile, value}`, `back`,
  `swipe {dir}` (-1 = finger moved right: back first, else the previous profile; 1 = the next one),
  `select_profile {profile}`, `lock`, `unlock`, `set_size {cols, rows}` → `{view, refused?}`;
  `refused = {reason: "locked", tile?}` when the lock says no (the client shakes the tile or rubber-bands).
- Events while open: `deck-view` (a whole view) and `deck-tiles` `{rev, base, tiles}`, the tiles of view
  `base` that changed (a client on another rev opens the view again).
- **Nothing is read from the host with a command.** Icons arrive as descriptors whose images come in the frame
  of the event that names them (binary kind 2); the theme (phone spec and images), `control-status`,
  `power-info`, `host-info` (`{name, id, urls?}`; `urls` = every `ws://` address the host can be reached
  at, such as a Tailscale one, sent only to approved devices) and a `heartbeat` are pushed (`caps.push`, see COMPAT.md). What a client sends is
  what the user did (`deck_view_intent`, `remote_overlay`, input frames) and what the client is (`deck_view_open`:
  the grid and the ink it shows; `set_device_info`; `control_recheck` = the user tapped Retry).

## Handshake

1. plain: `{"type":"noise","v":1,"pattern":"XX"|"IK","pc_id":…,"msg":b64}` → `{"type":"noise","msg":b64}`;
   XX adds a third plain `noise` frame from the phone. `noise` uses Noise_{XX,IK}_25519_ChaChaPoly_BLAKE2s,
   prologue `nervedeck-link-v1`; every later frame is one base64 Noise message (1 flag byte + UTF-8 chunk).
2. sealed: `hello{label, phone_id, pair[, protocol, caps]}` → `approved{features[, protocol, layers]}` |
   `approval_pending{code?}` then `approved` | `denied{reason}`.
3. then `{id, cmd, params}` → `{id, ok, result|error}`, `{event, payload}`, `{"input": …}` (no reply).

Plain refusals before the link exists: `other-pc`, `pc-key-changed`, `handshake-failed`, "Update the
NerveDeck phone app…". Sealed: `not-approved`, `approval timed out`, `protocol-unsupported`, the
user's own text, `expected hello frame`.

## Timers and limits

Host pings every 20 s; a client silent for 60 s is dropped. Handshake frames: 10 s each. Approval:
120 s. Approval prompts: one pending per IP, 3 in total, 30 s cooldown after a denial. Input queue:
512 frames per connection (beyond that, dropped); queued moves and scrolls are summed, queued gamepad
states keep the newest. A reassembled frame over 16 MiB is refused. Anything held (buttons, keys, the
virtual gamepad, the laser) is released when the connection ends or the device loses the mode.
Phone side: connect 8 s, reconnect 2 s doubling to 15 s, heartbeat `ping` every 15 s (6 s to answer).

## Tests

- `cargo test`: protocol tables and schema (`UPDATE_SCHEMA=1` rewrites `schema/`), the Noise vectors,
  host loopback sessions that record `fixtures/v1/` (`UPDATE_FIXTURES=1` rewrites).
- Rust client (`crates/nervedeck-link-client`): the same fixtures replayed byte for byte (`tests/replay.rs`), plus loopback
  against the real host crates, in-process and over a real WebSocket. It has no auto-reconnect (`Link::closed()` says when to connect again).
- `npm test`: the TypeScript Noise vectors, a replay of every fixture against the client, and table parity.
- `npm run gen:check`: the generated TypeScript matches the schema.
