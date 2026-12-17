// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { isKeyMismatch, rejoinProgress } from "./rejoin.ts";

test("a rejoin walks the old service out and the new one in", () => {
    const w = rejoinProgress({ phase: "waiting", detail: null }, true, false);
    assert.deepEqual([w.steps.run, w.steps.match, w.old, w.fresh, w.carrying], ["active", "waiting", "ok", "waiting", "old"]);
    const r = rejoinProgress({ phase: "registered", detail: null }, true, false);
    assert.deepEqual([r.steps.swap, r.old, r.fresh, r.carrying], ["active", "active", "active", "old"]);
    const c = rejoinProgress({ phase: "connected", detail: null }, true, false);
    assert.deepEqual([c.steps.swap, c.steps.verify, c.old, c.fresh, c.carrying], ["ok", "active", "waiting", "ok", "new"]);
    const v = rejoinProgress({ phase: "verified", detail: null }, true, false);
    assert.ok(Object.values(v.steps).every((s) => s === "ok"));
});

test("a refused run is shown at the matching step and the command keeps waiting", () => {
    const p = rejoinProgress({ phase: "waiting", detail: "This machine's tunnel key is not the key of 'mac', so nothing was changed" }, true, false);
    assert.deepEqual([p.steps.run, p.steps.match, p.old, p.carrying], ["ok", "failed", "ok", "old"]);
    assert.ok(isKeyMismatch(p.refused));
    assert.equal(isKeyMismatch("something else"), false);
});

test("an offline tunnel has no old lane carrying it, and an expired command waits", () => {
    const p = rejoinProgress({ phase: "waiting", detail: null }, false, true);
    assert.deepEqual([p.steps.run, p.old, p.carrying], ["waiting", "waiting", "none"]);
    const f = rejoinProgress({ phase: "failed", detail: "login failed" }, false, false);
    assert.equal(f.steps.verify, "failed");
});

test("an expired command stops spinning and no longer offers itself", () => {
    const r = rejoinProgress({ phase: "registered", detail: null }, true, true);
    assert.ok(!Object.values(r.steps).includes("active"));
    assert.deepEqual([r.old, r.fresh, r.carrying], ["ok", "waiting", "old"], "the old service still carries it");
    const w = rejoinProgress({ phase: "waiting", detail: "x is not the key of 'mac'" }, true, true);
    assert.equal(w.refused, null);
});

test("the lanes follow the tunnel as it is now", () => {
    const v = rejoinProgress({ phase: "verified", detail: null }, false, false);
    assert.deepEqual([v.steps.verify, v.fresh, v.carrying], ["ok", "waiting", "none"]);
    const w = rejoinProgress({ phase: "waiting", detail: null }, false, false);
    assert.deepEqual([w.old, w.carrying], ["waiting", "none"]);
});
