/**
 * 還在等的那一行（`components/flow/WaitLine.tsx`）什麼時候出現、什麼時候多說一句。
 * When the line about something still running (`components/flow/WaitLine.tsx`) appears, and when it says more.
 */

/** 這麼快就好的不顯示，免得閃一下。/ Anything done sooner shows nothing: no flicker. */
export const SHOW_AFTER = 1000;
/** 等這麼久才說為什麼會久、可以怎麼辦。/ After this long it also says why it can take a while and what to do. */
export const HINT_AFTER = 8000;

export type WaitStage = "none" | "line" | "hint";

export function waitStage(since: number, now: number): WaitStage {
    const waited = now - since;
    return waited < SHOW_AFTER ? "none" : waited < HINT_AFTER ? "line" : "hint";
}
