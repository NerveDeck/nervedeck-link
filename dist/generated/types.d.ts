/**
 * What part of the protocol a message belongs to. A client lists the layers it speaks in
 * `hello.caps.layers`; the host answers with what it allows in `approved.layers`. Missing =
 * everything (what phones do today), then narrowed by the user's feature switches.
 *
 * L0 (the Noise link and `/discover`) belongs to the transport and is not a layer here.
 *
 * This interface was referenced by `Link`'s JSON-Schema
 * via the `definition` "Layer".
 */
export type Layer = "session" | "deck" | "theme" | "control";
/**
 * The host's sealed answers to `hello`.
 *
 * This interface was referenced by `Link`'s JSON-Schema
 * via the `definition` "HandshakeOut".
 */
export type HandshakeOut = {
    code?: string | null;
    type: "approval_pending";
} | {
    /**
     * Binary mode is on: this frame is the last text one, everything after is binary.
     * Only sent to a client whose `hello.caps.binary` asked for it.
     */
    binary?: boolean | null;
    features: Features;
    layers?: Layer[] | null;
    protocol?: number | null;
    /**
     * Push mode is on (`hello.caps.push` with binary mode): the host pushes, the client asks nothing.
     */
    push?: boolean | null;
    type: "approved";
} | {
    reason: string;
    type: "denied";
};
/**
 * A Control-mode frame. Moves are px, scroll is notches (+dy = down).
 *
 * This interface was referenced by `Link`'s JSON-Schema
 * via the `definition` "InputFrame".
 */
export type InputFrame = {
    dx: number;
    dy: number;
    input: "move";
} | {
    button: string;
    down: boolean;
    input: "button";
} | {
    dx?: number;
    dy?: number;
    input: "scroll";
} | {
    input: "text";
    text: string;
} | {
    input: "keys";
    vks: number[];
} | {
    down: boolean;
    input: "key";
    repeat?: boolean;
    vk: number;
} | {
    buttons?: number;
    input: "pad";
    lt?: number;
    lx?: number;
    ly?: number;
    rt?: number;
    rx?: number;
    ry?: number;
    type: string;
} | {
    input: "padoff";
} | {
    dx?: number;
    dy?: number;
    input: "pointer";
    on: boolean;
};
/**
 * Root of the schema: every frame of the link by name.
 */
export interface Link {
    caps: Caps;
    command: CommandFrame;
    discover: Discover;
    event: EventFrame;
    features: Features;
    handshake_out: HandshakeOut;
    hello: Hello;
    input: InputFrame;
    layer: Layer;
    noise_init: NoiseInit;
    noise_next: NoiseNext;
    noise_out: NoiseOut;
    response: ResponseFrame;
}
/**
 * What a client says about itself in `hello`. Additive and optional: an old phone sends none.
 *
 * This interface was referenced by `Link`'s JSON-Schema
 * via the `definition` "Caps".
 */
export interface Caps {
    /**
     * The client can run the link in binary mode: after `approved` carries `binary: true`, every
     * Noise message travels as one WebSocket binary frame (no base64), and the host may send
     * raw-bytes frames ([`crate::binary`]). Without it the link stays text, as before.
     */
    binary?: boolean;
    /**
     * The client renders the host's deck view (`deck_view_open`) instead of resolving the deck
     * itself: the host leaves out the raw deck events (`slice-state`, `profiles-changed`,
     * `deck-auto-profile`).
     */
    deck_view?: boolean;
    /**
     * What the client already keeps (ids of images on its disk: icon ids, theme image hashes); the
     * host sends only what is not listed. Only read with `push`.
     */
    have?: string[];
    /**
     * The client draws icons from the host's processed images: the deck view's tiles carry an icon
     * descriptor `{ id, w, h, frames, delays_ms?, mode?, fill?, live?, image? }` instead of an icon
     * ref, and the host sends the image with the event that names it. Needs `binary`.
     */
    icon_atlas?: boolean;
    /**
     * The layers the client speaks. Missing = all (what phones do today). The host never gives
     * a client more than it asked for.
     */
    layers?: Layer[] | null;
    /**
     * **A client that only shows what the host sends:** it asks for nothing. After `approved` the
     * host pushes the session's state as events (`theme` with its spec and images,
     * `control-status`, `power-info`) and again when it changes, and a `heartbeat` event every few
     * seconds in place of the client's `ping`. Needs `binary`.
     */
    push?: boolean;
}
/**
 * A command from the device. Handlers run concurrently: replies come back in any order.
 *
 * This interface was referenced by `Link`'s JSON-Schema
 * via the `definition` "CommandFrame".
 */
