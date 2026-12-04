#!/usr/bin/env sh
# Cross-language end to end over a real WebSocket, without the NerveDeck app: the Rust host (a fake
# app behind nervedeck-link-ws) with the TypeScript and the Rust deck-only clients.
set -eu
cd "$(dirname "$0")/.."
PORT=${PORT:-7979}
LOG=$(mktemp)
STATE=$(mktemp)
rm -f "$STATE"
cargo build -q -p nervedeck-link-ws --example mock_host
./target/debug/examples/mock_host "127.0.0.1:$PORT" >"$LOG" 2>&1 &
HOST=$!
trap 'kill $HOST 2>/dev/null; rm -f "$LOG" "$STATE"' EXIT
sleep 1
curl -s "http://127.0.0.1:$PORT/discover"; echo
# TypeScript client: first run pairs (the mock approves at once), the second reconnects with the pinned key
OUT1=$(node typescript/examples/deck-only.mjs "ws://127.0.0.1:$PORT/ws" --state "$STATE" --pair)
echo "$OUT1"
OUT2=$(node typescript/examples/deck-only.mjs "ws://127.0.0.1:$PORT/ws" --state "$STATE")
echo "$OUT2"
echo "--- host saw"; cat "$LOG"
echo "$OUT1" | grep -q 'granted: {"protocol":1,"layers":\["session","deck","theme"\]}'
echo "$OUT1" | grep -q 'control_recheck: forbidden'
echo "$OUT2" | grep -q 'deck view: 2 tiles'
# the Rust client, same run: pair, then reconnect with the pinned key
RS=$(mktemp); rm -f "$RS"
cargo build -q -p nervedeck-link-client --example deck_only
R1=$(./target/debug/examples/deck_only "ws://127.0.0.1:$PORT/ws" "$RS.json" --pair)
echo "$R1"
R2=$(./target/debug/examples/deck_only "ws://127.0.0.1:$PORT/ws" "$RS.json")
echo "$R2"
rm -f "$RS.json"
echo "$R1" | grep -q 'granted: Some((1, \[Session, Deck, Theme\]))'
echo "$R1" | grep -q 'control_recheck: forbidden'
echo "$R2" | grep -q 'deck view: 2 tiles'
grep -q 'PAIR Deck-only example (Rust)' "$LOG"
grep -q 'PAIR Deck-only example' "$LOG"
! grep -q 'INPUT' "$LOG"
! grep -q 'CMD control_recheck' "$LOG"
echo E2E_OK
