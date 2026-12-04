/**
 * The raw-bytes frames of a link in binary mode (`nervedeck-link-protocol::binary` is the twin):
 *   kind 1 asset:           [1][flags][name length][name][bytes]
 *   kind 2 event + assets:  [2][json length u32][event JSON][count u16] then per asset
 *                           [flags][name length][name][length u32][bytes]
 * `flags` bit 0 = live (shown once, not worth keeping).
 */
export type Asset = { name: string; live: boolean; bytes: Uint8Array };
export type AssetFrame = { assets: Asset[]; event?: string };

const decoder = new TextDecoder();

/** Parse a frame; null when it is not one of ours or is cut short. */
export function parseAssetFrame(b: Uint8Array): AssetFrame | null {
  const u32 = (at: number) => ((b[at] << 24) | (b[at + 1] << 16) | (b[at + 2] << 8) | b[at + 3]) >>> 0;
  if (b[0] === 1) {
    if (b.length < 3 || b.length < 3 + b[2]) return null;
    return { assets: [{ name: decoder.decode(b.subarray(3, 3 + b[2])), live: (b[1] & 1) !== 0, bytes: b.subarray(3 + b[2]) }] };
  }
  if (b[0] !== 2 || b.length < 7) return null;
  const jsonLen = u32(1);
  let at = 5 + jsonLen;
  if (b.length < at + 2) return null;
  const event = decoder.decode(b.subarray(5, at));
  const count = (b[at] << 8) | b[at + 1];
  at += 2;
  const assets: Asset[] = [];
  for (let i = 0; i < count; i += 1) {
    if (b.length < at + 2) return null;
    const flags = b[at];
    const n = b[at + 1];
    if (b.length < at + 2 + n + 4) return null;
    const name = decoder.decode(b.subarray(at + 2, at + 2 + n));
    at += 2 + n;
    const len = u32(at);
    at += 4;
    if (b.length < at + len) return null;
    assets.push({ name, live: (flags & 1) !== 0, bytes: b.subarray(at, at + len) });
    at += len;
  }
  return { assets, event };
}
