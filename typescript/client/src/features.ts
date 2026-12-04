/**
 * features: the modes a PC lets this phone use (NerveDeck → Devices on the PC). The PC sends
 * them in `approved.features` and as a `permissions` event; a missing key reads as a new
 * phone's value (the deck only).
 */
import type { Features } from './generated/types.ts';

export const FEATURE_KEYS = ['deck', 'mouse', 'keyboard', 'gamepad', 'presenter'] as const;

/** A new phone on a PC: the deck only. */
export const DECK_ONLY: Readonly<Features> = Object.freeze({ deck: true, mouse: false, keyboard: false, gamepad: false, presenter: false });

/** The PC's set; a missing key reads as a new phone's value. */
export function normalizeFeatures(raw: unknown): Readonly<Features> {
  if (!raw || typeof raw !== 'object') return DECK_ONLY;
  const r = raw as Record<string, unknown>;
  return Object.freeze(Object.fromEntries(FEATURE_KEYS.map((k) => [k, typeof r[k] === 'boolean' ? r[k] : DECK_ONLY[k]])) as unknown as Features);
}

export function sameFeatures(a: Features | null | undefined, b: Features | null | undefined): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  return FEATURE_KEYS.every((k) => a[k] === b[k]);
}
