export declare const PROLOGUE: Uint8Array<ArrayBuffer>;
declare class CipherState {
    k: Uint8Array | null;
    n: number;
    constructor(key?: Uint8Array | null);
    hasKey(): boolean;
    encrypt(ad: Uint8Array, plaintext: Uint8Array): Uint8Array;
    decrypt(ad: Uint8Array, ciphertext: Uint8Array): Uint8Array;
}
export type KeyPair = {
    privateKey: Uint8Array;
    publicKey: Uint8Array;
};
export type RandomBytes = (n: number) => Uint8Array;
export declare function generateKeyPair(randomBytes: RandomBytes): KeyPair;
export declare function publicKeyOf(privateKey: Uint8Array): Uint8Array;
/**
 * An initiator handshake. `pattern` 'XX' or 'IK' (IK needs `remoteStatic`, the PC key the
 * phone pinned). Steps: `writeMessage()` → send; `readMessage(bytes)` → (XX only) another
 * `writeMessage()`; then `finish()` gives the transport. `handshakeHash` is set once done
 * (the pairing code comes from it).
 */
/** A whole frame, once its last chunk is in: text, or raw bytes (a binary-mode frame). */
export type Opened = {
    text: string;
} | {
    bytes: Uint8Array;
};
export type Transport = {
    seal(text: string): Uint8Array[];
    open(message: Uint8Array): string | null;
    /** Binary mode: one raw-bytes frame → Noise messages (each goes out as a WebSocket binary frame). */
    sealBytes(bytes: Uint8Array): Uint8Array[];
    /** Binary mode: one Noise message → the whole frame (text or bytes) once its last chunk arrived, else null. */
    openFrame(message: Uint8Array): Opened | null;
};
export type InitiatorOptions = {
    pattern: 'XX' | 'IK';
    staticKey: KeyPair;
    remoteStatic?: Uint8Array | null;
    randomBytes: RandomBytes;
    /** Tests only: a fixed ephemeral key. */
    ephemeral?: KeyPair | null;
};
export declare function createInitiator({ pattern, staticKey, remoteStatic, randomBytes, ephemeral }: InitiatorOptions): {
    writeMessage: (payload?: Uint8Array) => Uint8Array;
    readMessage: (message: Uint8Array) => Uint8Array;
    finish: () => {
        transport: Transport;
        handshakeHash: Uint8Array<ArrayBufferLike>;
        remoteStatic: Uint8Array<ArrayBufferLike> | null;
    };
    /** The PC's static key (XX: known after its first reply). */
    remoteStatic: () => Uint8Array<ArrayBufferLike> | null;
    /** True once the next step is `finish()` (XX after its 3rd message, IK after the reply). */
    isDone: () => boolean;
};
/** Seal / open frames over a finished handshake (see the header for the chunk format). */
export declare function createTransport(send: CipherState, recv: CipherState): Transport;
/** The 6-digit code both sides show while pairing (E7): from the handshake hash. */
export declare function pairingCode(handshakeHash: Uint8Array): string;
export declare function toBase64(bytes: Uint8Array): string;
export declare function fromBase64(text: string): Uint8Array;
export {};
