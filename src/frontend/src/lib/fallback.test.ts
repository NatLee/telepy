import { test } from "node:test";
import assert from "node:assert/strict";
import { accessText, afterEndText, heldByRow, keepsManaging, momentText, parseFallback, unshareQuery, type Held } from "./fallback.ts";
import { en, type TranslationKey } from "../locales/en.ts";
import { ja } from "../locales/ja.ts";
import { zhTW } from "../locales/zh-TW.ts";

const words = (all: Record<TranslationKey, string>) => (key: TranslationKey, vars?: Record<string, string | number>) =>
    Object.entries(vars ?? {}).reduce<string>((s, [k, v]) => s.split(`{${k}}`).join(String(v)), all[key]);

test("what a group would give is read from the server's answer; anything unreadable is nothing", () => {
    const raw = { group: "ops", group_id: 7, personal: false, owner: null, permission_type: "view", every_account: false, accounts: ["pi"], expires_at: "2026-12-31T15:59:00Z", more: true, from: null };
    const ops = { group: "ops", groupId: 7, owner: null, permission: "view", everyAccount: false, accounts: ["pi"], expiresAt: "2026-12-31T15:59:00Z", more: true, from: null };
    assert.deepEqual(parseFallback(raw), ops);
    assert.deepEqual(parseFallback({ ...raw, permission_type: "admin", every_account: true, accounts: [], personal: true, owner: "carol", expires_at: null, more: false, from: "2026-12-31T15:59:00Z" }), {
        ...ops,
        permission: "admin",
        everyAccount: true,
        accounts: [],
        owner: "carol",
        expiresAt: null,
        more: false,
        from: "2026-12-31T15:59:00Z",
    });
    assert.deepEqual(parseFallback({ group: "ops", permission_type: "edit", accounts: ["pi", 3, null] }), { ...ops, groupId: null, permission: "edit", expiresAt: null, more: false }, "missing fields");
    for (const nothing of [null, undefined, "ops", [], {}, { group: "ops" }, { group: "ops", permission_type: "root" }, { permission_type: "view" }]) {
        assert.equal(parseFallback(nothing), null, JSON.stringify(nothing));
    }
});

test("someone keeps managing the tunnel only when the group gives ADMIN right away", () => {
    const gives = (permission_type: string, from: string | null) => parseFallback({ group: "ops", permission_type, from });
    assert.deepEqual([gives("admin", null), gives("admin", "2026-12-31T15:59:00Z"), gives("edit", null), null].map(keepsManaging), [true, false, false, false]);
});

test("the server hears \"back to the group\" only when the dialog said the group gives more", () => {
    const gives = (more: boolean) => parseFallback({ group: "ops", permission_type: "view", more });
    const cases: [number[], ReturnType<typeof gives>, string][] = [
        [[], null, ""],
        [[3, 5], null, "?keep_machine_tokens=3,5"],
        [[], gives(false), ""],
        [[], gives(true), "?back_to_group=true"],
        [[3], gives(false), "?keep_machine_tokens=3"],
        [[3], gives(true), "?keep_machine_tokens=3&back_to_group=true"],
    ];
    for (const [keep, fallback, query] of cases) assert.equal(unshareQuery(keep, fallback), query);
});

test("what comes after an end: which group, what it gives, and from when if not at once", () => {
    const gives = (from: string | null) => parseFallback({ group: "ops", permission_type: "view", accounts: ["pi"], from })!;
    const later = new Date(2099, 11, 31, 18, 30).toISOString();
    assert.deepEqual(
        [en, zhTW, ja].map((all) => afterEndText(gives(null), words(all), "en")),
        ["Then through ops: View, accounts pi", "之後照群組 ops：檢視，帳號 pi", "その後はグループ ops：閲覧、アカウント pi"],
    );
    const text = afterEndText(gives(later), words(en), "en");
    assert.ok(text.startsWith("Then through ops: View, accounts pi") && text.includes(`From ${momentText(later, "en")}`), text);
});

test("a row of the shared list holds its permission and accounts, and ADMIN holds every account", () => {
    const row = (permission_type: string | undefined, names: string[]) => heldByRow({ permission_type, allowed_target_usernames: names.map((username, id) => ({ id, username })) });
    assert.deepEqual(row("edit", ["root", "pi"]), { permission: "edit", everyAccount: false, accounts: ["pi", "root"] });
    assert.deepEqual(row("admin", ["pi"]), { permission: "admin", everyAccount: true, accounts: [] });
    assert.deepEqual(row(undefined, []), { permission: "view", everyAccount: false, accounts: [] });
    assert.deepEqual(heldByRow({}), { permission: "view", everyAccount: false, accounts: [] });
});

test("a moment to come names its year only when it is not this year's", () => {
    const [now, at] = [new Date(2026, 11, 25, 9, 0).getTime(), (year: number) => new Date(year, 11, 31, 18, 30).toISOString()];
    assert.match(momentText(at(2026), "en", now), /^Dec 31, 0?6:30/);
    assert.match(momentText(at(2027), "en", now), /2027/);
    assert.equal(momentText("soon", "en", now), "soon", "not a time: as it is");
});

test("access in one phrase: the permission and which accounts", () => {
    const held = (permission: Held["permission"], accounts: string[] = [], everyAccount = false): Held => ({ permission, everyAccount, accounts });
    const cases: [Held, string, string, string][] = [
        [held(null), "no access", "沒有存取", "アクセスなし"],
        [held("view"), "View, no accounts", "檢視，不能登入", "閲覧、アカウントなし"],
        [held("edit", ["pi", "root"]), "Edit, accounts pi, root", "編輯，帳號 pi, root", "編集、アカウント pi, root"],
        [held("admin", [], true), "Admin, every account", "管理，每一個帳號", "管理、すべてのアカウント"],
    ];
    for (const [what, ...want] of cases) {
        assert.deepEqual([en, zhTW, ja].map((all) => accessText(what, words(all))), want);
    }
});
