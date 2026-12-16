import type { api as source } from "../en/api.ts";

export const api: Record<keyof typeof source, string> = {
    // ── API 錯誤 / API errors ──────────────────────────────────────
    "api.requestFailed": "請求失敗。",
    "api.serverUnavailable": "伺服器暫時無法使用（{status}）。後端可能正在啟動中，請稍後再試。",
    "api.serverError": "伺服器錯誤（{status}），請稍後再試。",
    "api.cannotReach": "無法連線到伺服器，請檢查你的網路連線。",
    "api.cutNoResult": "回應來之前連線就被切斷了，之後也沒收到結果。請重新整理頁面，看看現在的狀態。",
    "api.unexpectedError": "發生未預期的錯誤。",
};
