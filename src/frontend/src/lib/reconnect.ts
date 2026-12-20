/**
 * 通知連線與「該不該重讀」：靠通知保持最新的資料，只要有一段時間收不到通知（斷線，或頁面打開時還沒連上），連上的那一刻就
 * 要重讀一次——那段時間漏掉了什麼不知道。頁面打開時已經連著 = 資料才剛讀，不必。純函式，`reconnect.test.ts` 有測試。
 * The notification connection and "read again?": data kept current by notifications is read again the moment the
 * connection is up after any stretch without it (a drop, or the page opened before it connected) — what was missed
 * meanwhile is unknown. Opened while connected = the data was just read, nothing to do. Pure; tested.
 */
export interface ReconnectState {
    /** 有沒有收不到通知的一段還沒補讀。/ A stretch without notifications not yet made up for by a read. */
    missed: boolean;
}

/** 頁面打開時：還沒連上就已經是「漏了一段」。/ When the page opens: not connected yet is a stretch already missed. */
export function reconnectStart(connected: boolean): ReconnectState {
    return { missed: !connected };
}

/** 連線狀態變了：連上而且漏過一段 = 重讀。/ The connection changed: up after a missed stretch = read again. */
export function reconnectStep(state: ReconnectState, connected: boolean): { state: ReconnectState; reread: boolean } {
    if (!connected) return { state: { missed: true }, reread: false };
    return { state: { missed: false }, reread: state.missed };
}
