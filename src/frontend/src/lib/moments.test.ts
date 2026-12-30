import { test } from "node:test";
import assert from "node:assert/strict";
import { heldByRow } from "./fallback.ts";
import { parseAhead, stopsOf } from "./moments.ts";

test("a row's stops are now and every later change, and each says what is another than at the one before; accounts always stand in the same order", () => {
    const at = (day: number) => `2099-12-${day}T18:30:00.000Z`;
    const held = (permission_type: string, accounts: string[], group: [number, string] | null = null) => ({ permission_type, every_account: permission_type === "admin", accounts, group: group && group[1], group_id: group && group[0] });
    const [ops, leads]: [number, string][] = [[3, "ops"], [9, "leads"]];
    const row = (permission_type: string, names: string[], { until = null as string | null, groupId = null as number | null } = {}) => ({ now: heldByRow({ permission_type, allowed_target_usernames: names.map((username, id) => ({ id, username })) }), until, groupId });
    // 一站一行；「*」= 跟上一站不一樣。/ A stop a line; "*" = another than at the stop before.
    const told = (given: ReturnType<typeof row>, ahead: unknown) =>
        stopsOf(given, parseAhead(ahead)!).map(({ from, held: { permission, everyAccount, accounts }, group, news }) => {
            const mark = (is: boolean, what: string) => (is ? `*${what}` : what);
            return [from === null ? "now" : from.slice(8, 10), mark(news.permission, permission ?? "none"), mark(news.accounts, everyAccount ? "every" : accounts.join("+") || "-"), group && mark(news.group, group)].filter(Boolean).join(" ");
        });
    const cases: [string, ReturnType<typeof row>, unknown[], string[]][] = [
        ["it stays as it is: nothing to draw", row("edit", ["pi"]), [], []],
        ["the end the row shows says all there is", row("edit", ["pi"], { until: "2099-12-28T18:30:00Z" }), [{ from: at(28), held: null }], []],
        ["something is left at that end", row("edit", ["pi"], { until: at(28) }), [{ from: at(28), held: held("view", ["pi"], ops) }], ["now *edit *pi", "28 *view pi *ops"]],
        ["an end the row doesn't show", row("edit", ["pi"]), [{ from: at(28), held: null }], ["now *edit *pi", "28 *none *-"]],
        [
            "raised for a while, then by one group after the other, and the end is there as well",
            row("admin", ["pi"], { until: at(31) }),
            [{ from: at(27), held: held("edit", ["root", "pi"]) }, { from: at(28), held: held("edit", ["pi", "root"], ops) }, { from: at(29), held: held("edit", ["pi"], leads) }, { from: at(30), held: held("view", [], leads) }, { from: at(31), held: null }],
            ["now *admin *every", "27 *edit *pi+root", "28 edit pi+root *ops", "29 edit *pi *leads", "30 *view *- leads", "31 *none -"],
        ],
        [
            "through a group: which is said once it is another, and again when it is the row's own once more",
            row("view", ["pi"], { groupId: 3 }),
            [{ from: at(28), held: held("edit", ["pi"], ops) }, { from: at(29), held: held("edit", ["pi"], leads) }, { from: at(30), held: held("edit", ["pi"], ops) }],
            ["now *view *pi", "28 *edit pi", "29 edit pi *leads", "30 edit pi *ops"],
        ],
        ["a while with nothing", row("view", ["pi"], { until: at(28) }), [{ from: at(28), held: null }, { from: at(29), held: held("view", ["pi"], ops) }], ["now *view *pi", "28 *none *-", "29 *view *pi *ops"]],
    ];
    for (const [what, given, ahead, want] of cases) assert.deepEqual(told(given, ahead), want, what);
});

test("what a row will change to is told to those who manage the tunnel only: nothing told isn't nothing to tell", () => {
    for (const none of [null, undefined, {}, "soon"]) assert.equal(parseAhead(none), null, JSON.stringify(none));
    assert.deepEqual(parseAhead([null, 3, {}, { from: "" }, { from: "2099-12-31T04:00:00Z" }]), [{ from: "2099-12-31T04:00:00Z", held: { permission: null, everyAccount: false, accounts: [] }, group: null, groupId: null }]);
});
