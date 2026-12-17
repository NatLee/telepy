import { test } from "node:test";
import assert from "node:assert/strict";
import { applyCheck, emptyKey, groupPorts, matchPort, portGroup, portName, portsErrorKey, portsToCheck, schemeState, shownGroup, sortPorts, splitPorts, withChecks, type DevicePort } from "./devicePorts.ts";

const port = (p: Partial<DevicePort> & { port: number }): DevicePort => ({ web: "maybe", scheme: "http", url: `http://localhost:${p.port}/`, title: null, proto: null, loopback_only: false, ...p });
const names: Record<number, string> = { 22: "SSH", 3000: "HTTP", 5432: "PostgreSQL", 8123: "Home Assistant" };
const known = (n: number) => names[n] ?? null;

test("web pages and the rest are told apart by having a URL", () => {
    const list = [port({ port: 3000, web: "seen", title: "Grafana" }), port({ port: 5173 }), port({ port: 22, web: "no", url: null, scheme: null, proto: "ssh" })];
    const { web, other } = splitPorts(list);
    assert.deepEqual(web.map((p) => p.port), [3000, 5173]);
    assert.deepEqual(other.map((p) => p.port), [22]);
});

test("a port is named by the scan first, then by what usually runs there", () => {
    assert.equal(portName(port({ port: 3000, title: "Grafana" }), known), "Grafana");
    assert.equal(portName(port({ port: 9999, web: "no", url: null, proto: "ssh" }), known), "SSH");
    assert.equal(portName(port({ port: 5432, web: "no", url: null }), known), "PostgreSQL");
    assert.equal(portName(port({ port: 8123, web: "usual" }), known), "Home Assistant");
    // 網頁 port 的「HTTP」不是名字。/ "HTTP" doesn't name a web port.
    assert.equal(portName(port({ port: 3000, web: "usual" }), known), null);
    assert.equal(portName(port({ port: 5173 }), known), null);
    // 還在猜的：不拿常見名稱冒充（確認後用頁面的標題）。/ A guess isn't named from the table (the check brings the real title).
    assert.equal(portName(port({ port: 8123, web: "usual", guess: true }), known), null);
    assert.equal(portName(applyCheck(port({ port: 8123, web: "usual", guess: true }), { port: 8123, scheme: "http", url: "http://localhost:8123/", title: "Home Assistant" }), known), "Home Assistant");
});

test("errors and the empty state", () => {
    assert.equal(portsErrorKey("device_offline"), "browser.ports.offline");
    assert.equal(portsErrorKey("ports_failed"), null);
    assert.equal(emptyKey({ listed: true }), "browser.ports.empty");
    assert.equal(emptyKey({ listed: false }), "browser.ports.noTool");
});

test("each port lands in one group, and the non-web ones are the ones without a URL", () => {
    const list = [port({ port: 3000, web: "seen" }), port({ port: 8123, web: "usual" }), port({ port: 5173 }), port({ port: 22, web: "no", url: null, scheme: null })];
    const g = groupPorts(list);
    assert.deepEqual([g.seen, g.usual, g.maybe, g.no].map((l) => l.map((p) => p.port)), [[3000], [8123], [5173], [22]]);
    // 有網址就打得開，就算分類說 no。/ A URL means it opens, whatever the class says.
    assert.equal(portGroup(port({ port: 9, web: "no" })), "maybe");
});

test("search matches the number or the name", () => {
    const p = port({ port: 8080, title: "Portainer" });
    assert.equal(matchPort(p, "", null), true);
    assert.equal(matchPort(p, "80", null), true);
    assert.equal(matchPort(p, ":8080", null), true);
    assert.equal(matchPort(p, "PORTAIN", "Portainer"), true);
    assert.equal(matchPort(port({ port: 5432, web: "no", url: null }), "postgres", "PostgreSQL"), true);
    assert.equal(matchPort(p, "grafana", "Portainer"), false);
});

test("the shown group follows the choice, then the first group that has ports", () => {
    const g = groupPorts([port({ port: 5173 }), port({ port: 22, web: "no", url: null })]);
    assert.equal(shownGroup(g, null), "maybe");
    assert.equal(shownGroup(g, "no"), "no");
    assert.equal(shownGroup(g, "seen"), "maybe");
    assert.equal(shownGroup(groupPorts([]), "usual"), "usual");
});

test("a check turns a guessed scheme into what answered, and silence keeps the guess", () => {
    // rpi 的 noVNC 開在 8006：照表猜 https，確認後是 http、帶標題、算網頁。/ noVNC on 8006: guessed https, really http.
    const novnc = port({ port: 8006, web: "usual", scheme: "https", url: "https://localhost:8006/", guess: true });
    const odd = port({ port: 9999, guess: true });
    const seen = port({ port: 3000, web: "seen", title: "Grafana", guess: false });
    const ssh = port({ port: 22, web: "no", url: null, scheme: null });
    assert.deepEqual(portsToCheck([seen, novnc, odd, ssh], new Map()), [8006, 9999], "only guesses with a URL");
    const done = applyCheck(novnc, { port: 8006, scheme: "http", url: "http://localhost:8006/", title: "noVNC" });
    assert.equal(done.url, "http://localhost:8006/");
    assert.equal(done.title, "noVNC");
    assert.equal(portGroup(done), "seen");
    assert.equal(schemeState(done, false), "sure");
    const quiet = applyCheck(odd, { port: 9999, scheme: null, url: null, title: null });
    assert.equal(quiet.url, "http://localhost:9999/", "silence keeps the guessed URL");
    assert.equal(schemeState(quiet, false), "silent");
    assert.equal(schemeState(novnc, false), "guess");
    assert.equal(schemeState(novnc, true), "checking");
    assert.equal(schemeState(seen, true), "sure", "a port the scan saw is never shown as checking");
    // 快取的結果在打開時就套上、排進網頁那類；已有答案的不再確認。/ Cached answers apply on open; answered ports aren't re-checked.
    const known = new Map([[8006, { port: 8006, scheme: "http" as const, url: "http://localhost:8006/", title: "noVNC" }]]);
    assert.deepEqual(withChecks([odd, novnc, seen], known).map((p) => [p.port, p.web]), [[3000, "seen"], [8006, "seen"], [9999, "maybe"]]);
    assert.deepEqual(portsToCheck([odd, novnc], known), [9999]);
    // 舊後端沒有 guess：什麼都不確認，也不標猜測。/ An older backend sends no `guess`: nothing is checked or marked.
    const old = port({ port: 8443, web: "usual", scheme: "https" });
    assert.deepEqual(portsToCheck([old], new Map()), []);
    assert.equal(schemeState(old, false), "sure");
    assert.deepEqual(sortPorts([ssh, odd, seen]).map((p) => p.port), [3000, 9999, 22]);
});
