import { test } from "node:test";
import assert from "node:assert/strict";
import { filterSessions, groupByTunnel, mySshWays, usersIn } from "./liveSessions.ts";
import type { LiveSession } from "../types/liveSession.ts";

const s = (id: number, tunnel: [number, string], kind: string, mine: boolean, since: string): LiveSession => ({
    id, tunnel: { id: tunnel[0], name: tunnel[1] }, user: { id: mine ? 1 : 2, username: mine ? "me" : "bob" }, kind, ip: null, since, client: null, mine,
});

const list = [
    s(1, [2, "office-pi"], "terminal", true, "2026-10-24T10:05:00Z"),
    s(2, [1, "homelab"], "ssh", false, "2026-10-24T10:01:00Z"),
    s(3, [2, "office-pi"], "files", false, "2026-10-24T10:00:00Z"),
];

test("filters", () => {
    assert.deepEqual(filterSessions(list, { kind: "all", mineOnly: false, tunnelId: null }).map((x) => x.id), [1, 2, 3]);
    assert.deepEqual(filterSessions(list, { kind: "terminal", mineOnly: false, tunnelId: null }).map((x) => x.id), [1]);
    assert.deepEqual(filterSessions(list, { kind: "all", mineOnly: true, tunnelId: null }).map((x) => x.id), [1]);
    assert.deepEqual(filterSessions(list, { kind: "all", mineOnly: false, tunnelId: 2 }).map((x) => x.id), [1, 3]);
    // 管理區的使用者篩選；null / 沒給 = 不篩。/ The admin user filter; null / missing = no filter.
    assert.deepEqual(filterSessions(list, { kind: "all", mineOnly: false, tunnelId: null, userId: 2 }).map((x) => x.id), [2, 3]);
    assert.deepEqual(filterSessions(list, { kind: "all", mineOnly: false, tunnelId: 2, userId: 2 }).map((x) => x.id), [3]);
    assert.deepEqual(filterSessions(list, { kind: "all", mineOnly: false, tunnelId: null, userId: null }).map((x) => x.id), [1, 2, 3]);
});

test("the people in the list, once each, by name", () => {
    assert.deepEqual(usersIn(list), [{ id: 2, username: "bob" }, { id: 1, username: "me" }]);
    assert.deepEqual(usersIn([]), []);
});

test("groups per tunnel, sorted by name then start", () => {
    const g = groupByTunnel(list);
    assert.deepEqual(g.map((x) => x.name), ["homelab", "office-pi"]);
    assert.deepEqual(g[1].sessions.map((x) => x.id), [3, 1]);
});

test("SESSION-ENDED wording: feature, lost access, or who", async () => {
    const { endedNotice } = await import("./liveSessions.ts");
    assert.deepEqual(endedNotice({ feature: "terminal", by: "admin" }), { kind: "feature", feature: "terminal", detached: false });
    assert.deepEqual(endedNotice({ feature: "network", detached: true }), { kind: "feature", feature: "network", detached: true }, "a kept shell says so");
    assert.deepEqual(endedNotice({ reason: "access_removed", by: "Telepy (access changed)", detached: true }), { kind: "lost", reason: "accessRemoved", detached: true });
    assert.deepEqual(endedNotice({ reason: "detach_off" }), { kind: "lost", reason: "detachOff", detached: false });
    assert.deepEqual(endedNotice({ reason: "key_removed", by: "Telepy (access changed)" }), { kind: "lost", reason: "keyRemoved", detached: false });
    assert.deepEqual(endedNotice({ reason: "key_expired" }), { kind: "lost", reason: "keyExpired", detached: false });
    assert.deepEqual(endedNotice({ reason: "something_new", by: "Telepy" }), { kind: "by", by: "Telepy" }, "an unknown reason falls back to who");
    assert.deepEqual(endedNotice({ by: "carol" }), { kind: "by", by: "carol" });
});

test("an access-changed toast is worded per kind", async () => {
    const { lostToast } = await import("./liveSessions.ts");
    assert.deepEqual(lostToast("loginRemoved", "files"), { key: "sessions.lost.loginRemoved", need: "sessions.need.files" });
    assert.deepEqual(lostToast("accessRemoved", "rustdesk"), { key: "sessions.lost.accessRemoved", need: "sessions.need.desktop" }, "RustDesk needs what a desktop needs");
    assert.deepEqual(lostToast("loginRemoved", "ssh"), { key: "sessions.lost.ssh.loginRemoved", need: "sessions.need.ssh" }, "laptop SSH: no allowed account left");
    assert.deepEqual(lostToast("accessRemoved", "watch"), { key: "sessions.lost.watch", need: null }, "a watcher no longer manages the tunnel");
    assert.deepEqual(lostToast("accountDisabled", "terminal"), { key: "sessions.lost.accountDisabled", need: null }, "nothing to explain");
    assert.deepEqual(lostToast("detachOff", "terminal"), { key: "sessions.lost.detachOff", need: null });
    assert.deepEqual(lostToast("keyRemoved", "ssh"), { key: "sessions.lost.keyRemoved", need: null }, "the key that signed a laptop SSH in is gone");
    assert.deepEqual(lostToast("keyExpired", "ssh"), { key: "sessions.lost.keyExpired", need: null });
    assert.deepEqual(lostToast("loginRemoved", "something"), { key: "sessions.lost.loginRemoved", need: null }, "an unknown kind gets the plain sentence");
});

test("my own laptop ssh sessions say which port they took, newest first", () => {
    const base = { ip: null, client: null, mine: true, kind: "ssh", user: { id: 1, username: "alice" } };
    const list = [
        { ...base, id: 1, tunnel: { id: 7, name: "box" }, since: "2026-12-10T01:00:00Z", via: "ssh" as const },
        { ...base, id: 2, tunnel: { id: 8, name: null }, since: "2026-12-10T02:00:00Z", via: "wss" as const },
        { ...base, id: 3, tunnel: { id: 7, name: "box" }, since: "2026-12-10T03:00:00Z", via: "ssh" as const, mine: false },
        { ...base, id: 4, tunnel: { id: 7, name: "box" }, since: "2026-12-10T04:00:00Z", kind: "terminal", via: null },
        { ...base, id: 5, tunnel: { id: 7, name: "box" }, since: "2026-12-10T05:00:00Z" },
    ];
    assert.deepEqual(mySshWays(list), [
        { id: 2, tunnel: "#8", via: "wss" },
        { id: 1, tunnel: "box", via: "ssh" },
    ]);
});
