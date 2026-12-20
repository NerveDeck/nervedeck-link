export const FEATURE_KEYS = ['deck'];
/** A new phone on a PC: the deck (the only mode: the phone is a deck). */
export const DECK_ONLY = Object.freeze({ deck: true });
/** The PC's set; a missing key reads as a new phone's value. */
export function normalizeFeatures(raw) {
    if (!raw || typeof raw !== 'object')
        return DECK_ONLY;
    const r = raw;
    return Object.freeze(Object.fromEntries(FEATURE_KEYS.map((k) => [k, typeof r[k] === 'boolean' ? r[k] : DECK_ONLY[k]])));
}
export function sameFeatures(a, b) {
    if (a === b)
        return true;
    if (!a || !b)
        return false;
    return FEATURE_KEYS.every((k) => a[k] === b[k]);
}
