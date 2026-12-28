import test from "node:test";
import assert from "node:assert/strict";
import { nextTry, RESUME_DELAYS_MS, RESUME_WITHIN_MS, resumeAfter, STEADY_MS } from "./desktopResume.ts";
import type { DesktopFailure } from "./desktop.ts";

const loss = { target: "a", needsPassword: false, silentMs: 1000, upMs: 60_000 };
const lost: DesktopFailure = { key: "desktop.err.lost", at: "web", lost: true };

test("a lost connection is taken up again only when nothing has to be typed and it is not long ago", () => {
    for (const [what, l, before, want] of [
        ["a saved login", loss, null, { target: "a", tries: 0 }],
        ["a typed password is not kept", { ...loss, needsPassword: true }, null, null],
        ["the next morning", { ...loss, silentMs: RESUME_WITHIN_MS + 1 }, null, null],
        ["it had been steady: the tries start over", loss, { target: "a", tries: 3 }, { target: "a", tries: 0 }],
        ["it dropped again at once: they go on", { ...loss, upMs: STEADY_MS - 1 }, { target: "a", tries: 3 }, { target: "a", tries: 3 }],
    ] as const) assert.deepEqual(resumeAfter(l, before), want, what);
});

test("it waits longer each time, ends, and never goes to another desktop", () => {
    const r = (tries: number) => ({ target: "a", tries });
    assert.deepEqual([0, 1, 2, 3, 4].map((n) => nextTry(r(n), "a", lost)), [...RESUME_DELAYS_MS, null]);
    for (const [what, resume, target, failure, want] of [
        ["the network is not up yet", r(1), "a", { key: "desktop.err.network", at: "web" }, RESUME_DELAYS_MS[1]],
        ["the lost connection still holds the slot", r(0), "a", { key: "desktop.err.busy", at: "telepy" }, RESUME_DELAYS_MS[0]],
        ["another desktop was picked", r(0), "b", lost, null],
        ["a refusal stays a refusal", r(0), "a", { key: "desktop.err.forbidden", at: "telepy" }, null],
        ["nothing to take up", null, "a", lost, null],
        ["no failure", r(0), "a", null, null],
    ] as const) assert.equal(nextTry(resume, target, failure), want, what);
});
