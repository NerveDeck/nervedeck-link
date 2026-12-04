// Replays every recorded conversation (fixtures/v1/*.jsonl, written by the Rust host's loopback
// tests with fixed keys) against the TypeScript client: every frame the client sends must equal
// the recorded phone frame byte for byte, and the host's frames drive it to the recorded end.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createLink } from '../src/link.ts';
import { publicKeyOf, toBase64 } from '../src/noise.ts';

const dir = join(dirname(fileURLToPath(import.meta.url)), '../../../fixtures/v1');
const fill = (b) => new Uint8Array(32).fill(b);

// What the phone ends up in, per scenario. Fixtures the client cannot produce (a plain hello of an
// old phone, a pattern that does not exist, a protocol it never announces) are the host's alone.
const ENDS = {
  'xx-pair-approve': { phase: 'approved' },
  'ik-known-device': { phase: 'approved' },
  'input-released-on-disconnect': { phase: 'approved' },
  'versioned-deck-only': { phase: 'approved' },
  'denied-other-pc': { phase: 'closed', detail: 'other-pc' },
  'denied-pc-key-changed': { phase: 'denied', detail: 'pc-key-changed' },
  'denied-not-approved': { phase: 'denied', detail: 'stale-token' },
  'pair-denied-by-user': { phase: 'denied', detail: 'denied by user' },
  'pair-timeout': { phase: 'denied', detail: 'approval timed out' },
  'pair-refused': { phase: 'denied', detail: 'too many pending approval requests' },
  'revoked-while-connected': { phase: 'closed' },
};

class FakeWebSocket {
  static OPEN = 1;
  static last = null;
  static waiters = [];
  constructor(url) {
    this.url = url;
    this.readyState = 0;
    this.sent = [];
    FakeWebSocket.last = this;
    setTimeout(() => { this.readyState = 1; this.onopen?.(); }, 0);
  }
  send(data) { this.sent.push(data); FakeWebSocket.waiters.shift()?.(); }
  close() { this.readyState = 3; }
}

const nextSent = async (sock) => {
  while (!sock.sent.length) await new Promise((r) => FakeWebSocket.waiters.push(r));
  return sock.sent.shift();
};

for (const file of readdirSync(dir).filter((f) => f.endsWith('.jsonl')).sort()) {
  const name = file.replace(/\.jsonl$/, '');
  if (!(name in ENDS)) continue;
  test(`replay ${name}`, async () => {
    const lines = readFileSync(join(dir, file), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
    const init = JSON.parse(lines[0].text);
    const helloLine = lines.find((l) => l.kind === 'sealed' && l.dir === 'phone->pc');
    // Refused before any hello: the client's defaults.
    const hello = helloLine ? JSON.parse(helloLine.text) : { label: 'NerveDeck', phone_id: 'phone-0000-0001', pair: true };
    const phase = { name: null, detail: null };
    // IK = the phone pinned a PC key (the right one, or a wrong one for pc-key-changed).
    const pcKey = init.pattern === 'IK'
      ? toBase64(publicKeyOf(fill(name === 'denied-pc-key-changed' ? 9 : 3)))
      : null;
    const saved = [];
    FakeWebSocket.last = null;
    const link = createLink(['ws://pc:7878/ws'], hello.label, {
      repairStaleToken: hello.pair,
      deviceKey: 'dev',
      pcId: init.pc_id ?? undefined,
      announce: hello.protocol ? { layers: hello.caps?.layers, deckView: hello.caps?.deck_view } : undefined,
    }, {
      WebSocket: FakeWebSocket,
      randomBytes: (n) => fill(2).subarray(0, n),
      identity: {
        getStaticKey: async () => ({ privateKey: fill(1), publicKey: publicKeyOf(fill(1)) }),
        getPhoneId: async () => hello.phone_id,
        loadPairing: async () => (pcKey ? { pcKey, approved: true } : null),
        savePairing: async (k, p) => { saved.push([k, p]); },
        clearPairing: async () => {},
      },
    });
    link.onPhase((p, d) => { phase.name = p; phase.detail = d ?? null; });
    while (!FakeWebSocket.last) await new Promise((r) => setTimeout(r, 1));
    const sock = FakeWebSocket.last;
    while (sock.readyState !== 1) await new Promise((r) => setTimeout(r, 1));

    const handshakeKinds = new Set(['plain']);
    let sawHello = false;
    for (const line of lines) {
      if (line.dir === 'pc->phone') {
        if (line.kind === 'closed') { sock.onclose?.(); continue; }
        sock.onmessage?.({ data: line.wire });
        await new Promise((r) => setTimeout(r, 0));
        continue;
      }
      // A phone frame. After the handshake it is an API call or an input frame the test makes.
      if (line.kind === 'sealed' && sawHello) {
        const frame = JSON.parse(line.text);
        if (frame.cmd) link.call(frame.cmd, frame.params).catch(() => {});
        else if (frame.input) link.sendInput(frame);
        else assert.fail(`cannot drive ${line.text}`);
      }
      if (line.kind === 'sealed' && JSON.parse(line.text).type === 'hello') sawHello = true;
      const wire = await nextSent(sock);
      assert.equal(wire, line.wire, `${name}: phone frame differs from the recording`);
      assert.ok(handshakeKinds.has(line.kind) || line.kind === 'sealed');
    }
    const want = ENDS[name];
    assert.equal(phase.name, want.phase, `${name}: ended ${phase.name}/${phase.detail}`);
    if (want.detail) assert.equal(phase.detail?.code ?? phase.detail, want.detail);
    if (name === 'versioned-deck-only') {
      assert.deepEqual(link.getSession(), { protocol: 1, layers: ['session', 'deck', 'theme'] });
    }
    if (want.phase === 'approved') assert.equal(saved.at(-1)?.[1].approved, true, 'the pairing is saved on approval');
    link.close();
  });
}

test('a PC from before the encrypted link is named, not retried as a new pairing', async () => {
  FakeWebSocket.last = null;
  const phases = [];
  const link = createLink(['ws://old:7878/ws'], 'NerveDeck', {}, {
    WebSocket: FakeWebSocket,
    randomBytes: (n) => fill(2).subarray(0, n),
    identity: {
      getStaticKey: async () => ({ privateKey: fill(1), publicKey: publicKeyOf(fill(1)) }),
      getPhoneId: async () => null,
      loadPairing: async () => null,
      savePairing: async () => {},
      clearPairing: async () => {},
    },
  });
  link.onPhase((p, d) => phases.push([p, d]));
  while (!FakeWebSocket.last) await new Promise((r) => setTimeout(r, 1));
  const sock = FakeWebSocket.last;
  while (sock.readyState !== 1) await new Promise((r) => setTimeout(r, 1));
  await nextSent(sock);
  sock.onmessage({ data: '{"type":"denied","reason":"expected hello frame"}' });
  assert.deepEqual(phases.at(-1), ['denied', 'update-pc']);
  link.close();
});