export interface CommandFrame {
    cmd: string;
    id: string;
    params?: {
        [k: string]: unknown;
    };
}
/**
 * `GET /discover`.
 *
 * This interface was referenced by `Link`'s JSON-Schema
 * via the `definition` "Discover".
 */
export interface Discover {
    /**
     * Lets a phone find this PC again after its LAN address changes.
     */
    id: string;
    name: string;
    nervedeck: boolean;
    port: number;
    /**
     * The encrypted link (phones refuse PCs without it).
     */
    secure: number;
    ws_path: string;
}
/**
 * A pushed event.
 *
 * This interface was referenced by `Link`'s JSON-Schema
 * via the `definition` "EventFrame".
 */
export interface EventFrame {
    event: string;
    payload?: {
        [k: string]: unknown;
    };
}
/**
 * The phone modes one paired phone may use (Devices → the phone). A new phone gets Deck only.
 * The host refuses the commands, input frames and events of a mode that is off. A field missing
 * in a stored file reads as a new phone's value; unknown keys of removed features are ignored.
 * This is the *user's* switch per device, not a capability of the device (see `caps`).
 *
 * This interface was referenced by `Link`'s JSON-Schema
 * via the `definition` "Features".
 */
export interface Features {
    /**
     * Deck mode: the deck profiles and their actions.
     */
    deck?: boolean;
    /**
     * Gamepad mode: a virtual controller.
     */
    gamepad?: boolean;
    /**
     * Keyboard mode: keys and typed text.
     */
    keyboard?: boolean;
    /**
     * Mouse mode: pointer, clicks, scroll, and its overlay button.
     */
    mouse?: boolean;
    /**
     * Presenter mode: slide keys and the laser dot.
     */
    presenter?: boolean;
}
/**
 * The first sealed frame.
 *
 * This interface was referenced by `Link`'s JSON-Schema
 * via the `definition` "Hello".
 */
export interface Hello {
    caps?: Caps | null;
    label?: string | null;
    /**
     * May this connect ask the user to approve the phone? False for background reconnects.
     */
    pair?: boolean;
    phone_id?: string | null;
    /**
     * The protocol the client speaks. Missing = 1.
     */
    protocol?: number | null;
    type: string;
}
/**
 * The first (plain) frame: the start of the Noise handshake. `msg` = base64 Noise message.
 * `pc_id` = the PC the phone means to reach (another PC refuses with `other-pc`).
 *
 * This interface was referenced by `Link`'s JSON-Schema
 * via the `definition` "NoiseInit".
 */
export interface NoiseInit {
    msg?: string;
    pattern?: string;
    pc_id?: string | null;
    type: string;
    v?: number;
}
/**
 * XX only: the phone's last handshake message (plain).
 *
 * This interface was referenced by `Link`'s JSON-Schema
 * via the `definition` "NoiseNext".
 */
export interface NoiseNext {
    msg: string;
    type: string;
}
/**
 * The host's handshake reply (plain).
 *
 * This interface was referenced by `Link`'s JSON-Schema
 * via the `definition` "NoiseOut".
 */
export interface NoiseOut {
    msg: string;
    type: string;
}
/**
 * The reply to a [`CommandFrame`].
 *
 * This interface was referenced by `Link`'s JSON-Schema
 * via the `definition` "ResponseFrame".
 */
export interface ResponseFrame {
    error?: string | null;
    id: string;
    ok: boolean;
    result?: unknown;
}
