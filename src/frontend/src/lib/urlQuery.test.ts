import { test } from "node:test";
import assert from "node:assert/strict";
import { urlQueryPopped, urlQuerySeen, urlQueryStart, urlQueryTyped } from "./urlQuery.ts";

test("fast typing is not put back by its own late reports", () => {
    let s = urlQueryStart("");
    s = urlQueryTyped(s, "d", "d");
    s = urlQueryTyped(s, "db", "db");
    s = urlQuerySeen(s, "d");
    assert.equal(s.q, "db");
    s = urlQuerySeen(s, "db");
    assert.deepEqual([s.q, s.pending], ["db", []]);
});

test("a URL changed some other way is followed", () => {
    let s = urlQueryStart("web");
    s = urlQuerySeen(s, "");
    assert.equal(s.q, "");
});

test("Back right after unsettled typing follows the entry it goes to, even when that value was one of ours (#661)", () => {
    let s = urlQueryStart("");
    s = urlQueryTyped(s, "d", "d");
    s = urlQueryTyped(s, "db", "db");
    // 上一頁到 q=d 的那一頁（剛好等於還沒回報的 "d"）。/ Back to an entry with q=d (equal to the unreported "d").
    s = urlQueryPopped(s, "d");
    assert.equal(s.q, "d");
    // 之前寫的 "db" 晚到：不算。/ The earlier "db" arrives late: ignored.
    s = urlQuerySeen(s, "db");
    assert.equal(s.q, "d");
    s = urlQuerySeen(s, "d");
    assert.deepEqual([s.q, s.seen, s.pending, s.popped], ["d", "d", [], null]);
    // 之後別的方式換掉照樣跟。/ Later changes are followed as usual.
    s = urlQuerySeen(s, "x");
    assert.equal(s.q, "x");
});

test("typing right after Back keeps the new keystrokes when the popped value arrives late", () => {
    let s = urlQueryStart("");
    s = urlQueryTyped(s, "x", "x");
    s = urlQueryPopped(s, "d");
    s = urlQueryTyped(s, "db", "db");
    s = urlQuerySeen(s, "d");
    assert.equal(s.q, "db");
    s = urlQuerySeen(s, "db");
    assert.deepEqual([s.q, s.pending], ["db", []]);
});

test("a write from before Back arriving late does not put back over new typing", () => {
    let s = urlQueryStart("");
    s = urlQueryTyped(s, "x", "x");
    s = urlQueryPopped(s, "d");
    s = urlQueryTyped(s, "db", "db");
    s = urlQuerySeen(s, "x");
    assert.equal(s.q, "db");
    s = urlQuerySeen(s, "d");
    assert.equal(s.q, "db");
    s = urlQuerySeen(s, "db");
    assert.deepEqual([s.q, s.pending], ["db", []]);
});
