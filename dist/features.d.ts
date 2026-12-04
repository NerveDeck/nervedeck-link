/**
 * features: the modes a PC lets this phone use (NerveDeck → Devices on the PC). The PC sends
 * them in `approved.features` and as a `permissions` event; a missing key reads as a new
 * phone's value (the deck only).
 */
import type { Features } from './generated/types.ts';
export declare const FEATURE_KEYS: readonly ["deck", "mouse", "keyboard", "gamepad", "presenter"];
/** A new phone on a PC: the deck only. */
export declare const DECK_ONLY: Readonly<Features>;
/** The PC's set; a missing key reads as a new phone's value. */
export declare function normalizeFeatures(raw: unknown): Readonly<Features>;
export declare function sameFeatures(a: Features | null | undefined, b: Features | null | undefined): boolean;
