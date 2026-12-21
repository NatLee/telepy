import { test } from "node:test";
import assert from "node:assert/strict";
import { changeById, patchById, removeById, upsertById } from "./listItems.ts";

const a = { id: 1, name: "a" };
const b = { id: 2, name: "b" };

test("an add whose own notification already brought the item does not show it twice", () => {
    const after = upsertById([a, b], { id: 2, name: "b2" });
    assert.deepEqual(after, [a, { id: 2, name: "b2" }]);
});

test("an add of an item not listed yet goes at the end", () => {
    assert.deepEqual(upsertById([a], b), [a, b]);
});

test("a patch merges fields, and never brings back an item deleted elsewhere", () => {
    assert.deepEqual(patchById([a, b], 1, { name: "x" }), [{ id: 1, name: "x" }, b]);
    assert.deepEqual(patchById([b], 1, { name: "x" }), [b]);
});

test("a removal drops only that id, and an id already gone changes nothing", () => {
    assert.deepEqual(removeById([a, b], 1), [b]);
    assert.deepEqual(removeById([b], 1), [b]);
});

test("a change inside one item (a device's hosts) leaves the other items as they were", () => {
    const devices = [{ id: 1, hosts: [a] }, { id: 2, hosts: [] as { id: number; name: string }[] }];
    const after = changeById(devices, 2, (d) => ({ ...d, hosts: upsertById(d.hosts, b) }));
    assert.equal(after[0], devices[0]);
    assert.deepEqual(after[1].hosts, [b]);
});
