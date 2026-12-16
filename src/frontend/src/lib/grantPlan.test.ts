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

import { grantTree, pickFolder, treePage, type TreeRow } from "./grantPlan.ts";

const dev = (id: number, name: string, accounts = ["root"]) => ({ tunnel_id: id, host_friendly_name: name, accounts });
const devs = [dev(10, "db-01"), dev(11, "web-01", ["deploy"]), dev(12, "edge"), dev(13, "nas"), dev(14, "pi")];
const brief = (rows: TreeRow[]) => rows.map((r) => (r.kind === "folder" ? `F${r.group.id}${r.open ? "+" : ""}` : r.kind === "loose" ? `L${r.total}` : `d${r.id}`));

test("the tree puts each device under its one tunnel group, the rest last", () => {
    assert.deepEqual(brief(grantTree(groups, devs, "", new Set([1]))), ["F1+", "d10", "d11", "F2", "L2", "d13", "d14"]);
    assert.deepEqual(brief(grantTree([], devs, "", new Set())), ["L5", "d10", "d11", "d12", "d13", "d14"]);
});

test("search opens the folders of matching devices and shows a matching folder whole", () => {
    assert.deepEqual(brief(grantTree(groups, devs, "deploy", new Set())), ["F1+", "d11", "F2+", "d11"]);
    assert.deepEqual(brief(grantTree(groups, devs, "prod", new Set())), ["F1"]);
    // 資料夾與裡面的裝置都符合：裝置不會被收起來的資料夾藏住。/ Folder and device both match: a closed folder doesn't hide the device.
    const web = [{ ...prod, name: "web" }];
    assert.deepEqual(brief(grantTree(web, devs, "web", new Set())), ["F1+", "d11"]);
    assert.deepEqual(brief(grantTree(web, devs, "web", new Set([1]))), ["F1+", "d10", "d11"]);
    const f = grantTree(groups, devs, "deploy", new Set())[0];
    assert.ok(f?.kind === "folder" && f.forced && !f.matched && !f.full);
    const w = grantTree(web, devs, "web", new Set())[0];
    // 名稱符合的資料夾：開關仍可切到整組。/ A folder matching by name: its toggle still switches to all of it.
    assert.ok(w?.kind === "folder" && w.forced && w.matched && !w.full);
    assert.deepEqual(brief(grantTree(groups, devs, "nas", new Set())), ["L1", "d13"]);
});

test("a page that starts inside a folder repeats the folder on top", () => {
    const rows = grantTree(groups, devs, "", new Set([1, 2]));
    assert.deepEqual(brief(rows), ["F1+", "d10", "d11", "F2+", "d11", "d12", "L2", "d13", "d14"]);
    assert.deepEqual(brief(treePage(rows, 2, 4)), ["F2+", "d11", "d12", "L2", "d13"]);
    assert.deepEqual(brief(treePage(rows, 3, 4)), ["L2", "d14"]);
    assert.deepEqual(brief(treePage(rows, 9, 4)), ["L2", "d14"]);
});

test("ticking a tunnel group drops the devices inside it that were ticked one by one", () => {
    assert.deepEqual(pickFolder([D(10), D(13), G(2)], prod, true), [D(13), G(2), G(1)]);
    assert.deepEqual(pickFolder([D(13), G(1)], prod, false), [D(13)]);
});

test("the plan counts the places after this: existing grants plus new ones, changed ones once", () => {
    // 已經給了 Prod 與裝置 12；勾 Prod（改帳號）、Staging（新）、裝置 13（新）。
    // Given to Prod and device 12 already; picking Prod (accounts change), Staging (new) and device 13 (new).
    const g = kg([grant(1, G(1), null), grant(2, D(12), null)]);
    const plan = grantPlan(g, [G(1), G(2), D(13)], ["deploy"], groups);
    assert.equal(plan.after, 4);
    assert.ok(plan.send.length <= plan.after, "what is sent never exceeds the places after it");
    // 只改帳號不會變多。/ Only changing accounts adds no place.
    assert.equal(grantPlan(g, [G(1), D(12)], ["deploy"], groups).after, 2);
    assert.equal(grantPlan(kg([]), [], null, groups).after, 0);
});
