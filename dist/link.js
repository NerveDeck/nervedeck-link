/**
 * link: the phone's side of the NerveDeck device link (protocol 1; see `REFERENCE.md`).
 *
 * A factory, one client per PC; platform-neutral: the WebSocket, random bytes and the phone's
 * stored identity are passed in (`LinkDeps`), so it runs in React Native, a browser and Node
 * (the tests). Encrypted end to end (`noise.ts`); only the first Noise frames are plain JSON:
 *   • link:      client → { type:"noise", v:1, pattern:"XX"|"IK", pc_id, msg }
 *                server → { type:"noise", msg }   (XX: client → { type:"noise", msg })
 *                IK when this phone pinned the PC's key (an earlier pairing, or its QR
 *                code), else XX: the phone learns the key and both screens show a
 *                6-digit code until the PC approves (phase `pending`, detail `{ code }`).
 *                Plain refusals: `denied` + `other-pc` (another PC took this address:
 *                try the next one), `pc-key-changed` (IK failed: the PC was reset or
 *                isn't the one we paired with: phase `denied`, never re-paired on its
 *                own), anything an older PC says (→ reason `update-pc`).
 *   • sealed from here on (each WebSocket frame = base64 of one Noise message):
 *     handshake: client → { type:"hello", label, phone_id, pair }
 *                server → { type:"approval_pending"(+code) | "approved" | "denied"(+reason) }
 *                `pair: false` (background reconnects) makes an unknown phone a quiet
 *                `denied: not-approved` instead of an approval prompt nobody asked for.
 *                `approved.features`: the modes the PC lets this phone use; a change on the PC
 *                arrives as the `permissions` event. `getFeatures()` / `onFeatures(cb)` follow
 *                both (null before the first approval).
 *                `options.announce` adds `protocol` (and `caps.layers`) to the hello: for clients
 *                that speak less than the whole protocol (a deck-only page). The phone app does
 *                not announce: no `caps` means everything, as before.
 *
 * Addresses: a client gets every known address of its PC (newest first) and moves to the
 * next one after each failed attempt; `getUrl()` is the one that answered. `setTarget()`
 * swaps addresses / device key without dropping a working socket.
 *   • command:   client → { id, cmd, params }   server → { id, ok, result|error }
 *   • event:     server → { event, payload }
 *   • input:     client → { input:"move"|"button"|"scroll"|"text"|"keys"|…, … }
 *                Control mode, fire-and-forget (no id, no reply); the PC answers
 *                failures with a `control-error` event.
 *
 * Lifecycle: `suspend()` closes the socket and stops retrying while the app is in the
 * background; `resume()` reconnects at once, reporting the `resuming` phase (not `connecting`)
 * so the UI can keep the deck on screen. `reconnectNow()` skips the backoff wait (Wi-Fi back).
 */
