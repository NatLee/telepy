import { test } from "node:test";
import assert from "node:assert/strict";
import { scrollsAlong, type ScrollBox } from "./stillPage.ts";

const list = (over: Partial<ScrollBox> = {}): ScrollBox => ({
    overflowX: "hidden", overflowY: "auto", scrollTop: 0, scrollLeft: 0,
    scrollHeight: 1000, scrollWidth: 300, clientHeight: 400, clientWidth: 300, ...over,
});

test("a list scrolls while it has room in the finger's direction", () => {
    assert.equal(scrollsAlong(list(), 0, -30), true, "at the top, dragging up scrolls down");
    assert.equal(scrollsAlong(list(), 0, 30), false, "at the top, dragging down has nowhere to go");
    assert.equal(scrollsAlong(list({ scrollTop: 600 }), 0, -30), false, "at the end, dragging up has nowhere to go");
    assert.equal(scrollsAlong(list({ scrollTop: 600 }), 0, 30), true);
    assert.equal(scrollsAlong(list({ scrollTop: 599.5 }), 0, -30), false, "a fractional end still counts as the end");
});

test("boxes that do not scroll never take the drag", () => {
    assert.equal(scrollsAlong(list({ overflowY: "visible" }), 0, -30), false);
    assert.equal(scrollsAlong(list({ overflowY: "hidden" }), 0, -30), false);
    assert.equal(scrollsAlong(list({ scrollHeight: 400 }), 0, -30), false, "content that fits");
    assert.equal(scrollsAlong(list(), 0, 0), false, "no movement");
});

test("a sideways drag uses the horizontal axis", () => {
    const row = list({ overflowX: "auto", overflowY: "hidden", scrollWidth: 700 });
    assert.equal(scrollsAlong(row, -30, 5), true);
    assert.equal(scrollsAlong(row, 30, 5), false);
    assert.equal(scrollsAlong({ ...row, scrollLeft: 400 }, -30, 5), false);
    assert.equal(scrollsAlong({ ...row, scrollLeft: 400 }, 30, 5), true);
});
