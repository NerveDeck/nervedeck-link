/**
 * noise — the phone side of the encrypted link to the PC (PHONE_NEXT_PLAN F2, decision E1).
 *
 * Noise Protocol Framework (noiseprotocol.org, rev 34), initiator only, for
 *   Noise_XX_25519_ChaChaPoly_BLAKE2s  first pairing with a PC found by the LAN scan
 *   Noise_IK_25519_ChaChaPoly_BLAKE2s  every later connect, and pairing by QR (it carries the PC key)
 * matching the host's `snow` responder (`nervedeck-link-noise`). Same
 * prologue on both sides. Randomness is passed in (`randomBytes(n)`), so Node can run the
 * test vectors in `typescript/client/test/noise.test.mjs` and the app uses expo-crypto.
 *
 * Transport: each Noise message carries one chunk of a frame: 1 flag byte (bit 0 = more
 * chunks follow, bit 1 = raw bytes, not UTF-8 text) + the bytes; frames over 64 KB are split.
 * Each WebSocket text frame is base64 of one message; in binary mode (`hello.caps.binary`,
 * agreed in `approved`) each message is one WebSocket binary frame instead. Nonces are the message counters, so frames must
 * arrive in order (a WebSocket guarantees that).
 */
import { x25519 } from '@noble/curves/ed25519.js';
import { chacha20poly1305 } from '@noble/ciphers/chacha.js';
import { blake2s } from '@noble/hashes/blake2.js';
import { hmac } from '@noble/hashes/hmac.js';
export const PROLOGUE = new TextEncoder().encode('nervedeck-link-v1');
const PROTOCOL = {
    XX: 'Noise_XX_25519_ChaChaPoly_BLAKE2s',
    IK: 'Noise_IK_25519_ChaChaPoly_BLAKE2s',
};
const HASHLEN = 32;
const TAGLEN = 16;
const MAX_MESSAGE = 65535;
const CHUNK = MAX_MESSAGE - TAGLEN - 1;
// Reassembled frames above this are refused (a broken or hostile peer).
const MAX_FRAME = 16 * 1024 * 1024;
const EMPTY = new Uint8Array(0);
const utf8 = new TextEncoder();
const fromUtf8 = new TextDecoder();
function concat(...parts) {
    const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const p of parts) {
        out.set(p, at);
        at += p.length;
    }
    return out;
}
const hash = (data) => blake2s(data);
const hmacHash = (key, data) => hmac(blake2s, key, data);
/** HKDF from the Noise spec (two or three outputs). */
function hkdf(chainingKey, ikm, n) {
    const temp = hmacHash(chainingKey, ikm);
    const out1 = hmacHash(temp, Uint8Array.of(1));
    const out2 = hmacHash(temp, concat(out1, Uint8Array.of(2)));
    if (n === 2)
        return [out1, out2];
    return [out1, out2, hmacHash(temp, concat(out2, Uint8Array.of(3)))];
}
function nonceBytes(n) {
    // 32 bits of zeros + little-endian 64-bit counter.
    const out = new Uint8Array(12);
    let v = BigInt(n);
    for (let i = 4; i < 12; i += 1) {
        out[i] = Number(v & 0xffn);
        v >>= 8n;
    }
    return out;
}
class CipherState {
    k;
    n;
    constructor(key = null) { this.k = key; this.n = 0; }
    hasKey() { return !!this.k; }
    encrypt(ad, plaintext) {
        if (!this.k)
            return plaintext;
        const out = chacha20poly1305(this.k, nonceBytes(this.n), ad).encrypt(plaintext);
        this.n += 1;
        return out;
    }
    decrypt(ad, ciphertext) {
        if (!this.k)
            return ciphertext;
        const out = chacha20poly1305(this.k, nonceBytes(this.n), ad).decrypt(ciphertext); // throws on a bad tag
        this.n += 1;
        return out;
    }
}
class SymmetricState {
    h;
    ck;
    cipher;
    constructor(protocolName) {
        const name = utf8.encode(protocolName);
        this.h = name.length <= HASHLEN ? concat(name, new Uint8Array(HASHLEN - name.length)) : hash(name);
        this.ck = this.h;
        this.cipher = new CipherState();
    }
    mixHash(data) { this.h = hash(concat(this.h, data)); }
    mixKey(ikm) {
        const [ck, k] = hkdf(this.ck, ikm, 2);
        this.ck = ck;
        this.cipher = new CipherState(k);
    }
    encryptAndHash(plaintext) {
        const c = this.cipher.encrypt(this.h, plaintext);
        this.mixHash(c);
        return c;
    }
    decryptAndHash(ciphertext) {
        const p = this.cipher.decrypt(this.h, ciphertext);
        this.mixHash(ciphertext);
        return p;
    }
    split() {
        const [k1, k2] = hkdf(this.ck, EMPTY, 2);
        return [new CipherState(k1), new CipherState(k2)];
    }
}
export function generateKeyPair(randomBytes) {
    const privateKey = randomBytes(32);
    return { privateKey, publicKey: x25519.getPublicKey(privateKey) };
}
export function publicKeyOf(privateKey) {
    return x25519.getPublicKey(privateKey);
}
const dh = (privateKey, publicKey) => x25519.getSharedSecret(privateKey, publicKey);
export function createInitiator({ pattern, staticKey, remoteStatic = null, randomBytes, ephemeral = null }) {
    if (!PROTOCOL[pattern])
        throw new Error(`unknown Noise pattern ${pattern}`);
    if (pattern === 'IK' && !remoteStatic)
        throw new Error('IK needs the PC key');
    const ss = new SymmetricState(PROTOCOL[pattern]);
    ss.mixHash(PROLOGUE);
    if (pattern === 'IK')
        ss.mixHash(remoteStatic); // pre-message: <- s
    const s = staticKey;
    let e = null;
    let re = null;
    let rs = remoteStatic;
    let step = 0;
    const newEphemeral = () => ephemeral ?? generateKeyPair(randomBytes);
    function writeMessage(payload = EMPTY) {
        if (pattern === 'XX' && step === 0) {
            // -> e
            e = newEphemeral();
            ss.mixHash(e.publicKey);
            const out = concat(e.publicKey, ss.encryptAndHash(payload));
            step = 1;
            return out;
        }
        if (pattern === 'XX' && step === 2) {
            // -> s, se
            const encS = ss.encryptAndHash(s.publicKey);
            ss.mixKey(dh(s.privateKey, re));
            const out = concat(encS, ss.encryptAndHash(payload));
            step = 3;
            return out;
        }
        if (pattern === 'IK' && step === 0) {
            // -> e, es, s, ss
            e = newEphemeral();
            ss.mixHash(e.publicKey);
            ss.mixKey(dh(e.privateKey, rs));
            const encS = ss.encryptAndHash(s.publicKey);
            ss.mixKey(dh(s.privateKey, rs));
            const out = concat(e.publicKey, encS, ss.encryptAndHash(payload));
            step = 1;
            return out;
        }
        throw new Error('Noise: nothing to write now');
    }
    function readMessage(message) {
        if (step !== 1)
            throw new Error('Noise: nothing to read now');
        if (message.length < 32)
            throw new Error('Noise: message too short');
        re = message.slice(0, 32);
        ss.mixHash(re);
        ss.mixKey(dh(e.privateKey, re)); // ee
        let rest = message.slice(32);
        if (pattern === 'XX') {
            // <- e, ee, s, es
            if (rest.length < 32 + TAGLEN)
                throw new Error('Noise: message too short');
            rs = ss.decryptAndHash(rest.slice(0, 32 + TAGLEN));
            rest = rest.slice(32 + TAGLEN);
            ss.mixKey(dh(e.privateKey, rs)); // es
            const payload = ss.decryptAndHash(rest);
            step = 2;
            return payload;
        }
        // IK: <- e, ee, se
        ss.mixKey(dh(s.privateKey, re)); // se
        const payload = ss.decryptAndHash(rest);
        step = 3;
        return payload;
    }
    function finish() {
        if (step !== 3)
            throw new Error('Noise: handshake not finished');
        const [send, recv] = ss.split();
        return { transport: createTransport(send, recv), handshakeHash: ss.h, remoteStatic: rs };
    }
    return {
        writeMessage,
        readMessage,
        finish,
        /** The PC's static key (XX: known after its first reply). */
        remoteStatic: () => rs,
        /** True once the next step is `finish()` (XX after its 3rd message, IK after the reply). */
        isDone: () => step === 3,
    };
}
/** Seal / open frames over a finished handshake (see the header for the chunk format). */
export function createTransport(send, recv) {
    let inbox = [];
    let inboxSize = 0;
    let inboxRaw = false;
    const sealParts = (data, raw) => {
        const out = [];
        let at = 0;
        do {
            const part = data.subarray(at, at + CHUNK);
            at += part.length;
            const flags = (at < data.length ? 1 : 0) | (raw ? 2 : 0);
            out.push(send.encrypt(EMPTY, concat(Uint8Array.of(flags), part)));
        } while (at < data.length);
        return out;
    };
    const openFrame = (message) => {
        const plain = recv.decrypt(EMPTY, message);
        if (!plain.length)
            throw new Error('Noise: empty message');
        const part = plain.subarray(1);
        inboxSize += part.length;
        if (inboxSize > MAX_FRAME)
            throw new Error('Noise: frame too large');
        if (!inbox.length)
            inboxRaw = (plain[0] & 2) !== 0;
        inbox.push(part);
        if (plain[0] & 1)
            return null;
        const bytes = concat(...inbox);
        const raw = inboxRaw;
        inbox = [];
        inboxSize = 0;
        return raw ? { bytes } : { text: fromUtf8.decode(bytes) };
    };
    return {
        /** One text frame → Noise messages (bytes), in order. */
        seal: (text) => sealParts(utf8.encode(text), false),
        sealBytes: (bytes) => sealParts(bytes, true),
        openFrame,
        /** One Noise message → the whole text frame once its last chunk arrived, else null. Throws on tampering. */
        open(message) {
            const f = openFrame(message);
            if (!f)
                return null;
            if ('bytes' in f)
                throw new Error('Noise: raw bytes on a text link');
            return f.text;
        },
    };
}
/** The 6-digit code both sides show while pairing (E7): from the handshake hash. */
export function pairingCode(handshakeHash) {
    const n = ((handshakeHash[0] << 24) >>> 0) + (handshakeHash[1] << 16) + (handshakeHash[2] << 8) + handshakeHash[3];
    return String(n % 1000000).padStart(6, '0');
}
// base64 without Buffer/atob (Hermes has neither guaranteed).
const ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
const LOOKUP = new Map([...ALPHABET].map((c, i) => [c, i]));
export function toBase64(bytes) {
    let out = '';
    for (let i = 0; i < bytes.length; i += 3) {
        const n = (bytes[i] << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0);
        out += ALPHABET[(n >> 18) & 63] + ALPHABET[(n >> 12) & 63]
            + (i + 1 < bytes.length ? ALPHABET[(n >> 6) & 63] : '=')
            + (i + 2 < bytes.length ? ALPHABET[n & 63] : '=');
    }
    return out;
}
export function fromBase64(text) {
    const clean = String(text).replace(/=+$/, '');
    const out = new Uint8Array(Math.floor((clean.length * 3) / 4));
    let bits = 0;
    let value = 0;
    let at = 0;
    for (const c of clean) {
        const v = LOOKUP.get(c);
        if (v === undefined)
            throw new Error('bad base64');
        value = (value << 6) | v;
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            out[at] = (value >> bits) & 0xff;
            at += 1;
        }
    }
    return out.subarray(0, at);
}
