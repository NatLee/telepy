import { test } from "node:test";
import assert from "node:assert/strict";
import { accessText, givenNow, heldByRow, heldUntil, momentText, ownShareBody, parseFallback, unshareQuery, type Held } from "./fallback.ts";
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

test("the server hears \"back to the group\" only when the dialog said the group gives more", () => {
    const cases: [number[], boolean, string][] = [
        [[], false, ""],
        [[3, 5], false, "?keep_machine_tokens=3,5"],
        [[], true, "?back_to_group=true"],
        [[3], true, "?keep_machine_tokens=3&back_to_group=true"],
    ];
    for (const [keep, gives, query] of cases) assert.equal(unshareQuery(keep, gives), query);
});

test("a group that gives only later doesn't give now: the tunnel is out of sight until then", () => {
    const ops = { group: "ops", permission_type: "view", accounts: ["pi"] };
    assert.equal(givenNow({ ...ops, from: null })?.group, "ops");
    for (const not of [{ ...ops, from: "2099-12-31T15:59:00Z" }, null, {}]) assert.equal(givenNow(not), null, JSON.stringify(not));
});

test("a row is so until its end, or until the first of the groups behind it ends", () => {
    const [first, second] = ["2099-01-01T00:00:00Z", "2099-06-01T00:00:00Z"];
    const from = (at: string | null) => parseFallback({ group: "leads", permission_type: "view", from: at });
    const cases: [string, string | null | undefined, ReturnType<typeof from>, string | null][] = [
        ["no end", null, null, null],
        ["nothing after it", first, null, first],
        ["the group's at once", first, from(null), first],
        ["the group's only later: there is a gap", first, from(second), first],
        ["one of several groups ends", undefined, from(first), first],
        ["and the last of them later", second, from(first), first],
    ];
    for (const [what, end, after, want] of cases) assert.equal(heldUntil(end, after), want, what);
});

test("a row of the shared list holds its permission and accounts, and ADMIN holds every account", () => {
    const row = (permission_type: string | undefined, names: string[]) => heldByRow({ permission_type, allowed_target_usernames: names.map((username, id) => ({ id, username })) });
    assert.deepEqual(row("edit", ["root", "pi"]), { permission: "edit", everyAccount: false, accounts: ["pi", "root"] });
    assert.deepEqual(row("admin", ["pi"]), { permission: "admin", everyAccount: true, accounts: [] });
    assert.deepEqual(row(undefined, []), { permission: "view", everyAccount: false, accounts: [] });
    assert.deepEqual(heldByRow({}), { permission: "view", everyAccount: false, accounts: [] });
});

test("a moment to come says today and tomorrow by name, and its year only when it could be taken for another", () => {
    const now = new Date(2026, 11, 30, 15, 0).getTime();
    const cases: [string, Date, string, string, string][] = [
        ["today", new Date(2026, 11, 30, 17, 24), "today 5:24 PM", "今天 下午5:24", "今日 17:24"],
        ["tomorrow", new Date(2026, 11, 31, 9, 0), "tomorrow 9:00 AM", "明天 上午9:00", "明日 9:00"],
        ["the year is over by then, and everybody knows which January", new Date(2027, 0, 31, 17, 0), "Jan 31, 5:00 PM", "1月31日 下午5:00", "1月31日 17:00"],
        ["nearly a year from now", new Date(2027, 11, 29, 9, 0), "Dec 29, 2027, 9:00 AM", "2027年12月29日 上午9:00", "2027年12月29日 9:00"],
        ["gone by", new Date(2026, 11, 29, 9, 0), "Dec 29, 2026, 9:00 AM", "2026年12月29日 上午9:00", "2026年12月29日 9:00"],
    ];
    // 時間和上午、下午中間是哪一種空白，看 ICU 的版本。/ Which kind of space stands before AM / PM depends on the ICU version.
    for (const [what, at, ...want] of cases) assert.deepEqual(["en", "zh-TW", "ja"].map((l) => momentText(at.toISOString(), l, now).replace(/\s/g, " ")), want, what);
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

test("made into their own, a row through groups is what the list shows: until it is no longer so, and without what was only for a while", () => {
    const [first, second] = ["2099-01-01T00:00:00Z", "2099-06-01T00:00:00Z"];
    const accounts = [{ id: 11, username: "pi", until: null }, { id: 12, username: "root", until: first }];
    const row = { id: 3, permission_type: "admin", allowed_target_usernames: accounts, expires_at: null as string | null, after_end: null as unknown };
    const own = (permission_type: string, expires_at?: string) => ({ shared_with_user_id: 3, permission_type, allowed_target_username_ids: [11], expires_at });
    const leads = { group: "leads", permission_type: "view", accounts: [], from: first };
    const cases: [string, Parameters<typeof ownShareBody>[0], ReturnType<typeof own>][] = [
        ["no end", row, own("admin")],
        ["an end", { ...row, expires_at: second }, own("admin", second)],
        // 先到期的是「管理」那個群組，之後只剩「檢視」：不能變成一直是「管理」。/ The group that gives ADMIN ends first and VIEW is left: it must not become ADMIN for good.
        ["the first of two groups ends", { ...row, after_end: leads }, own("admin", first)],
        ["and the second after it", { ...row, expires_at: second, after_end: leads }, own("admin", first)],
        ["raised for a while", { ...row, base_permission: "view" }, own("view")],
        ["nothing said", { id: 3 }, { ...own("view"), allowed_target_username_ids: [] }],
    ];
    for (const [what, given, body] of cases) assert.deepEqual(ownShareBody(given), body, what);
});
