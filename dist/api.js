export function createApi(cmd) {
    return {
        // What this client DOES, never what it asks for: it is told everything else (events, see
        // `link.ts`). The protocol has no command that reads anything from the host.
        clearError: (instanceId) => cmd('clear_error', { instance_id: instanceId }),
        reportInstanceError: (instanceId, message) => cmd('report_instance_error', { instance_id: instanceId, message }),
        // Attach to the host's deck for a `cols` x `rows` grid (1..8 each); the answer is its first view
        // `{ rev, profiles, profile, index, locked, page, folder, back, cols, rows, tiles }`, then the host
        // pushes `deck-view` (a whole view) and `deck-tiles` (`{ rev, base, tiles }`: the tiles that
        // changed since view `base`). `tint` / `cardTint` (`#rrggbb`): the ink the host draws vectors in
        // for the tiles' and the profile cards' icons; a theme change sends the intent `set_tint`.
        deckViewOpen: ({ cols, rows, tint, cardTint }) => cmd('deck_view_open', { cols, rows, ...(tint ? { tint } : {}), ...(cardTint ? { card_tint: cardTint } : {}) }),
        // What the user did on the deck: `press` / `hold_start` / `hold_end` (a `tile` id),
        // `slider_set` (`tile`, `value`), `back`, `swipe` (`dir`: -1 = finger moved right, 1 = left),
        // `select_profile` (`profile`), `lock`, `unlock`, `set_size` (`cols`, `rows`), `set_tint`.
        // Answers `{ view, refused? }`; `refused` = `{ reason: 'locked', tile? }` when not allowed now.
        deckViewIntent: (intent, params = {}) => cmd('deck_view_intent', { ...params, intent }),
        // The overlay button of Mouse mode: 'toggle' | 'down' | 'up' | 'close' (global overlay).
        remoteOverlay: (verb) => cmd('remote_overlay', { verb }),
        // The user tapped Retry in a control mode: the host looks again and pushes `control-status`
        // (nothing comes back here).
        controlRecheck: () => cmd('control_recheck'),
        // What this device is, for the PC's Devices screen: its screen in dp (`width` x `height`, portrait
        // or landscape as held now) and its pixel density. Told to the host, nothing comes back.
        setDeviceInfo: (info) => cmd('set_device_info', info),
        // Liveness for a client that is not in push mode (a push client watches the host's `heartbeat`).
        ping: () => cmd('ping'),
    };
}
