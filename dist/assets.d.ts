/**
 * The raw-bytes frames of a link in binary mode (`nervedeck-link-protocol::binary` is the twin):
 *   kind 1 asset:           [1][flags][name length][name][bytes]
 *   kind 2 event + assets:  [2][json length u32][event JSON][count u16] then per asset
 *                           [flags][name length][name][length u32][bytes]
 * `flags` bit 0 = live (shown once, not worth keeping).
 */
export type Asset = {
    name: string;
    live: boolean;
    bytes: Uint8Array;
};
export type AssetFrame = {
    assets: Asset[];
    event?: string;
};
/** Parse a frame; null when it is not one of ours or is cut short. */
export declare function parseAssetFrame(b: Uint8Array): AssetFrame | null;
