// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { effectiveIds, isHere, keySource, sameSource, sourceOfMyKey, sourceOnDevice, uniqueGroups, type SourceInput } from "./keySource.ts";

const allowed = [
    { id: 1, username: "root" },
    { id: 2, username: "deploy" },
    { id: 3, username: "pi" },
];
const input = (opts: Partial<SourceInput>): SourceInput => ({ direct: false, directAccounts: null, groups: [], allowed, ...opts });
const ops = (accounts: string[] | null) => ({ id: 1, name: "Ops", accounts });

test("neither: nothing covered, nothing to ask", () => {
    const s = keySource(input({}));
    assert.equal(s.kind, "none");
    assert.equal(s.direct, null);
    assert.equal(s.group, null);
    assert.deepEqual(s.effective, { all: false, names: [] });
    assert.deepEqual(s.widens, []);
    assert.equal(isHere(s), false);
});

test("added directly: every account, or the chosen ones in the device's order", () => {
    assert.deepEqual(keySource(input({ direct: true })).direct, { all: true });
    assert.deepEqual(keySource(input({ direct: true, directAccounts: [3, 1] })).direct, { all: false, names: ["root", "pi"] });
    // 選了全部 = 全部；不在我能用的範圍裡的 id 不算。/ Choosing every one = all; ids outside the ceiling don't count.
    assert.deepEqual(keySource(input({ direct: true, directAccounts: [1, 2, 3] })).direct, { all: true });
    assert.deepEqual(keySource(input({ direct: true, directAccounts: [1, 99] })).direct, { all: false, names: ["root"] });
    assert.equal(keySource(input({ direct: true })).kind, "direct");
});

test("granted by a group limited to some accounts: adding directly would open the rest", () => {
    const s = keySource(input({ groups: [ops(["root"])] }));
    assert.equal(s.kind, "group");
    assert.deepEqual(s.group, { all: false, names: ["root"] });
    assert.deepEqual(s.groups, [{ id: 1, name: "Ops", coverage: { all: false, names: ["root"] } }]);
    assert.deepEqual(s.widens, ["deploy", "pi"]);
    assert.equal(isHere(s), true);
});

test("a group for every account: adding directly opens nothing new", () => {
    const s = keySource(input({ groups: [ops(null)] }));
    assert.deepEqual(s.group, { all: true });
    assert.deepEqual(s.widens, []);
});

test("several groups add up; one of them for every account covers all", () => {
    const two = keySource(input({ groups: [ops(["root"]), { id: 2, name: "Dev", accounts: ["pi", "nobody"] }] }));
    assert.deepEqual(two.group, { all: false, names: ["root", "pi"] });
    assert.deepEqual(two.groupNames, ["Ops", "Dev"]);
    // 每組只算我在這台能用的帳號（nobody 不算）。/ Each group counts only accounts I may use here.
    assert.deepEqual(two.groups[1].coverage, { all: false, names: ["pi"] });
    assert.deepEqual(two.widens, ["deploy"]);
    const all = keySource(input({ groups: [ops(["root"]), { id: 2, name: "Dev", accounts: null }] }));
    assert.deepEqual(all.group, { all: true });
    assert.deepEqual(all.widens, []);
});

test("one group granted two ways (this device and a tunnel group) is one group with both grants' accounts", () => {
    const s = keySource(input({ groups: [ops(["root"]), ops(["deploy"])] }));
    assert.deepEqual(s.groupNames, ["Ops"]);
    assert.deepEqual(s.groups, [{ id: 1, name: "Ops", coverage: { all: false, names: ["root", "deploy"] } }]);
    assert.deepEqual(s.widens, ["pi"]);
    assert.deepEqual(keySource(input({ groups: [ops(["root"]), ops(null)] })).groups[0].coverage, { all: true });
});

test("both: each side keeps its own accounts, together they cover the union, and nothing is asked", () => {
    const s = keySource(input({ direct: true, directAccounts: [2], groups: [ops(["root"])] }));
    assert.equal(s.kind, "both");
    assert.deepEqual(s.direct, { all: false, names: ["deploy"] });
    assert.deepEqual(s.group, { all: false, names: ["root"] });
    assert.deepEqual(s.effective, { all: false, names: ["root", "deploy"] });
    assert.deepEqual(s.widens, []);
    assert.deepEqual(keySource(input({ direct: true, directAccounts: [2, 3], groups: [ops(["root"])] })).effective, { all: true });
});

test("a group whose accounts I can't use covers nothing here", () => {
    const s = keySource(input({ groups: [ops(["admin"])] }));
    assert.deepEqual(s.group, { all: false, names: [] });
    assert.deepEqual(s.widens, ["root", "deploy", "pi"]);
});

test("no accounts of mine on the device: never 'all accounts', nothing to widen", () => {
    const s = keySource({ direct: true, directAccounts: null, groups: [ops(null)], allowed: [] });
    assert.deepEqual(s.direct, { all: false, names: [] });
    assert.deepEqual(s.group, { all: false, names: [] });
    assert.deepEqual(s.effective, { all: false, names: [] });
    assert.deepEqual(keySource({ direct: false, directAccounts: null, groups: [ops(["root"])], allowed: [] }).widens, []);
});

test("sameSource tells when a pending confirmation no longer matches", () => {
    const before = keySource(input({ groups: [ops(["root"])] }));
    assert.equal(sameSource(before, keySource(input({ groups: [ops(["root"])] }))), true);
    assert.equal(sameSource(before, keySource(input({ groups: [ops(null)] }))), false);
    assert.equal(sameSource(before, keySource(input({}))), false);
});

test("from the matrix data: a missing key is none, `direct` absent counts as direct (older backends)", () => {
    const device = {
        account_list: allowed,
        keys: [
            { user_key_id: 7, accounts: null, groups: [{ id: 1, name: "Ops", tunnel_group: null, accounts: ["root"] }], direct: false, targets: [] },
            { user_key_id: 8, accounts: [2], targets: [] },
        ],
    };
    assert.equal(sourceOnDevice(device, 6).kind, "none");
    assert.deepEqual(sourceOnDevice(device, 7).widens, ["deploy", "pi"]);
    const old = sourceOnDevice(device, 8);
    assert.equal(old.kind, "direct");
    assert.deepEqual(old.direct, { all: false, names: ["deploy"] });
});

test("the panel's data gives the same source, effective ids feed the placement diagram, duplicates show once", () => {
    const s = sourceOfMyKey({ in_list: true, accounts: [2], via_groups: [{ id: 1, name: "Ops", tunnel_group: null, accounts: ["root"] }] }, allowed);
    assert.equal(s.kind, "both");
    assert.deepEqual(effectiveIds(s, allowed), [1, 2]);
    assert.equal(effectiveIds(keySource(input({ direct: true })), allowed), null);
    assert.deepEqual(uniqueGroups([{ id: 1 }, { id: 2 }, { id: 1 }]), [{ id: 1 }, { id: 2 }]);
});
