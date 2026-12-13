import { test } from "node:test";
import assert from "node:assert/strict";
import { keyboardViewport } from "./keyboardViewport.ts";

test("closed keyboard: nothing lifted", () => {
    assert.deepEqual(keyboardViewport(852, 852, 0), { open: false, offset: 0 });
    // 位址列縮放 / the address bar moving
    assert.deepEqual(keyboardViewport(852, 800, 0), { open: false, offset: 0 });
});

test("open keyboard, page not scrolled: lifted by the keyboard", () => {
    assert.deepEqual(keyboardViewport(852, 516, 0), { open: true, offset: 336 });
});

test("open keyboard, page scrolled to the bottom: still open, nothing lifted", () => {
    assert.deepEqual(keyboardViewport(852, 516, 336), { open: true, offset: 0 });
});

test("open keyboard, scrolled part-way: lifted by what is left, even under 80px", () => {
    assert.deepEqual(keyboardViewport(852, 516, 300), { open: true, offset: 36 });
});

test("overscroll never lifts below zero", () => {
    assert.deepEqual(keyboardViewport(852, 516, 350), { open: true, offset: 0 });
});
