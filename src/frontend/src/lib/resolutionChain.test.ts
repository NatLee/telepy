import { test } from "node:test";
import assert from "node:assert/strict";
import { near, physicalSize, resolutionChain, sizeText, type ChainInput } from "./resolutionChain.ts";

const HD = { width: 1920, height: 1080 };
const base: ChainInput = { screen: HD, ratio: 1, frame: HD, asked: HD, wanted: HD, remote: HD, full: true, hidpi: false };

test("a 1080p screen in full screen: pixel for pixel", () => {
    const c = resolutionChain(base);
    assert.equal(c.note, "exact");
    assert.equal(c.tone, "ok");
    assert.equal(c.weak, null);
    assert.equal(c.scaled, false);
});

test("in the window the frame is the smaller link", () => {
    const frame = { width: 1400, height: 800 };
    const c = resolutionChain({ ...base, full: false, frame, asked: frame, wanted: frame, remote: frame });
    assert.equal(c.note, "notFull");
    assert.equal(c.weak, "frame");
});

test("a Retina screen with HiDPI off gets the CSS size", () => {
    const css = { width: 1512, height: 982 };
    const c = resolutionChain({ ...base, screen: css, ratio: 2, frame: css, asked: css, wanted: css, remote: css });
    assert.deepEqual(c.physical, { width: 3024, height: 1964 });
    assert.equal(c.scaled, true);
    assert.equal(c.note, "hidpiOff");
    assert.equal(c.weak, "asked");
    const on = resolutionChain({ ...base, screen: css, ratio: 2, frame: css, asked: c.physical, wanted: c.physical, remote: c.physical, hidpi: true });
    assert.equal(on.note, "exact");
});

test("the site's limit is named when it made the request smaller", () => {
    const k4 = { width: 3840, height: 2160 };
    const c = resolutionChain({ ...base, screen: k4, frame: k4, wanted: k4, asked: { width: 2560, height: 1440 }, remote: { width: 2560, height: 1440 } });
    assert.equal(c.note, "siteLimit");
    assert.equal(c.tone, "warning");
    assert.equal(c.weak, "asked");
});

test("a fixed size chosen by the person is named, unless it happens to be the screen", () => {
    const fixed = { width: 1280, height: 720 };
    const c = resolutionChain({ ...base, fixed: true, asked: fixed, wanted: fixed, remote: fixed });
    assert.equal(c.note, "fixed");
    assert.equal(c.weak, "asked");
    assert.equal(resolutionChain({ ...base, fixed: true }).note, "exact");
});

test("a remote that decides, or did not follow", () => {
    const own = { width: 1600, height: 900 };
    assert.equal(resolutionChain({ ...base, asked: null, wanted: null, remote: own }).note, "remoteDecides");
    assert.equal(resolutionChain({ ...base, asked: null, wanted: null, remote: own, couldAsk: true }).note, "couldAsk", "VNC: a setting would make Telepy ask");
    const kept = resolutionChain({ ...base, remote: own });
    assert.equal(kept.note, "remoteKept");
    assert.equal(kept.weak, "remote");
    assert.equal(resolutionChain({ ...base, remote: null }).note, "waiting");
});

test("a remote that follows the frame but cannot be the device pixels still matches", () => {
    // 手機：devicePixelRatio 3，HiDPI 最多要 2 倍。/ A phone: ratio 3, HiDPI asks for at most 2×.
    const css = { width: 400, height: 800 };
    const asked = { width: 800, height: 1600 };
    const c = resolutionChain({ ...base, screen: css, ratio: 3, frame: css, asked, wanted: asked, remote: asked, hidpi: true });
    assert.equal(c.note, "matches");
    // 沒有 HiDPI 選項的畫面不說「打開 HiDPI」。/ No HiDPI advice where there is no HiDPI choice.
    assert.equal(resolutionChain({ ...base, screen: css, ratio: 2, frame: css, asked: css, wanted: css, remote: css, hidpi: null }).note, "matches");
});

test("rounding by the server is not a difference", () => {
    assert.equal(near({ width: 1919, height: 1080 }, { width: 1916, height: 1080 }), true);
    assert.equal(near({ width: 1920, height: 1080 }, { width: 1920, height: 1036 }), false);
    assert.equal(near(null, HD), false);
    assert.equal(resolutionChain({ ...base, remote: { width: 1920, height: 1078 } }).note, "exact");
    assert.deepEqual(physicalSize({ width: 1536, height: 864 }, 1.25), HD);
    assert.equal(sizeText({ width: 1512.4, height: 982 }), "1512×982");
    assert.equal(sizeText(null), "—");
});
