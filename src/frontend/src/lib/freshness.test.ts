// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { freshness } from "./freshness.ts";

test("a read sent before a change cannot put old data back after the change's re-read", () => {
    const f = freshness();
    const before = f.take(); // GET sent before the grant is withdrawn
    const change = f.take(); // DELETE …/grants/…
    const reread = f.take(); // the change's re-read
    assert.equal(f.accept(reread), true);
    assert.equal(f.accept(before), false);
    assert.equal(f.accept(change), false);
});

test("answers in order are all applied", () => {
    const f = freshness();
    const a = f.take();
    const b = f.take();
    assert.equal(f.accept(a), true);
    assert.equal(f.accept(b), true);
});

test("reset voids everything sent before (another device, or the same one reopened)", () => {
    const f = freshness();
    const oldSync = f.take();
    f.reset();
    const fresh = f.take();
    assert.equal(f.accept(oldSync), false);
    assert.equal(f.accept(fresh), true);
});

test("a change that went through voids reads sent before it finished; its own answer takes a new number", () => {
    const f = freshness();
    const during = f.take(); // a notification's GET while the change runs
    f.reset(); // the change went through
    const own = f.take(); // the change's answer / re-read
    assert.equal(f.accept(own), true);
    assert.equal(f.accept(during), false);
});

test("a failure only matters while nothing newer was applied", () => {
    const f = freshness();
    const old = f.take();
    const newer = f.take();
    assert.equal(f.wanted(old), true);
    assert.equal(f.accept(newer), true);
    assert.equal(f.wanted(old), false);
});

test("reset says whether it voided a read still on its way, so the change that read was for is read again", () => {
    const f = freshness();
    assert.equal(f.reset(), false, "nothing on its way");
    const reread = f.take(); // a re-read for a change in another tab
    assert.equal(f.reset(), true, "a local save voided it: read again after the save (#661)");
    assert.equal(f.accept(reread), false);
    const again = f.take();
    assert.equal(f.accept(again), true);
    assert.equal(f.reset(), false, "the read after the save was applied");
});

test("a save's late answer cannot replace a newer read that was already applied", () => {
    const f = freshness();
    const save = f.take(); // tab A sends a rename; its answer is slow
    const reread = f.take(); // tab B renames the key again, tab A is told and reads the list
    assert.equal(f.accept(reread), true, "the newer list is shown");
    assert.equal(f.accept(save), false, "the save's late answer must not put the older name back (#661 follow-up)");
    const before = f.take(); // a read sent before a save
    const save2 = f.take();
    assert.equal(f.accept(save2), true, "a save's answer with nothing newer applied is shown");
    assert.equal(f.accept(before), false, "and voids the reads sent before it");
});

test("a read sent while a save was in flight may predate it, so the save voids it", () => {
    const f = freshness();
    const save = f.take();
    const midway = f.take(); // sent while the save is in flight: the server may answer it before writing
    assert.equal(f.accept(save), true, "the save's answer is shown");
    f.reset(); // what the save does next, before reading again
    assert.equal(f.accept(midway), false, "the read from before the write must not put the old name back");
    assert.equal(f.accept(f.take()), true, "the re-read after the save is applied");
});
