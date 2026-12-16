/** `api.*` — English: the source of truth for these keys. 英文，這些 key 的唯一來源。 */
export const api = {
    // ── API 錯誤 / API errors (lib/api.ts, lib/formatApiError.ts) ──
    "api.requestFailed": "Request failed.",
    "api.serverUnavailable": "Server unavailable ({status}). The backend may be starting up — please try again in a moment.",
    "api.serverError": "Server error ({status}). Please try again shortly.",
    "api.cannotReach": "Cannot reach the server. Please check your network connection.",
    "api.cutNoResult": "The connection to Telepy was cut before the answer came, and no result arrived afterwards. Reload the page to see where it stands.",
    "api.unexpectedError": "An unexpected error occurred.",
} as const;
