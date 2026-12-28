# nervedeck-link

[![CI](https://github.com/NerveDeck/nervedeck-link/actions/workflows/ci.yml/badge.svg)](https://github.com/NerveDeck/nervedeck-link/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-AGPL--3.0-blue)](LICENSE)
[![Stars](https://img.shields.io/github/stars/NerveDeck/nervedeck-link?style=flat)](https://github.com/NerveDeck/nervedeck-link/stargazers)
[![Ko-fi](https://img.shields.io/badge/Ko--fi-buy_me_a_coffee-FF5E5B?logo=ko-fi&logoColor=white)](https://ko-fi.com/codewrath)
[![GitHub Sponsors](https://img.shields.io/badge/GitHub_Sponsors-sponsor-EA4AAA?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/HarshalKudale)

The device link of NerveDeck: one typed protocol between the host app and the devices
that control it (today the phone remote), written once.

- `crates/nervedeck-link-protocol`: frames, commands, events, feature gates, JSON Schema (no I/O)
- `crates/nervedeck-link-noise`: the encrypted link (Noise XX/IK, chunked frames)
- `crates/nervedeck-link-host`: session engine; the app implements `LinkBackend`
- `crates/nervedeck-link-ws`: WebSocket transport and `/discover`
- `crates/nervedeck-link-client`: the Rust client (the twin of the TypeScript one; nothing uses it yet, adapters would)
- `typescript/client`: `@nervedeck/link-client`, the phone's side
- `fixtures/v1`: recorded conversations both languages replay; `schema/`: generated schema

Wire spec: `REFERENCE.md`, `COMPAT.md`.

## License

GNU AGPL 3.0 or later, see [LICENSE](LICENSE) and [NOTICE.md](NOTICE.md). Contributions go under the
[CLA](https://github.com/NerveDeck/.github/blob/master/CLA.md).
