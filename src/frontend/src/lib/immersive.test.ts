import { test } from "node:test";
import assert from "node:assert/strict";
import { BAR_HIDDEN, barStep, DWELL_MS, escGoes, INTRO_MS, LINGER_MS, TOUCH_MS, viewOf, type BarEvent, type BarState } from "./immersive.ts";

const run = (events: BarEvent[], from: BarState = BAR_HIDDEN) => events.reduce(barStep, from);

test("viewOf: which layout the picture gets", () => {
    const none = { fill: false, wantFull: false, nativeFull: false, browserFull: false };
    assert.deepEqual(viewOf(none), { mode: "page", kind: null });
    assert.deepEqual(viewOf({ ...none, fill: true }), { mode: "fill", kind: null });
    assert.deepEqual(viewOf({ ...none, nativeFull: true }), { mode: "full", kind: "native" });
    assert.deepEqual(viewOf({ ...none, nativeFull: true, fill: true, browserFull: true }), { mode: "full", kind: "native" }, "Telepy's own full screen wins");
    assert.deepEqual(viewOf({ ...none, wantFull: true }), { mode: "full", kind: "window" }, "a browser without full screen fills the window");
    assert.deepEqual(viewOf({ ...none, fill: true, browserFull: true }), { mode: "full", kind: "browser" }, "F11 while filling");
    assert.deepEqual(viewOf({ ...none, browserFull: true }), { mode: "page", kind: null }, "F11 alone changes nothing");
});

test("escGoes: only Telepy's own full screen without the key lock loses Esc", () => {
    assert.equal(escGoes("native", true), "remote");
    assert.equal(escGoes("native", false), "leaves");
    assert.equal(escGoes("browser", false), "remote");
    assert.equal(escGoes("window", false), "remote");
    assert.equal(escGoes(null, false), "remote");
});

test("the bar shows on entering full screen and then goes away", () => {
    let s = run([{ type: "enter", at: 1000 }]);
    assert.equal(s.shown, true);
    s = barStep(s, { type: "tick", at: 1000 + INTRO_MS - 1, busy: false });
    assert.equal(s.shown, true, "not yet");
    s = barStep(s, { type: "tick", at: 1000 + INTRO_MS, busy: false });
    assert.deepEqual(s, BAR_HIDDEN);
});

test("a leave right after entering does not cut the first seconds short", () => {
    // 按下全螢幕後版面變了，滑鼠沒動也會收到「離開」。/ The layout change sends a leave to a pointer that never moved.
    const s = run([{ type: "enter", at: 0 }, { type: "out", at: 40 }]);
    assert.deepEqual(s, { shown: true, due: INTRO_MS, next: "hide", hold: INTRO_MS });
    assert.equal(barStep(s, { type: "tick", at: 40 + LINGER_MS, busy: false }).shown, true);
    assert.deepEqual(barStep(s, { type: "tick", at: INTRO_MS, busy: false }), BAR_HIDDEN);
    // 先「進入」再「離開」也一樣。/ The same after an enter and then a leave.
    const t = run([{ type: "enter", at: 0 }, { type: "over", at: 30 }, { type: "out", at: 60 }]);
    assert.equal(t.due, INTRO_MS);
    // 過了那幾秒，離開就照平常的時間收。/ After those seconds a leave hides at the usual delay.
    assert.equal(barStep(t, { type: "out", at: INTRO_MS + 500 }).due, INTRO_MS + 500 + LINGER_MS);
    assert.deepEqual(barStep(t, { type: "away", at: 100 }), BAR_HIDDEN, "a press on the picture still hides at once");
});

test("the pointer has to rest on the handle; passing over it shows nothing", () => {
    let s = run([{ type: "handle", at: 0 }]);
    assert.equal(s.shown, false);
    assert.equal(s.due, DWELL_MS);
    assert.deepEqual(barStep(s, { type: "out", at: 50 }), BAR_HIDDEN, "left before the dwell: nothing scheduled");
    s = barStep(s, { type: "tick", at: DWELL_MS, busy: false });
    assert.deepEqual(s, { shown: true, due: null, next: null, hold: 0 });
});

test("leaving the bar hides it a little later, coming back cancels that", () => {
    const shown: BarState = { shown: true, due: null, next: null, hold: 0 };
    let s = barStep(shown, { type: "out", at: 100 });
    assert.equal(s.due, 100 + LINGER_MS);
    assert.deepEqual(barStep(s, { type: "over", at: 300 }), shown);
    assert.deepEqual(barStep(s, { type: "handle", at: 300 }), shown, "back on the handle keeps it");
    s = barStep(s, { type: "tick", at: 100 + LINGER_MS, busy: false });
    assert.deepEqual(s, BAR_HIDDEN);
});

test("an open menu keeps the bar until it closes", () => {
    let s = run([{ type: "tap", at: 0, touch: false }, { type: "out", at: 10 }]);
    s = barStep(s, { type: "tick", at: 10 + LINGER_MS, busy: true });
    assert.equal(s.shown, true);
    assert.equal(s.due, 10 + LINGER_MS + LINGER_MS);
    s = barStep(s, { type: "tick", at: s.due!, busy: false });
    assert.deepEqual(s, BAR_HIDDEN);
});

test("a tap toggles; a touch tap hides by itself, a touch on the picture hides at once", () => {
    let s = run([{ type: "tap", at: 0, touch: true }]);
    assert.deepEqual(s, { shown: true, due: TOUCH_MS, next: "hide", hold: 0 });
    assert.deepEqual(barStep(s, { type: "away", at: 20 }), BAR_HIDDEN);
    assert.deepEqual(barStep(s, { type: "tap", at: 30, touch: true }), BAR_HIDDEN, "a second tap closes it");
    s = run([{ type: "tap", at: 0, touch: false }]);
    assert.deepEqual(s, { shown: true, due: null, next: null, hold: 0 }, "a mouse click stays until the pointer leaves");
    assert.deepEqual(barStep(BAR_HIDDEN, { type: "over", at: 5 }), BAR_HIDDEN, "over a hidden bar means nothing");
});
