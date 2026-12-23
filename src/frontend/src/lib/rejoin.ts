/**
 * 重新加入這條通道：票的階段 → 四個步驟與「舊服務 / 新服務」兩條線現在的樣子。純函式。
 * 重新加入跟新加入不同：通道與安裝代號都在，裝置上做的是「換掉服務」，所以畫成兩條線，不是一台新機器撥進來。
 * Rejoining a tunnel: the ticket's phase → the four steps and the old / new service lanes. Pure. Unlike a new join,
 * the tunnel and install id exist; what happens on the device is a service being replaced, hence two lanes.
 */
import type { SpotState } from "@/lib/flow";
import type { JoinKind, JoinPhase } from "@/lib/joinScript";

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
export function rejoinProgress(t: { phase: JoinPhase; detail: string | null; tunnel_id?: number | null; run?: RejoinRun | null }, online: boolean, expired: boolean): RejoinProgress {
    // Telepy 代跑、腳本在註冊之前就失敗了（票被標成失敗，但從沒登記到通道）：裝置上什麼都沒換，舊服務照樣帶著通道。
    // Run by Telepy and the script failed before it registered (the ticket is failed but never reached the tunnel):
    // nothing changed on the device and the old service still carries the tunnel.
    if (runOver(t.run) && !t.tunnel_id) {
        return { steps: { run: "failed", match: "waiting", swap: "waiting", verify: "waiting" }, old: online ? "ok" : "waiting", fresh: "waiting", carrying: online ? "old" : "none", refused: null };
    }
    const refused = t.phase === "waiting" && t.detail && !expired ? t.detail : null;
    const settle = (steps: Record<RejoinStep, SpotState>): Record<RejoinStep, SpotState> =>
        expired ? (Object.fromEntries(Object.entries(steps).map(([k, v]) => [k, v === "active" ? "waiting" : v])) as Record<RejoinStep, SpotState>) : steps;
    switch (t.phase) {
        case "registered":
            // 代跑的腳本在登記之後失敗、已經結束：沒有東西在換了，舊的還帶著通道（新的晚點真的連上，階段會往前走）。
            // The script Telepy ran failed after it registered and is over: nothing is being replaced any more and the old
            // service still carries the tunnel (should the new one connect late, the phase moves on).
            // 結果不明（逾時、伺服器重啟）不算：腳本可能還在做。/ Not for an unknown outcome (timed out, the server restarted):
            // the script may still be at it.
            if (t.run?.state === "failed") {
                return { steps: { run: "ok", match: "ok", swap: "failed", verify: "waiting" }, old: online ? "ok" : "waiting", fresh: "waiting", carrying: online ? "old" : "none", refused: null };
            }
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

/**
 * Telepy 在裝置上代跑的重新加入（`POST …/rejoin/run`，`telepy rejoin --now`）：票上的 `run`。
 * The rejoin Telepy runs on the device (`POST …/rejoin/run`, `telepy rejoin --now`): the ticket's `run`.
 */
export interface RejoinRun {
    state: "starting" | "running" | "finished" | "failed" | "unknown";
    account: string;
    level: "system" | "user";
    code: string | null;
    log_tail: string | null;
    cleanup: "pending" | "done" | "left";
}

/** 啟動有沒有成功看不出來：Telepy 還在跟，不算結束。/ The launch was not seen: Telepy still follows it, not the end. */
const UNSEEN = "launch_unknown";

/** 代跑收尾了沒有（Telepy 不會再改它）。純函式。/ Whether a run settled (Telepy changes it no more). Pure. */
export function runSettled(run: RejoinRun | null | undefined): boolean {
    if (!run) return true;
    return run.state !== "starting" && run.state !== "running" && run.code !== UNSEEN;
}

/** 代跑沒有成功地結束了：失敗，或看不出結果（不是「還沒看到開始」）。純函式。/ The run is over without success. Pure. */
export function runOver(run: RejoinRun | null | undefined): boolean {
    if (!run) return false;
    return run.state === "failed" || (run.state === "unknown" && run.code !== UNSEEN);
}

/** 代跑那一行說什麼（翻譯鍵與參數）。純函式。/ What the run's status line says (key and values). Pure. */
export function runStatus(run: RejoinRun, phase?: JoinPhase): { key: string; vars?: Record<string, string>; tone: "info" | "tip" | "warning" | "danger" } {
    if (run.state === "finished") return { key: "join.rejoin.run.finished", tone: "tip" };
    // 驗證過了（設定也套用了），只是腳本最後回報有錯：不說「什麼都沒改」。/ Verified (settings applied), only the
    // script reported an error at the end: never "nothing changed".
    if (phase === "verified" && run.state === "failed") return { key: "join.rejoin.run.verifiedWithError", tone: "warning" };
    if (run.code === UNSEEN) return { key: "join.rejoin.run.unseen", tone: "info" };
    if (run.state === "starting" || run.state === "running") {
        return { key: run.level === "system" ? "join.rejoin.run.runningSystem" : "join.rejoin.run.runningUser", vars: { account: run.account }, tone: "info" };
    }
    const known = ["install_failed", "not_verified", "secure_http_unavailable", "launch_failed", "timeout", "restarted"];
    const code = run.code && known.includes(run.code) ? run.code : "other";
    return { key: `join.rejoin.run.code.${code}`, tone: run.state === "failed" ? "danger" : "warning" };
}

type Said = { service?: Exclude<JoinKind, "posix"> | null } | null | undefined;

/** 重新加入給哪一種指令：自己選的 → 票說的（產生指令那一刻的）→ 票還沒來時裝置安裝的檢視說的。「哪一種」只有伺服器回答
 * （`rejoin_service`），網頁不自己從裝置資訊推。純函式。
 * Which kind of command a rejoin shows: the person's own pick → what the ticket says (as of when the command was made) →
 * before a ticket, what the device-install view says. Only the server answers "which kind" (`rejoin_service`); the
 * page never works it out from the device facts. Pure. */
export function rejoinKind(picked: JoinKind | null, ticket: Said, view: Said): JoinKind {
    return picked ?? (ticket ? ticket.service : view?.service) ?? "posix";
}

/** 這台裝置能不能讓 Telepy 代跑（只看網頁知道的：在線、上次盤點的系統、是不是容器、Windows 上是不是只在登入時啟動）；其他規則伺服器判斷。純函式。
 * Whether Telepy can run the rejoin on this device, from what the page knows (online, the last survey's system, whether it is a container, whether a Windows install starts at sign-in only); the
 * server decides the rest. Pure. */
export function runAvailability(online: boolean, accounts: { os: string | null; platform: "posix" | "windows" | null }[], container = false, windowsSignIn = false): "ok" | "offline" | "platform" | "container" | "windowsSignIn" {
    if (!online) return "offline";
    // 跟伺服器同一個先後：先說是容器。/ The server's order: a container is said first.
    if (container) return "container";
    if (windowsSignIn) return "windowsSignIn";
    const known = accounts.filter((a) => a.os || a.platform);
    if (known.length > 0 && known.every((a) => a.platform === "windows")) return "ok";
    if (known.some((a) => a.platform === "windows" || (a.os !== null && a.os !== "Linux"))) return "platform";
    return "ok";
}
