"use client";

/**
 * WebSocket 共用基礎：連線來源、重連退避、關閉碼。/ Shared WebSocket primitives: origin, backoff, close codes.
 * 放在獨立模組避免 websocket.ts 與 reconnectingSocket.ts 互相 import 造成循環相依。
 * Kept in a standalone module so websocket.ts and reconnectingSocket.ts don't import each other (no cycle).
 */

export function getWsOrigin(): string {
    if (typeof window === "undefined") {
        return "ws://localhost:8787";
    }
    // In dev, NEXT_PUBLIC_WS_HOST is set to e.g. "localhost:8787"
    // In prod, WS goes through Traefik on the same origin
    const wsHost = process.env.NEXT_PUBLIC_WS_HOST;
    const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
    if (wsHost) {
        return `${protocol}//${wsHost}`;
    }
    return `${protocol}//${window.location.host}`;
}

// 重連策略：指數退避 + full jitter（天花板 30s）；連線穩定存活後才歸零退避計數。
// Reconnect strategy: exponential backoff + full jitter (30s ceiling); reset the counter only after a stable open.
export const BASE_RECONNECT_DELAY_MS = 1000;
export const MAX_RECONNECT_DELAY_MS = 30000;
export const STABLE_CONNECTION_MS = 10000;
// 認證/權限類關閉碼（見 consumers.py），重連也不會成功，直接停止。
// Auth/permission close codes (see consumers.py); retrying won't help, so stop.
// 4009 = 有人從即時 session 頁結束了它，不要自己連回去。/ 4009 = ended from the live sessions page; don't reconnect.
// 4010 = 這個瀏覽器的登入被登出了（別的裝置、管理員）；原因在 close reason。/ 4010 = this browser was signed out; reason = why.
export const SIGNED_OUT_CLOSE_CODE = 4010;
// 4012 = 管理員替這個人關掉了這個功能（close reason = 功能 id）。/ 4012 = the feature is turned off for this person.
export const FEATURE_DISABLED_CLOSE_CODE = 4012;
// 4017 = 區網主機的檔案 session 已經關了，要從網路頁重新打開。/ 4017 = the LAN host's file session ended; open it again.
export const LAN_FILES_GONE_CLOSE_CODE = 4017;
// 4018 = 區網跳板用 Telepy 的金鑰登入一個不允許給這個人的帳號。/ 4018 = Telepy's key for a LAN login not allowed to this person.
export const LAN_KEY_NOT_ALLOWED_CLOSE_CODE = 4018;
// 4019 = 裝置連著，卻沒在期限內回答開 session 的請求（不是離線）；可以重試，下一次會換新連線。
// 4019 = the device is connected but did not answer the session open in time (not offline); a retry uses a new connection.
export const DEVICE_NOT_ANSWERING_CLOSE_CODE = 4019;
// 4023 = 區網終端機：裝置連不到那台主機（名稱解析不了、被拒、連不上），通道本身沒事。
// 4023 = LAN terminal: the device could not reach the host (name, refusal, connect); the tunnel itself is fine.
export const LAN_UNREACHABLE_CLOSE_CODE = 4023;
export const NON_RETRYABLE_CLOSE_CODES = new Set([4000, 4001, 4002, 4003, 4004, 4006, 4009, SIGNED_OUT_CLOSE_CODE, FEATURE_DISABLED_CLOSE_CODE, LAN_FILES_GONE_CLOSE_CODE, LAN_KEY_NOT_ALLOWED_CLOSE_CODE]);

/**
 * 一次關閉之後下一次用第幾次的退避：只有「就緒」（後端說它準備好了；沒有就緒訊號的 socket = 連上）之後撐過
 * STABLE_CONNECTION_MS 才從頭算，否則加一。檔案管理要等裝置開好 SFTP 才算就緒：裝置連著卻不回答時（4019），socket
 * 每次都連得上，卻不該每次都從第一次的退避重來。
 * The backoff attempt after a close: start over only after being ready (the backend said so; for sockets without a
 * ready signal, open) for STABLE_CONNECTION_MS, else one more. The file manager is ready once the device opened
 * SFTP: a device that never answers (4019) lets every socket open, which must not reset the backoff each time.
 */
export function attemptAfterClose(attempt: number, readyAt: number | null, closedAt: number): number {
    return readyAt !== null && closedAt - readyAt >= STABLE_CONNECTION_MS ? 0 : attempt + 1;
}

/** 每隔多久送一次心跳。/ How often a ping is sent. */
export const HEARTBEAT_INTERVAL_MS = 25000;

/**
 * pong 多久沒到就當這條連線斷了。很大的回答（好幾萬個檔案的資料夾，網路又慢）要整個傳完才輪得到 pong，所以有回答在等的時候
 * 給久一點（比伺服器送一則訊息的上限 30 秒久）：不然每次都在快傳完的時候斷線、重連、再要一次，永遠拿不到。
 * How long a pong may take before the connection is taken for dead. A very big answer (a folder with tens of thousands of
 * files, over a slow link) has to arrive whole before the pong's turn comes, so while an answer is awaited it gets longer
 * (longer than the 30 s the server gives one message): otherwise the connection is dropped just before the answer is there
 * and asks again, for ever.
 */
export function pongWithin(answerAwaited: boolean): number {
    return answerAwaited ? 60000 : 10000;
}

/** full-jitter 指數退避：delay ∈ [0, min(ceiling, base * 2^attempt)] */
export function backoffDelay(attempt: number): number {
    const capped = Math.min(MAX_RECONNECT_DELAY_MS, BASE_RECONNECT_DELAY_MS * 2 ** attempt);
    return Math.random() * capped;
}
