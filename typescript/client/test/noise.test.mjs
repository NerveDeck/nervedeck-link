// The TS Noise initiator vs the host's snow responder (PHONE_NEXT_PLAN F2). The vectors come
// from `nervedeck-link-noise` (`cargo test -p nervedeck-link-noise print_vectors -- --ignored --nocapture`).
// Run: npm test
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createInitiator, publicKeyOf, pairingCode, toBase64, fromBase64 } from '../src/noise.ts';

const fill = (b) => new Uint8Array(32).fill(b);
const hex = (bytes) => Buffer.from(bytes).toString('hex');
const unhex = (s) => new Uint8Array(Buffer.from(s, 'hex'));
const PHONE = { privateKey: fill(1), publicKey: publicKeyOf(fill(1)) };
const PHONE_E = { privateKey: fill(2), publicKey: publicKeyOf(fill(2)) };
const PC_PUBLIC = '5dfedd3b6bd47f6fa28ee15d969d5bb0ea53774d488bdaf9df1c6e0124b3ef22';
const TO_PHONE = '{"type":"approved"}';
const TO_PC = '{"type":"hello","label":"NerveDeck on Android"}';
const noRandom = () => { throw new Error('vectors use fixed keys'); };

const VECTORS = {
  XX: {
    msgs: [
      'ce8d3ad1ccb633ec7b70c17814a5c76ecd029685050d344745ba05870e587d59',
      'ac01b2209e86354fb853237b5de0f4fab13c7fcbf433a61c019369617fecf10bd79d2e51b86962d5759770fd5394c7a3d176a38a7f9c9cb2967adadd5eace0b484d678c986fd1e7260787c9e602499fd36d5a3bc00d247f78cab29f9b9ab0c3e',
      '951423d8da4503430f19aa0ec8b533fddf9d0688be87c3486e53fd6916eb8627f77fef7e8b02e59dda180a3953ce3a16f45e9b192f3ba73ae7313b4b7137a35d',
    ],
    hash: 'ae5772cecb68596ff77fd8f552aa2bd39248333a3ad129e780e68114d7bda7a1',
    toPhone: '22331e71b66a8ca070ffdefa74ac5ffc8233707ee91c7e8921ab5be401b217513e591812',
    toPc: '8b87e7b69b4d011e4ea9eed1720bed29435bc0611f36804928c15b8dba056472bede2560ad276b627cfaed882c8e4137970b73cf6b6defd61d8e9a9df988ff0c',
    raw: ['fa1d0b73c66c28383726e35b5bcc20f19c7a075f37', '19eddca20b0a0c363c164fadc9abde1bb5769c66816a3ba43a90', '93fd7ac6a90b871f94d1df8ea19f0e7d7bd6d4'],
  },
  IK: {
    msgs: [
      'ce8d3ad1ccb633ec7b70c17814a5c76ecd029685050d344745ba05870e587d594391bcfef3f1b0f051873c2103356110f8056ef928c4354783347c74dc7b71b78697fa42f8c04532d28e59ae0487a431ec15e4ec1c9abe8fd6b0a55da3c04c70',
      'ac01b2209e86354fb853237b5de0f4fab13c7fcbf433a61c019369617fecf10b96d468ed7dad22c0a5b909367490680b',
    ],
    hash: 'f99a5f1bec76df6dd40918f1e42ec3bd50208f780b984564a8ffcff0963964c6',
    toPhone: 'f057089721019edcbb247d12b425a259dba1a8f0d7b9ed981e2c7d9a2d78965cf9d2d774',
    toPc: '485430a705eebe90b5182b59757fc3c378cf06acd7221317f3b0c8510b270b678d690211d0fb15f47c940b39250ff1bc60297a4c61d737486d628f4a4c28ed1c',
    raw: ['e4cce9b161da54119d592399baee700b665a8a2516', 'd3a2528dec4481732c8f480b35782e608129736bed968beb2d05', '2bf7edb122e6135e4f0b4d482ab7e74bb6757a'],
  },
};

for (const pattern of ['XX', 'IK']) {
  test(`${pattern} matches the host byte for byte`, () => {
    const v = VECTORS[pattern];
    const hs = createInitiator({
      pattern, staticKey: PHONE, ephemeral: PHONE_E, randomBytes: noRandom,
      remoteStatic: pattern === 'IK' ? unhex(PC_PUBLIC) : null,
    });
    assert.equal(hex(hs.writeMessage()), v.msgs[0]);
    hs.readMessage(unhex(v.msgs[1]));
    if (pattern === 'XX') {
      assert.equal(hex(hs.remoteStatic()), PC_PUBLIC, 'learned the PC key');
      assert.equal(hex(hs.writeMessage()), v.msgs[2]);
    }
    const { transport, handshakeHash } = hs.finish();
    assert.equal(hex(handshakeHash), v.hash);
    assert.equal(transport.open(unhex(v.toPhone)), TO_PHONE);
    assert.deepEqual(transport.seal(TO_PC).map(hex), [v.toPc]);
    // Binary mode: the same messages, raw. PC → phone bytes, PC → phone text, phone → PC bytes.
    assert.deepEqual(transport.openFrame(unhex(v.raw[0])), { bytes: Uint8Array.of(1, 2, 3, 250) });
    assert.deepEqual(transport.openFrame(unhex(v.raw[1])), { text: 'é binary' });
    assert.deepEqual(transport.sealBytes(Uint8Array.of(9, 9)).map(hex), [v.raw[2]]);
  });
}

test('a wrong PC key fails, a tampered message throws', () => {
  const hs = createInitiator({ pattern: 'XX', staticKey: PHONE, ephemeral: PHONE_E, randomBytes: noRandom });
  hs.writeMessage();
  const bad = unhex(VECTORS.XX.msgs[1]);
  bad[40] ^= 1;
  assert.throws(() => hs.readMessage(bad));
});

test('pairing code and base64', () => {
  assert.equal(pairingCode(Uint8Array.of(0, 0, 0, 7)), '000007');
  assert.equal(pairingCode(Uint8Array.of(255, 255, 255, 255)), '967295');
  for (const n of [0, 1, 2, 3, 31, 32, 33]) {
    const bytes = Uint8Array.from({ length: n }, (_, i) => (i * 37) & 255);
    assert.equal(toBase64(bytes), Buffer.from(bytes).toString('base64'));
    assert.deepEqual(fromBase64(toBase64(bytes)), bytes);
  }
});
