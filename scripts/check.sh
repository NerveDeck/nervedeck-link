#!/usr/bin/env sh
# Everything CI would run (this repo is private and has no CI: run this before a push).
set -eu
cd "$(dirname "$0")/.."
cargo test --workspace
npm run --silent gen:check
npm run --silent build:check
npm run --silent typecheck
npm test --silent
