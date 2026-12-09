import { test } from "node:test";
import assert from "node:assert/strict";
import { factorText, hidpiFacts, sampleGlyph } from "./hidpiInfo.ts";

test("a 1× screen: the switch changes nothing", () => {
    const f = hidpiFacts({ width: 1920, height: 1080 }, 1, 2560);
    assert.equal(f.matters, false);
    assert.deepEqual(f.off, { width: 1920, height: 1080 });
    assert.deepEqual(f.on, f.off);
    assert.equal(f.limited, false);
});

test("a Retina laptop: on asks for the real pixels, and the site's limit is named when it bites", () => {
    const f = hidpiFacts({ width: 1512, height: 982 }, 2, 2560);
    assert.equal(f.matters, true);
    assert.deepEqual(f.physical, { width: 3024, height: 1964 });
    assert.deepEqual(f.off, { width: 1512, height: 982 });
    assert.deepEqual(f.wanted, { width: 3024, height: 1964 });
    assert.deepEqual(f.on, { width: 2560, height: 1663 }, "what a real xrdp session got at this size");
    assert.equal(f.limited, true);
    const free = hidpiFacts({ width: 1512, height: 982 }, 2, 3840);
    assert.deepEqual(free.on, free.wanted);
    assert.equal(free.limited, false);
    assert.equal(hidpiFacts({ width: 1512, height: 982 }, 2, null).limited, false, "limit unknown: not claimed");
});

test("the factor is the screen's, at most 2", () => {
    assert.equal(hidpiFacts({ width: 1536, height: 864 }, 1.25, null).factor, 1.25);
    assert.deepEqual(hidpiFacts({ width: 1536, height: 864 }, 1.25, null).on, { width: 1920, height: 1080 });
    const phone = hidpiFacts({ width: 400, height: 800 }, 3, null);
    assert.equal(phone.factor, 2);
    assert.deepEqual(phone.on, { width: 800, height: 1600 });
    assert.deepEqual(phone.physical, { width: 1200, height: 2400 });
    assert.equal(factorText(2), "2");
    assert.equal(factorText(1.25), "1.25");
    assert.equal(factorText(1.5000001), "1.5");
});

test("the sample letter has more detail on the finer grid", () => {
    const coarse = sampleGlyph(8);
    const fine = sampleGlyph(16);
    assert.equal(coarse.length, 8);
    assert.equal(fine[0].length, 16);
    const ink = (g: boolean[][]) => g.flat().filter(Boolean).length;
    assert.ok(ink(coarse) >= 10 && ink(coarse) <= 30, `coarse ink ${ink(coarse)}`);
    assert.ok(ink(fine) > ink(coarse) * 2, "about four times the cells to draw with");
    // 左右對稱。/ Symmetric left to right.
    for (const g of [coarse, fine]) for (const row of g) assert.deepEqual(row, [...row].reverse());
    // 每一列都有墨的範圍：字母從上到下是連著的。/ Ink from top to bottom of the letter.
    assert.ok(fine.slice(2, 14).every((row) => row.some(Boolean)));
});
