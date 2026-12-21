// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { listOrder } from "./orderedList.ts";

// 每一列是一個找到過的競態（#728、#734 與它的審查）。/ Each row is a race found before (#728, #734 and its reviews).

test("a write's late answer cannot put older data back over a newer read already applied", () => {
    // 分頁 A 改名（回答很慢）；分頁 B 又改了；A 聽到通知重讀、套用了；A 的存檔回答才到。
    // Tab A renames (slow answer); tab B renames again; A hears of it, re-reads and applies; A's answer arrives last.
    const o = listOrder();
    const save = o.write();
    const reread = o.read();
    assert.equal(o.readDone(reread), true);
    assert.deepEqual(o.writeDone(save, { ok: true, answer: true }), { apply: false, reread: true }, "not applied, and read again: the applied read may predate the write");
});

test("a read sent mid-write may predate the write, so the write voids it and reads again", () => {
    const o = listOrder();
    const save = o.write();
    const midway = o.read();
    assert.deepEqual(o.writeDone(save, { ok: true, answer: true }), { apply: true, reread: true });
    assert.equal(o.readDone(midway), false, "the read from before the write must not put old data back");
    assert.equal(o.readDone(o.read()), true);
});

test("a read sent before the write and still on its way is voided, and the list is read again", () => {
    // 先送了讀取、寫入先回來：讀取作廢，而且要再讀（它要帶的別處變更還沒讀到）。/ A read sent first, the write answers
    // first: the read is voided and the list is read again (what it was to bring from elsewhere is unread).
    const o = listOrder();
    const before = o.read();
    const save = o.write();
    assert.deepEqual(o.writeDone(save, { ok: true, answer: true }), { apply: true, reread: true });
    assert.equal(o.readDone(before), false);
});

test("a write with nothing else on its way is applied and needs no read", () => {
    const o = listOrder();
    assert.deepEqual(o.writeDone(o.write(), { ok: true, answer: true }), { apply: true, reread: false });
});

test("two writes answering in the order they were sent: both are applied, then the list is read once", () => {
    // 通道群組連續排序兩次，照順序回來：第二次的不能被第一次作廢；但伺服器可能是倒過來寫的（B 再 A），兩個都做完後讀一次。
    // Two order changes answered in order: the first must not void the second; but the server may have written them the
    // other way round (B, then A), so once both are done the list is read once.
    const o = listOrder();
    const first = o.write();
    const second = o.write();
    assert.deepEqual(o.writeDone(first, { ok: true, answer: true }), { apply: true, reread: false }, "one still on its way: not yet");
    assert.deepEqual(o.writeDone(second, { ok: true, answer: true }), { apply: true, reread: true }, "the last overlapping write reads again");
    assert.deepEqual(o.writeDone(o.write(), { ok: true, answer: true }), { apply: true, reread: false }, "a later write on its own needs no read");
});

test("two writes, the second answering first: the first one's late answer cannot win", () => {
    const o = listOrder();
    const first = o.write();
    const second = o.write();
    assert.equal(o.writeDone(second, { ok: true, answer: true }).apply, true);
    assert.deepEqual(o.writeDone(first, { ok: true, answer: true }), { apply: false, reread: true });
});

test("a write's change (one item) is ordered like a whole list", () => {
    // 改一筆的回答也照順序：送出後才發、已套用的讀取比它新，晚到的改法不能蓋上去。/ An item-change answer is ordered too:
    // a read sent after it and already applied is newer, so the late change is not applied.
    const o = listOrder();
    const promote = o.write();
    const notified = o.read();
    assert.equal(o.readDone(notified), true);
    assert.deepEqual(o.writeDone(promote, { ok: true, answer: true }), { apply: false, reread: true });
});

test("a write that brings nothing back always reads again", () => {
    const o = listOrder();
    const add = o.write();
    const notified = o.read();
    assert.equal(o.readDone(notified), true);
    assert.deepEqual(o.writeDone(add, { ok: true, answer: false }), { apply: false, reread: true });
});

test("a failed write leaves the list alone unless the screen was changed first", () => {
    const o = listOrder();
    assert.deepEqual(o.writeDone(o.write(), { ok: false, answer: false }), { apply: false, reread: false });
    assert.deepEqual(o.writeDone(o.write(), { ok: false, answer: false, local: true }), { apply: false, reread: true });
});

test("a read failure is reported only while nothing newer was applied and it was not voided", () => {
    const o = listOrder();
    const stale = o.read();
    assert.equal(o.readDone(o.read()), true);
    assert.equal(o.readFailed(stale), false, "a stale read failing must not show an error");
    const voidedRead = o.read();
    o.writeDone(o.write(), { ok: true, answer: true });
    assert.equal(o.readFailed(voidedRead), false, "a voided read failing must not show an error either");
    assert.equal(o.readFailed(o.read()), true);
});

test("after a restart, the previous generation changes nothing", () => {
    // 分享視窗切走再切回（或換了通道）：舊的寫入晚到，不能作廢新一代的讀取，也不套用。/ The share dialog switches away
    // and back (or to another tunnel): an old write answering late neither voids the new generation's read nor applies.
    const o = listOrder();
    const oldWrite = o.write();
    const oldRead = o.read();
    o.restart();
    const fresh = o.read();
    assert.deepEqual(o.writeDone(oldWrite, { ok: true, answer: true }), { apply: false, reread: false });
    assert.equal(o.readDone(oldRead), false);
    assert.equal(o.readFailed(oldRead), false);
    assert.equal(o.readDone(fresh), true, "the new generation's read is still applied");
});
