import { test } from "node:test";
import assert from "node:assert/strict";
import { CLI_EXAMPLE_TOPICS } from "./cliExamples.gen.ts";
import { catalogue } from "./sheetCatalogue.ts";
import { CI_ACTIONS, findItem, guideOf, movedCliPage, neighbour, sheetTree, startItem } from "./sheetTree.ts";
import { en } from "../locales/en.ts";

const all = catalogue();
const tree = sheetTree(all);

test("every catalogue entry is in the tree once, under its own feature", () => {
    const ids = tree.flatMap((f) => f.items.map((i) => i.id));
    assert.deepEqual([...ids].sort(), [...all.map((e) => e.id), CI_ACTIONS].sort());
    assert.equal(new Set(ids).size, ids.length);
    for (const f of tree) for (const i of f.items) assert.equal(i.topic, f.id, i.id);
    assert.deepEqual(tree.map((f) => f.id), CLI_EXAMPLE_TOPICS.map((t) => t.id), "features keep the CLI's topic order");
});

test("a feature lists its fill-in tasks first, and a feature is never listed twice", () => {
    for (const f of tree) {
        const kinds = f.items.map((i) => i.kind);
        const lastTask = kinds.lastIndexOf("task");
        const firstOther = kinds.findIndex((k) => k !== "task");
        assert.ok(lastTask < 0 || firstOther < 0 || lastTask < firstOther, f.id);
    }
    // VPN：任務與它的範例在同一個功能底下（以前「連整個網段」和「整個網段（VPN）」分在兩處）。/ The VPN task and its examples share one feature.
    const vpn = tree.find((f) => f.id === "vpn")!;
    // 全部流量在前（找 VPN 的人多半要這個），再來是一個網段。/ Everything first (what most people want), then one network.
    assert.deepEqual(vpn.items.slice(0, 2).map((i) => i.id), ["task:vpn", "task:vpnNet"]);
    assert.ok(vpn.items.length > 5);
    assert.equal(tree.find((f) => f.id === "ci")!.items.at(-1)!.id, CI_ACTIONS);
});

test("every row has a name, and a task's short name exists", () => {
    for (const f of tree) for (const i of f.items) {
        assert.ok(i.short in en, `${i.id}: ${i.short}`);
        assert.ok(i.title in en, `${i.id}: ${i.title}`);
        if (i.kind === "task" && i.recipe !== "vpnNet") assert.ok(i.flag, i.id);
    }
});

test("the page opens on what the link names", () => {
    assert.equal(startItem(tree, {}).id, "task:local");
    assert.equal(startItem(tree, { recipe: "vpn" }).id, "task:vpn");
    assert.equal(startItem(tree, { recipe: "vpnNet" }).id, "task:vpnNet");
    assert.equal(startItem(tree, { example: "vpnCheck" }).id, "ex:vpnCheck");
    assert.equal(startItem(tree, { topic: "files" }).id, "task:copy", "a feature opens on its first item");
    assert.equal(startItem(tree, { topic: "everyday" }).id, "ex:ls");
    assert.equal(startItem(tree, { recipe: "nonsense", topic: "nonsense" }).id, "task:local");
    assert.equal(findItem(tree, "ex:nope"), null);
});

test("neighbours stay inside the feature", () => {
    const vpn = tree.find((f) => f.id === "vpn")!;
    assert.equal(neighbour(tree, vpn.items[0].id, -1), null);
    assert.equal(neighbour(tree, vpn.items[0].id, 1)!.id, vpn.items[1].id);
    assert.equal(neighbour(tree, vpn.items.at(-1)!.id, 1), null);
});

test("the old CLI page's URLs land on the same guide of this page", () => {
    assert.equal(movedCliPage(null, null), "/tunnels/cheatsheet?guide=install");
    assert.equal(movedCliPage("start", null), "/tunnels/cheatsheet?guide=install");
    assert.equal(movedCliPage("commands", "7"), "/tunnels/cheatsheet?tunnel=7&guide=commands");
    assert.equal(movedCliPage("help", null), "/tunnels/cheatsheet?guide=help");
    assert.equal(movedCliPage("examples", "7"), "/tunnels/cheatsheet?tunnel=7&way=telepy&topic=everyday");
    assert.equal(movedCliPage("nonsense", null), "/tunnels/cheatsheet?guide=install");
    assert.equal(guideOf("help"), "help");
    assert.equal(guideOf("examples"), null);
    assert.equal(guideOf(null), null);
});
