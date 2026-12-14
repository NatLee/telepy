// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { backUrl, closeSteps, entryFromParams, markMatches, paramsWith, parseStamp, stampForLanding, stampForPush, urlKey } from "./inspector.ts";

const p = (qs: string) => new URLSearchParams(qs);

test("the URL says which key or device is open; key wins, unknown tabs fall back", () => {
    assert.deepEqual(entryFromParams(p("key=12&tab=devices")), { kind: "key", id: 12, tab: "devices" });
    assert.deepEqual(entryFromParams(p("key=12&tab=bogus")), { kind: "key", id: 12, tab: "overview" });
    assert.deepEqual(entryFromParams(p("device=5")), { kind: "device", id: 5, tab: null });
    assert.deepEqual(entryFromParams(p("device=5&tab=accounts")), { kind: "device", id: 5, tab: "accounts" });
    assert.deepEqual(entryFromParams(p("device=5&key=3")), { kind: "key", id: 3, tab: "overview" });
    for (const bad of ["key=0", "key=-1", "key=1.5", "key=abc", "device=", "key=99999999999999999999", ""]) assert.equal(entryFromParams(p(bad)), null, bad);
});

test("swapping the entry keeps other parameters and drops the previous entry's", () => {
    assert.equal(paramsWith(p("view=matrix&key=12&tab=devices"), { kind: "device", id: 5, tab: null }).toString(), "view=matrix&device=5");
    assert.equal(paramsWith(p("view=matrix&device=5&tab=accounts"), { kind: "key", id: 12, tab: "devices" }).toString(), "view=matrix&key=12&tab=devices");
    assert.equal(paramsWith(p("q=db&key=12"), { kind: "key", id: 12, tab: "overview" }).toString(), "q=db&key=12");
    assert.equal(paramsWith(p("q=db&key=12&tab=edit"), null).toString(), "q=db");
});

test("URLs compare regardless of parameter order", () => {
    assert.equal(urlKey("/tunnels/keys", p("key=1&tab=devices")), urlKey("/tunnels/keys", p("tab=devices&key=1")));
    assert.equal(urlKey("/tunnels/keys", p("")), "/tunnels/keys");
});

const K = (id: number, tab = "") => `/tunnels/keys?key=${id}${tab ? `&tab=${tab}` : ""}`;
const D = (id: number) => `/tunnels/keys?device=${id}`;

test("opening from the keys page starts a known flow; each push is one level up and remembers the level below", () => {
    const one = stampForPush(null, "/tunnels/keys", "f1");
    assert.deepEqual(one, { flow: "f1", depth: 1, prev: null, known: true });
    assert.equal(backUrl(one), null);
    assert.equal(closeSteps(one), 1);
    const two = stampForPush(one, K(1, "devices"), "unused");
    assert.deepEqual(two, { flow: "f1", depth: 2, prev: K(1, "devices"), known: true });
    assert.equal(backUrl(two), K(1, "devices"));
    assert.equal(closeSteps(two), 2);
});

test("the same URL on two levels keeps both levels apart (each entry has its own stamp)", () => {
    const a = stampForPush(null, "/tunnels/keys", "f");
    const b = stampForPush(a, D(5), "x");
    const c = stampForPush(b, K(1, "devices"), "x"); // back on device 5, one level higher
    assert.equal(c.depth, 3);
    assert.equal(backUrl(c), K(1, "devices"));
    assert.equal(closeSteps(c), 3);
});

test("landing without a stamp (direct link, reload) is level one; another page's mark makes its start known", () => {
    const pasted = stampForLanding(false, "g");
    assert.equal(backUrl(pasted), null);
    assert.equal(closeSteps(pasted), null);
    const fromTunnel = stampForLanding(true, "g");
    assert.equal(closeSteps(fromTunnel), 1);
    // 在起點不明的操作裡往上推，退得回來，但 ✕ 仍然只拿掉參數。/ Pushes inside an unknown flow go back, ✕ still drops parameters.
    const up = stampForPush(pasted, D(5), "x");
    assert.equal(backUrl(up), D(5));
    assert.equal(closeSteps(up), null);
});

test("stamps read back from history.state are validated", () => {
    assert.deepEqual(parseStamp({ flow: "f", depth: 2, prev: K(1), known: true }), { flow: "f", depth: 2, prev: K(1), known: true });
    assert.deepEqual(parseStamp({ flow: "f", depth: 1, prev: null }), { flow: "f", depth: 1, prev: null, known: false });
    for (const bad of [null, undefined, "x", {}, { flow: "f", depth: 0, prev: null }, { flow: "f", depth: 1.5, prev: null }, { flow: 1, depth: 1, prev: null }, { flow: "f", depth: 2, prev: 3 }]) {
        assert.equal(parseStamp(bad), null, JSON.stringify(bad));
    }
});

test("another page's mark counts only for that URL", () => {
    assert.equal(markMatches({ url: D(5) }, D(5)), true);
    assert.equal(markMatches({ url: D(5) }, D(6)), false);
    assert.equal(markMatches(null, D(5)), false);
});
