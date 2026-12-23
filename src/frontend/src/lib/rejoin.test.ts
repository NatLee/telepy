// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { isKeyMismatch, rejoinKind, rejoinProgress, runAvailability, runOver, runSettled, runStatus, type RejoinRun } from "./rejoin.ts";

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

test("a run by Telepy: settled, over and what its line says", () => {
    const run = (state: RejoinRun["state"], code: string | null = null, level: RejoinRun["level"] = "system"): RejoinRun => ({ state, account: "root", level, code, log_tail: null, cleanup: "pending" });
    assert.equal(runSettled(null), true);
    assert.equal(runSettled(run("running")), false);
    assert.equal(runSettled(run("unknown", "launch_unknown")), false, "an unseen launch is still followed");
    assert.equal(runSettled(run("failed", "install_failed")), true);
    assert.equal(runOver(run("unknown", "launch_unknown")), false);
    assert.equal(runOver(run("unknown", "timeout")), true);
    assert.equal(runOver(run("finished")), false);
    assert.deepEqual(runStatus(run("running")), { key: "join.rejoin.run.runningSystem", vars: { account: "root" }, tone: "info" });
    assert.equal(runStatus(run("running", null, "user")).key, "join.rejoin.run.runningUser");
    assert.equal(runStatus(run("finished")).tone, "tip");
    assert.equal(runStatus(run("failed", "secure_http_unavailable")).key, "join.rejoin.run.code.secure_http_unavailable");
    assert.equal(runStatus(run("failed", "something_new")).key, "join.rejoin.run.code.other");
    assert.equal(runStatus(run("unknown", "timeout")).tone, "warning");
    assert.equal(runStatus(run("failed", "install_failed"), "verified").key, "join.rejoin.run.verifiedWithError", "verified never says nothing changed");
});

test("whether the page offers Telepy's run", () => {
    assert.equal(runAvailability(false, []), "offline");
    assert.equal(runAvailability(true, []), "ok", "nothing surveyed yet: the server decides");
    assert.equal(runAvailability(true, [{ os: "Linux", platform: "posix" }]), "ok");
    assert.equal(runAvailability(true, [{ os: "Darwin", platform: "posix" }]), "platform");
    assert.equal(runAvailability(true, [{ os: null, platform: "windows" }]), "ok");
    assert.equal(runAvailability(true, [{ os: null, platform: "windows" }], false, true), "windowsSignIn", "it starts when someone signs in: nothing outside can restart it there");
    assert.equal(runAvailability(true, [], false, true), "windowsSignIn", "known from the join before any survey");
    assert.equal(runAvailability(true, [{ os: null, platform: "windows" }, { os: "Linux", platform: "posix" }]), "platform", "a mix is not understood");
    assert.equal(runAvailability(true, [{ os: "Linux", platform: "posix" }], true), "container");
});

test("a run that failed before it registered changed nothing on the device", () => {
    const failedEarly = { phase: "failed" as const, detail: "ended before it registered", tunnel_id: null, run: { state: "failed" as const, account: "root", level: "system" as const, code: "install_failed", log_tail: "x", cleanup: "done" as const } };
    const p = rejoinProgress(failedEarly, true, false);
    assert.deepEqual(p.steps, { run: "failed", match: "waiting", swap: "waiting", verify: "waiting" });
    assert.equal(p.carrying, "old", "the old service still carries the tunnel");
    assert.equal(p.fresh, "waiting");
    // 登記之後、換掉服務之前失敗：不再轉圈，舊的還帶著通道。/ Failed after registering, before replacing anything: no more
    // spinning, the old service still carries the tunnel.
    const stuck = rejoinProgress({ ...failedEarly, phase: "registered", tunnel_id: 34 }, true, false);
    assert.deepEqual([stuck.steps.swap, stuck.old, stuck.fresh, stuck.carrying], ["failed", "ok", "waiting", "old"]);
    const unseen = rejoinProgress({ ...failedEarly, phase: "registered", tunnel_id: 34, run: { ...failedEarly.run, state: "unknown", code: "timeout" } }, true, false);
    assert.equal(unseen.steps.swap, "active", "an unknown outcome may still turn out well");
    // 登記到通道之後才失敗：照一般的失敗畫。/ Failed after it reached the tunnel: drawn as any failure.
    assert.equal(rejoinProgress({ ...failedEarly, tunnel_id: 34 }, true, false).steps.verify, "failed");
});

test("the kind of a rejoin command is the server's answer unless the person picked one", () => {
    const cases: [string, Parameters<typeof rejoinKind>, ReturnType<typeof rejoinKind>][] = [
        ["nothing read yet", [null, null, null], "posix"],
        ["the view says Windows before a ticket", [null, null, { service: "windows" }], "windows"],
        ["the view says nothing special", [null, undefined, { service: null }], "posix"],
        ["the ticket decides once it is there", [null, { service: "openwrt" }, { service: "windows" }], "openwrt"],
        ["a ticket that says the usual command is not overruled by a later view", [null, { service: null }, { service: "windows" }], "posix"],
        ["a ticket from a server that sends no field", [null, {}, { service: "windows" }], "posix"],
        ["the person's pick comes first", ["compose", { service: "windows" }, { service: "windows" }], "compose"],
        ["and may be the usual command on a Windows device", ["posix", null, { service: "windows" }], "posix"],
    ];
    for (const [what, args, kind] of cases) assert.equal(rejoinKind(...args), kind, what);
});
