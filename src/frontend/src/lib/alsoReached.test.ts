import { test } from "node:test";
import assert from "node:assert/strict";
import { alsoReached, goesBackTo, parseLook, whoLoses, whoText, withQuery, worthAsking, type Look, type ReachedLine } from "./alsoReached.ts";
import { accessText, momentText, type Move } from "./fallback.ts";
import { en, type TranslationKey } from "../locales/en.ts";
import { ja } from "../locales/ja.ts";
import { zhTW } from "../locales/zh-TW.ts";

const ME = 8;
const words = (all: Record<TranslationKey, string>) => (key: TranslationKey, vars?: Record<string, string | number>) =>
    Object.entries(vars ?? {}).reduce<string>((s, [k, v]) => s.split(`{${k}}`).join(String(v)), all[key]);

type Raw = Record<string, unknown>;
/** 伺服器說一個人有什麼；`group` = 經由哪個群組。/ What the server says someone holds; `group` = through which group. */
const held = (permission_type: string, accounts: string[] = [], group: string | null = null): Raw => ({
    permission_type,
    every_account: permission_type === "admin",
    accounts,
    expires_at: null,
    group,
    group_id: group ? 7 : null,
    personal: group !== null,
    owner: group ? "dave" : null,
});
const entry = (id: number, username: string, before: Raw | null, after: Raw | null, more: Raw = {}): Raw => ({
    tunnel: { id: 1, name: "nas" },
    person: { id, username, email: `${username}@example.com` },
    group: null,
    named: false,
    more: false,
    before,
    after,
    later: null,
    ...more,
});
const answer = (changes: Raw[], more: Raw = {}): Raw => ({ dry_run: true, seen: "4f1c", changes, tokens: [], refused: null, ...more });
const looked = (changes: Raw[], more: Raw = {}): Look => parseLook(answer(changes, more), ME)!;

const dave = (after: Raw | null = held("edit", ["pi"])) => entry(5, "dave", held("admin"), after, { named: true });
const inNight = (id: number, username: string) => entry(id, username, held("view", ["pi"], "night"), null);

/** 一行寫成一句，好比。/ One line as one sentence, to compare. */
const moved = (m: Move) => `${accessText(m.before, words(en))} → ${accessText(m.after, words(en))}${m.from ? ` from ${momentText(m.from, "en")}` : ""}`;
const brief = (l: ReachedLine) => `${whoText(l, words(en))}${l.people.length > 1 ? ` (${l.people.join(" ")})` : ""}: ${moved(l)}`;

test("nobody else is reached: there is nothing to show but what was asked for", () => {
    const { you, named, others } = looked([dave()]);
    assert.deepEqual([you, others], [[], []]);
    assert.deepEqual(named.map(brief), ["dave: Admin, every account → Edit, accounts pi"]);
});

test("the caller is told apart from the others, and those who change alike through one group are one line", () => {
    const { you, named, others } = looked([dave(), inNight(6, "erin"), entry(ME, "me", held("admin", [], "night"), null), inNight(9, "heidi"), entry(10, "ivan", held("view", [], "night"), null), entry(11, "judy", held("view", ["pi"], "day"), null)]);
    assert.deepEqual(you.map(moved), ["Admin, every account → no access"]);
    assert.equal(named.length, 1);
    assert.deepEqual(others.map(brief), [
        "2 people in night (erin heidi): View, accounts pi → no access",
        "ivan, through night: View, no accounts → no access",
        "judy, through day: View, accounts pi → no access",
    ]);
});

test("the caller is told even as one of a group the change is about: nobody can pick themselves here", () => {
    const lowered = { named: true };
    const { you, named } = looked([entry(6, "erin", held("admin", [], "leads"), held("view", [], "leads"), lowered), entry(ME, "me", held("admin", [], "leads"), held("view", [], "leads"), lowered)]);
    assert.deepEqual(you.map(moved), ["Admin, every account → View, no accounts"]);
    assert.deepEqual(named.map(brief), ["erin, through leads: Admin, every account → View, no accounts"]);
});

