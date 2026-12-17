/**
 * 重新加入這條通道：票的階段 → 四個步驟與「舊服務 / 新服務」兩條線現在的樣子。純函式。
 * 重新加入跟新加入不同：通道與安裝代號都在，裝置上做的是「換掉服務」，所以畫成兩條線，不是一台新機器撥進來。
 * Rejoining a tunnel: the ticket's phase → the four steps and the old / new service lanes. Pure. Unlike a new join,
 * the tunnel and install id exist; what happens on the device is a service being replaced, hence two lanes.
 */
import type { SpotState } from "@/lib/flow";
import type { JoinPhase } from "@/lib/joinScript";

export const REJOIN_STEPS = ["run", "match", "swap", "verify"] as const;
export type RejoinStep = (typeof REJOIN_STEPS)[number];

export interface RejoinProgress {
    steps: Record<RejoinStep, SpotState>;
    /** 舊服務：帶著通道 → 換掉中 → 已換掉（重新加入時離線 = waiting）。/ The old service lane. */
    old: SpotState;
    /** 新服務：還沒 → 換上中 → 帶著通道。/ The new service lane. */
    fresh: SpotState;
    carrying: "old" | "new" | "none";
    /** 裝置那邊被拒的原因（票還能用）。/ Why the device was refused (the command still works). */
    refused: string | null;
}

/**
 * `online`：通道現在在不在線（即時的，不是產生指令那一刻的）：圖上誰帶著通道照它畫，步驟照票的階段（已經做到的不會退回）。
 * `expired`：指令過期了（還沒用，或卡在半路、伺服器重開過）：進行中的步驟不再轉圈，也不再說「指令還能用」。
 * `online`: whether the tunnel is online now (live, not at the moment the command was made): the lanes follow it,
 * the steps follow the ticket's phase (milestones reached stay reached). `expired`: the command is gone (unused, or
 * stuck halfway, or the server restarted): no step keeps spinning and nothing says the command still works.
 */
export function rejoinProgress(t: { phase: JoinPhase; detail: string | null }, online: boolean, expired: boolean): RejoinProgress {
    const refused = t.phase === "waiting" && t.detail && !expired ? t.detail : null;
    const settle = (steps: Record<RejoinStep, SpotState>): Record<RejoinStep, SpotState> =>
        expired ? (Object.fromEntries(Object.entries(steps).map(([k, v]) => [k, v === "active" ? "waiting" : v])) as Record<RejoinStep, SpotState>) : steps;
    switch (t.phase) {
        case "registered":
            return { steps: settle({ run: "ok", match: "ok", swap: "active", verify: "waiting" }), old: online ? (expired ? "ok" : "active") : "waiting", fresh: expired ? "waiting" : "active", carrying: online ? "old" : "none", refused: null };
        case "connected":
        case "verified":
        case "failed": {
            const steps: Record<RejoinStep, SpotState> =
                t.phase === "verified" ? { run: "ok", match: "ok", swap: "ok", verify: "ok" } : t.phase === "failed" ? { run: "ok", match: "ok", swap: "ok", verify: "failed" } : { run: "ok", match: "ok", swap: "ok", verify: "active" };
            // 舊服務已經換掉；新服務帶著通道，除非通道現在不在線。/ The old service is replaced; the new one carries
            // the tunnel unless the tunnel is offline now.
            return { steps: settle(steps), old: "waiting", fresh: online ? "ok" : "waiting", carrying: online ? "new" : "none", refused: null };
        }
        default:
            return {
                steps: { run: refused ? "ok" : expired ? "waiting" : "active", match: refused ? "failed" : "waiting", swap: "waiting", verify: "waiting" },
                old: online ? "ok" : "waiting",
                fresh: "waiting",
                carrying: online ? "old" : "none",
                refused,
            };
    }
}

/** 伺服器的拒絕原因裡認得出的那種（金鑰不是這條通道的）。/ The refusal the page can say in its own words. */
export function isKeyMismatch(detail: string | null): boolean {
    return !!detail && detail.includes("is not the key of");
}
