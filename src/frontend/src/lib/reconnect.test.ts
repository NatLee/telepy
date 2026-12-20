import { test } from "node:test";
import assert from "node:assert/strict";
import { reconnectStart, reconnectStep, type ReconnectState } from "./reconnect.ts";

/** 從頁面打開時的狀態走過一串連線變化，回傳每一步要不要重讀。/ Walk a series of connection states; which steps re-read. */
function walk(start: boolean, steps: boolean[]): boolean[] {
    let s: ReconnectState = reconnectStart(start);
    return steps.map((connected) => {
        const r = reconnectStep(s, connected);
        s = r.state;
        return r.reread;
    });
}

test("opened while connected: nothing to read until a drop comes back", () => {
    assert.deepEqual(walk(true, [true, true]), [false, false]);
    assert.deepEqual(walk(true, [false, true, true]), [false, true, false]);
});

test("opened while the connection is down: the first connection reads again", () => {
    // 頁面打開時還沒連上：那段時間的通知收不到，第一次連上就要重讀（#661）。/ Opened before connecting (#661).
    assert.deepEqual(walk(false, [false, true]), [false, true]);
    assert.deepEqual(walk(false, [true, false, false, true]), [true, false, false, true]);
});
