// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { focusChain } from "./focusReturn.ts";

test("focus returns to the opener's own id, then each home in order", () => {
    assert.deepEqual(focusChain("card-1-device-7", "card-1-devices-fold card-1-give"), ["card-1-device-7", "card-1-devices-fold", "card-1-give"]);
    assert.deepEqual(focusChain("key-3-details", "key-3"), ["key-3-details", "key-3"]);
    assert.deepEqual(focusChain(null, "  a   b "), ["a", "b"]);
    assert.deepEqual(focusChain("a", "a b a"), ["a", "b"]);
    assert.deepEqual(focusChain(null, null), []);
});
