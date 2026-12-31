// node --test（Node 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { en } from "../locales/en.ts";
import { changed, PARTS, waitSays, WAITS, type Says, type WaitFor, type Waits } from "./waits.ts";

const backend = (path: string) => readFileSync(new URL(`../../../backend-api/${path}`, import.meta.url), "utf8");

test("a step becomes a sentence, and one not known here the plainest", () => {
    const says = (key: string, more: Partial<Says> = {}): Says => ({ key: key as Says["key"], accounts: [], part: null, count: null, ...more });
    const cases: [WaitFor, Record<string, unknown> & { step: string } | null, Says][] = [
        ["survey", null, says("waits.survey")],
        ["survey", { step: "login", accounts: ["root", "pi"] }, says("waits.login", { accounts: ["root", "pi"] })],
        ["survey", { step: "look", account: "root", n: 1, of: 2 }, says("waits.survey.look", { accounts: ["root"], count: { n: 1, of: 2 } })],
        ["survey", { step: "look", account: "root", n: 1, of: 1, part: "Docker" }, says("waits.survey.part", { accounts: ["root"], part: "waits.part.docker" })],
        ["survey", { step: "look", account: "root", n: 1, of: 1, part: "starter" }, says("waits.survey.look", { accounts: ["root"] })],
        ["keySync", { step: "write", accounts: ["pi"], n: 2, of: 3 }, says("waits.keys.writeFor", { accounts: ["pi"], count: { n: 2, of: 3 } })],
        ["keySync", { step: "write" }, says("waits.keys.write")],
        ["keySync", { step: "login", account: "pi" }, says("waits.login", { accounts: ["pi"] })],
        ["keySync", { step: "login" }, says("waits.keys")],
        ["keySync", { step: "begun" }, says("waits.keys")],
        ["keySync", { step: "turn" }, says("waits.keys.turn")],
        ["facts", { step: "public_ip" }, says("waits.facts.publicIp")],
        ["facts", { step: "login" }, says("waits.facts")],
        ["facts", { step: "something newer", n: 1, of: 4 }, says("waits.facts")],
    ];
    for (const [what, step, want] of cases) assert.deepEqual(waitSays(what, step), want, `${what} ${JSON.stringify(step)}`);
});

test("news of an earlier run changes nothing, and each thing is waited for on its own", () => {
    const wait = (run: number) => ({ run, since: 0, step: null, cut: false });
    const waits: Waits<number> = new Map([[7, wait(2)], [8, wait(3)]]);
    const step = { step: "ask" };
    assert.equal(changed(waits, 7, 1, { step }), waits, "a step of the run before");
    assert.equal(changed(waits, 7, 1, null), waits, "the end of the run before");
    assert.equal(changed(waits, 9, 1, { cut: true }), waits, "one that is over");
    assert.deepEqual([...changed(waits, 7, 2, { step })], [[7, { ...wait(2), step }], [8, wait(3)]]);
    assert.deepEqual([...changed(waits, 7, 2, { cut: true })], [[7, { ...wait(2), cut: true }], [8, wait(3)]]);
    assert.deepEqual([...changed(waits, 7, 2, null)], [[8, wait(3)]]);
    assert.deepEqual([...waits.keys()], [7, 8], "the old one is left as it was");
});

test("every step the server says has its sentence here, and no other", () => {
    const said: Record<WaitFor, string[]> = {
        survey: ["src/tunnel_service.rs"],
        keySync: ["src/device_keys/mod.rs", "src/api/device_keys.rs"],
        facts: ["src/device_info.rs"],
    };
    for (const [what, files] of Object.entries(said) as [WaitFor, string[]][]) {
        const steps = files.flatMap((f) => [...backend(f).matchAll(/json!\(\{ "step": "(\w+)"/g)].map((m) => m[1]));
        assert.deepEqual([...new Set(steps)].sort(), Object.keys(WAITS[what].steps).sort(), what);
    }
});

test("every part the survey's scripts name has a word here, and no other", () => {
    const parts = [
        ...[...backend("templates/remove_tunnel.sh").matchAll(/^step "([^"]+)"$/gm)].map((m) => m[1]),
        ...[...backend("templates/remove_tunnel.ps1").matchAll(/^Out-Step '([^']+)'$/gm)].map((m) => m[1]),
    ].filter((part) => part !== "end");
    assert.ok(parts.length > 20, `found only ${parts.length}`);
    assert.deepEqual([...new Set(parts)].sort(), Object.keys(PARTS).sort());
});

test("each sentence has the names it is given", () => {
    for (const { start, hint, count, steps } of Object.values(WAITS)) {
        if (count) assert.match(en[count], /\{n\}.*\{of\}/, count);
        for (const key of [start, hint, ...Object.values(steps).flatMap((s) => (s.plain ? [s.plain] : []))]) assert.doesNotMatch(en[key], /\{/, key);
        for (const { named, part } of Object.values(steps)) {
            if (named) assert.match(en[named], /\{accounts\}/, named);
            if (part) assert.match(en[part], /\{accounts\}.*\{part\}/, part);
        }
    }
});
