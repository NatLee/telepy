import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { alsoReached, goesBackTo, handsOver, onlyGives, parseLook, whoLoses, whoText, withQuery, worthAsking, type Look, type ReachedLine } from "./alsoReached.ts";
import { accessText, parseHeld } from "./fallback.ts";
import type { Lasts, Move } from "./moments.ts";
import { en, type TranslationKey } from "../locales/en.ts";
import { ja } from "../locales/ja.ts";
import { zhTW } from "../locales/zh-TW.ts";

const ME = 8;
const [NOON, EVENING] = ["2099-12-31T04:00:00Z", "2099-12-31T10:40:00Z"];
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
    group_id: group ? ["night", "ops", "day", "leads"].indexOf(group) + 6 : null,
    personal: group !== null,
    owner: group ? "dave" : null,
});
/** 其中一刻：從什麼時候起、不改的話有什麼、改了有什麼、是不是比較多。/ One moment: since when, what is held without the change, what with it, and whether that is more. */
type At = [from: string | null, before: Raw | null, after: Raw | null, more?: boolean];
const entry = (id: number, username: string, steps: At[], more: Raw = {}): Raw => ({
    tunnel: { id: 1, name: "nas" },
    person: { id, username, email: `${username}@example.com` },
    group: null,
    named: false,
    steps: steps.map(([from, before, after, more = false]) => ({ from, before, after, more })),
    ...more,
});
const answer = (changes: Raw[], more: Raw = {}): Raw => ({ dry_run: true, seen: "4f1c", changes, tokens: [], refused: null, ...more });
const looked = (changes: Raw[], more: Raw = {}): Look => parseLook(answer(changes, more), ME)!;

const dave = (after: Raw | null = held("edit", ["pi"])) => entry(5, "dave", [[null, held("admin"), after]], { named: true });
const inNight = (id: number, username: string) => entry(id, username, [[null, held("view", ["pi"], "night"), null]]);

const clock = (iso: string) => iso.slice(11, 16);
const access = (h: Parameters<typeof accessText>[0]) => accessText(h, words(en));
/** 一行寫成一句，好比。/ One line as one sentence, to compare. */
const moved = (m: Move) => `${access(m.before)} → ${access(m.after)}${m.from ? ` from ${clock(m.from)}` : ""}${m.until ? ` until ${clock(m.until)}` : ""}`;
const brief = (l: ReachedLine) => `${whoText(l, words(en))}${l.people.length > 1 ? ` (${l.people.join(" ")})` : ""}: ${l.moves.map(moved).join("; ")}`;

test("nobody else is reached: there is nothing to show but what was asked for", () => {
    const { you, named, others } = looked([dave()]);
    assert.deepEqual([you, others], [[], []]);
    assert.deepEqual(named.map(brief), ["dave: Admin, every account → Edit, account pi"]);
});

test("the caller is told apart from the others, and those who change alike through one group are one line", () => {
    const { you, named, others } = looked([
        dave(),
        inNight(6, "erin"),
        entry(ME, "me", [[null, held("admin", [], "night"), null]]),
        inNight(9, "heidi"),
        entry(10, "ivan", [[null, held("view", [], "night"), null]]),
        entry(11, "judy", [[null, held("view", ["pi"], "day"), null]]),
    ]);
    assert.deepEqual(you.map(moved), ["Admin, every account → no access"]);
    assert.equal(named.length, 1);
    assert.deepEqual(others.map(brief), [
        "2 people in night (erin heidi): View, account pi → no access",
        "ivan, through night: View, no accounts → no access",
        "judy, through day: View, account pi → no access",
    ]);
});

test("the caller is told even as one of a group the change is about: nobody can pick themselves here", () => {
    const lowered: At[] = [[null, held("admin", [], "leads"), held("view", [], "leads")]];
    const { you, named } = looked([entry(6, "erin", lowered, { named: true }), entry(ME, "me", lowered, { named: true })]);
    assert.deepEqual(you.map(moved), ["Admin, every account → View, no accounts"]);
    assert.deepEqual(named.map(brief), ["erin, through leads: Admin, every account → View, no accounts"]);
});

