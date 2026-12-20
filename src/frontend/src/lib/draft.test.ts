import { test } from "node:test";
import assert from "node:assert/strict";
import { keepUnseen, pruneDraft, sameValue, withDraft } from "./draft.ts";

type Host = { label: string; port: number; notes: string | null; labels: string[] };
const saved: Host = { label: "nas", port: 22, notes: null, labels: ["home", "prod"] };

test("the same value: Object.is, and arrays element by element", () => {
    assert.ok(sameValue("a", "a") && sameValue(null, null) && sameValue(NaN, NaN));
    assert.ok(!sameValue("22", 22) && !sameValue(null, undefined) && !sameValue("", null));
    assert.ok(sameValue(["a", "b"], ["a", "b"]) && sameValue([], []));
    assert.ok(!sameValue(["a", "b"], ["b", "a"]) && !sameValue(["a"], ["a", "b"]) && !sameValue(["a"], "a"));
    // 只比一層。/ One level only.
    assert.ok(!sameValue([["a"]], [["a"]]) && !sameValue({ a: 1 }, { a: 1 }));
});

test("untouched fields follow the saved value, changed ones stay", () => {
    const draft: Partial<Host> = { notes: "rack 2" };
    assert.deepEqual(withDraft(saved, draft), { ...saved, notes: "rack 2" });
    // 別人改了沒動過的欄位：跟上；動過的留著。/ Someone else changed an untouched field: followed; the touched one stays.
    const later: Host = { ...saved, label: "nas-2", notes: "theirs" };
    assert.deepEqual(withDraft(later, draft), { ...saved, label: "nas-2", notes: "rack 2" });
    assert.deepEqual(withDraft(saved, {}), saved);
    // 改成「沒有」也是一個改動。/ Clearing a field is a change too.
    assert.equal(withDraft<Host>({ ...saved, notes: "x" }, { notes: null }).notes, null);
});

test("a field that equals the saved value leaves the draft", () => {
    assert.deepEqual(pruneDraft(saved, { label: "nas", port: 2222 }), { port: 2222 });
    assert.deepEqual(pruneDraft(saved, { labels: ["home", "prod"], notes: null }), {});
    assert.deepEqual(pruneDraft(saved, { labels: ["prod"] }), { labels: ["prod"] });
    // 存好之後（已存的值追上草稿）整份草稿消失。/ After the save lands the whole draft dissolves.
    const draft: Partial<Host> = { label: "box", port: 2222 };
    assert.deepEqual(pruneDraft(withDraft(saved, draft), draft), {});
});

test("nothing to drop returns the same object", () => {
    const draft: Partial<Host> = { port: 2222 };
    assert.equal(pruneDraft(saved, draft), draft);
    const empty: Partial<Host> = {};
    assert.equal(pruneDraft(saved, empty), empty);
    // 有東西可拿時不改原本的物件。/ Dropping never changes the object passed in.
    const mixed: Partial<Host> = { label: "nas", port: 2222 };
    assert.notEqual(pruneDraft(saved, mixed), mixed);
    assert.deepEqual(mixed, { label: "nas", port: 2222 });
});

test("a caller's own comparison decides what counts as unchanged", () => {
    const trimmed = (a: unknown, b: unknown) => (typeof a === "string" && typeof b === "string" ? a.trim() === b.trim() : sameValue(a, b));
    assert.deepEqual(pruneDraft(saved, { label: " nas ", port: 22 }, trimmed), {});
    assert.deepEqual(pruneDraft(saved, { label: " nas " }), { label: " nas " });
});

import { rebasePicks } from "./draft.ts";

test("a member draft replays the person's ticks on the list just read", () => {
    // 沒動過：就是新的清單。/ Untouched: simply the new list.
    assert.deepEqual(rebasePicks([1, 2], [1, 2], [2, 3]), [2, 3]);
    // 人取消了 1、勾了 9；別處拿掉 2、加了 3。/ The person unticked 1 and ticked 9; elsewhere 2 left and 3 came.
    assert.deepEqual(rebasePicks([2, 9], [1, 2], [1, 3]), [3, 9]);
    // 人勾的那個別處也加了：只出現一次。/ What the person ticked was added elsewhere too: once.
    assert.deepEqual(rebasePicks([1, 5], [1], [1, 5]), [1, 5]);
    // 人取消的那個別處也拿掉了。/ What the person unticked was removed elsewhere too.
    assert.deepEqual(rebasePicks([2], [1, 2], [2]), [2]);
    assert.deepEqual(rebasePicks([], [], []), []);
});

test("keepUnseen: a member the options list has not shown yet stays in what is saved (#661)", () => {
    // 另一個分頁新增金鑰 9 並放進群組：群組回覆有它，金鑰清單還沒有。/ Key 9 added elsewhere: the group has it, the list not yet.
    const members = [1, 2, 9];
    const shown = [1, 2, 3];
    // 人取消了 2、勾了 3：9 照樣送出。/ The person unticked 2 and ticked 3: 9 is still sent.
    assert.deepEqual(keepUnseen([1, 3], members, shown), [1, 3, 9]);
    // 沒動過：兩邊都帶上 9，比起來還是一樣（不送成員）。/ Untouched: both sides carry 9, still equal (no member list sent).
    assert.deepEqual(keepUnseen([1, 2], members, shown), keepUnseen([1, 2], members, shown));
    // 看得到的就照人的選擇。/ Shown members follow the person's choice.
    assert.deepEqual(keepUnseen([1], [1, 2], shown), [1]);
});
