// node --test（Node 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { en } from "../locales/en.ts";
import { changed, latest, PARTS, waitSays, WAITS, type FileJob, type Says, type WaitFor, type Waits } from "./waits.ts";

const backend = (path: string) => readFileSync(new URL(`../../../backend-api/${path}`, import.meta.url), "utf8");

test("a step becomes a sentence, and one not known here the plainest", () => {
    const says = (key: string, more: Partial<Says> = {}): Says => ({ key: key as Says["key"], accounts: [], name: "", part: null, count: null, bytes: null, done: null, ...more });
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
        ["fileCount", { step: "count", n: 1200 }, says("waits.files.count", { count: { n: 1200, of: null } })],
        ["fileDelete", { step: "begun", of: 20 }, says("waits.files.delete")],
        ["fileDelete", { step: "delete", n: 5, of: 20 }, says("waits.files.delete", { count: { n: 5, of: 20 }, done: 0.25 })],
        ["fileDelete", { step: "delete", n: 5 }, says("waits.files.delete", { count: { n: 5, of: null } })],
        ["fileDelete", { step: "delete", n: 21, of: 20 }, says("waits.files.delete", { count: { n: 21, of: 21 }, done: 1 })],
        ["fileDelete", { step: "delete", n: 1, of: 1 }, says("waits.files.delete")],
        ["fileMove", { step: "move", n: 1, of: 4 }, says("waits.files.move", { count: { n: 1, of: 4 }, done: 0 })],
        ["fileMove", { step: "move", n: 3, of: 4 }, says("waits.files.move", { count: { n: 3, of: 4 }, done: 0.5 })],
        ["fileChmod", { step: "chmod", n: 7 }, says("waits.files.chmod", { count: { n: 7, of: null } })],
        ["fileCopy", { step: "count", n: 300 }, says("waits.files.count", { count: { n: 300, of: null } })],
        ["fileCopy", { step: "copy", n: 2, of: 3 }, says("waits.files.copy", { count: { n: 2, of: 3 }, done: 1 / 3 })],
        ["fileCopy", { step: "copy", name: "a.iso", n: 1, of: 1 }, says("waits.files.copyOne", { name: "a.iso" })],
        ["fileCopy", { step: "copy", name: "a.iso", n: 1, of: 1, bytes: 25, total: 100 }, says("waits.files.copyOne", { name: "a.iso", bytes: { n: 25, of: 100 }, done: 0.25 })],
        ["fileCopy", { step: "copy", name: "b", n: 2, of: 2, bytes: 50, total: 100 }, says("waits.files.copyOne", { name: "b", count: { n: 2, of: 2 }, bytes: { n: 50, of: 100 }, done: 0.75 })],
        ["fileCopy", { step: "copy", name: "b", n: 1, of: 2, bytes: 120, total: 100 }, says("waits.files.copyOne", { name: "b", count: { n: 1, of: 2 }, bytes: { n: 120, of: 120 }, done: 0.5 })],
        ["fileCopy", { step: "copy", name: "empty", n: 1, of: 1, bytes: 0, total: 0 }, says("waits.files.copyOne", { name: "empty" })],
        ["auditVerify", { step: "verify", n: 5000, of: 20000 }, says("waits.audit.verify", { count: { n: 5000, of: 20000 }, done: 0.25 })],
        ["auditPlan", { step: "plan", n: 5000, of: 5000 }, says("waits.audit.plan", { count: { n: 5000, of: 5000 }, done: 1 })],
        ["auditReseal", { step: "begun" }, says("waits.audit.verify")],
        ["auditReseal", { step: "seal", n: 1, of: 2 }, says("waits.audit.reseal", { count: { n: 1, of: 2 }, done: 0.5 })],
        ["auditReseal", { step: "again", n: 3, of: 4 }, says("waits.audit.again", { count: { n: 3, of: 4 }, done: 0.75 })],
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

test("the file manager's work of one kind is told by the one started last", () => {
    const wait = (run: number) => ({ run, since: 0, step: null, cut: false });
    const [first, other, last]: FileJob[] = [{ what: "fileCopy", count: 1 }, { what: "fileMove", count: 2 }, { what: "fileCopy", count: 1 }];
    const working: Waits<FileJob> = new Map([[first, wait(1)], [other, wait(2)], [last, wait(3)]]);
    assert.equal(latest(working, "fileCopy")?.run, 3);
    assert.equal(latest(changed(working, last, 3, null), "fileCopy")?.run, 1, "the one before it, once that is over");
    assert.equal(latest(changed(working, first, 1, { cut: true }), "fileCopy")?.run, 3, "news of the earlier one");
    assert.equal(latest(working, "fileDelete"), null);
});

test("every step the server says has its sentence here, and no other", () => {
    const said = (rs: string) => [...rs.matchAll(/(?:json!\(\{ "step": |detached::far\([^"]+, )"(\w+)"/g)].map((m) => m[1]).sort();
    /** 這幾個函式的內容。/ What these functions hold. */
    const inside = (rs: string, ...fns: string[]) => fns.map((fn) => rs.slice(rs.indexOf(`async fn ${fn}(`)).split("\n}\n", 1)[0]).join("\n");
    const sftp = backend("src/api/sftp.rs"), health = backend("src/api/health.rs");
    const files = { fileCount: inside(sftp, "count_all"), fileDelete: inside(sftp, "delete_all"), fileCopy: inside(sftp, "copy_all", "copy_one"), fileMove: inside(sftp, "move_all"), fileChmod: inside(sftp, "chmod_all") };
    const audit = { auditPlan: inside(health, "plan"), auditReseal: inside(health, "reseal") };
    const from: Record<WaitFor, string> = {
        survey: backend("src/tunnel_service.rs"),
        keySync: backend("src/device_keys/mod.rs") + backend("src/api/device_keys.rs"),
        facts: backend("src/device_info.rs"),
        ...files,
        auditVerify: backend("src/api/logs.rs"),
        ...audit,
    };
    for (const what of Object.keys(WAITS) as WaitFor[]) assert.deepEqual([...new Set(said(from[what]))], Object.keys(WAITS[what].steps).sort(), what);
    for (const [whole, parts] of [[sftp, files], [health, audit]] as const) assert.deepEqual(said(whole), said(Object.values(parts).join("\n")), "nothing else in there says a step");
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
    for (const { start, hint, count, soFar, steps } of Object.values(WAITS)) {
        if (count) assert.match(en[count], /\{n\}.*\{of\}/, count);
        if (soFar) assert.match(en[soFar], /^\{n\} [^{]+$/, soFar);
        for (const key of [start, hint, ...Object.values(steps).flatMap((s) => (s.plain ? [s.plain] : []))]) assert.doesNotMatch(en[key], /\{/, key);
        for (const { named, part } of Object.values(steps)) {
            if (named) assert.match(en[named], /\{(accounts|name)\}/, named);
            if (part) assert.match(en[part], /\{accounts\}.*\{part\}/, part);
        }
    }
});
