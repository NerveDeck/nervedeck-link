export declare const PROTOCOL = 1;
export declare const PROTOCOL_MIN = 1;
export type { Layer } from './types.ts';
export type Feature = 'deck' | 'mouse' | 'keyboard' | 'gamepad' | 'presenter';
export declare const COMMANDS: readonly [{
    readonly feature: null;
    readonly layer: "session";
    readonly name: "ping";
}, {
    readonly feature: null;
    readonly layer: "session";
    readonly name: "set_device_info";
}, {
    readonly feature: "deck";
    readonly layer: "deck";
    readonly name: "clear_error";
}, {
    readonly feature: "deck";
    readonly layer: "deck";
    readonly name: "report_instance_error";
}, {
    readonly feature: "deck";
    readonly layer: "deck";
    readonly name: "deck_view_open";
}, {
    readonly feature: "deck";
    readonly layer: "deck";
    readonly name: "deck_view_intent";
}];
export declare const EVENTS: readonly [{
    readonly bus: false;
    readonly feature: "deck";
    readonly layer: "deck";
    readonly name: "deck-view";
}, {
    readonly bus: false;
    readonly feature: "deck";
    readonly layer: "deck";
    readonly name: "deck-tiles";
}, {
    readonly bus: false;
    readonly feature: null;
    readonly layer: "session";
    readonly name: "permissions";
}, {
    readonly bus: false;
    readonly feature: null;
    readonly layer: "theme";
    readonly name: "theme";
}, {
    readonly bus: false;
    readonly feature: null;
    readonly layer: "theme";
    readonly name: "power-info";
}, {
    readonly bus: false;
    readonly feature: null;
    readonly layer: "session";
    readonly name: "host-info";
}, {
    readonly bus: false;
    readonly feature: null;
    readonly layer: "session";
    readonly name: "heartbeat";
}];
export type CommandName = "ping" | "set_device_info" | "clear_error" | "report_instance_error" | "deck_view_open" | "deck_view_intent";
export type EventName = "deck-view" | "deck-tiles" | "permissions" | "theme" | "power-info" | "host-info" | "heartbeat";
