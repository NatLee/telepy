// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { coveringGroups, grantPlan, previewGrants, reachOf, sameAccounts, togglePick, togglePicks, withPreview, type TargetRef } from "./grantPlan.ts";
import type { KeyGroup, KeyGroupGrant, TunnelGroup } from "../types/groups.ts";

const tg = (id: number, name: string, tunnel_ids: number[]): TunnelGroup => ({ id, name, tunnel_ids, position: id, description: "", labels: [], created_at: "" }) as TunnelGroup;
const grant = (id: number, ref: TargetRef, accounts: string[] | null): KeyGroupGrant => ({
    id,
    tunnel: ref.kind === "device" ? { id: ref.id, name: `d${ref.id}` } : null,
    tunnel_group: ref.kind === "group" ? { id: ref.id, name: `g${ref.id}` } : null,
    accounts,
    created_at: "",
});
const kg = (grants: KeyGroupGrant[]): KeyGroup => ({ id: 1, name: "Laptops", description: "", labels: [], key_ids: [1], grants, created_at: "" });

const prod = tg(1, "Prod", [10, 11]);
const staging = tg(2, "Staging", [11, 12]);
const groups = [prod, staging];
const G = (id: number): TargetRef => ({ kind: "group", id });
const D = (id: number): TargetRef => ({ kind: "device", id });

test("a tunnel group and a device with the same id are different targets", () => {
    assert.deepEqual(togglePick([G(10)], D(10), true), [G(10), D(10)]);
    assert.deepEqual(togglePick([G(10), D(10)], D(10), false), [G(10)]);
    // 再勾一次不重複。/ Ticking again does not repeat it.
    assert.deepEqual(togglePick([D(10), G(1)], D(10), true), [G(1), D(10)]);
});

test("select all keeps the order and touches one kind only", () => {
    assert.deepEqual(togglePicks([D(12), G(1)], "device", [10, 12, 11], true), [D(12), G(1), D(10), D(11)]);
    assert.deepEqual(togglePicks([D(12), G(1), D(10)], "device", [10, 12], false), [G(1)]);
});

test("devices are counted once whether reached one by one or through groups", () => {
    assert.deepEqual(reachOf([G(1), G(2), D(10), D(13)], groups), [10, 11, 12, 13]);
    assert.deepEqual(reachOf([G(99)], groups), []);
});

test("a device is covered by picked groups and by groups already given", () => {
    const g = kg([grant(5, G(2), null)]);
    assert.deepEqual(coveringGroups(11, g, [G(1)], groups), ["Prod", "Staging"]);
    assert.deepEqual(coveringGroups(12, g, [], groups), ["Staging"]);
    assert.deepEqual(coveringGroups(13, g, [G(1)], groups), []);
});

test("the plan splits new, changed and unchanged targets", () => {
    const g = kg([grant(5, G(1), ["deploy"]), grant(6, D(12), null)]);
    const plan = grantPlan(g, [G(1), D(12), D(13), D(10)], null, groups);
    assert.deepEqual(plan.fresh, [D(13), D(10)]);
    assert.deepEqual(plan.changed, [{ ref: G(1), from: ["deploy"] }]);
    assert.deepEqual(plan.same, [D(12)]);
    assert.deepEqual(plan.send, [G(1), D(13), D(10)]);
    assert.deepEqual(plan.devices, [10, 11, 12, 13]);
    // 10 在勾的 Prod 裡。/ 10 is in the picked Prod.
    assert.deepEqual(plan.overlap, [10]);
    // 帳號一樣 → 什麼都不送。/ Same accounts → nothing to send.
    assert.deepEqual(grantPlan(g, [G(1)], ["deploy"], groups).send, []);
});

test("account choices compare as sets, null meaning every account", () => {
    assert.ok(sameAccounts(null, null));
    assert.ok(!sameAccounts(null, []));
    assert.ok(sameAccounts(["a", "b"], ["b", "a"]));
    assert.ok(!sameAccounts(["a"], ["a", "b"]));
});

test("the preview replaces a re-given target instead of listing it twice", () => {
    const g = kg([grant(5, G(1), ["deploy"]), grant(6, D(12), null)]);
    const plan = grantPlan(g, [G(1), D(13)], null, groups);
    const extras = previewGrants(plan, null, { group: (id) => `g${id}`, device: (id) => `d${id}` });
    assert.deepEqual(extras.map((e) => e.id), [-1, -2]);
    const all = withPreview(g.grants, extras);
    assert.deepEqual(all.map((x) => x.id), [6, -1, -2]);
    assert.equal(all.find((x) => x.id === -1)?.accounts, null);
});
