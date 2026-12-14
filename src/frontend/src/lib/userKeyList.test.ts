// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { filterKeys, matrixColumns, sortKeys } from "./userKeyList.ts";
import type { UserKey } from "../types/keys.ts";

const key = (id: number, name: string, used: string | null, created = "2026-01-01T00:00:00Z"): UserKey =>
    ({ id, host_friendly_name: name, last_used_at: used, created_at: created, comment: null, fingerprint: `SHA256:${name}`, key_type: "ED25519", bits: 256, description: null, last_used_ip: null }) as unknown as UserKey;

const keys = [key(1, "old", "2026-01-01T00:00:00Z"), key(2, "fresh", "2026-10-01T00:00:00Z"), key(3, "never", null), key(4, "mid", "2026-05-01T00:00:00Z"), key(5, "late", "2026-09-01T00:00:00Z")];

test("recent sort puts unused keys last", () => {
    assert.deepEqual(sortKeys(keys, "recent").map((k) => k.id), [2, 5, 4, 1, 3]);
});

test("matrix columns default to the most recently used", () => {
    assert.deepEqual(matrixColumns(keys, null, 3).map((k) => k.id), [2, 5, 4]);
});

test("matrix columns keep the choice in recently-used order and skip deleted keys", () => {
    assert.deepEqual(matrixColumns(keys, [3, 1, 99], 3).map((k) => k.id), [1, 3]);
});

test("a choice with nothing left falls back to the default", () => {
    assert.deepEqual(matrixColumns(keys, [98, 99], 2).map((k) => k.id), [2, 5]);
    assert.deepEqual(matrixColumns(keys, [], 2).map((k) => k.id), [2, 5]);
});

test("filter counts follow the query", () => {
    const r = filterKeys(keys, "l", "all", "recent", () => 0);
    assert.deepEqual(r.keys.map((k) => k.id), [5, 1]);
    assert.equal(r.counts.all, 2);
    assert.equal(r.counts.unused, 0);
});

test("a key group's text finds its keys, and buckets count them", () => {
    const mk = (id: number, name: string, last: string | null = null) => ({ id, host_friendly_name: name, comment: "", fingerprint: "", key_type: "ssh-ed25519", bits: 256, description: "", last_used_ip: null, last_used_at: last, created_at: "2026-01-01T00:00:00Z", expires_at: null }) as unknown as UserKey;
    const keys = [mk(1, "alpha"), mk(2, "beta"), mk(3, "gamma")];
    const extraOf = (id: number) => (id <= 2 ? ["Ops"] : []);
    const placed = (id: number) => (id === 1 ? 1 : 0);
    // 「ops」沒有金鑰自己符合，但群組名稱讓 alpha、beta 符合；數量照這個算，分類不會被打回全部。
    // No key matches "ops" itself, but the group's name makes alpha and beta match; counts follow, so the bucket holds.
    const r = filterKeys(keys, "ops", "placed", "name", placed, "en", extraOf);
    assert.deepEqual(r.keys.map((k) => k.id), [1]);
    assert.equal(r.counts.all, 2);
    assert.equal(r.counts.placed, 1);
    // 金鑰的字和群組的字可以一起用。/ Key and group words combine.
    assert.deepEqual(filterKeys(keys, "ops beta", "all", "name", placed, "en", extraOf).keys.map((k) => k.id), [2]);
});
