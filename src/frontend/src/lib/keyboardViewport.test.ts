import { test } from "node:test";
import assert from "node:assert/strict";
import { keyboardViewport, reserveBelow } from "./keyboardViewport.ts";

test("closed keyboard: the edge is the visible bottom", () => {
    assert.deepEqual(keyboardViewport(852, 852, 0), { open: false, bottom: 852 });
    // 位址列縮放不是鍵盤，但底緣跟著看得到的範圍 / the address bar moving is not a keyboard, yet the edge follows what is visible
    assert.deepEqual(keyboardViewport(852, 800, 0), { open: false, bottom: 800 });
});

test("open keyboard: the edge is the visual viewport's bottom, wherever it has panned", () => {
    assert.deepEqual(keyboardViewport(852, 516, 0), { open: true, bottom: 516 });
    assert.deepEqual(keyboardViewport(852, 516, 300), { open: true, bottom: 816 });
    assert.deepEqual(keyboardViewport(852, 516, 336), { open: true, bottom: 852 });
});

test("the terminal's room is measured, so a scrolled document or a container taller than the window still lines up", () => {
    // 容器底在 852、特殊鍵列頂在 467 / area bottom 852, bar top 467
    assert.equal(reserveBelow(852, 467), 385);
    // 文件捲了 46px：容器底跟著上移，留的空間跟著變小 / document scrolled by 46: the area moved up, so less room
    assert.equal(reserveBelow(806, 467), 339);
    assert.equal(reserveBelow(400, 467), 0);
});
