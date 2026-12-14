// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { createSourceStore, sourceFresh } from "./sourceVersion.ts";

test("a write locks while it runs and bumps the version only when it succeeded", () => {
    const s = createSourceStore();
    assert.deepEqual(s.get(), { writes: 0, version: 0 });
    const end = s.begin();
    assert.deepEqual(s.get(), { writes: 1, version: 0 });
    assert.equal(sourceFresh(s.get(), 0), false);
    end(true);
    assert.deepEqual(s.get(), { writes: 0, version: 1 });
    // 寫入前讀的資料已經不夠新；寫入後開始讀的才算。/ Data read before is stale; a read started after counts.
    assert.equal(sourceFresh(s.get(), 0), false);
    assert.equal(sourceFresh(s.get(), 1), true);
    s.begin()(false);
    assert.deepEqual(s.get(), { writes: 0, version: 1 });
});

test("ending twice counts once; overlapping writes keep the lock until both end", () => {
    const s = createSourceStore();
    const a = s.begin();
    const b = s.begin();
    a(true);
    a(true);
    assert.deepEqual(s.get(), { writes: 1, version: 1 });
    b(true);
    assert.deepEqual(s.get(), { writes: 0, version: 2 });
});

test("touch asks everyone to read again without a write; subscribers hear every change", () => {
    const s = createSourceStore();
    let heard = 0;
    const off = s.subscribe(() => heard++);
    s.touch();
    s.begin()(true);
    assert.equal(heard, 3);
    off();
    s.touch();
    assert.equal(heard, 3);
    assert.deepEqual(s.get(), { writes: 0, version: 3 });
});
