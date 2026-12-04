# nervedeck-link: working rules

Private repo, forever: the protocol, the host crates and the client SDKs are never published.
Only hardware adapters (if ever built) would be public, and they are not part of this repo.

- Scope: encapsulate the phone link. No device, adapter, rendering or layout code here. The Rust
  client crate exists so an adapter could be a client later; nothing in this repo or the apps uses it.
- Protocol 1 is frozen to the shipped wire. A change to `fixtures/v1/` is a wire change: see `COMPAT.md`.
- `link-host` never depends on Tauri, axum, USB, an OS or `nervedeck-core`; the app implements `LinkBackend`.
- Rust types are the source of truth: after changing them run
  `UPDATE_SCHEMA=1 cargo test -p nervedeck-link-protocol` then `npm run gen`.
- `dist/` is the compiled client (committed: the phone installs this repo as a git dependency and Node refuses to run TypeScript from node_modules). `npm run build` after any change under `typescript/client/src`.
- Checks before a push: `scripts/check.sh` (cargo test, schema, TypeScript gen check, tsc, npm test).
- Builds on the user's PC: `nice -n 19`, `-j2` (they may be gaming).
