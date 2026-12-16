// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import {
    accountChoices,
    deviceProgress,
    groupBringsTo,
    groupIdsOf,
    groupMatches,
    groupNameProblem,
    groupOf,
    groupSections,
    keyGroupReach,
    keyGroupText,
    sameIds,
    moveId,
    normalizeGroupDescription,
    normalizeGroupName,
    placedAccounts,
    unionAccounts,
} from "./groups.ts";
import type { KeyGroup, KeyGroupGrant, TunnelGroup } from "../types/groups";

const tg = (id: number, name: string, position: number, tunnel_ids: number[]): TunnelGroup => ({ id, name, description: "", labels: [], position, tunnel_ids, created_at: "" });
const grant = (id: number, over: Partial<KeyGroupGrant>): KeyGroupGrant => ({ id, tunnel: null, tunnel_group: null, accounts: null, created_at: "", ...over });

test("names are normalised and checked like the backend", () => {
    assert.equal(normalizeGroupName("  Prod   web "), "Prod web");
    const existing = [{ id: 1, name: "Prod" }];
    assert.equal(groupNameProblem("   ", existing), "empty");
    assert.equal(groupNameProblem("prod", existing), "taken", "case-insensitive");
    assert.equal(groupNameProblem("PROD", existing, 1), null, "its own name is fine");
    assert.equal(groupNameProblem("x".repeat(49), existing), "tooLong");
    assert.equal(groupNameProblem("字".repeat(48), existing), null, "characters, not bytes");
});

test("sections follow my order and put ungrouped last", () => {
    const groups = [tg(1, "B", 1, [2]), tg(2, "A", 0, [1, 4])];
    const all = [{ id: 1 }, { id: 2 }, { id: 3 }, { id: 4 }];
    assert.deepEqual(groupOf(groups).get(4), 2);
    const s = groupSections(all, all, groups, false);
    assert.deepEqual(s.map((x) => [x.group?.name ?? null, x.items.map((i) => i.id), x.total]), [["A", [1, 4], 2], ["B", [2], 1], [null, [3], 1]]);
    // 篩選中：沒有符合的段拿掉；平常空的群組留著、空的「未分組」拿掉。/ Filtering hides empty sections.
    const visible = [{ id: 3 }];
    assert.deepEqual(groupSections(visible, all, groups, true).map((x) => x.group?.name ?? null), [null]);
    const allGrouped = [{ id: 1 }, { id: 2 }, { id: 4 }];
    assert.deepEqual(groupSections(allGrouped, allGrouped, [...groups, tg(3, "Empty", 2, [])], false).map((x) => x.group?.name ?? null), ["A", "B", "Empty"]);
});

test("moving an id stops at the ends", () => {
    assert.deepEqual(moveId([1, 2, 3], 2, -1), [2, 1, 3]);
    assert.deepEqual(moveId([1, 2, 3], 3, 1), [1, 2, 3]);
    assert.deepEqual(moveId([1, 2, 3], 9, 1), [1, 2, 3]);
});

test("a key group reaches tunnels through both kinds of grants", () => {
    const groups = [tg(10, "Prod", 0, [1, 2])];
    const kg: KeyGroup = {
        id: 5,
        name: "Laptops",
        description: "",
        labels: [],
        key_ids: [7],
        created_at: "",
        grants: [grant(1, { tunnel_group: { id: 10, name: "Prod" }, accounts: ["deploy"] }), grant(2, { tunnel: { id: 2, name: "two" }, accounts: ["ubuntu"] }), grant(3, { tunnel: { id: 3, name: "three" } })],
    };
    const reach = keyGroupReach(kg, groups);
    assert.deepEqual(reach.map((r) => [r.tunnelId, r.via.map((g) => g.id), r.accounts]), [
        [1, [1], ["deploy"]],
        [2, [1, 2], ["deploy", "ubuntu"]],
        [3, [3], null],
    ]);
    // 通道群組被刪 / 找不到：那筆授予不碰任何通道。/ A missing tunnel group reaches nothing.
    assert.deepEqual(keyGroupReach(kg, []).map((r) => r.tunnelId), [2, 3]);
});