test("what is the same for now says from when; what differs both now and later says both", () => {
    const later = { from: "2099-12-31T10:30:00Z", before: held("view", ["pi"], "night"), after: null };
    const now = held("view", ["pi"], "night");
    const { others } = looked([entry(6, "erin", now, now, { later }), entry(9, "heidi", held("edit", [], "night"), null, { more: true, later: { ...later, before: null, after: held("admin", [], "night") } })]);
    assert.deepEqual(
        others.map((l) => [l.people[0], l.from, l.more]),
        [
            ["erin", "2099-12-31T10:30:00Z", false],
            ["heidi", null, false],
            ["heidi", "2099-12-31T10:30:00Z", true],
        ],
    );
    assert.match(brief(others[0]), /^erin, through night: View, accounts pi → no access from Dec 31, 2099/);
});

test("what is given for a while only says until when", () => {
    const [later, until] = ["2099-12-31T10:30:00Z", "2099-12-31T18:40:00Z"];
    const now = held("view", ["pi"], "night");
    const { others } = looked([
        entry(6, "erin", null, now, { more: true, until }),
        entry(9, "heidi", held("edit", [], "night"), null, { more: true, until, later: { from: later, before: null, after: now } }),
        entry(10, "ivan", null, now, { more: true, until: null }),
    ]);
    assert.deepEqual(
        others.map((l) => [l.people[0], l.from, l.until]),
        [
            ["erin", null, until],
            ["heidi", null, null],
            ["heidi", later, until],
            ["ivan", null, null],
        ],
        "of a change that takes away now and gives later, the end belongs to what is given",
    );
});

test("a group nobody is in is a line of its own", () => {
    const empty = { ...entry(0, "", held("view", ["pi"]), held("view", ["admin"])), person: null, group: { id: 7, name: "night", members: 0, personal: true, owner: "dave" } };
    assert.deepEqual(looked([empty]).others.map(brief), ["the group night: View, accounts pi → View, accounts admin"]);
});

test("who a line is about, in every language", () => {
    const line = (people: string[], group: string | null): ReachedLine => ({ ...looked([inNight(6, "erin")]).others[0], people, group });
    const cases: [ReachedLine, string, string, string][] = [
        [line(["erin"], null), "erin", "erin", "erin"],
        [line(["erin"], "night"), "erin, through night", "erin（經由群組 night）", "erin（グループ night 経由）"],
        [line(["erin", "heidi"], "night"), "2 people in night", "群組 night 的 2 個人", "グループ night の 2 人"],
        [line(["erin", "heidi"], null), "2 people", "2 個人", "2 人"],
        [line([], "night"), "the group night", "群組 night", "グループ night"],
    ];
    for (const [l, ...want] of cases) assert.deepEqual([en, zhTW, ja].map((all) => whoText(l, words(all))), want);
});

test("it is worth asking when somebody else, the caller or a tunnel token is hit, or it is asked about anyway; never when it would be refused all the same", () => {
    const token = { id: 3, name: "deploy", made_by: "frank", tunnel_id: 1, keep: false };
    const others = [dave(), inNight(6, "erin")];
    const cases: [string, Look, boolean, boolean?][] = [
        ["only the one it names", looked([dave()]), false],
        ["nobody at all", looked([]), false],
        ["somebody else", looked(others), true],
        ["the caller", looked([entry(ME, "me", held("admin"), null)]), true],
        ["a tunnel token ends", looked([dave()], { tokens: [token] }), true],
        ["it is asked about anyway", looked([dave()]), true, true],
        // 這幾種拒絕，問完就不是拒絕了：確認是本人、知道會照群組的、要留下的 token 重新勾過。/ These are no refusals once asked: confirming it is you, knowing that the group's applies, ticking again which tokens stay.
        ["it has to be confirmed first", looked(others, { refused: { code: "step_up_required", error: "…" } }), true],
        ["the group gives more", looked([dave()], { refused: { code: "back_to_group", error: "…" } }), true, true],
        ["a token to keep can't be kept", looked([dave()], { refused: { code: "cannot_keep", error: "…" }, tokens: [token] }), true],
        ["it would be refused", looked(others, { refused: { code: "leave_gives_more", error: "…" } }), false],
        ["it would be refused, without a code", looked(others, { refused: { error: "…" } }), false],
        ["asked about anyway, but it would be refused", looked([dave()], { refused: { code: "leave_gives_more", error: "…" } }), false, true],
    ];
    for (const [what, look, want, anyway] of cases) assert.equal(worthAsking(look, anyway ?? false), want, what);
    assert.deepEqual(cases[4][1].tokens, [{ id: 3, name: "deploy", madeBy: "frank" }]);
});

