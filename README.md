# nervedeck-link

Private. The device link of NerveDeck: one typed protocol between the host app and the devices
that control it (today the phone remote), written once.

- `crates/nervedeck-link-protocol`: frames, commands, events, feature gates, JSON Schema (no I/O)
- `crates/nervedeck-link-noise`: the encrypted link (Noise XX/IK, chunked frames)
- `crates/nervedeck-link-host`: session engine; the app implements `LinkBackend`
- `crates/nervedeck-link-ws`: WebSocket transport and `/discover`
- `crates/nervedeck-link-client`: the Rust client (the twin of the TypeScript one; nothing uses it yet, adapters would)
- `typescript/client`: `@nervedeck/link-client`, the phone's side
- `fixtures/v1`: recorded conversations both languages replay; `schema/`: generated schema

Plan: `plans/DEVICE_LINK_PLAN.md` (workspace, not in git). Wire spec: `REFERENCE.md`, `COMPAT.md`.
