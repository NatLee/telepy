// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { keyReach, USER_FILE } from "./keyReach.ts";

const allowed = [
    { id: 1, username: "root" },
    { id: 2, username: "deploy" },
    { id: 3, username: "pi" },
];
const view = [
    { username: "deploy", file: USER_FILE, windows_admin: false, rows: [{ user_key_id: 7, state: "installed" }] },
    { username: "root", file: USER_FILE, windows_admin: false, rows: [{ user_key_id: 7, state: "error" }, { user_key_id: 9, state: "installed" }] },
    { username: "nobody", file: USER_FILE, windows_admin: false, rows: [] },
];

test("every path, what it covers, and each account's union and state", () => {
    const m = keyReach({
        keyId: 7,
        direct: true,
        directAccounts: [1],
        groups: [
            { id: 5, name: "Ops", tunnel_group: { id: 10, name: "Prod" }, accounts: ["deploy"] },
            { id: 5, name: "Ops", tunnel_group: null, accounts: null },
        ],
        allowed,
        view,
    });
    // 帳號順序：裝置讀到的，再補上沒讀到的；不能用的不畫。/ Order: as read, then the rest; not mine left out.
    assert.deepEqual(m.accounts.map((a) => a.username), ["deploy", "root", "pi"]);
    assert.deepEqual(
        m.paths.map((p) => [p.id, p.covers, p.all, p.tunnelGroup]),
        [
            ["direct", ["root"], false, null],
            ["g5:10", ["deploy"], false, "Prod"],
            ["g5:t", ["deploy", "root", "pi"], true, null],
        ]
    );
    assert.deepEqual(
        m.accounts.map((a) => [a.username, a.via, a.state]),
        [
            ["deploy", ["g5:10", "g5:t"], "installed"],
            ["root", ["direct", "g5:t"], "error"],
            ["pi", ["g5:t"], "pending"], // 涵蓋了但還沒讀到 / covered, not read yet
        ]
    );
    assert.equal(m.reached, 3);
});

test("an account no path gives", () => {
    const m = keyReach({ keyId: 7, direct: true, directAccounts: [2], groups: [], allowed, view });
    // root 那一列是安裝失敗、沒讀到在檔案裡：不算還在。/ root's row is a failed install, not seen in the file: not "present".
    assert.deepEqual(m.accounts.map((a) => [a.username, a.state]), [["deploy", "installed"], ["root", "none"], ["pi", "none"]]);
    assert.equal(m.reached, 1);
    assert.equal(m.paths[0].all, false);
});

test("presence is told apart from coverage", () => {
    const v = [
        { username: "root", file: USER_FILE, windows_admin: false, rows: [{ user_key_id: 7, state: "removing" }] },
        { username: "deploy", file: USER_FILE, windows_admin: false, rows: [{ user_key_id: 7, state: "manual", verified: true }] },
        { username: "pi", file: USER_FILE, windows_admin: false, rows: [{ user_key_id: 7, state: "manual", verified: false }] },
    ];
    const m = keyReach({ keyId: 7, direct: false, directAccounts: null, groups: [], allowed, view: v });
    // 只有讀檔確實看到的才說「還在」。/ Only what the last read really saw counts as "still there".
    assert.deepEqual(m.accounts.map((a) => [a.username, a.state]), [["root", "removing"], ["deploy", "present"], ["pi", "none"]]);
    assert.equal(m.reached, 0);
});
