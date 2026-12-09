import { test } from "node:test";
import assert from "node:assert/strict";
import { addDays, defaultKeyExpiry, expiryState, keyExpiryChoices, keyExpiryValue, lastKeyDate } from "./keyExpiry.ts";

const NOW = new Date(2026, 9, 24, 10, 0, 0); // local 2026-10-24 10:00
const DAY = 86_400_000;

test("a fixed lifetime or a date becomes the end of that local day", () => {
    assert.equal(addDays(30, NOW), "2026-11-23");
    assert.equal(keyExpiryValue("30", "", 0, NOW), new Date(2026, 10, 23, 23, 59, 59).toISOString());
    assert.equal(keyExpiryValue("custom", "2027-01-05", 0, NOW), new Date(2027, 0, 5, 23, 59, 59).toISOString());
    assert.equal(keyExpiryValue("custom", "", 0, NOW), undefined, "no date picked yet");
    assert.equal(keyExpiryValue("custom", "2026-10-23", 0, NOW), undefined, "yesterday");
    assert.equal(keyExpiryValue("custom", "soon", 0, NOW), undefined);
});

test("without a site limit a key may never expire, and a new key starts there", () => {
    assert.deepEqual(keyExpiryChoices(0), ["30", "90", "180", "365", "custom", "never"]);
    assert.equal(defaultKeyExpiry(0), "never");
    assert.equal(keyExpiryValue("never", "", 0, NOW), null, "null is what the API takes for never");
    assert.equal(keyExpiryValue("max", "", 0, NOW), undefined, "there is no limit to fill");
    assert.equal(lastKeyDate(0, NOW), undefined);
});

test("a site limit removes never and the longer lifetimes, and offers the limit itself", () => {
    assert.deepEqual(keyExpiryChoices(120), ["30", "90", "max", "custom"]);
    // 等於上限的固定天數也是 max：「那天結束」會超過上限。/ A fixed lifetime equal to the limit is `max`: the end of that day is past it.
    assert.deepEqual(keyExpiryChoices(90), ["30", "max", "custom"]);
    assert.deepEqual(keyExpiryChoices(7), ["max", "custom"]);
    assert.equal(defaultKeyExpiry(90), "max");
    assert.equal(keyExpiryValue("never", "", 90, NOW), undefined);
});

test("what is sent under a limit is always inside it", () => {
    for (const max of [1, 7, 30, 90, 365]) {
        const limit = NOW.getTime() + max * DAY;
        const whole = keyExpiryValue("max", "", max, NOW);
        assert.ok(whole && Date.parse(whole) <= limit && Date.parse(whole) > limit - 5 * 60_000, `max of ${max}`);
        for (const choice of keyExpiryChoices(max)) {
            if (choice === "max" || choice === "custom") continue;
            const v = keyExpiryValue(choice, "", max, NOW);
            assert.ok(typeof v === "string" && Date.parse(v) <= limit, `${choice} under ${max}`);
        }
        const last = lastKeyDate(max, NOW)!;
        const v = keyExpiryValue("custom", last, max, NOW);
        // 上限 1 天時最晚的日期是今天；今天結束還在未來，所以能送。/ With a 1-day limit the last date is today, whose end is still ahead.
        assert.ok(typeof v === "string" && Date.parse(v) <= limit, `the last date under ${max}`);
        assert.equal(keyExpiryValue("custom", addDays(max + 1, NOW), max, NOW), undefined, `past ${max}`);
    }
});

test("card state", () => {
    const now = NOW.getTime();
    assert.equal(expiryState(null, now), "none");
    assert.equal(expiryState(new Date(now - 1000).toISOString(), now), "expired");
    assert.equal(expiryState(new Date(now + 3 * 86_400_000).toISOString(), now), "soon");
    assert.equal(expiryState(new Date(now + 30 * 86_400_000).toISOString(), now), "ok");
});
