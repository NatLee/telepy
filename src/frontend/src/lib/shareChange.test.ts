import { test } from "node:test";
import assert from "node:assert/strict";
import { carryOut, openQuestion, type AboutToAsk, type ShareAnswer, type ShareChange } from "./shareChange.ts";

const ME = 8;
type Raw = Record<string, unknown>;

const held = { permission_type: "view", every_account: false, accounts: ["pi"], expires_at: null, group: null, group_id: null, personal: false, owner: null };
/** 清單上的一個人：被點名的，或跟著沒有的。/ One person on the list: the one it names, or one who loses it along with them. */
const loses = (id: number, username: string, named: boolean): Raw => ({ tunnel: { id: 1, name: "nas" }, person: { id, username }, group: null, named, more: false, before: held, after: null, later: null });
const dave = loses(5, "dave", true);
const erin = loses(6, "erin", false);
/** 自己的設定變了，能做的沒變。/ Their own settings change, and what they can do doesn't. */
const same = { ...dave, after: held };
const list = (seen: string, changes: Raw[], refused: string | null = null): Raw => ({ seen, changes, tokens: [], refused: refused && { error: "…", code: refused } });

const reply = (status: number, data: Raw): ShareAnswer => ({ res: new Response(null, { status }), data });
const look = (seen: string, changes: Raw[], refused: string | null = null) => reply(200, { ...list(seen, changes, refused), dry_run: true });
const changed = (seen: string, changes: Raw[], refused: string | null = null) => reply(409, { ...list(seen, changes, refused), error: "…", code: "share_changed" });
const done = reply(200, { message: "ok" });

/** 跑一次：伺服器照順序回 `answers`，人照順序答 `says`。回做了什麼、問了什麼。/ One run: the server answers in the order of `answers`, the person in that of `says`. Tells what was sent and what was asked. */
async function run(change: Partial<ShareChange>, answers: ShareAnswer[], says: (number[] | null)[] = []) {
    const [sent, asked, wrapped]: [string[], AboutToAsk[], string[]] = [[], [], []];
    const left = { answers: [...answers], says: [...says] };
    const result = await carryOut(
        {
            method: "DELETE",
            request: (keep) => ({ path: `/unshare/1/5${keep.length > 0 ? `?keep=${keep.join(",")}` : ""}` }),
            sending: async (go) => {
                const before = sent.length;
                const answer = await go();
                wrapped.push(...sent.slice(before));
                return answer;
            },
            ...change,
        },
        {
            me: ME,
            call: async (path, init) => {
                sent.push(`${init.method} ${path}${init.body ? ` ${init.body}` : ""}`);
                return left.answers.shift() ?? assert.fail(`nothing left to answer ${path}`);
            },
            ask: async (about) => {
                asked.push(about);
                return left.says.length > 0 ? left.says.shift()! : assert.fail("asked once too often");
            },
        },
    );
    assert.deepEqual(left, { answers: [], says: [] }, "all of it was used");
    return { result, sent, asked, wrapped };
}

