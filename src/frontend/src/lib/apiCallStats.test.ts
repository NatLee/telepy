import { test } from "node:test";
import assert from "node:assert/strict";
import { bucketTotals, bucketize, emptyBuckets, fitBuckets, niceMax, shortCount, type StatHour } from "./apiCallStats.ts";

const now = new Date(2026, 11, 3, 16, 40, 0);
const hourAgo = (h: number, calls: number, errors = 0): StatHour => {
    const d = new Date(now.getTime() - h * 3_600_000);
    d.setMinutes(0, 0, 0);
    return { hour: d.toISOString().replace(".000Z", "Z"), calls, errors };
};

test("24 h is 24 hour buckets ending with the current hour, empty hours filled with 0", () => {
    const b = bucketize([hourAgo(0, 5, 1), hourAgo(23, 2), hourAgo(24, 99), hourAgo(3, 7)], "24h", now);
    assert.equal(b.length, 24);
    assert.equal(b[23].start.getHours(), 16);
    assert.deepEqual([b[23].calls, b[23].errors, b[20].calls, b[0].calls], [5, 1, 7, 2]);
    assert.deepEqual(bucketTotals(b), { calls: 14, errors: 1 }, "the hour before the range is left out");
    assert.equal(b.filter((x) => x.calls === 0).length, 21);
});

test("days are local calendar days, today last", () => {
    const b = bucketize([hourAgo(0, 3), hourAgo(16, 4), hourAgo(17, 10, 2), hourAgo(24 * 6 + 16, 1), hourAgo(24 * 7 + 17, 50)], "7d", now);
    assert.equal(b.length, 7);
    assert.deepEqual([b[6].start.getDate(), b[6].start.getHours(), b[6].unit], [3, 0, "day"]);
    assert.deepEqual([b[6].calls, b[5].calls, b[5].errors, b[0].calls], [7, 10, 2, 1], "00:40 today is today, 23:40 yesterday is yesterday");
    assert.equal(bucketTotals(b).calls, 18, "eight days ago is outside");
    assert.equal(emptyBuckets("30d", now).length, 30);
    assert.equal(emptyBuckets("90d", now)[0].start.getTime(), new Date(2026, 8, 5).getTime());
});

test("the axis top is a round number and big counts are shortened", () => {
    assert.deepEqual([0, 3, 5, 14, 20, 21, 86400, 100].map(niceMax), [4, 4, 5, 20, 20, 50, 100000, 100]);
    assert.deepEqual([0, 999, 1000, 1234, 86400, 2_592_000].map(shortCount), ["0", "999", "1K", "1.2K", "86K", "2.6M"]);
});

test("a narrow chart joins days into fewer bars without losing a call", () => {
    const days = bucketize([hourAgo(0, 3, 1), hourAgo(24 * 40, 10), hourAgo(24 * 89 + 16, 2)], "90d", now);
    assert.equal(fitBuckets(days, 600).length, 90, "wide enough: one bar a day");
    const joined = fitBuckets(days, 200);
    assert.equal(joined.length, 30, "40 bars fit, so three days a bar");
    assert.deepEqual(bucketTotals(joined), bucketTotals(days));
    const lastBar = joined[joined.length - 1];
    assert.deepEqual([lastBar.span, lastBar.last?.getDate(), lastBar.start.getDate(), lastBar.calls, lastBar.errors], [3, 3, 1, 3, 1], "the last bar ends today");
    assert.equal(fitBuckets(days, 0).length, 90, "not measured yet: unchanged");
});
