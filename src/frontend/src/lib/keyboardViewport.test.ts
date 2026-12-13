import { test } from "node:test";
import assert from "node:assert/strict";
import { IOS_TAB_KEYBOARD_STRIP, keyboardViewport, reserveBelow } from "./keyboardViewport.ts";

test("closed keyboard: the edge is the visible bottom", () => {
    assert.deepEqual(keyboardViewport(852, 852, 0), { open: false, bottom: 852, covered: 0 });
    // 位址列縮放不是鍵盤，但底緣跟著看得到的範圍 / the address bar moving is not a keyboard, yet the edge follows what is visible
    assert.deepEqual(keyboardViewport(852, 800, 0), { open: false, bottom: 800, covered: 0 });
});

test("open keyboard: the edge is the visual viewport's bottom, wherever it has panned", () => {
    assert.deepEqual(keyboardViewport(852, 516, 0), { open: true, bottom: 516, covered: 0 });
    assert.deepEqual(keyboardViewport(852, 516, 300), { open: true, bottom: 816, covered: 0 });
    assert.deepEqual(keyboardViewport(852, 516, 336), { open: true, bottom: 852, covered: 0 });
});

test("an installed iPhone app shrinks innerHeight with the keyboard: the tallest height seen still says open", () => {
    // innerHeight 跟著縮成 470 時，只比 innerHeight 會說收著 / with innerHeight shrunk to 470 too, innerHeight alone says closed
    assert.deepEqual(keyboardViewport(470, 470, 0), { open: false, bottom: 470, covered: 0 });
    assert.deepEqual(keyboardViewport(470, 470, 0, 818), { open: true, bottom: 470, covered: 0 });
    assert.deepEqual(keyboardViewport(818, 818, 0, 818), { open: false, bottom: 818, covered: 0 });
    assert.deepEqual(keyboardViewport(818, 760, 0, 818), { open: false, bottom: 760, covered: 0 }, "a small change is not a keyboard");
});

test("an iPhone browser tab reports the strip that covers the edge, only while the keyboard is open", () => {
    // Chrome 的錄影：可見高度 418，網址列從 410 開始 / Chrome recording: visible height 418, the strip starts at 410
    assert.deepEqual(keyboardViewport(756, 418, 0, 756, IOS_TAB_KEYBOARD_STRIP), { open: true, bottom: 418, covered: 12 });
    assert.deepEqual(keyboardViewport(682, 682, 0, 756, IOS_TAB_KEYBOARD_STRIP), { open: false, bottom: 682, covered: 0 }, "keyboard closed: no strip");
    assert.deepEqual(keyboardViewport(756, 418, 0, 756), { open: true, bottom: 418, covered: 0 }, "installed app: no strip");
});

test("the terminal's room is measured, so a scrolled document or a container taller than the window still lines up", () => {
    // 容器底在 852、特殊鍵列頂在 467 / area bottom 852, bar top 467
    assert.equal(reserveBelow(852, 467), 385);
    // 文件捲了 46px：容器底跟著上移，留的空間跟著變小 / document scrolled by 46: the area moved up, so less room
    assert.equal(reserveBelow(806, 467), 339);
    assert.equal(reserveBelow(400, 467), 0);
});
