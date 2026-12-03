import { test } from "node:test";
import assert from "node:assert/strict";
import { lineCount, squeezed, words } from "./textFit.ts";

const box = (top: number, h = 16, width = 20) => ({ top, bottom: top + h, width });

test("boxes that overlap vertically are one line, a code chip included", () => {
    assert.equal(lineCount([]), 0);
    assert.equal(lineCount([box(10), box(8, 20), box(11)]), 1, "a taller chip in the same line");
    assert.equal(lineCount([box(10), box(30), box(50)]), 3);
    assert.equal(lineCount([box(10), box(30, 16, 0)]), 1, "empty boxes don't count");
});

test("one or two characters a line is squeezed, ordinary wrapping is not", () => {
    assert.equal(squeezed("機器 token", 5), true);
    assert.equal(squeezed("給沒有人坐在前面的系統用", 2), false);
    assert.equal(squeezed("ab", 2), false, "too short to judge");
    assert.equal(squeezed("目的地看到的是裝置的位址", 3), false);
});

test("words keep names like tws-database and proxy:use whole", () => {
    const t = "帶 proxy:use 的 token 到 tws-database";
    assert.deepEqual(words(t).map((w) => t.slice(w.start, w.end)), ["proxy:use", "token", "tws-database"]);
    assert.deepEqual(words("a " + "x".repeat(30)).length, 0, "long ids and hashes may break");
});
