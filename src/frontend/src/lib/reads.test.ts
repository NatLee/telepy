import assert from "node:assert/strict";
import { test } from "node:test";
import { reads } from "./reads.ts";

/** 一次問到一半的詢問：什麼時候、怎麼回答由測試決定。/ A question under way: the test decides when and how it is answered. */
function asked() {
    let answer!: (value: string | null) => void;
    let fail!: (error: unknown) => void;
    const promise = new Promise<string | null>((resolve, reject) => {
        answer = resolve;
        fail = reject;
    });
    return { ask: () => promise, answer, fail };
}

/** 一頁：畫面上的、有沒有在等、說過的失敗。/ A page: what it shows, whether it waits, the failures it said. */
function page() {
    const seen = { shown: "", waiting: false, said: [] as (string | undefined)[] };
    const r = reads((on) => {
        seen.waiting = on;
    });
    const read = (q: ReturnType<typeof asked>, quiet = false) => r.read(q.ask, (answer) => void (seen.shown = answer), { quiet, failed: (message) => void seen.said.push(message) });
    return { seen, r, read };
}

test("answers count in the order they were asked for", async () => {
    const { seen, read } = page();
    const [first, second] = [asked(), asked()];
    const [a, b] = [read(first), read(second, true)];
    second.answer("new");
    assert.equal(await b, "shown");
    assert.deepEqual(seen, { shown: "new", waiting: false, said: [] }, "whoever waited has a newer answer than the one asked for");
    first.answer("old");
    assert.equal(await a, "overtaken");
    assert.equal(seen.shown, "new", "a late older answer changes nothing");
});

test("nothing asked before another subject counts, not even that it failed", async () => {
    const { seen, r, read } = page();
    const [late, lost, next] = [asked(), asked(), asked()];
    const before = [read(late), read(lost)];
    r.reset();
    assert.equal(seen.waiting, false, "nobody waits for what no longer counts");
    const now = read(next);
    late.answer("the other tunnel");
    lost.fail(new Error("the other tunnel"));
    assert.deepEqual(await Promise.all(before), ["overtaken", "overtaken"]);
    assert.deepEqual(seen, { shown: "", waiting: true, said: [] }, "the read of the new subject is still waited for");
    next.answer("this tunnel");
    await now;
    assert.deepEqual(seen, { shown: "this tunnel", waiting: false, said: [] });
});

test("only a read somebody waits for shows that it runs and says when it fails", async () => {
    const { seen, read } = page();
    // [背景嗎、怎麼結束、結果、說了什麼] / [in the background, how it ends, the outcome, what is said]
    const rows: [boolean, (q: ReturnType<typeof asked>) => void, string, (string | undefined)[]][] = [
        [false, (q) => q.fail(new Error("no network")), "failed", ["no network"]],
        [false, (q) => q.answer(null), "failed", [undefined]],
        [true, (q) => q.fail(new Error("no network")), "failed", []],
        [true, (q) => q.answer(null), "failed", []],
    ];
    for (const [quiet, end, outcome, said] of rows) {
        Object.assign(seen, { shown: "kept", said: [] });
        const q = asked();
        const running = read(q, quiet);
        assert.equal(seen.waiting, !quiet);
        end(q);
        assert.equal(await running, outcome);
        assert.deepEqual(seen, { shown: "kept", waiting: false, said }, "what is on screen stays");
    }
});

test("a failure is not said while a later read is waited for", async () => {
    const { seen, read } = page();
    const [first, second] = [asked(), asked()];
    const [a, b] = [read(first), read(second)];
    first.fail(new Error("no network"));
    assert.equal(await a, "failed");
    assert.deepEqual(seen, { shown: "", waiting: true, said: [] });
    second.answer("here");
    await b;
    assert.deepEqual(seen, { shown: "here", waiting: false, said: [] });
});

test("an answer asked for before a change does not undo it", async () => {
    const list = { items: [] as string[] };
    const r = reads(() => {});
    const read = (q: ReturnType<typeof asked>) => r.read(q.ask, (answer) => void (list.items = answer.split(" ")), { quiet: true });
    const add = (item: string) => r.changed(() => void (list.items = [...list.items.filter((x) => x !== item), item]));
    const drop = (item: string) => r.changed(() => void (list.items = list.items.filter((x) => x !== item)));

    add("early");
    const [first, second, third] = [asked(), asked(), asked()];
    const a = read(first);
    // 問了之後才來的，與自己決定掉的。/ One that came after it was asked, and one decided meanwhile.
    add("new");
    drop("decided");
    const b = read(second);
    first.answer("decided other");
    await a;
    assert.deepEqual(list.items, ["other", "new"], "what came is there, what was decided stays away, what was before the question is the answer's to say");
    // 這一次是在它們之後問的：照它說的。/ This one was asked after them: it is as it says.
    second.answer("other");
    await b;
    assert.deepEqual(list.items, ["other"]);
    // 沒有在路上的讀取時不用記著。/ With no read on its way nothing is kept for later.
    add("later");
    const c = read(third);
    third.answer("other");
    await c;
    assert.deepEqual(list.items, ["other"]);
});

test("a change of the subject before is not carried over", async () => {
    const list = { items: [] as string[] };
    const r = reads(() => {});
    const [old, now] = [asked(), asked()];
    const before = r.read(old.ask, () => assert.fail("no longer counts"));
    r.changed(() => list.items.push("the other tunnel's"));
    r.reset();
    list.items = [];
    const after = r.read(now.ask, (answer) => void (list.items = [answer]));
    old.answer("");
    now.answer("this tunnel's");
    await Promise.all([before, after]);
    assert.deepEqual(list.items, ["this tunnel's"]);
});

test("a subject changed as an answer is put up takes nothing of the one before along", async () => {
    const list = { items: [] as string[] };
    const r = reads(() => {});
    const q = asked();
    const before = r.read(q.ask, () => {
        r.reset();
        list.items = ["this tunnel's"];
    });
    r.changed(() => list.items.push("the other tunnel's"));
    q.answer("the other tunnel");
    await before;
    assert.deepEqual(list.items, ["this tunnel's"]);
});
