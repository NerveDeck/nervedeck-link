import type { Features, Layer } from './generated/types.ts';
import type { KeyPair, RandomBytes } from './noise.ts';
export type Pairing = {
    pcKey: string;
    approved?: boolean;
};
/** What the app provides: the phone's stored identity and its platform's primitives. */
export type LinkDeps = {
    /** The WebSocket class; default `globalThis.WebSocket`. */
    WebSocket?: any;
    randomBytes: RandomBytes;
    identity: {
        getStaticKey(): Promise<KeyPair>;
        getPhoneId(): Promise<string | null>;
        loadPairing(deviceKey: string): Promise<Pairing | null>;
        savePairing(deviceKey: string, pairing: Pairing): Promise<void> | void;
        clearPairing(deviceKey: string): Promise<void> | void;
        /** Bearer tokens from before the encrypted link: cleared once a PC approves. */
        clearLegacyToken?(deviceKey: string): Promise<void> | void;
    };
};
export type LinkOptions = {
    /** This connect may ask the PC to approve the phone (false for background reconnects). */
    repairStaleToken?: boolean;
    /** Where the pairing is kept (default: the first URL). */
    deviceKey?: string;
    /** The PC's id, sent as `pc_id`. */
    pcId?: string;
    /** Speak a versioned hello: `protocol`, and `caps` (`layers`, `deck_view`) when given.
     * `deckView`: this client renders the host's deck view, so the host leaves out the raw deck events.
     * `binary`: run the link as binary frames when the host agrees (no base64; the host can send
     * raw-bytes assets). `iconAtlas` (needs `binary`): tiles carry icon descriptors, their images come
     * with the events that name them. `push` (needs `binary`): this client asks the host for nothing;
     * the host pushes `theme`, `control-status`, `power-info` and a `heartbeat` (watched here in place
     * of a `ping`). `have()`: the ids of the images this client keeps, so the host sends only new ones. */
    announce?: {
        layers?: Layer[];
        deckView?: boolean;
        binary?: boolean;
        iconAtlas?: boolean;
        push?: boolean;
        have?: () => string[];
    };
};
export type Phase = 'connecting' | 'resuming' | 'pending' | 'approved' | 'denied' | 'closed' | 'suspended';
export declare function createLink(wsUrls: string | string[], label: string | undefined, { repairStaleToken, deviceKey, pcId, announce }: LinkOptions | undefined, deps: LinkDeps): {
    api: {
        clearError: (instanceId: string) => Promise<any>;
        reportInstanceError: (instanceId: string, message: string) => Promise<any>;
        deckViewOpen: ({ cols, rows, tint, cardTint }: {
            cols: number;
            rows: number;
            tint?: string;
            cardTint?: string;
        }) => Promise<any>;
        deckViewIntent: (intent: string, params?: Record<string, unknown>) => Promise<any>;
        remoteOverlay: (verb: string) => Promise<any>;
        controlRecheck: () => Promise<any>;
        setDeviceInfo: (info: {
            width: number;
            height: number;
            density?: number;
        }) => Promise<any>;
        ping: () => Promise<any>;
    };
    call: (name: string, params?: Record<string, unknown>) => Promise<any>;
    listen: (event: string, cb: (e: {
        payload: any;
    }) => void) => () => boolean;
    isBinary: () => boolean;
    isPush: () => boolean;
    onAsset: (cb: (name: string, bytes: Uint8Array, live: boolean) => void) => () => boolean;
    onPhase: (cb: (p: Phase, detail?: any) => void) => () => boolean;
    getPhase: () => Phase;
    retry: () => Promise<void>;
    close: () => void;
    suspend: () => void;
    resume: () => void;
    reconnectNow: () => void;
    sendInput: (frame: Record<string, unknown>) => boolean;
    getUrl: () => string;
    setTarget: ({ urls: nextUrls, deviceKey: nextKey, pcId: nextPc }?: {
        urls?: string[];
        deviceKey?: string;
        pcId?: string;
    }) => void;
    getFeatures: () => Features | null;
    onFeatures: (cb: (f: Features) => void) => () => boolean;
    getSession: () => {
        protocol: number;
        layers: Layer[];
    } | null;
};
export type Link = ReturnType<typeof createLink>;
