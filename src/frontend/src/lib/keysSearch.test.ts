// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { hiddenProblemKeys, matrixSearch } from "./keysSearch.ts";

const devices = [
    { id: 1, name: "db-01", accounts: ["root", "deploy"] },
    { id: 2, name: "web-02", accounts: ["root", "pi"] },
];
const keys = [
    { id: 10, name: "laptop", group: "Ops" },
    { id: 11, name: "phone", group: "" },
];
const run = (q: string) => {
    const r = matrixSearch(q, devices, keys, (d) => [d.name, ...d.accounts], (k) => [k.name, k.group]);
    return { devices: r.devices?.map((d) => d.id) ?? null, keys: r.keys?.map((k) => k.id) ?? null };
};

test("the matrix search: devices filter rows, keys become columns", () => {
    assert.deepEqual(run(""), { devices: null, keys: null });
    // 裝置名稱 / 帳號：只留那些列，欄位不變。/ A device's name or account: those rows, columns unchanged.
    assert.deepEqual(run("db"), { devices: [1], keys: null });
    assert.deepEqual(run("pi"), { devices: [2], keys: null });
    // 金鑰（或它的群組）：那些金鑰當欄位，列不篩。/ A key (or its group): those keys as columns, all rows.
    assert.deepEqual(run("laptop"), { devices: null, keys: [10] });
    assert.deepEqual(run("ops"), { devices: null, keys: [10] });
    // 兩邊都中 / both
    assert.deepEqual(run("o"), { devices: [1, 2], keys: [10, 11] });
    // 都沒中：沒有列。/ Neither: no rows.
    assert.deepEqual(run("zzz"), { devices: [], keys: null });
});

test("keys that need attention but are not columns", () => {
    const dk = [
        { user_key_id: 10, bad: true },
        { user_key_id: 11, bad: true },
        { user_key_id: 12, bad: false },
    ];
    assert.deepEqual(hiddenProblemKeys(dk, new Set([10]), (k) => k.bad), [11]);
    assert.deepEqual(hiddenProblemKeys(dk, new Set([10, 11]), (k) => k.bad), []);
});
