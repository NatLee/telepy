import { test } from "node:test";
import assert from "node:assert/strict";
import { addGone, goneSummary, shownOnly, splitShown } from "./shownSelection.ts";

test("a selection splits into what is offered and what is not, order kept", () => {
    assert.deepEqual(splitShown([5, 2, 9, 1], new Set([1, 2, 3])), { shown: [2, 1], gone: [5, 9] });
    assert.deepEqual(splitShown([], new Set([1])), { shown: [], gone: [] });
});

test("nothing to take off returns the very same array", () => {
    const picked = [1, 2];
    assert.equal(shownOnly(picked, [1, 2, 3]), picked);
    assert.deepEqual(shownOnly(picked, new Set([2])), [2]);
    assert.deepEqual(shownOnly(["a", "b"], []), []);
});

test("what went is reported once, with the name it had while it was offered", () => {
    const names = new Map([[2, "Ops"]]);
    const first = addGone([], [2, 7], names);
    assert.deepEqual(first, [{ id: 2, name: "Ops" }, { id: 7, name: null }]);
    assert.deepEqual(addGone(first, [7, 2], names), first, "the same ids again add nothing");
    assert.deepEqual(addGone(first, [8], new Map([[8, "SRE"]])).at(-1), { id: 8, name: "SRE" });
});

test("the notice lists the names it knows and counts the rest", () => {
    assert.deepEqual(goneSummary([{ id: 2, name: "Ops" }, { id: 7, name: null }, { id: 8, name: "SRE" }]), { names: ["Ops", "SRE"], unnamed: 1 });
    assert.deepEqual(goneSummary([]), { names: [], unnamed: 0 });
});