test("account choices and placement", () => {
    assert.deepEqual(unionAccounts([["b"], ["a", "b"]]), ["a", "b"]);
    assert.equal(unionAccounts([["a"], null]), null);
    const devices = [{ tunnel_id: 1, accounts: ["ubuntu", "deploy"] }, { tunnel_id: 2, accounts: ["root"] }, { tunnel_id: 3, accounts: ["x"] }];
    assert.deepEqual(accountChoices([1, 2], devices), ["deploy", "root", "ubuntu"]);
    assert.deepEqual(placedAccounts(["ubuntu", "deploy"], null), ["ubuntu", "deploy"]);
    assert.deepEqual(placedAccounts(["ubuntu", "deploy"], ["deploy", "root"]), ["deploy"]);
});

test("device progress counts only the group's keys", () => {
    const device = {
        keys: [
            { user_key_id: 1, targets: [{ status: "installed" }, { status: "pending" }] },
            { user_key_id: 2, targets: [{ status: "error" }] },
            { user_key_id: 9, targets: [{ status: "installed" }] },
        ],
    };
    assert.deepEqual(deviceProgress(device, [1, 2]), { installed: 1, pending: 1, error: 1 });
    assert.deepEqual(deviceProgress(undefined, [1]), { installed: 0, pending: 0, error: 0 });
});

test("group search matches the name, the description and labels", () => {
    const g = { name: "Production", description: "Web servers in Tokyo", labels: ["env=prod", "web"] };
    assert.ok(groupMatches(g, ["prod"]));
    assert.ok(groupMatches(g, ["tokyo", "env=prod"]));
    assert.ok(groupMatches(g, []));
    assert.ok(!groupMatches(g, ["osaka"]));
    assert.ok(groupMatches({ name: "Old" }, ["old"]), "older replies without the fields still match by name");
});

test("descriptions are trimmed like the backend", () => {
    assert.equal(normalizeGroupDescription("  a\r\nb  "), "a\nb");
});

test("a key's group text is searched with it", () => {
    const groups: KeyGroup[] = [{ id: 1, name: "Ops", description: "on call", labels: ["prod"], key_ids: [7, 8], created_at: "", grants: [] }];
    const text = keyGroupText(groups);
    assert.deepEqual(text.get(7), ["Ops", "on call", "prod"]);
    assert.equal(text.get(9), undefined);
});

test("where a key group brings a new key", () => {
    const tgs = [tg(10, "Prod", 0, [1, 2])];
    const kg: KeyGroup = {
        id: 5,
        name: "Ops",
        description: "",
        labels: [],
        key_ids: [],
        created_at: "",
        grants: [grant(1, { tunnel_group: { id: 10, name: "Prod" }, accounts: ["deploy"] }), grant(2, { tunnel: { id: 3, name: "three" } })],
    };
    const devices = [
        { tunnel_id: 1, accounts: ["root", "deploy"] },
        { tunnel_id: 2, accounts: ["root"] }, // 群組只給 deploy，這裡我沒有 / the group gives deploy only, which I lack here
        { tunnel_id: 3, accounts: ["pi"] },
    ];
    assert.deepEqual(
        groupBringsTo([kg], tgs, devices).map((r) => [r.device.tunnel_id, r.accounts, r.all]),
        [
            [1, ["deploy"], false],
            [3, ["pi"], true],
        ]
    );
    // 好幾組（多對多）：觸及與帳號都取聯集，並記下是哪幾組帶去的。/ Several groups: reach and accounts are unions, with the groups that bring it.
    const root: KeyGroup = { ...kg, id: 6, name: "Root", grants: [grant(4, { tunnel: { id: 1, name: "one" }, accounts: ["root"] })] };
    assert.deepEqual(
        groupBringsTo([kg, root], tgs, devices).map((r) => [r.device.tunnel_id, r.accounts, r.all, r.via.map((g) => g.name)]),
        [
            [1, ["root", "deploy"], true, ["Ops", "Root"]],
            [3, ["pi"], true, ["Ops"]],
        ]
    );
});

test("a key in several groups: its text includes every group's", () => {
    const kg = (id: number, name: string, keyIds: number[]): KeyGroup => ({ id, name, description: "", labels: [], key_ids: keyIds, created_at: "", grants: [] });
    const groups = [kg(1, "Ops", [1, 2]), kg(2, "Oncall", [2, 3])];
    assert.deepEqual(keyGroupText(groups).get(2), ["Ops", "", "Oncall", ""]);
    assert.deepEqual(groupIdsOf({ group_ids: [1, 2] }), [1, 2]);
    assert.deepEqual(groupIdsOf({ group_id: 3 }), [3], "an older backend sends one group_id");
    assert.deepEqual(groupIdsOf({}), []);
    assert.equal(sameIds([1, 2], [2, 1]), true);
    assert.equal(sameIds([1, 2], [1]), false);
});

