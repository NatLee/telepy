import { test } from "node:test";
import assert from "node:assert/strict";
import { endsBy, maxShareDate, minShareDate, shareEndsIn, shareExpiryState, shareExpiryValue } from "./shareExpiry.ts";

const NOW = new Date(2026, 9, 24, 10, 0, 0); // local 2026-10-24 10:00

test("spans count from now, dates end at the end of a local day", () => {
    assert.equal(shareExpiryValue("never", "", NOW), null);
    assert.equal(shareExpiryValue("1h", "", NOW), new Date(2026, 9, 24, 11, 0, 0).toISOString());
    assert.equal(shareExpiryValue("7d", "", NOW), new Date(NOW.getTime() + 7 * 86_400_000).toISOString());
    assert.equal(shareExpiryValue("date", "2026-11-02", NOW), new Date(2026, 10, 2, 23, 59, 59).toISOString());
    assert.equal(shareExpiryValue("date", "", NOW), undefined, "no date picked yet");
    assert.equal(minShareDate(NOW), "2026-10-25");
});

test("an end that may only come sooner", () => {
    const latest = new Date(2026, 9, 26, 18, 0, 0).toISOString(); // two days and eight hours from NOW
    const can = (p: "1h" | "1d" | "7d" | "never", by: string | null) => endsBy(shareExpiryValue(p, "", NOW), by);
    assert.deepEqual([can("1h", latest), can("1d", latest), can("7d", latest), can("never", latest)], [true, true, false, false]);
    assert.deepEqual([can("7d", null), can("never", null)], [true, false], "there is no end now: any is sooner, none is no change");
    assert.equal(endsBy(latest, latest), true, "the end it has");
    // 一天算到那天結束：26 日 18:00 到期的，最晚選 25 日；本來就選到那天結束的，那天還選得到。
    // A day counts to its end: with an end at 18:00 on the 26th the last day is the 25th; one that was picked as the end of a day can be picked again.
    assert.equal(maxShareDate(latest), "2026-10-25");
    assert.equal(maxShareDate(shareExpiryValue("date", "2026-10-26", NOW)!), "2026-10-26");
});

test("state", () => {
    const now = NOW.getTime();
    assert.equal(shareExpiryState(null, now), "none");
    assert.equal(shareExpiryState("garbage", now), "none");
    assert.equal(shareExpiryState(new Date(now + 2 * 86_400_000).toISOString(), now), "ok");
    assert.equal(shareExpiryState(new Date(now + 3_600_000).toISOString(), now), "soon");
    assert.equal(shareExpiryState(new Date(now - 1000).toISOString(), now), "ending");
});

test("ends in, rounded", () => {
    const now = NOW.getTime();
    const at = (ms: number) => new Date(now + ms).toISOString();
    assert.equal(shareEndsIn(at(8 * 3_600_000 - 60_000), "en", now), "in 8 hours");
    assert.equal(shareEndsIn(at(3 * 86_400_000 - 60_000), "en", now), "in 3 days");
    assert.equal(shareEndsIn(at(90_000), "en", now), "in 2 minutes");
    assert.equal(shareEndsIn(at(10_000), "en", now), "in 1 minute");
});