test("every difference from now on is told, in turn, and only those who change alike all along are one line", () => {
    const [night, all] = [held("view", ["pi"], "night"), held("admin", [], "night")];
    const { others } = looked([
        entry(6, "erin", [[null, night, night], [NOON, night, null]]),
        entry(9, "heidi", [[null, held("edit", [], "night"), null], [NOON, null, all, true], [EVENING, null, null]]),
        entry(10, "ivan", [[null, night, night], [NOON, night, null]]),
        entry(11, "judy", [[null, night, night], [EVENING, night, null]]),
    ]);
    assert.deepEqual(others.map(brief), [
        "2 people in night (erin ivan): View, account pi → no access from 04:00",
        "heidi, through night: Edit, no accounts → no access; no access → Admin, every account from 04:00 until 10:40",
        "judy, through night: View, account pi → no access from 10:40",
    ]);
    assert.deepEqual(others[1].moves.map((m) => m.more), [false, true], "each says whether it is more");
});

test("what somebody has through two groups is a line for each: the name is followed by the group it is about", () => {
    const both = entry(6, "erin", [[null, held("edit", ["pi"], "night"), null], [NOON, held("view", ["pi"], "day"), null], [EVENING, null, null]]);
    assert.deepEqual(looked([both]).others.map(brief), ["erin, through night: Edit, account pi → no access", "erin, through day: View, account pi → no access from 04:00"]);
});

// 指令列讀的是同一張表（`src/cli/src/cmd/share/moments.rs`）：兩邊讀出來的要一樣。/ The command line reads the same table: both have to read a change the same way.
const table = JSON.parse(readFileSync(new URL("../../../backend-api/tests/data/access_steps.json", import.meta.url), "utf8")) as {
    held: Record<string, Raw | null>;
    cases: { what: string; steps: string[]; stretches: string[] }[];
    in_two: { what: string; told: string[]; until: string | null; stretches: string[] }[];
};

test("a change is read as the stretches in which it makes a difference, as the command line reads it", () => {
    const moment = (at: string) => `2099-12-31T${at}:00Z`;
    const named = (name: string) => (name in table.held ? table.held[name] : assert.fail(name));
    /** 「04:00 view → edit until 10:40」：從什麼時候起、改之前、改之後、到什麼時候為止。/ Since when, before, after, until when. */
    const read = (line: string) => {
        const [at, before, , after, , until] = line.split(" ");
        return { from: at === "now" ? null : moment(at), before: named(before), after: named(after), until: until === undefined ? null : moment(until) };
    };
    const told = (raw: Raw) => looked([{ ...entry(6, "erin", []), ...raw }]).changes[0].moves.map(({ from, before, after, until }) => ({ from, before, after, until }));
    const want = (stretches: string[]) => stretches.map(read).map(({ from, before, after, until }) => ({ from, before: parseHeld(before), after: parseHeld(after), until }));
    assert.ok(table.cases.length > 10 && table.in_two.length > 3);
    for (const { what, steps, stretches } of table.cases) assert.deepEqual(told({ steps: steps.map((line) => ({ ...read(line), more: false })) }), want(stretches), what);
    // 不說給你每一刻的：現在，和代表其他全部的那一刻。/ Where every moment isn't told to you: now, and the one that stands for all the others.
    for (const { what, told: both, until, stretches } of table.in_two) {
        const [now, later] = both.map(read);
        assert.deepEqual(told({ steps: null, more: true, before: now.before, after: now.after, later: later ?? null, until: until && moment(until) }), want(stretches), what);
    }
});

test("where only two moments are told, what is more is the later one", () => {
    const [night, all] = [held("view", ["pi"], "night"), held("admin", [], "night")];
    const two = (more: Raw) => looked([{ ...entry(6, "erin", []), steps: null, more: true, until: null, later: null, ...more }]).others.flatMap((l) => l.moves.map((m) => [m.from, m.more]));
    assert.deepEqual(two({ before: night, after: all }), [[null, true]]);
    assert.deepEqual(two({ before: all, after: null, later: { from: NOON, before: null, after: night } }), [[null, false], [NOON, true]]);
});

test("a group nobody is in is a line of its own", () => {
    const empty = { ...entry(0, "", [[null, held("view", ["pi"]), held("view", ["admin"])]]), person: null, group: { id: 7, name: "night", members: 0, personal: true, owner: "dave" } };
    assert.deepEqual(looked([empty]).others.map(brief), ["the group night: View, account pi → View, account admin"]);
});

