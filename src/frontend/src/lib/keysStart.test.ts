import { test } from "node:test";
import assert from "node:assert/strict";
import { nextStart, showStart, startFacts, startStates } from "./keysStart.ts";

const key = (id: number, used: string | null = null) => ({ id, last_used_at: used });
const device = (...ids: number[]) => ({ keys: ids.map((user_key_id) => ({ user_key_id })) });

test("no key yet: the path shows and adding one is next", () => {
    const f = startFacts([], [device(), device()]);
    assert.deepEqual([f.keys, f.devices, f.placedKeys], [0, 2, 0]);
    assert.equal(showStart(f), true);
    assert.equal(nextStart(f), "add");
    assert.deepEqual(startStates(f), { add: "todo", place: "todo", connect: "todo" });
});

test("a key on no device, never used: putting it on a device is next", () => {
    const f = startFacts([key(1), key(2)], [device(), device()]);
    assert.equal(showStart(f), true);
    assert.equal(nextStart(f), "place");
    assert.deepEqual(startStates(f), { add: "done", place: "todo", connect: "todo" });
});

test("once a key is on a device the path goes away, connected or not", () => {
    const f = startFacts([key(1), key(2)], [device(2), device(2), device()]);
    assert.deepEqual([f.placedKeys, f.placedDevices], [1, 2]);
    assert.equal(showStart(f), false);
    assert.equal(nextStart(f), "connect");
});

test("someone who connected with a key they placed by hand is not shown the path", () => {
    const f = startFacts([key(1, "2026-12-01T00:00:00Z"), key(2, "2026-12-08T00:00:00Z")], [device()]);
    assert.equal(f.lastUsedAt, "2026-12-08T00:00:00Z");
    assert.equal(showStart(f), false);
    assert.equal(nextStart(f), "place", "placing is still open, should they look");
});

test("another person's key on a device's list is not mine", () => {
    const f = startFacts([key(1)], [device(7, 8)]);
    assert.deepEqual([f.placedKeys, f.placedDevices], [0, 0]);
    assert.equal(showStart(f), true);
});
