import { test } from "node:test";
import assert from "node:assert/strict";
import { snugPadding } from "./snugBody.ts";

test("the bottom padding gives way by what doesn't fit, and only while nothing but padding is hidden", () => {
    for (const [overflow, pad, left, why] of [
        [0, 20, null, "it fits"],
        [6, 20, 13, "6 px over: 6 of the padding's 20 go, and one more for what scrollHeight rounded away"],
        [19, 20, 0, "all but the last pixel of it"],
        [20, 20, 0, "exactly the padding"],
        [23, 22.5, 0, "a padding of 22.5 px measured as 23"],
        [21, 20, null, "more than the padding: real content is below, scroll as usual"],
        [6, 8, 1, "a dialog with less padding of its own"],
        [10, 8, null, "there, 10 px over is content already"],
        [3, 0, null, "one without any has nothing to give"],
    ] as const) assert.equal(snugPadding(overflow, pad), left, why);
});

test("a footer that grows takes the padding bit by bit: the dialog never gets shorter in one step", () => {
    const pad = 26, room = 12;
    // 內容、平常的留白和頁尾共要 `needs`，對話框最多長到 `max`。/ Content, the usual padding and the footer need `needs`; the dialog grows to `max`.
    const max = 700, tall = (footer: number) => {
        const needs = max - room + footer, over = Math.max(0, needs - max), left = snugPadding(over, pad);
        return Math.min(max, needs - (left === null ? 0 : pad - left));
    };
    const heights = Array.from({ length: 76 }, (_, footer) => tall(footer));
    for (const [i, h] of heights.entries()) if (i) assert.ok(h - heights[i - 1] >= -1, `${heights[i - 1]} → ${h} with a footer of ${i}`);
});
