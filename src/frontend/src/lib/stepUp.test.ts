import { test } from "node:test";
import assert from "node:assert/strict";
import { notConfirmed, requestStepUp, saveStepUp, setStepUpHandler, stepUpToken, usableToken } from "./stepUp.ts";

test("a token is usable until shortly before it ends", () => {
    const now = Date.parse("2026-10-24T10:00:00Z");
    assert.equal(usableToken(null, now), null);
    assert.equal(usableToken({ token: "tps_a", until: "2026-10-24T10:15:00Z" }, now), "tps_a");
    assert.equal(usableToken({ token: "tps_a", until: "2026-10-24T10:00:05Z" }, now), null, "about to expire");
    assert.equal(usableToken({ token: "tps_a", until: "garbage" }, now), null);
    assert.equal(usableToken({ token: "", until: "2026-10-24T10:15:00Z" }, now), null);
});

test("a confirmation the server refused is asked for again, once", async () => {
    const kept = new Map<string, string>();
    const storage = { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v), removeItem: (k: string) => void kept.delete(k) };
    Object.defineProperty(globalThis, "window", { value: globalThis, configurable: true });
    Object.defineProperty(globalThis, "sessionStorage", { value: storage, configurable: true });
    const until = new Date(Date.now() + 10 * 60_000).toISOString();
    let asked = 0;
    setStepUpHandler(async () => {
        asked += 1;
        saveStepUp({ token: `tps_new${asked}`, until });
        return true;
    });
    saveStepUp({ token: "tps_old", until });

    assert.equal(await requestStepUp(), true);
    assert.equal(asked, 0, "nobody said it is no good");

    // 伺服器重新啟動過、或換了人登入：分頁裡的那一張不算數了。/ The server restarted, or someone else signed in.
    assert.deepEqual(await Promise.all([requestStepUp("tps_old"), requestStepUp("tps_old")]), [true, true]);
    assert.equal(asked, 1);
    assert.equal(stepUpToken(), "tps_new1");

    assert.equal(await requestStepUp("tps_old"), true, "a late answer about the old one");
    assert.equal(asked, 1, "leaves the new one alone");

    setStepUpHandler(async () => false);
    assert.equal(await requestStepUp("tps_new1"), false);
    assert.equal(stepUpToken(), null, "cancelled: the refused one is gone all the same");
    setStepUpHandler(null);
});

test("an answer that only waits for a confirmation is told apart", () => {
    assert.equal(notConfirmed({ code: "step_up_required", error: "…" }), true);
    for (const other of [null, undefined, "text", {}, { code: "step_up_refused" }, { error: "step_up_required" }]) assert.equal(notConfirmed(other), false);
});
