# Compatibility

Protocol numbers start at **1 = the wire behaviour of the phone app as shipped** before the link was
versioned (host app v0.4.2, phone 1.0). It is frozen: `fixtures/v1/*.jsonl` record it byte for byte
and both languages replay them.

- The host accepts `PROTOCOL_MIN..=PROTOCOL` (today 1..=1). A `hello` without `protocol` means 1.
  Outside the window the host answers `denied: protocol-unsupported`.
- A number is retired only after a notice in the release notes, one release ahead.
- Additive changes never count toward the window: new optional fields (`caps`, `layers`), new
  commands (with a layer and a mode gate in the table), new events. Unknown fields are ignored on
  both ends; a client must ignore events and frames it does not know.
- Old phones keep getting exactly the frames they got before: `approved` carries `protocol` and
  `layers` only for a client whose `hello` carried `protocol` or `caps`.
- No plain-text fallback exists or comes back: a phone from before the encrypted link is told to
  update (or, with a saved token, quietly closed so it keeps its PC).
- Release order for any wire change: **host first, phone second**, the host accepting both.

Changing a recorded conversation (`UPDATE_FIXTURES=1 cargo test -p nervedeck-link-host`) is a wire
change and needs a line here.

## Changes

- 2026-12-20, removal (protocol stays 1; recordings changed): **the phone is a deck.** The Mouse,
  Keyboard, Gamepad and Presenter modes are gone from the phone app, and with them the control layer:
  `{"input": …}` frames, `remote_overlay`, `control_recheck`, the events `control-status`,
  `control-error` and `pad-rumble`, and the layer `control`. `features` is now `{deck}` only:
  `approved` and `permissions` carry `{"deck": …}`; a stored file or a client that still has the old
  keys is read as before (they are ignored). A phone of the old modes that still sends an input frame
  gets no reply, as when its mode was off. A client that declares `layers` must not list `control`
  (its `hello` would not parse); no released client does (the Flutter phone declares none). The
  recordings with an `approved` or `permissions` frame changed; `input-released-on-disconnect` is gone.

- 2026-12-19, additive (protocol stays 1, no recording changes): `host-info` may carry `urls`, every
  WebSocket address the host can be reached at (LAN first, then any VPN or overlay one: Tailscale, ZeroTier, Hamachi, …), from the
  app's `LinkBackend::reach_urls`. Only approved devices get it; `/discover` is unchanged. Clients that
  don't know the field ignore it. Lets a phone paired on the LAN connect later over a VPN.

- 2026-12-04, **breaking**: the rename to NerveDeck. The names are part of the handshake, so every
  recording and the Noise vectors were re-recorded. No earlier client connects.

- 2026-11-26, additive (protocol stays 1): **binary mode** and the icon assets. `hello.caps.binary`
  asks for it; the host answers `approved.binary: true` and `approved` is then the last text frame:
  every Noise message after it is one WebSocket binary frame (raw, no base64) instead of base64 text,
  in both directions. A client that did not ask gets the text link exactly as before (the recorded
  conversations are unchanged). Plaintext chunk flag byte: bit 0 = more chunks follow (as before),
  new bit 1 = the frame is raw bytes, not UTF-8 text (only ever set on a binary link). Raw frames
  (`binary.rs`): kind 1 asset `[1][flags][name length][name][bytes]`; kind 2 an **event with the images it names**
  as one frame (so a client has the images when it handles the event); flags bit 0 = live. New command `get_icon_assets` (`{ ids }` → `{ sent,
  missing }`; each image in `sent` arrives as an asset frame just before the answer; `forbidden`-like
  error `binary-required` on a text link) and `hello.caps.icon_atlas` (needs `binary`): the deck view's
  tiles carry an icon descriptor instead of an icon ref (its image comes with the event that names it). `hello.caps.push` (needs `binary`; `approved.push`) + `caps.have`: a client that **asks the host for nothing**: the host pushes `theme` (with the theme's phone spec and the images the client lacks), `control-status`, `power-info` and `host-info` on connect and when they change, and a `heartbeat` event every 20 s in place of the client's `ping`. **The pull commands are gone** (`get_states`, `get_deck_overlays`, `get_deck_overlay_profiles`, `get_icons_for_refs`, `execute_slice`, `execute_dynamic_slice`, `get_dynamic_wheel`, `get_theme`, `get_theme_spec`, `get_theme_image`, `get_background`, `power_info`, `control_status`) with the raw deck events (`slice-state`, `profiles-changed`, `deck-auto-profile`): no phone that used them is released, and a client asks the host for nothing. `control_recheck`: Retry tells the host, which pushes `control-status`; the TS client no longer has them. Release order: host first, phone second.

- 2026-11-25, additive (protocol stays 1): the deck view (`deck_view_open`, `deck_view_intent`, events
  `deck-view` / `deck-tiles`, `hello.caps.deck_view`) and the host-kept theme (`get_theme_spec`,
  `get_theme_image`). New fixtures `versioned-deck-view`, `deck-view-deck-off`; the recorded ones are
  unchanged. The raw deck commands and events stay for phones from before it.
