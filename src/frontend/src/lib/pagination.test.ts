import { test } from "node:test";
import assert from "node:assert/strict";
import { choicePage, clampPage, pageCount, pageRange, pageSlice, pageWindow } from "./pagination.ts";

test("page count, clamping and range", () => {
    assert.equal(pageCount(0, 10), 1);
    assert.equal(pageCount(10, 10), 1);
    assert.equal(pageCount(11, 10), 2);
    assert.equal(clampPage(0, 3), 1);
    assert.equal(clampPage(9, 3), 3);
    assert.equal(clampPage(Number.NaN, 3), 1);
    assert.deepEqual(pageRange(2, 10, 47), { from: 11, to: 20 });
    assert.deepEqual(pageRange(5, 10, 47), { from: 41, to: 47 });
    assert.deepEqual(pageRange(9, 10, 47), { from: 41, to: 47 });
    assert.deepEqual(pageRange(1, 10, 0), { from: 0, to: 0 });
});

test("slice follows the clamped page", () => {
    const items = Array.from({ length: 23 }, (_, i) => i);
    assert.deepEqual(pageSlice(items, 3, 10), [20, 21, 22]);
    assert.deepEqual(pageSlice(items, 7, 10), [20, 21, 22]);
    assert.deepEqual(pageSlice([], 1, 10), []);
});

test("page window keeps seven slots with gaps", () => {
    assert.deepEqual(pageWindow(1, 1), [1]);
    assert.deepEqual(pageWindow(3, 7), [1, 2, 3, 4, 5, 6, 7]);
    assert.deepEqual(pageWindow(1, 20), [1, 2, 3, 4, 5, "gap", 20]);
    assert.deepEqual(pageWindow(4, 20), [1, 2, 3, 4, 5, "gap", 20]);
    assert.deepEqual(pageWindow(10, 20), [1, "gap", 9, 10, 11, "gap", 20]);
    assert.deepEqual(pageWindow(17, 20), [1, "gap", 16, 17, 18, 19, 20]);
    assert.deepEqual(pageWindow(20, 20), [1, "gap", 16, 17, 18, 19, 20]);
});

test("a single-choice page appends the choice from another page, and keeps its room on its own page", () => {
    const items = Array.from({ length: 23 }, (_, i) => ({ id: i + 1 }));
    const ids = (xs: { id: number }[]) => xs.map((x) => x.id);
    // 選了第 1 頁的 5：第 1 頁留位置，第 2 頁把它接在最後。/ 5 (on page 1) chosen: room on page 1, appended on page 2.
    assert.deepEqual(choicePage(items, 1, 10, 5).ghost, { id: 5 });
    assert.equal(choicePage(items, 1, 10, 5).extra, undefined);
    const second = choicePage(items, 2, 10, 5);
    assert.deepEqual(ids(second.rows), [11, 12, 13, 14, 15, 16, 17, 18, 19, 20]);
    assert.deepEqual(second.extra, { id: 5 });
    assert.equal(second.ghost, undefined);
    // 沒選、或只有一頁：什麼都不加。/ Nothing chosen, or one page: nothing added.
    assert.deepEqual(choicePage(items, 1, 10, null), { rows: items.slice(0, 10) });
    assert.equal(choicePage(items.slice(0, 4), 1, 10, 2).ghost, undefined);
    // 選中的已被搜尋濾掉：不接。/ The choice filtered out by a search: not appended.
    assert.equal(choicePage(items.slice(0, 12), 2, 10, 20).extra, undefined);
});