test("a change is asked about only when there is something to say, once, and made with the list that was seen", async () => {
    const [ask, make] = ["DELETE /unshare/1/5?dry_run=true", (seen: string) => `DELETE /unshare/1/5?seen=${seen}`];
    const no = reply(403, { error: "…" });
    const more = reply(409, { error: "…", code: "leave_gives_more" });
    const again = changed("c", [dave], "leave_gives_more");
    const nothing = changed("c", [same]);
    type Case = [string, Partial<ShareChange>, ShareAnswer[], (number[] | null)[], { sent: string[]; stale: boolean[]; result: ShareAnswer | null }];
    const cases: Case[] = [
        ["nobody but the one it names", {}, [look("a", [dave]), done], [], { sent: [ask, make("a")], stale: [], result: done }],
        ["somebody else: yes", {}, [look("a", [dave, erin]), done], [[]], { sent: [ask, make("a")], stale: [false], result: done }],
        ["somebody else: no", {}, [look("a", [dave, erin])], [null], { sent: [ask], stale: [false], result: null }],
        ["always asked", { always: true }, [look("a", [dave]), done], [[]], { sent: [ask, make("a")], stale: [false], result: done }],
        ["the list says to ask", { always: (l) => l.seen === "a" }, [look("a", [dave]), done], [[]], { sent: [ask, make("a")], stale: [false], result: done }],
        ["the list says there is nothing to ask", { always: (l) => l.seen !== "a" }, [look("a", [dave]), done], [], { sent: [ask, make("a")], stale: [], result: done }],
        ["the list says to ask, and it would be refused", { always: () => true }, [look("a", [dave], "leave_gives_more"), more], [], { sent: [ask, make("a")], stale: [], result: more }],
        ["kept tokens go along", { always: true }, [look("a", [dave]), done], [[3, 4]], { sent: [ask, "DELETE /unshare/1/5?keep=3,4&seen=a"], stale: [false], result: done }],
        ["refused outright", { always: true }, [no], [], { sent: [ask], stale: [], result: no }],
        ["it changed meanwhile: the new list is asked about", {}, [look("a", [dave]), changed("b", [dave, erin]), done], [[]], { sent: [ask, make("a"), make("b")], stale: [true], result: done }],
        ["it changed twice", {}, [look("a", [dave, erin]), changed("b", [dave]), changed("c", [dave]), done], [[], [], []], { sent: [ask, make("a"), make("b"), make("c")], stale: [false, true, true], result: done }],
        // 到現在誰能做的都一樣：沒有東西好看，不拿空的問句來問。/ By now nobody can do anything else: there is nothing to read, and no empty question is asked.
        ["it changed meanwhile: by now it makes no difference to anybody", {}, [look("a", [dave, erin]), changed("b", [same]), done], [[]], { sent: [ask, make("a"), make("b")], stale: [false], result: done }],
        ["it changed meanwhile: by now it makes no difference, and it is always asked", { always: true }, [look("a", [dave]), changed("b", [same]), done], [[], []], { sent: [ask, make("a"), make("b")], stale: [false, true], result: done }],
        // 自己再試的那一次又撞到，而這次有東西要看：問，不是說做不成。/ The try made with nothing to read meets another change, and this time there is something: it is asked about, not given up.
        ["it changed twice: nothing to read at first, then somebody else", {}, [look("a", [dave, erin]), changed("b", [same]), changed("c", [dave, erin]), done], [[], []], { sent: [ask, make("a"), make("b"), make("c")], stale: [false, true], result: done }],
        ["it changed twice with nothing to read: tried once more, not on and on", {}, [look("a", [dave]), changed("b", [same]), nothing], [], { sent: [ask, make("a"), make("b")], stale: [], result: nothing }],
        ["it changed meanwhile: no", { always: true }, [look("a", [dave]), changed("b", [dave, erin])], [[], null], { sent: [ask, make("a")], stale: [false, true], result: null }],
        // 反正會被擋下來的：不問，讓拒絕自己說為什麼。/ It would be refused anyway: not asked, the refusal says why.
        ["it would be refused", { always: true }, [look("a", [dave, erin], "leave_gives_more"), more], [], { sent: [ask, make("a")], stale: [], result: more }],
        ["by now it would be refused", { always: true }, [look("a", [dave]), changed("b", [dave], "leave_gives_more"), more], [[]], { sent: [ask, make("a"), make("b")], stale: [false], result: more }],
        ["it keeps changing and would be refused: tried once more, not on and on", { always: true }, [look("a", [dave], "leave_gives_more"), changed("b", [dave], "leave_gives_more"), again], [], { sent: [ask, make("a"), make("b")], stale: [], result: again }],
        // 勾著要留的 token 留不住了：重新問，不能當作沒勾就把它收掉。/ A token ticked to stay can't be kept any more: asked again, never ended as if it hadn't been ticked.
        ["by now a kept token can't stay", { always: true }, [look("a", [dave]), changed("b", [dave], "cannot_keep"), done], [[3], []], { sent: [ask, "DELETE /unshare/1/5?keep=3&seen=a", make("b")], stale: [false, true], result: done }],
        // 這兩種拒絕，正是問了才有的答案：確認是本人、知道會照群組的。/ These two refusals are what the asking settles: confirming it is you, knowing that the group's applies.
        ["it has to be confirmed first", { always: true }, [look("a", [dave], "step_up_required"), done], [[]], { sent: [ask, make("a")], stale: [false], result: done }],
        ["the group gives more", { always: true }, [look("a", [dave], "back_to_group"), done], [[]], { sent: [ask, make("a")], stale: [false], result: done }],
    ];
    for (const [what, change, answers, says, want] of cases) {
        const { result, sent, asked, wrapped } = await run(change, answers, says);
        assert.deepEqual({ sent, stale: asked.map((a) => a.stale) }, { sent: want.sent, stale: want.stale }, what);
        assert.equal(result, want.result, what);
        assert.deepEqual(wrapped, sent.slice(1), `${what}: only what is really made is wrapped, not the asking`);
    }
});

test("a body goes along with the asking and with the change, and one's own line is no news when the change is about oneself", async () => {
    const mine = loses(ME, "me", false);
    const body = { permission_type: "view" };
    const patch: Partial<ShareChange> = { method: "PATCH", request: () => ({ path: "/share/1/5", body }) };
    const other = await run(patch, [look("a", [dave, mine]), done], [[]]);
    assert.deepEqual(other.sent, [`PATCH /share/1/5?dry_run=true ${JSON.stringify(body)}`, `PATCH /share/1/5?seen=a ${JSON.stringify(body)}`]);
    assert.deepEqual([other.asked[0].look.you.length, other.asked[0].look.others.length], [1, 0]);
    const leaving = await run({ yourself: true, always: true }, [look("a", [mine]), done], [[]]);
    assert.equal(leaving.asked[0].look.you.length, 0);
});

test("the answer always reaches the question that is open now, whoever kept the way to answer", async () => {
    const { ask, answer } = openQuestion<string>();
    const first = ask();
    answer("yes");
    assert.equal(await first, "yes");
    // 畫面上留著的是問第一題時拿到的 `answer`，回答的仍是現在這一題。/ What a screen kept since the first question still answers the one open now.
    const second = ask();
    answer(null);
    assert.equal(await second, null);
});

test("nobody waits forever: a new question, or closing after an answer, leaves none behind", async () => {
    const { ask, answer } = openQuestion<string>();
    answer("to nobody");
    const [first, second] = [ask(), ask()];
    assert.equal(await first, null, "the one before it is taken for a no");
    answer("yes");
    answer(null);
    assert.equal(await second, "yes", "the first answer counts");
});
