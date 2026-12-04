import test from 'node:test';
import assert from 'node:assert/strict';
import { parseAssetFrame } from '../src/assets.ts';

const unhex = (h) => Uint8Array.from(h.match(/../g).map((x) => parseInt(x, 16)));
const text = (s) => Array.from(new TextEncoder().encode(s)).map((x) => x.toString(16).padStart(2, '0')).join('');

// The same bytes `nervedeck-link-protocol` makes (binary.rs `frames_match_the_typescript_fixtures`).
test('an asset frame', () => {
  const f = parseAssetFrame(unhex('0101026162' + '0708'));
  assert.deepEqual(f.assets.map((a) => [a.name, a.live, [...a.bytes]]), [['ab', true, [7, 8]]]);
  assert.equal(f.event, undefined);
});

test('an event with its images', () => {
  const hex = '02' + '0000000d' + text('{"event":"x"}') + '0002' + '00016e00000003010203' + '01026d6d00000000';
  const f = parseAssetFrame(unhex(hex));
  assert.equal(f.event, '{"event":"x"}');
  assert.deepEqual(f.assets.map((a) => [a.name, a.live, [...a.bytes]]), [['n', false, [1, 2, 3]], ['mm', true, []]]);
  assert.equal(parseAssetFrame(unhex(hex.slice(0, -2))), null, 'a cut frame is refused');
  assert.equal(parseAssetFrame(Uint8Array.of(9, 9)), null);
});
