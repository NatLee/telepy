import { test } from "node:test";
import assert from "node:assert/strict";
import { NO_HOLD, nextHold } from "./pageHold.ts";

test("the tallest page seen is kept while the condition stays the same", () => {
    let hold = nextHold(NO_HOLD, "10|", 600, 480);
    assert.equal(hold.height, 480);
    // 最後一頁只有 3 筆：不縮。/ A last page of 3 rows: no shrinking.
    hold = nextHold(hold, "10|", 600, 150);
    assert.equal(hold.height, 480);
    // 有一頁的列比較高（帳號名稱換行）：長高。/ A page with taller rows (wrapped account names): it grows.
    hold = nextHold(hold, "10|", 600, 510);
    assert.equal(hold.height, 510);
});

test("a new page size, search or width starts again from the page on screen", () => {
    const hold = nextHold(NO_HOLD, "10|", 600, 480);
    assert.equal(nextHold(hold, "25|", 600, 900).height, 900);
    assert.equal(nextHold(hold, "10|mac", 600, 96).height, 96, "a search with two matches is not held at ten rows");
    assert.equal(nextHold(hold, "10|", 360, 820).height, 820, "a narrower container reflows the rows");
    assert.equal(nextHold(hold, "10|", 720, 300).height, 300);
});
