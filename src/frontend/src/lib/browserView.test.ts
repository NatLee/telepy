import { test } from "node:test";
import assert from "node:assert/strict";
import { clampScreenSize, maxResolutionOf } from "./browserView.ts";

test("a request within the limit is untouched", () => {
    const s = { w: 1920, h: 1080, scale: 0 };
    assert.equal(clampScreenSize(s, 3840), s);
    assert.equal(clampScreenSize({ w: 3840, h: 2160, scale: 0 }, 3840).w, 3840);
    assert.equal(clampScreenSize(s, null), s, "an older backend sends no limit");
    assert.equal(clampScreenSize(s, 0), s);
});

test("a request above the limit shrinks keeping its shape, like the backend relay", () => {
    assert.deepEqual(clampScreenSize({ w: 5120, h: 2880, scale: 0 }, 3840), { w: 3840, h: 2160, scale: 0 });
    assert.deepEqual(clampScreenSize({ w: 3840, h: 2160, scale: 0.5 }, 2560), { w: 2560, h: 1440, scale: 0.5 });
    assert.deepEqual(clampScreenSize({ w: 1080, h: 3000, scale: 0 }, 2000), { w: 720, h: 2000, scale: 0 }, "a tall screen");
    assert.deepEqual(clampScreenSize({ w: 10000, h: 100, scale: 0 }, 2560), { w: 2560, h: 200, scale: 0 }, "never under the minimum side");
});

test("maxResolutionOf reads the start answer", () => {
    assert.equal(maxResolutionOf(3840), 3840);
    assert.equal(maxResolutionOf(undefined), null);
    assert.equal(maxResolutionOf("3840"), null);
    assert.equal(maxResolutionOf(0), null);
});
