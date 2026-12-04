/**
 * 裝置代理的兩個上限（網站設定 → 裝置代理的圖）：一個憑證同時經幾條通道（`proxy_max_sessions`，每條通道 + 裝置帳號是一個
 * session）× 每個 session 同時幾條連線（`proxy_max_connections`）。值沒有或不合理時用後端的預設（8 / 128）。
 * The device proxy's two limits (the diagram on Site settings → Device proxy): tunnels at once per credential
 * (`proxy_max_sessions`, one session per tunnel and device account) × connections at once in each session
 * (`proxy_max_connections`). Missing or unusable values fall back to the backend defaults (8 / 128).
 */

export const DEFAULT_PROXY_SESSIONS = 8;
export const DEFAULT_PROXY_CONNECTIONS = 128;
/** 圖上最多畫幾條範例通道、每條最多畫幾格連線。/ How many example tunnels and connection cells the diagram draws at most. */
export const EXAMPLE_TUNNELS = 2;
export const MAX_CELLS = 12;

export interface ProxyLimits {
    enabled: boolean;
    sessions: number;
    connections: number;
    /** 一個憑證同時最多幾條連線。/ Connections one credential may hold at once. */
    total: number;
}

function positive(v: unknown, fallback: number): number {
    const n = typeof v === "number" ? v : typeof v === "string" ? Number(v) : NaN;
    return Number.isFinite(n) && n >= 1 ? Math.floor(n) : fallback;
}

export function proxyLimits(values: Record<string, unknown>): ProxyLimits {
    const sessions = positive(values.proxy_max_sessions, DEFAULT_PROXY_SESSIONS);
    const connections = positive(values.proxy_max_connections, DEFAULT_PROXY_CONNECTIONS);
    return { enabled: values.proxy_enabled !== false, sessions, connections, total: sessions * connections };
}

/** 圖上的範例通道（A、B…），不超過上限。/ The example tunnels the diagram shows (A, B…), never more than the limit. */
export function exampleTunnels(sessions: number): string[] {
    return Array.from({ length: Math.max(1, Math.min(sessions, EXAMPLE_TUNNELS)) }, (_, i) => String.fromCharCode(65 + i));
}

/** 一條通道畫幾格連線，以及後面要不要加「…」。/ How many connection cells to draw, and whether "…" follows. */
export function connectionCells(connections: number): { cells: number; more: boolean } {
    return { cells: Math.max(1, Math.min(connections, MAX_CELLS)), more: connections > MAX_CELLS };
}