test("who a line is about, in every language", () => {
    const line = (people: string[], group: string | null): ReachedLine => ({ people, group, moves: [] });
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
        ["the caller", looked([entry(ME, "me", [[null, held("admin"), null]])]), true],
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

test("a change that only gives is no dangerous step, and one that hands the tunnel over says so", () => {
    const token = { id: 3, name: "deploy", made_by: "frank", tunnel_id: 1, keep: false };
    const [view, edit, admin] = [held("view"), held("edit"), held("admin")];
    const gives = (id: number, username: string) => entry(id, username, [[null, view, edit, true]], { named: true });
    // (什麼情況, 清單, 只會多, 你自己管不了了) / (the case, the list, it only gives, you no longer manage it)
    const cases: [string, Look, boolean, boolean][] = [
        ["more for everyone", looked([gives(5, "dave"), gives(6, "erin")]), true, false],
        ["more now, and less from noon on", looked([entry(5, "dave", [[null, view, edit, true], [NOON, view, null]], { named: true })]), false, false],
        ["more for one, less for another", looked([gives(5, "dave"), inNight(6, "erin")]), false, false],
        ["a tunnel token ends", looked([gives(5, "dave")], { tokens: [token] }), false, false],
        ["you have more", looked([entry(ME, "me", [[null, view, edit, true]])]), true, false],
        ["you no longer manage it", looked([entry(ME, "me", [[null, admin, view]])]), false, true],
        ["only from noon on", looked([entry(ME, "me", [[null, admin, admin], [NOON, admin, null]])]), false, true],
        // 本來中午就管不了了：不是這個改動害的。/ They would no longer have managed it from noon on anyway: that isn't this change's doing.
        ["you lose what is left once you no longer manage it anyway", looked([entry(ME, "me", [[null, admin, admin], [NOON, view, null]])]), false, false],
    ];
    for (const [what, look, only, over] of cases) assert.deepEqual([onlyGives(look), handsOver(look)], [only, over], what);
});

test("no longer shared with a group: who is locked out, and what the rest of its people have then", () => {
    const [night, day] = [held("view", ["pi"], "night"), held("view", ["pi"], "day")];
    const inIt = (id: number, username: string, ...steps: At[]) => entry(id, username, steps, { named: true });
    const out = (id: number, username: string) => inIt(id, username, [null, night, null]);
    const itself = { ...inIt(0, "", [null, held("view", ["pi"]), null]), person: null, group: { id: 7, name: "night", members: 3, personal: true, owner: "dave" } };
    const cases: [string, Raw[], number, string[]][] = [
        ["everyone in it", [out(6, "erin"), out(9, "heidi"), itself], 2, []],
        ["the caller is one of them", [out(6, "erin"), out(ME, "me"), itself], 2, []],
        ["one goes by another group", [out(6, "erin"), inIt(9, "heidi", [null, held("edit", ["pi"], "night"), day]), itself], 1, ["heidi, through night: Edit, account pi → View, account pi"]],
        ["the group's was to follow their own", [inIt(6, "erin", [null, held("edit"), held("edit")], [NOON, night, null]), itself], 0, ["erin, through night: View, account pi → no access from 04:00"]],
        // 他們有的本來就會變少：一樣是現在就進不來了。/ What they had would have become less anyway: they are locked out now all the same.
        ["what they had was to become less", [inIt(6, "erin", [null, held("admin", [], "night"), null], [NOON, night, null]), itself], 1, []],
        ["they had it through two groups, and both go", [inIt(6, "erin", [null, held("edit", ["pi"], "night"), null], [NOON, day, null]), itself], 1, []],
        // 進不來一陣子，也是現在就進不來了；到什麼時候，列在下面。/ Locked out for a while is locked out all the same; until when is on the line below.
        ["locked out until another group takes over", [inIt(6, "erin", [null, night, null], [NOON, day, day]), out(9, "heidi"), itself], 2, ["erin, through night: View, account pi → no access until 04:00"]],
        ["nobody has it only through the group", [itself], 0, []],
        ["somebody whose own group is on it", [inIt(5, "dave", [null, held("admin", [], "night"), null]), inNight(6, "erin")], 1, []],
    ];
    for (const [what, changes, gone, rest] of cases) {
        const got = whoLoses(looked(changes));
        assert.deepEqual([got.gone, got.rest.map(brief)], [gone, rest], what);
    }
    // 「沒有人會失去存取」要對每一個人都是真的：現在或之後、跟著變的、你自己；沒有人在裡面的群組不算。
    // "Nobody loses access" has to be true of everybody: now or later, those who change along, and yourself. A group nobody is in doesn't count.
    const none: [string, Raw[], boolean][] = [
        ["nobody has it only through the group", [itself], true],
        ["one is left with less", [inIt(9, "heidi", [null, held("edit", ["pi"], "night"), day]), itself], true],
        ["one is locked out", [out(6, "erin"), itself], false],
        ["one loses it only later", [inIt(6, "erin", [null, held("edit"), held("edit")], [NOON, night, null]), itself], false],
        ["somebody in a group of theirs loses it", [inIt(5, "dave", [null, held("admin", [], "leads"), held("view", [], "ops")]), inNight(6, "erin")], false],
        ["you lose it", [inIt(ME, "me", [null, held("admin", [], "leads"), null])], false],
    ];
    for (const [what, changes, want] of none) assert.equal(whoLoses(looked(changes)).nobody, want, what);
});

test("whose share ends goes by a group at once, or from some moment on, or by none; and every later difference is told", () => {
    const by = (group: string, level: string, accounts: string[] = ["pi"]) => held(level, accounts, group);
    const [own, admin] = [held("view", ["pi"]), held("admin")];
    const until = (ends: string, has: Raw): Raw => ({ ...has, expires_at: ends });
    const back = (steps: At[], more: Raw = {}) => goesBackTo(looked([entry(5, "dave", steps, { named: true, ...more })]), 5);
    /** 到什麼時候為止：之後變成別的，還是就沒有了。/ Until when: whether it turns into something else then, or there is nothing left. */
    const lasts = (l: Lasts) => (l.until ? ` ${l.turns ? "until" : "ends"} ${clock(l.until)}` : "");
    const told = (b: ReturnType<typeof back>) =>
        b && [
            `${access(b.now)}${lasts(b.now)} → ${b.then.group}: ${access(b.then)}${b.then.more ? ", more" : ""}${b.then.from ? ` from ${clock(b.then.from)}` : ""}${lasts(b.then)}`,
            ...b.later.map((m) => `${m.group ?? "-"}: ${moved(m)}`),
            `${b.more ? "gives" : "takes"}${b.groups.length > 1 ? `, also through ${b.groups.slice(1).map((g) => g.name).join(" ")}` : ""}`,
        ];
    const cases: [string, At[], string[] | null][] = [
        ["nothing is left", [[null, own, null]], null],
        ["less, at once", [[null, held("edit", ["pi"]), by("ops", "view")]], ["Edit, account pi → ops: View, account pi", "takes"]],
        ["more, at once", [[null, own, by("ops", "admin", []), true]], ["View, account pi → ops: Admin, every account, more", "gives"]],
        // 現在比較少，本來的提升結束之後比較多：圖上看不出來，下面那行說。/ Less now, and more once the raise would have been over: the picture doesn't show it, the line below does.
        ["less now, more once a raise would have been over", [[null, admin, by("ops", "edit")], [NOON, own, by("ops", "edit"), true]], ["Admin, every account until 04:00 → ops: Edit, account pi", "ops: View, account pi → Edit, account pi from 04:00", "gives"]],
        ["only later, and no more than it would have been", [[null, own, null], [NOON, null, null], [EVENING, by("ops", "view"), by("ops", "view")]], ["View, account pi ends 04:00 → ops: View, account pi from 10:40", "takes"]],
        ["only later, and more", [[null, own, null], [NOON, null, by("ops", "admin", []), true]], ["View, account pi ends 04:00 → ops: Admin, every account from 04:00", "ops: no access → Admin, every account from 04:00", "gives"]],
        // 期限改早：右邊那一格畫的就是「從現在有的變成這樣」，標記在那一格上，下面不再說一次。/ An end made sooner: the card on the right is this very change, from what they have now; it carries the mark, and no line says it again.
        ["their own share ends sooner, and the group gives more", [[null, until(EVENING, own), until(NOON, own)], [NOON, until(EVENING, own), by("ops", "admin", []), true]], ["View, account pi ends 10:40 → ops: Admin, every account, more from 04:00", "gives"]],
        [
            "their own share ends sooner; one group gives the same, then another more",
            [[null, own, until(NOON, own)], [NOON, own, by("ops", "view")], [EVENING, own, by("leads", "admin", []), true]],
            ["View, account pi → ops: View, account pi from 04:00 until 10:40", "leads: View, account pi → Admin, every account from 10:40", "gives, also through leads"],
        ],
        [
            "one group and then another",
            [[null, held("edit", ["pi"]), by("ops", "view")], [NOON, held("edit", ["pi"]), by("leads", "view", ["root"])], [EVENING, held("edit", ["pi"]), null]],
            ["Edit, account pi → ops: View, account pi until 04:00", "leads: Edit, account pi → View, account root from 04:00", "-: Edit, account pi → no access from 10:40", "takes, also through leads"],
        ],
        // 中午起本來就會照群組的，傍晚它給的變少：兩邊一樣，下面不說；卡片上寫的不能說成一直有。/ From noon on they would have gone by the group anyway, and in the evening it gives less: the same on both sides, so no line says it; what a card says must not read as if it lasted.
        [
            "what the group gives becomes less, with or without this",
            [[null, own, by("ops", "edit"), true], [NOON, by("ops", "edit"), by("ops", "edit")], [EVENING, by("ops", "view", []), by("ops", "view", [])]],
            ["View, account pi until 04:00 → ops: Edit, account pi, more until 10:40", "gives"],
        ],
        ["a group hands over to another that gives the same", [[null, own, by("ops", "view", [])], [NOON, own, by("leads", "view", [])], [EVENING, own, null]], ["View, account pi → ops: View, no accounts ends 10:40", "-: View, account pi → no access from 10:40", "takes, also through leads"]],
        // 自己的分享到期，群組給的一樣：能做的沒有變，可是「自己的分享」就到那時候。/ Their own share ends and the group gives the same: nothing changes in what they can do, yet their own share is over by then.
        ["their own share ends, and the group gives the same", [[null, until(NOON, own), by("ops", "view")]], ["View, account pi ends 04:00 → ops: View, account pi", "takes"]],
        ["their own share ends first, and what the group gives later", [[null, until(NOON, own), by("ops", "view")], [EVENING, null, null]], ["View, account pi ends 04:00 → ops: View, account pi ends 10:40", "takes"]],
        ["a raise that is over before their own share is", [[null, until(EVENING, admin), by("ops", "admin", [])], [NOON, until(EVENING, own), by("ops", "admin", []), true]], ["Admin, every account until 04:00 → ops: Admin, every account", "ops: View, account pi → Admin, every account from 04:00", "gives"]],
    ];
    for (const [what, steps, want] of cases) assert.deepEqual(told(back(steps)), want, what);
    const after = { permission: "admin", everyAccount: true, accounts: [], group: "ops", groupId: 7, owner: "dave", expiresAt: null, more: true, from: null };
    const now = { permission: "view", everyAccount: false, accounts: ["pi"], until: EVENING, turns: true };
    assert.deepEqual(back([[null, own, by("ops", "admin", []), true], [EVENING, by("ops", "admin", []), by("ops", "admin", [])]]), { now, then: { ...after, until: null, turns: false }, later: [], groups: [{ id: 7, name: "ops", owner: "dave" }], more: true });
    // 只說得出兩刻的時候也一樣。/ The same where only two moments are told.
    assert.deepEqual(told(back([], { steps: null, more: true, before: own, after: null, later: { from: NOON, before: null, after: by("ops", "admin", []) }, until: null })), cases[5][2]);
    // 沒有列出每一刻的，群組給的到什麼時候寫在那一份裡。/ Where the moments aren't listed, until when the group gives it is written on what it gives.
    assert.deepEqual(told(back([], { steps: null, more: false, before: own, after: until(EVENING, by("ops", "view", [])), later: null, until: null })), ["View, account pi → ops: View, no accounts ends 10:40", "takes"]);
    assert.equal(goesBackTo(looked([dave(by("ops", "admin", []))]), 99), null, "somebody else");
});

test("only what a group then gives counts as more: an end made sooner may do that, one made later doesn't", () => {
    const by = (group: string, level: string) => held(level, ["pi"], group);
    const [view, edit, ops, admin] = [held("view", ["pi"]), held("edit", ["pi"]), by("ops", "view"), by("leads", "admin")];
    // undefined = 沒有群組讓對方進來。/ undefined = no group lets them in.
    const cases: [string, At[], boolean | undefined][] = [
        ["sooner, and the group gives more", [[null, view, view], [NOON, view, admin, true]], true],
        ["sooner, and first one group gives the same, then another more", [[null, view, view], [NOON, view, ops], [EVENING, view, admin, true]], true],
        ["sooner, and one group gives more, then another as well", [[null, view, view], [NOON, view, admin, true], [EVENING, view, by("ops", "edit"), true]], true],
        ["sooner, and the group gives the same", [[null, view, view], [NOON, view, ops]], false],
        ["sooner, and the group gives less", [[null, edit, edit], [NOON, edit, ops]], false],
        ["sooner, and no group lets them in", [[null, view, view], [NOON, view, null]], undefined],
        // 改晚的：多出來的是自己的分享給的，正是要做的事。/ Made later: what is more comes from their own share, which is the very thing asked for.
        ["later, with a group once it is over", [[null, edit, edit], [NOON, ops, edit, true], [EVENING, ops, ops]], false],
        ["without an end from now on", [[null, edit, edit], [NOON, ops, edit, true]], undefined],
    ];
    for (const [what, moments, want] of cases) assert.equal(goesBackTo(looked([entry(5, "erin", moments, { named: true })]), 5)?.more, want, what);
});

test("keeping somebody out takes every group that lets them in: each is told once, the one they go by first", () => {
    const by = (group: string, level: string) => held(level, ["pi"], group);
    const said = (name: string, owner: string | null) => ({ id: ["night", "ops", "day", "leads"].indexOf(name) + 6, name, members: 2, personal: owner !== null, owner });
    const [night, ops, day, leads] = [said("night", null), said("ops", "dave"), said("day", "frank"), said("leads", "dave")];
    const once: At[] = [[null, held("admin"), by("ops", "edit")]];
    const twice: At[] = [...once, [NOON, held("admin"), by("leads", "view")]];
    const cases: [string, At[], unknown, string[]][] = [
        ["only the one they go by", once, [ops], ["ops of dave"]],
        ["one that gives less is among them", once, [day, night, ops], ["ops of dave", "day of frank", "night"]],
        ["the moments name some of them as well", twice, [leads, night, ops], ["ops of dave", "leads of dave", "night"]],
        ["what can't be read is left out", once, [null, 3, { id: "x", name: "x" }, { id: 4 }, night], ["ops of dave", "night"]],
        // 伺服器沒說的話，就是每一刻寫著的那幾個。/ Where the server doesn't tell, those the moments name.
        ["not told", twice, null, ["ops of dave", "leads of dave"]],
    ];
    for (const [what, moments, via_groups, want] of cases) {
        const back = goesBackTo(looked([entry(5, "erin", moments, { named: true, via_groups })]), 5)!;
        assert.deepEqual(back.groups.map((g) => (g.owner === null ? g.name : `${g.name} of ${g.owner}`)), want, what);
    }
});

test("an answer that is not a list of who changes is none", () => {
    for (const raw of [null, undefined, "", [], {}, { seen: "4f1c" }, { changes: [] }, { seen: 7, changes: [] }, { message: "Tunnel shared successfully" }]) assert.equal(parseLook(raw, ME), null, JSON.stringify(raw));
    const odd = parseLook({ seen: "4f1c", changes: [null, 3, {}, { person: { id: "x" } }, dave()], tokens: [null, { id: 1 }] }, ME)!;
    assert.deepEqual([odd.named.length, odd.others.length, odd.tokens.length, odd.blocked], [1, 0, 0, false]);
});

test("alsoReached leaves nobody out: every person of the answer is in exactly one place", () => {
    const changes = [dave(), inNight(6, "erin"), entry(ME, "me", [[null, held("admin"), null]]), inNight(9, "heidi")];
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
