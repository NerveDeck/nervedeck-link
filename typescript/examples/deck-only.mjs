// A deck-only client in about a hundred lines: layers session + deck + theme, nothing of L4.
// It proves the protocol does not force input injection on a client that only shows the deck.
//
//   node typescript/examples/deck-only.mjs ws://<pc>:7878/ws [--state ./deck-only.json] [--pair]
//
// The first run pairs (`--pair`): approve it on the PC (NerveDeck → Devices). The state file keeps
// this client's key and the PC's pinned key, so later runs reconnect without a prompt.
import { readFileSync, writeFileSync, existsSync } from 'node:fs';
import { randomBytes } from 'node:crypto';
import { createLink } from '../client/src/index.ts';
import { generateKeyPair, fromBase64, toBase64 } from '../client/src/index.ts';

const args = process.argv.slice(2);
const url = args.find((a) => a.startsWith('ws://'));
if (!url) { console.error('usage: deck-only.mjs ws://host:7878/ws [--state file] [--pair]'); process.exit(2); }
const statePath = args.includes('--state') ? args[args.indexOf('--state') + 1] : './deck-only.json';
const pair = args.includes('--pair');

const rand = (n) => new Uint8Array(randomBytes(n));
const state = existsSync(statePath) ? JSON.parse(readFileSync(statePath, 'utf8')) : {};
if (!state.key) {
  const k = generateKeyPair(rand);
  state.key = { privateKey: toBase64(k.privateKey), publicKey: toBase64(k.publicKey) };
  state.phoneId = `deck-only-${toBase64(rand(9)).replace(/[^A-Za-z0-9]/g, 'x')}`;
}
const save = () => writeFileSync(statePath, JSON.stringify(state, null, 2));
save();

const link = createLink([url], 'Deck-only example', { repairStaleToken: pair, deviceKey: url, announce: { layers: ['deck', 'theme'] } }, {
  WebSocket: globalThis.WebSocket,
  randomBytes: rand,
  identity: {
    getStaticKey: async () => ({ privateKey: fromBase64(state.key.privateKey), publicKey: fromBase64(state.key.publicKey) }),
    getPhoneId: async () => state.phoneId,
    loadPairing: async () => state.pairing ?? null,
    savePairing: async (_k, p) => { state.pairing = p; save(); },
    clearPairing: async () => { delete state.pairing; save(); },
  },
});

const done = (code) => { link.close(); process.exit(code); };
setTimeout(() => { console.error('timed out'); done(1); }, 60_000);

link.onPhase(async (phase, detail) => {
  console.log('phase:', phase, detail ? JSON.stringify(detail) : '');
  if (phase === 'denied') done(1);
  if (phase !== 'approved') return;
  console.log('granted:', JSON.stringify(link.getSession()), 'features:', JSON.stringify(link.getFeatures()));
  const view = await link.api.deckViewOpen({ cols: 4, rows: 2 });
  console.log('deck view:', view.tiles.length, 'tiles');
  // Everything of the control layer is refused, whatever the user allowed this device.
  for (const [name, call] of [['control_recheck', () => link.api.controlRecheck()], ['remote_overlay', () => link.api.remoteOverlay('toggle')]]) {
    await call().then(() => { console.error(`${name} was allowed!`); done(1); }, (e) => console.log(`${name}:`, e.message));
  }
  link.sendInput({ input: 'move', dx: 50, dy: 50 }); // never reaches the PC's input
  setTimeout(() => done(0), 500);
});