import { createApi } from "./api.js";
import { parseAssetFrame } from "./assets.js";
import { normalizeFeatures, sameFeatures } from "./features.js";
import { PROTOCOL } from "./generated/tables.js";
import { createInitiator, fromBase64, pairingCode, toBase64 } from "./noise.js";
// Refusal reasons from PCs that predate the encrypted link.
const OLD_PC_REASONS = new Set(['expected hello frame', 'token not recognized']);
const RECONNECT_DELAY_MS = 2000;
const RECONNECT_MAX_DELAY_MS = 15000;
// A socket that hasn't opened by then is treated as failed (a PC that's off
// can leave a TCP connect hanging far longer than this).
const CONNECT_TIMEOUT_MS = 8000;
// Heartbeat: Wi-Fi power save, a sleeping PC or a router change can leave a
// socket that never fires `onclose`. Every HEARTBEAT_MS the client sends a
// `ping` command; ANY reply (the PC may answer `forbidden` if it doesn't know
// `ping`) proves the link. No reply within HEARTBEAT_TIMEOUT_MS → reconnect.
const HEARTBEAT_MS = 15000;
const HEARTBEAT_TIMEOUT_MS = 6000;
// A push client: no frame of any kind for this long (the host beats every 20 s) = a dead link.
const PUSH_SILENCE_MS = 50000;
const WS_OPEN = 1;
export function createLink(wsUrls, label = 'NerveDeck', { repairStaleToken = true, deviceKey, pcId, announce } = {}, deps) {
    const { randomBytes, identity } = deps;
    const WS = deps.WebSocket ?? globalThis.WebSocket;
    let urls = [].concat(wsUrls).filter(Boolean);
    let urlIndex = 0;
    let pairKey = (deviceKey || urls[0]);
    let expectedPc = pcId || null;
    let mayPair = repairStaleToken;
    let lastDeny = null;
    // The current socket's link once its handshake finished (null before).
    let link = null;
    const currentUrl = () => urls[urlIndex % Math.max(1, urls.length)];
    // A failed attempt: the next one tries the PC's next address.
    const nextUrl = () => { if (urls.length > 1)
        urlIndex = (urlIndex + 1) % urls.length; };
    let ws = null;
    let reqSeq = 1;
    const pending = new Map(); // id -> { resolve, reject }
    const eventListeners = new Map(); // event -> Set<cb>
    const phaseListeners = new Set();
    const featureListeners = new Set();
    // What the PC lets this phone use (lib/features.js); null until approved.
    let features = null;
    // What the PC said about the protocol and layers (only to a client that announced).
    let session = null;
    let phase = 'connecting'; // connecting | resuming | pending | approved | denied | closed | suspended
    let approved = false;
    // Binary mode of the current socket: set when `approved` says so (the last text frame).
    let binaryMode = false;
    // Push mode of the current socket: the host pushes its state and a heartbeat; nothing is asked.
    let pushMode = false;
    let lastFrameAt = 0;
    const assetListeners = new Set();
    let reconnectTimer = null;
    let connectTimer = null;
    let heartbeatTimer = null;
    let reconnectAttempts = 0;
    let destroyed = false;
    let suspended = false;
    // Bumped by every `connect()`: handlers of an older socket see they're stale
    // and do nothing, so a retry/re-pair never leaves two live sockets behind.
    let generation = 0;
    function setPhase(p, detail) {
        phase = p;
        for (const cb of phaseListeners) {
            try {
                cb(p, detail);
            }
            catch { /* ignore */ }
        }
    }
    function onPhase(cb) {
        phaseListeners.add(cb);
        try {
            cb(phase);
        }
        catch { /* ignore */ }
        return () => phaseListeners.delete(cb);
    }
    function getPhase() { return phase; }
    function setFeatures(raw) {
        const next = normalizeFeatures(raw);
        if (sameFeatures(next, features))
            return;
        features = next;
        for (const cb of featureListeners) {
            try {
                cb(features);
            }
            catch { /* ignore */ }
        }
    }
    function getFeatures() { return features; }
    function onFeatures(cb) {
        featureListeners.add(cb);
        return () => featureListeners.delete(cb);
    }
    // Sealed: nothing leaves before the link is up.
    function send(obj) {
        if (!link || !ws || ws.readyState !== WS_OPEN)
            return false;
        for (const message of link.seal(JSON.stringify(obj)))
            ws.send(binaryMode ? message : toBase64(message));
        return true;
    }
    function sendPlain(obj) {
        if (ws && ws.readyState === WS_OPEN)
            ws.send(JSON.stringify(obj));
    }
    function stopTimers() {
        clearTimeout(reconnectTimer);
        clearTimeout(connectTimer);
        clearTimeout(heartbeatTimer);
    }
    function rejectPending(message) {
        for (const [, p] of pending)
            p.reject(new Error(message));
        pending.clear();
    }
    // Detach and close the current socket without triggering its handlers.
    function dropSocket() {
        const old = ws;
        ws = null;
        approved = false;
        binaryMode = false;
        pushMode = false;
        link = null;
        if (!old)
            return;
        old.onopen = null;
        old.onmessage = null;
        old.onclose = null;
        old.onerror = null;
        try {
            old.close();
        }
        catch { /* ignore */ }
    }
    function scheduleHeartbeat() {
        clearTimeout(heartbeatTimer);
        if (destroyed || suspended)
            return;
        if (pushMode) {
            // The host sends a `heartbeat` every few seconds; any frame proves the link. Silence means a
            // half-open socket: drop it and reconnect.
            heartbeatTimer = setTimeout(() => {
                if (!approved || destroyed || suspended)
                    return;
                if (Date.now() - lastFrameAt <= PUSH_SILENCE_MS) {
                    scheduleHeartbeat();
                    return;
                }
                dropSocket();
                rejectPending('connection lost');
                setPhase('closed');
                reconnectAttempts = 0;
                connect();
            }, HEARTBEAT_MS);
            return;
        }
        heartbeatTimer = setTimeout(async () => {
            if (!approved || destroyed || suspended)
                return;
            const gen = generation;
            const alive = await new Promise((resolve) => {
                const t = setTimeout(() => resolve(false), HEARTBEAT_TIMEOUT_MS);
                rawCmd('ping', {}).then(() => true, (e) => e?.remote === true).then((ok) => {
                    clearTimeout(t);
                    resolve(ok);
                });
            });
            if (gen !== generation || destroyed || suspended)
                return;
            if (alive) {
                scheduleHeartbeat();
                return;
            }
            // Half-open socket: drop it and reconnect straight away.
            dropSocket();
            rejectPending('connection lost');
            setPhase('closed');
            reconnectAttempts = 0;
            connect();
        }, HEARTBEAT_MS);
    }
    function scheduleReconnect() {
        if (destroyed || suspended || phase === 'denied')
            return;
        clearTimeout(reconnectTimer);
        // Back off while the PC stays unreachable (e.g. a known device that's
        // switched off) so idle auto-reconnects don't hammer the radio.
        const delay = Math.min(RECONNECT_MAX_DELAY_MS, RECONNECT_DELAY_MS * 2 ** reconnectAttempts);
        reconnectAttempts += 1;
        reconnectTimer = setTimeout(connect, delay);
    }
    async function connect({ resuming = false } = {}) {
        if (destroyed || suspended)
            return;
        stopTimers();
        dropSocket();
        const gen = ++generation;
        setPhase(resuming ? 'resuming' : 'connecting');
        let staticKey = null;
        let pairing = null;
        try {
            staticKey = await identity.getStaticKey();
            pairing = await identity.loadPairing(pairKey);
        }
        catch (error) {
            console.warn('NerveDeck link key unavailable', error);
        }
        const phoneId = await identity.getPhoneId().catch(() => null);
        if (destroyed || suspended || gen !== generation)
            return;
        if (!staticKey) {
            setPhase('closed');
            scheduleReconnect();
            return;
        }
        let sock;
        try {
            sock = new WS(currentUrl());
        }
        catch {
            nextUrl();
            setPhase('closed');
            scheduleReconnect();
            return;
        }
        ws = sock;
        // Binary frames (binary mode) arrive as ArrayBuffers.
        try {
            sock.binaryType = 'arraybuffer';
        }
        catch { /* a text-only socket */ }
        const current = () => gen === generation && ws === sock;
        const pattern = pairing?.pcKey ? 'IK' : 'XX';
        let handshake = null;
        let code = null;
        let learnedKey = pairing?.pcKey ?? null;
        connectTimer = setTimeout(() => {
            if (!current() || sock.readyState === WS_OPEN)
                return;
            dropSocket();
            nextUrl();
            setPhase('closed');
            scheduleReconnect();
        }, CONNECT_TIMEOUT_MS);
        sock.onopen = () => {
            if (!current())
                return;
            clearTimeout(connectTimer);
            try {
                handshake = createInitiator({
                    pattern, staticKey, randomBytes,
                    remoteStatic: pattern === 'IK' ? fromBase64(pairing.pcKey) : null,
                });
                sendPlain({ type: 'noise', v: 1, pattern, pc_id: expectedPc, msg: toBase64(handshake.writeMessage()) });
            }
            catch (error) {
                console.warn('NerveDeck handshake failed to start', error);
                dropSocket();
                setPhase('closed');
                scheduleReconnect();
            }
        };
        const refuse = (reason) => {
            dropSocket();
            lastDeny = reason;
            setPhase('denied', reason);
        };
        // Plain frames: the PC's Noise replies, or a refusal before the link exists.
        const onPlain = (msg) => {
            if (msg.type === 'denied') {
                if (msg.reason === 'other-pc') {
                    // Another PC took this address; ours may be on its next one (or moved: the
                    // connection hook looks for it after a few failures). Keep the pairing.
                    dropSocket();
                    nextUrl();
                    setPhase('closed', 'other-pc');
                    scheduleReconnect();
                    return;
                }
                if (msg.reason === 'pc-key-changed') {
                    refuse('pc-key-changed');
                    return;
                }
                refuse(OLD_PC_REASONS.has(msg.reason) ? 'update-pc' : (msg.reason || null));
                return;
            }
            if (msg.type !== 'noise' || !handshake)
                return;
            try {
                handshake.readMessage(fromBase64(msg.msg));
                if (!handshake.isDone())
                    sendPlain({ type: 'noise', msg: toBase64(handshake.writeMessage()) });
                const done = handshake.finish();
                link = done.transport;
                learnedKey = toBase64(done.remoteStatic);
                code = pattern === 'XX' ? pairingCode(done.handshakeHash) : null;
            }
            catch {
                // IK: the reply doesn't match the PC key we pinned.
                refuse(pattern === 'IK' ? 'pc-key-changed' : 'handshake-failed');
                return;
            }
            send({
                type: 'hello', label, phone_id: phoneId, pair: mayPair,
                ...(announce ? { protocol: PROTOCOL, ...(announce.layers || announce.deckView || announce.binary || announce.iconAtlas || announce.push ? {
                        caps: {
                            ...(announce.layers ? { layers: announce.layers } : {}),
                            ...(announce.deckView ? { deck_view: true } : {}),
                            ...(announce.binary ? { binary: true } : {}),
                            ...(announce.iconAtlas ? { icon_atlas: true } : {}),
                            ...(announce.push ? { push: true, have: announce.have?.() ?? [] } : {}),
                        },
                    } : {}) } : {}),
            });
        };
        sock.onmessage = (ev) => {
            if (!current())
                return;
            lastFrameAt = Date.now();
            let msg;
            if (!link) {
                try {
                    msg = JSON.parse(String(ev.data));
                }
                catch {
                    return;
                }
                onPlain(msg);
                return;
            }
            try {
                let frame;
                if (binaryMode) {
                    if (typeof ev.data === 'string')
                        throw new Error('a text frame on a binary link');
                    frame = link.openFrame(new Uint8Array(ev.data));
                }
                else {
                    const text = link.open(fromBase64(String(ev.data)));
                    frame = text == null ? null : { text };
                }
                if (frame == null)
                    return; // more chunks to come
                if ('bytes' in frame) {
                    const parsed = parseAssetFrame(frame.bytes);
                    if (!parsed)
                        return;
                    // An event comes with the images it names: they are in before the event is handled.
                    for (const a of parsed.assets) {
                        for (const cb of assetListeners) {
                            try {
                                cb(a.name, a.bytes, a.live);
                            }
                            catch { /* ignore */ }
                        }
                    }
                    if (parsed.event == null)
                        return;
                    msg = JSON.parse(parsed.event);
                }
                else {
                    msg = JSON.parse(frame.text);
                }
            }
            catch {
                // Tampered or garbled: this socket can't be trusted any more.
                dropSocket();
                setPhase('closed');
                scheduleReconnect();
                return;
            }
            if (msg.type === 'approval_pending') {
                setPhase('pending', { code: msg.code ?? code });
                return;
            }
            if (msg.type === 'approved') {
                identity.savePairing(pairKey, { pcKey: learnedKey, approved: true });
                identity.clearLegacyToken?.(pairKey);
                approved = true;
                mayPair = repairStaleToken;
                lastDeny = null;
                reconnectAttempts = 0;
                // Before the phase: whoever reacts to `approved` already sees what it may use.
                setFeatures(msg.features);
                session = typeof msg.protocol === 'number' ? { protocol: msg.protocol, layers: Array.isArray(msg.layers) ? msg.layers : [] } : null;
                // `approved` is the last text frame when the PC runs the link in binary mode.
                binaryMode = msg.binary === true && !!announce?.binary;
                pushMode = binaryMode && msg.push === true && !!announce?.push;
                setPhase('approved');
                lastFrameAt = Date.now();
                scheduleHeartbeat();
                return;
            }
            if (msg.type === 'denied') {
                if (msg.reason === 'not-approved') {
                    // A background reconnect to a PC that no longer knows this phone (removed on
                    // the PC): not a user decision to surface; tapping the PC pairs again.
                    refuse('stale-token');
                    return;
                }
                refuse(msg.reason || null);
                return;
            }
            if (msg.id != null && (msg.ok === true || msg.ok === false)) {
                const p = pending.get(msg.id);
                if (p) {
                    pending.delete(msg.id);
                    if (msg.ok)
                        p.resolve(msg.result);
                    else {
                        const err = new Error(msg.error || 'command failed');
                        err.remote = true; // the PC answered: the link itself is fine
                        p.reject(err);
                    }
                }
                return;
            }
            if (msg.event === 'permissions')
                setFeatures(msg.payload);
            if (msg.event) {
                const set = eventListeners.get(msg.event);
                if (set)
                    for (const cb of set) {
                        try {
                            cb({ payload: msg.payload });
                        }
                        catch { /* ignore */ }
                    }
            }
        };
        sock.onclose = () => {
            if (!current())
                return;
            ws = null;
            if (!approved)
                nextUrl();
            approved = false;
            clearTimeout(connectTimer);
            clearTimeout(heartbeatTimer);
            rejectPending('connection closed');
            if (phase !== 'denied' && !destroyed)
                setPhase('closed');
            scheduleReconnect();
        };
        sock.onerror = () => {
            if (!current())
                return;
            try {
                sock.close();
            }
            catch { /* ignore */ }
        };
    }
    /**
     * Try again after a deny, allowed to ask the PC for approval. After `pc-key-changed`
     * the old pin is dropped first, so this pairs from scratch (with a code): only call it
     * once the user chose to trust the PC again.
     */
    async function retry() {
        if (lastDeny === 'pc-key-changed')
            await identity.clearPairing(pairKey);
        lastDeny = null;
        mayPair = true;
        reconnectAttempts = 0;
        connect();
    }
    /** Background: close the socket and stop retrying until `resume()`. */
    function suspend() {
        if (destroyed || suspended)
            return;
        suspended = true;
        generation += 1;
        stopTimers();
        dropSocket();
        rejectPending('suspended');
        if (phase !== 'denied')
            setPhase('suspended');
    }
    /** Foreground again: reconnect at once (no backoff). */
    function resume() {
        if (destroyed || !suspended)
            return;
        suspended = false;
        if (phase === 'denied')
            return;
        reconnectAttempts = 0;
        connect({ resuming: true });
    }
    /** The network came back: skip whatever backoff wait is pending. */
    function reconnectNow() {
        if (destroyed || suspended || phase === 'denied')
            return;
        if (phase === 'approved' || phase === 'pending')
            return;
        reconnectAttempts = 0;
        connect();
    }
    /** Tear the connection down for good — call when leaving the remote. */
    function close() {
        destroyed = true;
        generation += 1;
        stopTimers();
        rejectPending('closed');
        dropSocket();
    }
    function rawCmd(name, params) {
        return new Promise((resolve, reject) => {
            if (!ws || ws.readyState !== WS_OPEN) {
                reject(new Error('not connected'));
                return;
            }
            const id = String(reqSeq++);
            pending.set(id, { resolve, reject });
            if (!send({ id, cmd: name, params })) {
                pending.delete(id);
                reject(new Error('not connected'));
            }
        });
    }
    function cmd(name, params = {}) {
        return new Promise((resolve, reject) => {
            if (!ws || ws.readyState !== WS_OPEN || !approved) {
                reject(new Error('not connected'));
                return;
            }
            const id = String(reqSeq++);
            pending.set(id, { resolve, reject });
            send({ id, cmd: name, params });
        });
    }
    /** Control mode: send one input frame, no reply. False when it couldn't go out. */
    function sendInput(frame) {
        if (!approved)
            return false;
        return send(frame);
    }
    /**
     * Every image the PC sends (binary mode), as it arrives: with the event that names it, or before
     * the answer that needs it. `bytes` is only valid during the call (copy it to keep it). Returns
     * an unsubscribe.
     */
    function onAsset(cb) {
        assetListeners.add(cb);
        return () => assetListeners.delete(cb);
    }
    /** Is the current link in binary mode (the PC agreed to `announce.binary`)? */
    function isBinary() { return approved && binaryMode; }
    /** Is the current link in push mode (the host tells this client everything; it asks nothing)? */
    function isPush() { return approved && pushMode; }
    /** Register an event handler; returns an unlisten function. */
    function listen(event, cb) {
        let set = eventListeners.get(event);
        if (!set) {
            set = new Set();
            eventListeners.set(event, set);
        }
        const own = set;
        own.add(cb);
        return () => own.delete(cb);
    }
    // The commands as functions (api.ts); the heartbeat and everything else go through `cmd`.
    const api = createApi(cmd);
    connect();
    /** What the PC granted a client that announced itself (`null` for one that did not). */
    function getSession() { return session; }
    /** The address in use (or being tried). */
    function getUrl() { return currentUrl(); }
    /**
     * New addresses (newest first) / token key / PC id, e.g. the PC was found on a new
     * address or its key changed. A working socket stays; the next attempt uses them.
     */
    function setTarget({ urls: nextUrls, deviceKey: nextKey, pcId: nextPc } = {}) {
        if (nextUrls?.length) {
            const now = currentUrl();
            urls = [...nextUrls];
            // Keep a working address; a failing one starts over at the newest.
            const at = approved ? urls.indexOf(now) : -1;
            urlIndex = at >= 0 ? at : 0;
        }
        if (nextKey)
            pairKey = nextKey;
        if (nextPc)
            expectedPc = nextPc;
    }
    return {
        api, call: cmd, listen, isBinary, isPush, onAsset, onPhase, getPhase, retry, close, suspend, resume, reconnectNow, sendInput,
        getUrl, setTarget, getFeatures, onFeatures, getSession,
    };
}
