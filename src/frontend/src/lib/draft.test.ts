import { test } from "node:test";
import assert from "node:assert/strict";
import { pruneDraft, sameValue, withDraft } from "./draft.ts";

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
