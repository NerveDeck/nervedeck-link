/**
 * The commands a device calls, as functions. Names and params are the wire's (snake_case);
 * the table of which command exists, its layer and its mode gate is generated from the Rust
 * protocol (`generated/tables.ts`), and a test fails if this file and that table drift apart.
 */
import type { CommandName } from './generated/tables.ts';
export type Call = (name: CommandName, params?: Record<string, unknown>) => Promise<any>;
export declare function createApi(cmd: Call): {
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
export type Api = ReturnType<typeof createApi>;
