import { test } from "node:test";
import assert from "node:assert/strict";
import { ownGroupShare, sharedUserActions, sharedUsersView, throughGroup } from "./sharedUsers.ts";

const rows = [
    { username: "alice", permission_type: "admin", allowed_target_usernames: [{ username: "root" }] },
    { username: "bob", permission_type: "view", via_group: { name: "ops" } },
    { username: "carol", permission_type: "view", via_group: { name: "ops" }, allowed_target_usernames: [{ username: "ubuntu" }] },
];

test("buckets split direct shares from shares through a group", () => {
    const v = sharedUsersView(rows, "", "group");
    assert.deepEqual(v.shown.map((r) => r.username), ["bob", "carol"]);
    assert.deepEqual(v.counts, { all: 3, direct: 1, group: 2 });
    assert.deepEqual(sharedUsersView(rows, "", "direct").shown.map((r) => r.username), ["alice"]);
});

test("search looks at names, the group, the permission and the accounts; counts follow it", () => {
    assert.deepEqual(sharedUsersView(rows, "ops", "all").shown.map((r) => r.username), ["bob", "carol"]);
    assert.deepEqual(sharedUsersView(rows, "ubuntu", "all").shown.map((r) => r.username), ["carol"]);
    assert.deepEqual(sharedUsersView(rows, "ADMIN root", "all").shown.map((r) => r.username), ["alice"]);
    assert.deepEqual(sharedUsersView(rows, "o", "all").counts, { all: 3, direct: 1, group: 2 });
    assert.deepEqual(sharedUsersView(rows, "carol", "direct").counts, { all: 1, direct: 0, group: 1 });
});

test("what can be done with a row: a group's is changed on the Groups tab, your own only by leaving the tunnel", () => {
    const [direct, viaGroup] = [{ id: 3 }, { id: 3, via_group: { name: "ops" } }];
    const nothing = { mine: false, edit: false, makeOwn: false, stop: false };
    const cases: [string, Parameters<typeof sharedUserActions>, Partial<typeof nothing>][] = [
        ["a share of their own", [direct, { me: 1 }], { edit: true, stop: true }],
        ["through a group", [viaGroup, { me: 1 }], { makeOwn: true }],
        ["sharing is off: it can be made smaller, and go", [direct, { me: 1, lessOnly: true }], { edit: true, stop: true }],
        ["through a group, sharing is off: a share of their own would be a new one", [viaGroup, { me: 1, lessOnly: true }], {}],
        ["someone who only looks", [direct, { me: 1, readOnly: true }], {}],
        ["your own share", [direct, { me: 3 }], { mine: true }],
        ["your own, through a group", [viaGroup, { me: 3 }], { mine: true }],
        ["your own, only looking", [direct, { me: 3, readOnly: true }], { mine: true }],
        ["not known yet who you are", [direct, { me: undefined }], { edit: true, stop: true }],
    ];
    for (const [what, [row, by], may] of cases) assert.deepEqual(sharedUserActions(row, by), { ...nothing, ...may }, what);
});

test("the group share one's own ADMIN comes from is found, so that nobody takes their own away there", () => {
    const rows = [{ id: 1 }, { id: 3, via_group: { group_share_id: 40 } }, { id: 4, via_group: { group_share_id: 41 } }, { id: 5, via_group: null }];
    assert.deepEqual([3, 4, 5, 1, 9, undefined].map((me) => ownGroupShare(rows, me)), [40, 41, null, null, null, null]);
});

test("a tunnel held only through a group: which one, and whether one can leave it alone", () => {
    const through = (share_group: string | null, share_group_owner: string | null, is_owner = false) => throughGroup({ is_owner, share_group, share_group_id: share_group ? 7 : null, share_group_owner });
    assert.deepEqual(through("day-shift", "alice"), { name: "day-shift", leave: { groupId: 7, owner: "alice" } });
    assert.deepEqual(through("ops", null), { name: "ops", leave: null }, "one admins keep");
    assert.equal(through(null, null), null, "a share of their own");
    assert.equal(through("day-shift", "alice", true), null, "the owner");
    assert.equal(throughGroup({ is_owner: false }), null, "an older server without the fields");
});
