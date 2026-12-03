import assert from "node:assert/strict";
import { test } from "node:test";

import { keepTypingFocus, settledBlur } from "./desktopFocus.ts";

const tick = () => new Promise((r) => setTimeout(r, 5));

test("a blur that is refocused at once is not reported", async () => {
    let focused = false;
    let blurred = 0;
    const [onBlur] = settledBlur(() => focused, () => blurred++);
    onBlur();
    focused = true; // 點一下畫面：焦點馬上回來 / a click on the picture: focus comes straight back
    await tick();
    assert.equal(blurred, 0);
    focused = false;
    onBlur();
    await tick();
    assert.equal(blurred, 1, "focus really left");
});

test("a cancelled blur never reports", async () => {
    let blurred = 0;
    const [onBlur, cancel] = settledBlur(() => false, () => blurred++);
    onBlur();
    cancel();
    await tick();
    assert.equal(blurred, 0);
});

test("a press on the picture keeps focus; a press on a control keeps its default", () => {
    const press = (interactive: boolean) => {
        const seen = { prevented: false, focused: false };
        keepTypingFocus({ target: { closest: () => (interactive ? {} : null) } as unknown as EventTarget, preventDefault: () => { seen.prevented = true; } }, () => { seen.focused = true; });
        return seen;
    };
    assert.deepEqual(press(false), { prevented: true, focused: true });
    assert.deepEqual(press(true), { prevented: false, focused: true });
});