import { reachState, reachSummary } from "./groups.ts";

test("a device's state for a key group: failed, installed, waiting, offline or none", () => {
    const d = (online: boolean, statuses: string[], accounts = ["deploy", "root"]) => ({ online, accounts, keys: [{ user_key_id: 1, targets: statuses.map((status) => ({ status })) }] });
    assert.equal(reachState(d(true, ["installed", "error"]), [1], null), "failed");
    assert.equal(reachState(d(false, ["installed", "installed"]), [1], null), "installed");
    assert.equal(reachState(d(true, ["installed", "pending"]), [1], null), "waiting");
    assert.equal(reachState(d(false, []), [1], null), "offline");
    // 群組沒有金鑰、或選的帳號這台都沒有。/ No keys, or none of the chosen accounts here.
    assert.equal(reachState(d(true, []), [], null), "none");
    assert.equal(reachState(d(true, []), [1], ["pi"]), "none");
});

test("the reach summary counts each device once with its state", () => {
    const tg = { id: 1, name: "Prod", description: "", labels: [], position: 0, tunnel_ids: [10, 11], created_at: "" };
    const group = { id: 1, name: "K", description: "", labels: [], key_ids: [1], created_at: "", grants: [
        { id: 1, tunnel: null, tunnel_group: { id: 1, name: "Prod" }, accounts: null, created_at: "" },
        { id: 2, tunnel: { id: 10, name: "a" }, tunnel_group: null, accounts: null, created_at: "" },
    ] };
    const devices = [
        { tunnel_id: 10, online: true, accounts: ["root"], keys: [{ user_key_id: 1, targets: [{ status: "installed" }] }] },
        { tunnel_id: 11, online: false, accounts: ["root"], keys: [] },
    ];
    const s = reachSummary(group, [tg], devices);
    assert.deepEqual(s.rows.map((r) => [r.device.tunnel_id, r.state]), [[10, "installed"], [11, "offline"]]);
    assert.deepEqual(s.counts, { installed: 1, waiting: 0, offline: 1, failed: 0, none: 0 });
});

import { heldOrder } from "./groups.ts";

test("a held order keeps what is still there in place and appends the new", () => {
    const id = (x: { id: number }) => x.id;
    const items = [{ id: 3 }, { id: 1 }, { id: 4 }, { id: 2 }];
    assert.deepEqual(heldOrder(items, id, null).map(id), [3, 1, 4, 2]);
    // 9 已經不在；4 是新的。/ 9 is gone; 4 is new.
    assert.deepEqual(heldOrder(items, id, [1, 9, 2, 3]).map(id), [1, 2, 3, 4]);
});

import { readFileSync } from "node:fs";
import { groupPatch, keyExpired, liveKeyIds, MAX_GROUP_DESCRIPTION, MAX_GROUP_NAME, MAX_KEY_GROUP_GRANTS } from "./groups.ts";

test("the limits are the backend's", () => {
    const rust = readFileSync(new URL("../../../backend-api/src/db/groups.rs", import.meta.url), "utf8");
    const limit = (name: string) => Number(new RegExp(`pub const ${name}: usize = (\\d+);`).exec(rust)?.[1]);
    assert.equal(MAX_GROUP_NAME, limit("MAX_NAME_CHARS"));
    assert.equal(MAX_GROUP_DESCRIPTION, limit("MAX_DESCRIPTION_CHARS"));
    assert.equal(MAX_KEY_GROUP_GRANTS, limit("MAX_GRANTS"));
});

test("an edit is one patch: changed fields and the member list only when it changed", () => {
    const g = { name: "Ops", description: "on call", labels: ["prod"] };
    const meta = { description: "on call", labels: ["prod"] };
    assert.equal(groupPatch(g, "Ops", meta), null);
    assert.equal(groupPatch(g, "Ops", meta, { field: "key_ids", saved: [1, 2], picked: [2, 1] }), null, "the same members in another order are no change");
    assert.deepEqual(groupPatch(g, "Ops", meta, { field: "key_ids", saved: [1, 2], picked: [2] }), { key_ids: [2] });
    assert.deepEqual(groupPatch(g, "On call", { description: "", labels: ["prod"] }, { field: "tunnel_ids", saved: [], picked: [7, 8] }), { name: "On call", description: "", tunnel_ids: [7, 8] });
    assert.deepEqual(groupPatch(g, "Ops", meta, { field: "key_ids", saved: [1], picked: [] }), { key_ids: [] }, "emptying the group is a change");
});

