import { test } from "node:test";
import assert from "node:assert/strict";
import { accountsFailed, filterAccounts, inBucket, ownerDisabledNote, rowMatches, rowSections, splitUnplaced } from "./keyRows.ts";
import type { DeviceKeyEntry, DeviceKeys, ViewAccount, ViewRow } from "../types/keys.ts";

function row(state: ViewRow["state"], extra: Partial<ViewRow> = {}): ViewRow {
    return {
        state,

        verified: true,
        on_list: false,
        mine: false,
        user_key_id: 1,
        name: "laptop",
        owner: "bob",
        fingerprint: "SHA256:x",
        key_type: "ED25519",
        bits: null,
        comment: null,
        options: null,
        line_no: 1,
        line_count: 1,
        error: null,
        raw: null,
        accounts: null,
        ...extra,
    };
}

test("a disabled owner's rows say what happens to them", () => {
    assert.equal(ownerDisabledNote(row("removing", { owner_disabled: true })), "removing");
    assert.equal(ownerDisabledNote(row("manual", { owner_disabled: true })), "manual");
    assert.equal(ownerDisabledNote(row("unknown", { owner_disabled: true })), null);
    assert.equal(ownerDisabledNote(row("removing")), null, "active owners: nothing to say");
    assert.equal(ownerDisabledNote(row("manual", { owner_disabled: false })), null);
});

test("a hand-added key of a disabled owner needs attention", () => {
    assert.equal(inBucket(row("manual", { owner_disabled: true }), "attention", true), true);
    assert.equal(inBucket(row("manual"), "attention", true), false);
    const account = { username: "pi", file: "~/.ssh/authorized_keys", windows_admin: false, checked_at: null, exists: true, error: null, rows: [row("manual", { owner_disabled: true }), row("manual", { name: "other" })] } as ViewAccount;
    const { counts } = filterAccounts([account], "", "all", true);
    assert.deepEqual(counts, { all: 2, list: 0, other: 2, attention: 1 });
});

test("an account counts as failed once, whatever went wrong there", () => {
    const account = (username: string, error: string | null, rows: ViewRow[]) => ({ username, error, rows }) as unknown as ViewAccount;
    const synced = (username: string, ok: boolean) => ({ username, ok, error: ok ? null : "refused", synced_at: "" });
    const cases: [ViewAccount[], DeviceKeys["sync"], number][] = [
        [[account("pi", null, [row("installed"), row("pending")])], [synced("pi", true)], 0],
        [[account("pi", "not readable", [])], [], 1],
        [[account("pi", null, [row("error")])], [synced("pi", false)], 1],
        [[account("pi", null, [row("installed")]), account("root", null, [row("error")])], [synced("pi", false), synced("root", false)], 2],
        [[], [synced("ops", false)], 1],
    ];
    for (const [accounts, sync, want] of cases) assert.equal(accountsFailed({ view: { accounts }, sync }), want, JSON.stringify([accounts, sync]));
});

test("listed keys in no account are split by a disabled owner", () => {
    const entry = (id: number, targets: number, owner_disabled?: boolean) =>
        ({ user_key_id: id, targets: Array.from({ length: targets }, () => ({ username: "pi", status: "installed", error: null })), owner_disabled }) as unknown as DeviceKeyEntry;
    const { suspended, unplaced } = splitUnplaced([entry(1, 0, true), entry(2, 0), entry(3, 1), entry(4, 0, false)]);
    assert.deepEqual(suspended.map((e) => e.user_key_id), [1]);
    assert.deepEqual(unplaced.map((e) => e.user_key_id), [2, 4]);
});

test("rows in sections by whose they are", () => {
    const rs = [
        row("service"),
        row("installed", { owner: "zoe", mine: false, user_key_id: 3 }),
        row("installed", { owner: "nat", mine: true, user_key_id: 1 }),
        row("manual", { owner: null, mine: false }),
        row("manual", { owner: "amy", mine: false, user_key_id: 6 }), // 手動貼的：不算經由分享 / hand-added: not through a share
        row("installed", { owner: "amy", mine: false, user_key_id: 4 }),
        row("removing", { owner: "zoe", mine: false, user_key_id: 5 }),
    ];
    const people = [{ id: 7, username: "amy", access: "share" as const, permission: "view", via_group: null, expires_at: null, is_active: true }];
    const { sections, sectioned } = rowSections(rs, people);
    assert.equal(sectioned, true);
    assert.deepEqual(
        sections.map((s) => [s.key, s.rows.length, s.person?.id ?? null]),
        [
            ["service", 1, null],
            ["mine", 1, null],
            ["p:amy", 1, 7],
            ["p:zoe", 2, null], // 不在 people 裡 = 已經沒有存取權 / not in people = no access any more
            ["unmanaged", 2, null],
        ]
    );
    // Telepy 服務金鑰自成一段，就算旁邊只有一把。/ The Telepy service key is a section of its own, even beside one other row.
    assert.equal(rowSections([row("service"), row("manual", { owner: null })], []).sectioned, true);
    // 只有一段：不加標題。/ One section only: no headers.
    assert.equal(rowSections([row("installed", { owner: "nat", mine: true })], []).sectioned, false);
    assert.equal(rowSections([row("service")], []).sectioned, false);
});

test("a tunnel's device key gets a section of its own, even when it is someone's personal key too", () => {
    const rs = [
        row("service"),
        row("installed", { owner: "nat", mine: true, user_key_id: 1, device_of: [{ id: 3, name: "mac-mini" }] }),
        row("unknown", { owner: null, mine: false, device_of: [{ id: null, name: null }] }),
        row("installed", { owner: "nat", mine: true, user_key_id: 2 }),
    ];
    const { sections, sectioned } = rowSections(rs, []);
    assert.equal(sectioned, true);
    assert.deepEqual(sections.map((s) => [s.kind, s.rows.length]), [["service", 1], ["mine", 1], ["device", 2]]);
    // 搜尋也找得到裝置名稱。/ The search finds the device's name too.
    assert.equal(rowMatches(rs[1], ["mac-mini"]), true);
});

import { readFileSync } from "node:fs";
import { batches, MAX_REMOVE_BATCH } from "./keyRows.ts";

test("a bulk removal past the backend's limit goes in several batches", () => {
    const rust = readFileSync(new URL("../../../backend-api/src/api/device_keys.rs", import.meta.url), "utf8");
    assert.equal(MAX_REMOVE_BATCH, Number(/const MAX_BATCH: usize = ([\d_]+);/.exec(rust)?.[1].replaceAll("_", "")));
    assert.deepEqual(batches([1, 2, 3, 4, 5], 2), [[1, 2], [3, 4], [5]]);
    assert.deepEqual(batches([], 2), []);
    assert.deepEqual(batches([1, 2], 10), [[1, 2]]);
    assert.equal(batches(Array.from({ length: 12_945 }, (_, i) => i), MAX_REMOVE_BATCH).length, 2);
});
