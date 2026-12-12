/**
 * 遠端桌面在觸控裝置上的「補充鍵列」（純函式）：手機的原生鍵盤沒有 Esc、Tab、Ctrl、Alt、方向鍵、F 鍵，
 * 所以鍵盤開著時在它上方補一排。這裡是鍵的清單、各自的 X11 keysym（guacd 用；RustDesk 用 DOM 的 `code`，
 * 就是這裡的 id），以及修飾鍵的三態：點一下 = 只套用在下一個鍵（armed），很快再點一下 = 鎖住（locked），再點 = 放開。
 * The extra keys row for the remote desktop on touch devices (pure): a phone's own keyboard has no Esc, Tab, Ctrl,
 * Alt, arrows or F keys, so a row above it adds them. This holds the key list, each key's X11 keysym (for guacd;
 * RustDesk takes the DOM `code`, which is the id here) and the modifiers' three states: one tap applies to the next
 * key only (armed), a quick second tap locks it, another tap lets go.
 */

export type ModKey = "ControlLeft" | "AltLeft" | "ShiftLeft" | "MetaLeft";
export type ModState = "off" | "armed" | "locked";
export type Mods = Record<ModKey, ModState>;

export const MOD_KEYS: readonly ModKey[] = ["ControlLeft", "AltLeft", "ShiftLeft", "MetaLeft"];
export const MODS_OFF: Mods = { ControlLeft: "off", AltLeft: "off", ShiftLeft: "off", MetaLeft: "off" };

/** 第二下要在這麼短的時間內才算鎖住。/ A second tap this soon locks the modifier. */
export const LOCK_TAP_MS = 350;

/** 一般鍵（id = DOM `code`）。/ The plain keys (id = the DOM `code`). */
export const PLAIN_KEYS = ["Escape", "Tab", "ArrowLeft", "ArrowDown", "ArrowUp", "ArrowRight", "Home", "End", "PageUp", "PageDown", "Delete", "Insert"] as const;
export const FN_KEYS = ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"] as const;
export type PlainKey = (typeof PLAIN_KEYS)[number] | (typeof FN_KEYS)[number];
export type DesktopKey = PlainKey | ModKey;

const KEYSYM: Record<DesktopKey, number> = {
    Escape: 0xff1b, Tab: 0xff09, ArrowLeft: 0xff51, ArrowUp: 0xff52, ArrowRight: 0xff53, ArrowDown: 0xff54,
    Home: 0xff50, End: 0xff57, PageUp: 0xff55, PageDown: 0xff56, Delete: 0xffff, Insert: 0xff63,
    F1: 0xffbe, F2: 0xffbf, F3: 0xffc0, F4: 0xffc1, F5: 0xffc2, F6: 0xffc3, F7: 0xffc4, F8: 0xffc5, F9: 0xffc6, F10: 0xffc7, F11: 0xffc8, F12: 0xffc9,
    ControlLeft: 0xffe3, AltLeft: 0xffe9, ShiftLeft: 0xffe1, MetaLeft: 0xffe7,
};

/** 鍵的 X11 keysym（guacd）。/ A key's X11 keysym (guacd). */
export function keysymOf(key: DesktopKey): number {
    return KEYSYM[key];
}

/** Windows 鍵在 X11 是 Super，不是 Meta（⌘ 在 macOS 的 VNC / RDP 則是 Meta）。/ The Windows key is Super in X11; ⌘ is Meta. */
export const KEYSYM_SUPER = 0xffeb;

export function isMod(key: DesktopKey): key is ModKey {
    return (MOD_KEYS as readonly string[]).includes(key);
}

/**
 * 點了一個修飾鍵：off → armed；armed 很快再點 → locked、慢了 → off；locked → off。
 * 回傳新狀態，以及遠端那邊要「按下」還是「放開」這個鍵（null = 不變）。
 * A modifier was tapped. Returns the new state and whether the remote key goes down, up or stays (null).
 */
export function tapMod(mods: Mods, key: ModKey, sinceLastTapMs: number): { mods: Mods; send: "down" | "up" | null } {
    const cur = mods[key];
    const next: ModState = cur === "off" ? "armed" : cur === "armed" && sinceLastTapMs < LOCK_TAP_MS ? "locked" : "off";
    return { mods: { ...mods, [key]: next }, send: cur === "off" ? "down" : next === "off" ? "up" : null };
}

/** 打了一個一般鍵之後：armed 的修飾鍵放開（回傳要放開哪些），locked 的留著。/ After a plain key: armed modifiers let go, locked ones stay. */
export function afterKey(mods: Mods): { mods: Mods; release: ModKey[] } {
    const release = MOD_KEYS.filter((k) => mods[k] === "armed");
    if (!release.length) return { mods, release };
    const next = { ...mods };
    for (const k of release) next[k] = "off";
    return { mods: next, release };
}

/** 還按著的修飾鍵（收起鍵盤、斷線時全部放開）。/ The modifiers still held (all released when the keyboard closes). */
export function heldMods(mods: Mods): ModKey[] {
    return MOD_KEYS.filter((k) => mods[k] !== "off");
}

/** RustDesk 的修飾旗標。/ RustDesk's modifier flags. */
export function modFlags(mods: Mods): { ctrlKey: boolean; altKey: boolean; shiftKey: boolean; metaKey: boolean } {
    return { ctrlKey: mods.ControlLeft !== "off", altKey: mods.AltLeft !== "off", shiftKey: mods.ShiftLeft !== "off", metaKey: mods.MetaLeft !== "off" };
}
