import { test } from "node:test";
import assert from "node:assert/strict";
import { attemptAfterClose, STABLE_CONNECTION_MS } from "./wsCommon.ts";

test("the backoff starts over only after a stable ready connection", () => {
    const t = 1_000_000;
    // (attempt, readyAt, closedAt) → the next attempt
    const cases: [number, number | null, number, number][] = [
        [3, t, t + STABLE_CONNECTION_MS, 0],
        [3, t, t + STABLE_CONNECTION_MS - 1, 4],
        [0, null, t + 60_000, 1],
        [4, null, t + 60_000, 5],
    ];
    for (const [attempt, readyAt, closedAt, want] of cases) {
        assert.equal(attemptAfterClose(attempt, readyAt, closedAt), want, `${attempt} ${readyAt} ${closedAt}`);
    }
});

test("a device that never answers keeps backing off: each open is never ready", () => {
    // 四次「連上 → 4019」：以前每次都從第一次退避重來，現在一次比一次久。/ Four opens closed with 4019 grow the backoff.
    let attempt = 0;
    const seen: number[] = [];
    for (let i = 0; i < 4; i++) {
        attempt = attemptAfterClose(attempt, null, 1_000_000 + i * 60_000);
        seen.push(attempt);
    }
    assert.deepEqual(seen, [1, 2, 3, 4]);
});
