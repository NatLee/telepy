import test from "node:test";
import assert from "node:assert/strict";
import { nextTry, originOf, RESUME_DELAYS_MS, RESUME_WITHIN_MS, resumeAfter, STEADY_MS } from "./desktopResume.ts";
import type { DesktopFailure } from "./desktop.ts";

const at = 1_000_000;
const loss = { origin: "a", heardAt: at, upSince: at - STEADY_MS };
const lost: DesktopFailure = { key: "desktop.err.lost", at: "web", lost: true };
const until = at + RESUME_WITHIN_MS;

test("a lost connection is taken up again only with a saved login, and until a set moment", () => {
    for (const [what, l, before, want] of [
        ["a saved login", loss, null, { origin: "a", tries: 0, until }],
        ["nothing saved to sign in with", { ...loss, origin: null }, null, null],
        ["it had been steady: the tries start over", loss, { origin: "a", tries: 3, until: 1 }, { origin: "a", tries: 0, until }],
        ["it dropped again at once: they go on", { ...loss, upSince: at - 1 }, { origin: "a", tries: 3, until: 1 }, { origin: "a", tries: 3, until }],
        ["another desktop starts from the first try", { ...loss, upSince: at - 1 }, { origin: "b", tries: 3, until: 1 }, { origin: "a", tries: 0, until }],
    ] as const) assert.deepEqual(resumeAfter(l, before), want, what);
});

test("anything changed in the form is another connection", () => {
    const c = { protocol: "vnc", tunnelId: 1, hostId: null, account: "me", port: "5900", loginId: 7 };
    const base = originOf(c);
    assert.notEqual(base, null);
    for (const change of [{ protocol: "rdp" }, { tunnelId: 2 }, { hostId: 3 }, { account: "you" }, { port: "5901" }, { loginId: 8 }]) assert.notEqual(originOf({ ...c, ...change }), base, JSON.stringify(change));
    assert.equal(originOf({ ...c, loginId: null }), null, "typed in: nothing to sign in with");
});

test("it waits longer each time, ends, and never goes to another desktop", () => {
    const r = (tries: number) => ({ origin: "a", tries, until });
    assert.deepEqual([0, 1, 2, 3, 4].map((n) => nextTry(r(n), "a", lost)), [...RESUME_DELAYS_MS, null]);
    for (const [what, resume, origin, failure, want] of [
        ["the network is not up yet", r(1), "a", { key: "desktop.err.network", at: "web" }, RESUME_DELAYS_MS[1]],
        ["the lost connection still holds the slot", r(0), "a", { key: "desktop.err.busy", at: "telepy" }, RESUME_DELAYS_MS[0]],
        ["another desktop or login was picked", r(0), "b", lost, null],
        ["the saved login was let go", r(0), null, lost, null],
        ["a refusal stays a refusal", r(0), "a", { key: "desktop.err.forbidden", at: "telepy" }, null],
        ["nothing to take up", null, "a", lost, null],
        ["no failure", r(0), "a", null, null],
    ] as const) assert.equal(nextTry(resume, origin, failure), want, what);
});