test("no longer shared with a group: who is locked out, and what the rest of its people have then", () => {
    const night = held("view", ["pi"], "night");
    const inIt = (id: number, username: string, before: Raw | null, after: Raw | null, more: Raw = {}) => entry(id, username, before, after, { named: true, ...more });
    const itself = { ...entry(0, "", held("view", ["pi"]), null, { named: true }), person: null, group: { id: 7, name: "night", members: 3, personal: true, owner: "dave" } };
    const cases: [string, Raw[], number, string[]][] = [
        ["everyone in it", [inIt(6, "erin", night, null), inIt(9, "heidi", night, null), itself], 2, []],
        ["the caller is one of them", [inIt(6, "erin", night, null), inIt(ME, "me", night, null), itself], 2, []],
        ["one goes by another group", [inIt(6, "erin", night, null), inIt(9, "heidi", held("edit", ["pi"], "night"), held("view", ["pi"], "day")), itself], 1, ["heidi, through night: Edit, accounts pi → View, accounts pi"]],
        ["the group's was to follow their own", [inIt(6, "erin", held("edit"), held("edit"), { later: { from: "2099-12-31T10:30:00Z", before: night, after: null } }), itself], 0, ["erin, through night: View, accounts pi → no access"]],
        ["nobody has it only through the group", [itself], 0, []],
        ["somebody whose own group is on it", [inIt(5, "dave", held("admin", [], "night"), null), inNight(6, "erin")], 1, []],
    ];
    for (const [what, changes, gone, rest] of cases) {
        const got = whoLoses(looked(changes));
        assert.deepEqual([got.gone, got.rest.map((l) => brief(l).replace(/ from .*/, ""))], [gone, rest], what);
    }
});

test("whose share ends goes by a group at once, or from some moment on, or by none", () => {
    const back = (after: Raw | null, more: Raw = {}) => goesBackTo(looked([entry(5, "dave", held("view", ["pi"]), after, { named: true, ...more })]), 5);
    const ops = { permission: "admin", everyAccount: true, accounts: [], group: "ops", groupId: 7, owner: "dave", expiresAt: null, from: null };
    assert.deepEqual(back(held("admin", [], "ops"), { more: true }), { ...ops, more: true });
    assert.deepEqual(back(null, { more: true, later: { from: "2099-12-31T10:30:00Z", before: null, after: held("admin", [], "ops") } }), { ...ops, more: true, from: "2099-12-31T10:30:00Z" });
    assert.equal(back(null), null);
    assert.equal(goesBackTo(looked([dave(held("admin", [], "ops"))]), 99), null, "somebody else");
});

test("an answer that is not a list of who changes is none", () => {
    for (const raw of [null, undefined, "", [], {}, { seen: "4f1c" }, { changes: [] }, { seen: 7, changes: [] }, { message: "Tunnel shared successfully" }]) assert.equal(parseLook(raw, ME), null, JSON.stringify(raw));
    const odd = parseLook({ seen: "4f1c", changes: [null, 3, {}, { person: { id: "x" } }, dave()], tokens: [null, { id: 1 }] }, ME)!;
    assert.deepEqual([odd.named.length, odd.others.length, odd.tokens.length, odd.blocked], [1, 0, 0, false]);
});

test("alsoReached leaves nobody out: every person of the answer is in exactly one place", () => {
    const changes = [dave(), inNight(6, "erin"), entry(ME, "me", held("admin"), null), inNight(9, "heidi")];
    const { you, named, others } = alsoReached(parseLook(answer(changes), ME)!.changes, ME);
    assert.equal(you.length + named.flatMap((l) => l.people).length + others.flatMap((l) => l.people).length, changes.length);
});

test("what goes along is added to an address that may have a query already", () => {
    const cases: [string, string, string][] = [
        ["/tunnels/unshare/1/5", "dry_run=true", "/tunnels/unshare/1/5?dry_run=true"],
        ["/tunnels/unshare/1/5?back_to_group=true", "seen=4f1c", "/tunnels/unshare/1/5?back_to_group=true&seen=4f1c"],
    ];
    for (const [path, extra, want] of cases) assert.equal(withQuery(path, extra), want);
});
