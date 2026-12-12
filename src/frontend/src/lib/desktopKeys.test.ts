import { test } from "node:test";
import assert from "node:assert/strict";
import { afterKey, FN_KEYS, heldMods, isMod, keysymOf, LOCK_TAP_MS, modFlags, MODS_OFF, PLAIN_KEYS, tapMod } from "./desktopKeys.ts";

test("every key has its own keysym", () => {
    const all = [...PLAIN_KEYS, ...FN_KEYS, "ControlLeft", "AltLeft", "ShiftLeft", "MetaLeft"] as const;
    const syms = all.map((k) => keysymOf(k));
    assert.equal(new Set(syms).size, all.length);
    assert.equal(keysymOf("Escape"), 0xff1b);
    assert.equal(keysymOf("F12"), 0xffc9);
    assert.ok(isMod("AltLeft"));
    assert.ok(!isMod("Tab"));
});

test("one tap arms a modifier for the next key only", () => {
    const a = tapMod(MODS_OFF, "ControlLeft", 9999);
    assert.equal(a.mods.ControlLeft, "armed");
    assert.equal(a.send, "down");
    assert.deepEqual(modFlags(a.mods), { ctrlKey: true, altKey: false, shiftKey: false, metaKey: false });
    const b = afterKey(a.mods);
    assert.deepEqual(b.release, ["ControlLeft"]);
    assert.deepEqual(b.mods, MODS_OFF);
});

test("a quick second tap locks, and a locked modifier outlives keys", () => {
    const a = tapMod(MODS_OFF, "AltLeft", 9999);
    const b = tapMod(a.mods, "AltLeft", LOCK_TAP_MS - 1);
    assert.equal(b.mods.AltLeft, "locked");
    assert.equal(b.send, null);
    const c = afterKey(b.mods);
    assert.deepEqual(c.release, []);
    assert.equal(c.mods, b.mods);
    assert.deepEqual(heldMods(c.mods), ["AltLeft"]);
    const d = tapMod(c.mods, "AltLeft", 9999);
    assert.equal(d.mods.AltLeft, "off");
    assert.equal(d.send, "up");
});

test("a slow second tap lets an armed modifier go", () => {
    const a = tapMod(MODS_OFF, "ShiftLeft", 9999);
    const b = tapMod(a.mods, "ShiftLeft", LOCK_TAP_MS + 1);
    assert.equal(b.mods.ShiftLeft, "off");
    assert.equal(b.send, "up");
});
