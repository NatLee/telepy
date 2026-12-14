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
    keySections,
    sameIds,
    moveId,
    normalizeGroupDescription,
    normalizeGroupName,
    placedAccounts,
    sameMeta,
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

test("descriptions are trimmed like the backend, and meta compares both fields", () => {
    assert.equal(normalizeGroupDescription("  a\r\nb  "), "a\nb");
    assert.ok(sameMeta({ description: "x", labels: ["a", "b"] }, { description: "x", labels: ["a", "b"] }));
    assert.ok(!sameMeta({ description: "x", labels: ["a"] }, { description: "x", labels: ["a", "b"] }));
    assert.ok(!sameMeta({ description: "x", labels: [] }, { description: "y", labels: [] }));
});

test("the keys page in sections by key group", () => {
    const kg = (id: number, name: string, keyIds: number[], description = ""): KeyGroup => ({ id, name, description, labels: [], key_ids: keyIds, created_at: "", grants: [] });
    const groups = [kg(1, "Ops", [1, 2]), kg(2, "Empty", []), kg(3, "Laptops", [3], "personal machines")];
    const all = [1, 2, 3, 4, 5].map((id) => ({ id }));
    const shape = (s: ReturnType<typeof keySections<{ id: number }>>) => s.map((x) => [x.key, x.keys.map((k) => k.id)]);
    // 沒篩選：每個群組（空的也留著），沒分組的在最後。/ Not filtering: every group (empty ones too), ungrouped last.
    assert.deepEqual(shape(keySections(groups, all, "", false)), [["g1", [1, 2]], ["g2", []], ["g3", [3]], ["none", [4, 5]]]);
    // 篩選中：沒有符合金鑰的群組不出現。/ Filtering: groups without matching keys are left out.
    assert.deepEqual(shape(keySections(groups, [{ id: 2 }, { id: 5 }], "x", true)), [["g1", [2]], ["none", [5]]]);
    // 只用分類篩選（沒有搜尋字）：空群組也不出現。/ A bucket alone (no text): empty groups are left out too.
    assert.deepEqual(shape(keySections(groups, [{ id: 5 }], "", true)), [["none", [5]]]);
    // 群組本身符合搜尋字：沒有金鑰（或都被分類濾掉）也出現。/ The group itself matches the text: shown even with no keys left.
    assert.deepEqual(shape(keySections(groups, [], "empty", true)), [["g2", []]]);
    assert.deepEqual(shape(keySections(groups, [], "ops", true)), [["g1", []], ["g3", []]]); // "Lapt-ops" too
    // 全部都分好組：沒有「未分組」段。/ Everything grouped: no ungrouped section.
    assert.deepEqual(shape(keySections(groups, all.slice(0, 3), "", false)), [["g1", [1, 2]], ["g2", []], ["g3", [3]]]);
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

test("a key in several groups shows in each section, and its text includes every group's", () => {
    const kg = (id: number, name: string, keyIds: number[]): KeyGroup => ({ id, name, description: "", labels: [], key_ids: keyIds, created_at: "", grants: [] });
    const groups = [kg(1, "Ops", [1, 2]), kg(2, "Oncall", [2, 3])];
    const all = [1, 2, 3, 4].map((id) => ({ id }));
    assert.deepEqual(
        keySections(groups, all, "", false).map((x) => [x.key, x.keys.map((k) => k.id)]),
        [
            ["g1", [1, 2]],
            ["g2", [2, 3]],
            ["none", [4]],
        ]
    );
    assert.deepEqual(keyGroupText(groups).get(2), ["Ops", "", "Oncall", ""]);
    assert.deepEqual(groupIdsOf({ group_ids: [1, 2] }), [1, 2]);
    assert.deepEqual(groupIdsOf({ group_id: 3 }), [3], "an older backend sends one group_id");
    assert.deepEqual(groupIdsOf({}), []);
    assert.equal(sameIds([1, 2], [2, 1]), true);
    assert.equal(sameIds([1, 2], [1]), false);
});
