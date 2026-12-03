import { test } from "node:test";
import assert from "node:assert/strict";
import { INTENT_TTL_MS, rememberBrowserStart, takeBrowserStart, type IntentStorage } from "./browserStartIntent.ts";

function memory(): IntentStorage & { data: Map<string, string> } {
    const data = new Map<string, string>();
    return { data, getItem: (k) => data.get(k) ?? null, setItem: (k, v) => void data.set(k, v), removeItem: (k) => void data.delete(k) };
}

test("only a click on Telepy's own button lets the page start by itself, once", () => {
    const s = memory();
    const url = "http://192.168.1.10:8080/admin";
    // 外來的連結：沒有記號。/ A link from outside: no entry.
    assert.equal(takeBrowserStart(7, url, s, 1000), false);
    // 按了按鈕：新頁面拿得到，而且只有一次。/ After the button: the new page gets it, once.
    rememberBrowserStart(7, url, s, 1000);
    assert.equal(takeBrowserStart("7", url, s, 1500), true);
    assert.equal(takeBrowserStart("7", url, s, 1600), false, "one use");
    assert.equal(s.data.size, 0, "nothing is left behind");
});

test("the entry is for that tunnel and that address, and expires", () => {
    const s = memory();
    const url = "http://192.168.1.10/";
    rememberBrowserStart(7, url, s, 0);
    assert.equal(takeBrowserStart(8, url, s, 10), false, "another tunnel");
    assert.equal(takeBrowserStart(7, "http://evil.example/", s, 10), false, "another address");
    assert.equal(takeBrowserStart(7, url + "x", s, 10), false);
    assert.equal(takeBrowserStart(7, url, s, INTENT_TTL_MS + 1), false, "too late");
    rememberBrowserStart(7, url, s, 100_000);
    assert.equal(takeBrowserStart(7, url, s, 99_000), false, "an entry from the future is not trusted");
    rememberBrowserStart(7, url, s, 200_000);
    assert.equal(takeBrowserStart(7, url, s, 200_000 + INTENT_TTL_MS), true, "the last moment still counts");
});

test("several clicks each get their own start; junk in storage is ignored", () => {
    const s = memory();
    rememberBrowserStart(1, "http://a/", s, 0);
    rememberBrowserStart(1, "http://a/", s, 5);
    rememberBrowserStart(2, "http://b/", s, 6);
    assert.equal(takeBrowserStart(1, "http://a/", s, 10), true);
    assert.equal(takeBrowserStart(2, "http://b/", s, 10), true);
    assert.equal(takeBrowserStart(1, "http://a/", s, 10), true);
    assert.equal(takeBrowserStart(1, "http://a/", s, 10), false);
    for (const junk of ["not json", "{}", "[1,null,{\"server\":7}]", "[{\"server\":\"7\",\"url\":\"http://a/\",\"at\":\"now\"}]"]) {
        s.data.set("telepy.browserStartIntent", junk);
        assert.equal(takeBrowserStart(7, "http://a/", s, 10), false, junk);
    }
    // 沒有儲存空間（伺服器端、被擋掉）：不記、也不自動開始。/ No storage: nothing remembered, nothing starts by itself.
    rememberBrowserStart(1, "http://a/", null, 0);
    assert.equal(takeBrowserStart(1, "http://a/", null, 0), false);
    // 最多留 8 筆。/ At most eight entries are kept.
    const many = memory();
    for (let i = 0; i < 20; i++) rememberBrowserStart(1, `http://h/${i}`, many, i);
    assert.equal(JSON.parse(many.data.get("telepy.browserStartIntent")!).length, 8);
    assert.equal(takeBrowserStart(1, "http://h/0", many, 30), false);
    assert.equal(takeBrowserStart(1, "http://h/19", many, 30), true);
});