test("expired keys don't count towards a key group's install state", () => {
    const keys = [{ id: 1, expired: true }, { id: 2, expired: false }];
    assert.deepEqual(liveKeyIds({ key_ids: [1, 2, 3] }, keys), [2, 3], "a key the list does not have counts as not expired");
    assert.deepEqual(liveKeyIds({ key_ids: [1] }, keys), []);
    // 頁面開著時到期：清單裡的 `expired` 還是 false，照到期時間算。/ Expired while the page was open: `expired` is still false, so the end decides.
    const soon = [{ id: 5, expired: false, expires_at: "2026-12-16T10:00:00+08:00" }, { id: 6, expired: false, expires_at: null }];
    assert.deepEqual(liveKeyIds({ key_ids: [5, 6] }, soon, Date.parse("2026-12-16T01:59:59Z")), [5, 6]);
    assert.deepEqual(liveKeyIds({ key_ids: [5, 6] }, soon, Date.parse("2026-12-16T02:00:00Z")), [6]);
    assert.equal(keyExpired({ expired: false, expires_at: "not a date" }), false);
    const tg = { id: 1, name: "Prod", description: "", labels: [], position: 0, tunnel_ids: [10, 11], created_at: "" };
    const grants = [{ id: 1, tunnel: null, tunnel_group: { id: 1, name: "Prod" }, accounts: null, created_at: "" }];
    // 後端不替過期的金鑰產生帳號狀態：targets 是空的。/ The backend lists no account state for an expired key: no targets.
    const devices = [
        { tunnel_id: 10, online: true, accounts: ["root"], keys: [{ user_key_id: 1, targets: [] }, { user_key_id: 2, targets: [{ status: "installed" }] }] },
        { tunnel_id: 11, online: false, accounts: ["root"], keys: [{ user_key_id: 1, targets: [] }] },
    ];
    // 只剩過期的金鑰：沒有東西要裝，不是「等待中 / 離線」。/ Only expired keys left: nothing to install, not "waiting" / "offline".
    const gone = { id: 1, name: "K", description: "", labels: [], key_ids: [1], created_at: "", grants };
    assert.deepEqual(reachSummary(gone, [tg], devices, liveKeyIds(gone, keys)).counts, { installed: 0, waiting: 0, offline: 0, failed: 0, none: 2 });
    // 一把過期、一把還在：照還在的那把算。/ One expired, one live: the live one decides.
    const mixed = { ...gone, key_ids: [1, 2] };
    assert.deepEqual(reachSummary(mixed, [tg], devices, liveKeyIds(mixed, keys)).rows.map((r) => r.state), ["installed", "offline"]);
});

test("a key group's reach keeps first-reached order with many devices", () => {
    const ids = Array.from({ length: 5000 }, (_, i) => 5000 - i);
    const tg = { id: 1, name: "All", description: "", labels: [], position: 0, tunnel_ids: ids, created_at: "" };
    const group = { id: 1, name: "K", description: "", labels: [], key_ids: [1], created_at: "", grants: [
        { id: 1, tunnel: { id: 3, name: "c" }, tunnel_group: null, accounts: ["root"], created_at: "" },
        { id: 2, tunnel: null, tunnel_group: { id: 1, name: "All" }, accounts: ["deploy"], created_at: "" },
    ] };
    const reach = keyGroupReach(group, [tg]);
    assert.equal(reach.length, 5000);
    assert.deepEqual(reach.slice(0, 3).map((r) => r.tunnelId), [3, 5000, 4999]);
    assert.deepEqual(reach[0]?.accounts, ["deploy", "root"], "reached twice: the accounts add up");
});

test("a patch for one kind of group can't carry the other kind's member list", () => {
    const forTunnels = groupPatch({ name: "a" }, "b", { description: "", labels: [] }, { field: "tunnel_ids", saved: [], picked: [1] });
    // @ts-expect-error — `tunnel_ids` in a key group patch: the backend would ignore it and save only the name.
    const forKeys: import("./groups.ts").GroupPatch<"key_ids"> | null = forTunnels;
    assert.deepEqual(forKeys, { name: "b", tunnel_ids: [1] });
});
