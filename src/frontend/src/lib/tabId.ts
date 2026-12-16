/**
 * 這個瀏覽器分頁的代號：每個 API 請求都帶在 `X-Telepy-Tab`（`lib/api.ts`），後端把它放回 `KEY-SOURCES-CHANGED` 通知的
 * `tab`。同一個人的每個分頁都會收到那則通知；發出變更的分頁自己已經更新過了，靠這個代號認出是自己的而略過，其他分頁才重讀。
 * 只有英數與 `-`（後端只收這些）。放在模組層級：整個分頁的生命週期都是同一個，重新整理才換。
 * This browser tab's id: every API request carries it in `X-Telepy-Tab` (`lib/api.ts`) and the backend echoes it as
 * `tab` in `KEY-SOURCES-CHANGED`. Every tab of the same person gets that notification; the tab that made the change
 * has already updated itself and skips its own by this id, the others read again. Letters, digits and `-` only (all
 * the backend accepts). Module level: one id for the tab's whole life, a new one after a reload.
 */
let id: string | null = null;

function make(): string {
    const c = typeof crypto !== "undefined" ? crypto : undefined;
    if (c && typeof c.randomUUID === "function") return c.randomUUID();
    // 沒有 randomUUID（非安全來源的舊瀏覽器）：夠分辨同一個人的幾個分頁就好。/ No randomUUID (an old browser on an
    // insecure origin): telling one person's few tabs apart is all it has to do.
    return `t-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 12)}`;
}

export function tabId(): string {
    if (id === null) id = make();
    return id;
}

/** 這則 `KEY-SOURCES-CHANGED` 是不是別的地方（另一個分頁、CLI、MCP）造成的。沒有 `tab` = 不是瀏覽器分頁發的，一律算別處。
 *  Whether a `KEY-SOURCES-CHANGED` came from somewhere else (another tab, the CLI, MCP). No `tab` = not sent by a
 *  browser tab, so it always counts as elsewhere. */
export function fromElsewhere(msg: Record<string, unknown>, mine: string): boolean {
    return typeof msg.tab !== "string" || msg.tab !== mine;
}
