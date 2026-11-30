// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { compareTunnels, matchTunnel, parseQuery, pinnedFirst, tokenize, type MatchContext } from "./tunnelQuery.ts";
import type { Tunnel, TunnelHealth } from "../types/tunnel";

const NOW = Date.parse("2026-10-23T12:00:00Z");
const tunnel = (over: Partial<Tunnel>): Tunnel => ({
    id: 1, host_friendly_name: "nas", reverse_port: 1024, is_owner: true, can_edit: true, can_share: true, can_delete: true, ...over,
});
const ctx = (health: TunnelHealth): MatchContext => ({ health, now: NOW });
const match = (q: string, t: Tunnel, health: TunnelHealth = "online") => matchTunnel(t, parseQuery(q), ctx(health));

test("tokenize keeps quoted phrases", () => {
    assert.deepEqual(tokenize(`status:up "home lab" -shared:in`), ["status:up", "home lab", "-shared:in"]);
    assert.deepEqual(tokenize(`user:"bob smith"`), ["user:bob smith"]);
});

test("parse separates filters, text and invalid terms", () => {
    const q = parseQuery("Status:Offline,never nas port:abc foo:bar");
    assert.deepEqual(q.filters.map((f) => [f.key, f.values]), [["status", ["offline", "never"]]]);
    assert.deepEqual(q.text, ["nas"]);
    assert.deepEqual(q.invalid, ["port:abc", "foo:bar"], "unknown keys are reported, not searched");
    assert.deepEqual(parseQuery("fe80::1 10.0.0.1:22").text, ["fe80::1", "10.0.0.1:22"], "addresses stay text");
});

test("status, up/down and negation", () => {
    const t = tunnel({});
    assert.ok(match("status:degraded", t, "degraded"));
    assert.ok(match("status:up", t, "degraded"));
    assert.ok(!match("status:down", t, "degraded"));
    assert.ok(match("status:offline,never", t, "never"));
    assert.ok(!match("-status:never", t, "never"));
});

test("shared", () => {
    assert.ok(match("shared:in", tunnel({ is_owner: false })));
    assert.ok(match("shared:out", tunnel({ shared_with_count: 2 })));
    assert.ok(match("shared:no", tunnel({ shared_with_count: 0 })));
    assert.ok(!match("shared:no", tunnel({ is_owner: false })));
});

test("port exact, range and comparison", () => {
    const t = tunnel({ reverse_port: 1500 });
    assert.ok(match("port:1500", t));
    assert.ok(match("port:2000-1000", t), "reversed ranges work");
    assert.ok(match("port:>1024", t));
    assert.ok(!match("port:<1024", t));
});

test("lastseen counts connected tunnels as now and never as missing", () => {
    const old = tunnel({ last_seen_at: "2026-10-20T12:00:00Z" });
    assert.ok(match("lastseen:>2d", old, "offline"));
    assert.ok(!match("lastseen:<1d", old, "offline"));
    assert.ok(match("lastseen:<5m", tunnel({}), "online"));
    assert.ok(match("lastseen:never", tunnel({}), "never"));
    assert.ok(!match("lastseen:>1h", tunnel({}), "never"));
});

test("text matches name, description, port, IP and users", () => {
    const t = tunnel({
        description: "Plex in the garage",
        endpoint: { ip: "203.0.113.7", live: true, connected_at: "", last_seen_at: null },
        presence: { count: 1, sessions: [{ user: "alice", kind: "terminal", ip: null, since: "", client: null }] },
    });
    for (const q of ["NAS", "garage", "1024", "203.0", "alice", "ip:203.0.113", "user:ali", `"in the garage"`]) assert.ok(match(q, t), q);
    assert.ok(!match("nas basement", t), "all terms must match");
    // 經代理 / Docker 轉進來的裝置：gateway 看到的是內部位址，要找的是裝置回報的公網 IP 與內網 IP。
    // Behind a proxy / Docker forward the gateway's peer is internal: the reported public IP and the LAN IPs match.
    const internal = { scope: "private", country: null, org: null, asn: null, source: null };
    const hidden = tunnel({
        endpoint: { ip: "192.168.167.1", geo: internal, public_ip: "198.51.100.20", lan: [{ iface: "eth0", ip: "10.0.8.23", prefix: 24 }], live: true, connected_at: "", last_seen_at: null },
    });
    for (const q of ["ip:198.51.100", "198.51.100.20", "10.0.8.23"]) assert.ok(match(q, hidden), q);
    for (const q of ["ip:192.168.167", "192.168.167.1", "ip:10.0.8"]) assert.ok(!match(q, hidden), q);
    // 公網 IP 不明：內部位址不拿來充數。/ Unknown public IP: the internal peer does not stand in for it.
    const unknown = tunnel({ endpoint: { ip: "192.168.167.1", geo: internal, live: true, connected_at: "", last_seen_at: null } });
    assert.ok(!match("ip:192", unknown));
    // 裝置上的服務名稱（安裝代號）也找得到。/ A device's service name (the install id) finds it too.
    const named = tunnel({ device_install: { id: "k7m2q9xd", older: [] } });
    for (const q of ["k7m2q9xd", "telepy-k7m2q9xd", "telepy-k7m2"]) assert.ok(match(q, named), q);
});

test("status sort puts degraded first, lastseen puts never last", () => {
    const list = [
        tunnel({ id: 1, host_friendly_name: "a" }),
        tunnel({ id: 2, host_friendly_name: "b", last_seen_at: "2026-10-23T11:00:00Z" }),
        tunnel({ id: 3, host_friendly_name: "c" }),
        tunnel({ id: 4, host_friendly_name: "d", last_seen_at: "2026-10-01T00:00:00Z" }),
    ];
    const health: Record<number, TunnelHealth> = { 1: "never", 2: "offline", 3: "degraded", 4: "offline" };
    const c = (t: Tunnel) => ctx(health[t.id]);
    assert.deepEqual([...list].sort((x, y) => compareTunnels(x, y, "status", c)).map((t) => t.id), [3, 2, 4, 1]);
    assert.deepEqual([...list].sort((x, y) => compareTunnels(x, y, "lastseen", c)).map((t) => t.id), [3, 2, 4, 1]);
});

test("labels (tag: alias) and pins", () => {
    const t = tunnel({ labels: ["env=prod", "home"], pinned: true });
    assert.ok(match("label:home", t));
    assert.ok(match("tag:env=prod", t), "tag is an alias");
    assert.ok(!match("label:hom", t), "labels match exactly");
    assert.ok(match("hom", t), "free text matches inside labels");
    assert.ok(match("pinned:yes", t));
    assert.ok(match("pinned:no", tunnel({})));
    assert.deepEqual(parseQuery("pinned:maybe").invalid, ["pinned:maybe"]);
    const list = [tunnel({ id: 1 }), tunnel({ id: 2, pinned: true })];
    assert.deepEqual(list.sort(pinnedFirst).map((x) => x.id), [2, 1]);
});

test("group matches my group's name, none = ungrouped, and free text finds it", () => {
    const t = tunnel({});
    const inGroup = (q: string, group: string | null) => matchTunnel(t, parseQuery(q), { health: "online", now: NOW, group });
    assert.ok(inGroup("group:prod", "Prod"), "case-insensitive");
    assert.ok(inGroup(`group:"home lab"`, "Home lab"), "quoted names with spaces");
    assert.ok(!inGroup("group:prod", "Production"), "the whole name, not a prefix");
    assert.ok(inGroup("group:none", null));
    assert.ok(!inGroup("group:none", "Prod"));
    assert.ok(inGroup("-group:none", "Prod"));
    assert.ok(inGroup("prod", "Production"), "free text searches the group name too");
    assert.deepEqual(parseQuery("group:").invalid, ["group:"]);
});

test("label also matches the labels of the tunnel's group", () => {
    const t = tunnel({ labels: ["web"] });
    const m = (q: string, groupLabels?: string[]) => matchTunnel(t, parseQuery(q), { health: "online", now: NOW, group: "Prod", groupLabels });
    assert.ok(m("label:web"), "its own label");
    assert.ok(m("label:env=prod", ["env=prod"]), "its group's label");
    assert.ok(!m("label:env=prod"), "no group labels");
    assert.ok(!m("-label:env=prod", ["env=prod"]));
    assert.ok(m("env=prod", ["env=prod"]), "free text finds group labels");
});

test("warn: device warnings", () => {
    const facts = (...kinds: string[]) => ({ ip: "1.2.3.4", live: true, connected_at: "2026-10-23T10:00:00Z", last_seen_at: null, facts: { warnings: kinds.map((kind) => ({ kind, detail: "" })) } });
    const full = tunnel({ endpoint: facts("disk", "reboot") });
    const fine = tunnel({ endpoint: facts() });
    assert.ok(match("warn:disk", full));
    assert.ok(match("warn:memory,reboot", full));
    assert.ok(!match("warn:load", full));
    assert.ok(match("warn:any", full));
    assert.ok(!match("warn:any", fine));
    assert.ok(match("-warn:any", fine));
    assert.ok(!match("warn:any", tunnel({ endpoint: null })), "hidden endpoint = no warnings");
    assert.deepEqual(parseQuery("warn:cpu").invalid, ["warn:cpu"]);
});

test("os: and via: (device platform and way in)", () => {
    const ep = (facts: object | null, transport: "tcp" | "websocket" | null, live = true) => ({ ip: "1.2.3.4", live, transport, connected_at: "2026-10-23T10:00:00Z", last_seen_at: null, facts });
    const pi = tunnel({ endpoint: ep({ os: "Debian GNU/Linux 12 (bookworm)", kernel: "Linux 6.6.51", cpu_model: "Raspberry Pi 5 Model B Rev 1.0" }, "tcp") });
    const mac = tunnel({ endpoint: ep({ os: "macOS 15.1", kernel: "Darwin 24.1.0" }, "websocket", false) });
    assert.ok(match("os:raspberrypi", pi));
    assert.ok(match("os:linux", pi), "a Pi is Linux too");
    assert.ok(!match("os:linux", mac));
    assert.ok(match("os:macos,windows", mac));
    assert.ok(match("via:ssh", pi));
    assert.ok(match("via:http", mac), "offline keeps the last way in");
    assert.ok(match("via:wss", mac));
    assert.ok(match("-via:wss", pi));
    assert.ok(!match("via:ssh", tunnel({ endpoint: null })), "unknown = no match");
    // way_in 給每個看得到的人：看不到 endpoint 的 sharee 也能搜。/ way_in reaches every viewer, endpoint or not.
    const shared = tunnel({ endpoint: null, way_in: { setup: "websocket", last: "websocket", live: true, tls: true } });
    assert.ok(match("via:wss", shared) && !match("via:ssh", shared));
    const fresh = tunnel({ endpoint: null, way_in: { setup: "ssh", last: null, live: false, tls: null } });
    assert.ok(match("via:ssh", fresh), "never connected: how it was set up");
    assert.deepEqual(parseQuery("os:amiga via:pigeon").invalid, ["os:amiga", "via:pigeon"]);
});

test("make me a sandwich (xkcd 149)", () => {
    assert.equal(parseQuery("make me a sandwich").reply, "makeItYourself");
    assert.equal(parseQuery("  sudo make me a sandwich!").reply, "okay");
    assert.equal(parseQuery("SUDO Make Me A Sandwich.").reply, "okay");
    assert.deepEqual(parseQuery("sudo make me a sandwich").text, []);
    // 只認整句；放在別的詞旁邊就是一般文字。/ Only the whole query counts.
    assert.equal(parseQuery("sandwich").reply, undefined);
    // 找 Tapi：叫它出來，不篩選。/ Looking for Tapi: calls it, filters nothing.
    assert.equal(parseQuery("tapi").reply, "tapi");
    assert.equal(parseQuery("  Where is Tapi?").reply, "tapi");
    assert.equal(parseQuery("where's tapi").reply, "tapi");
    assert.deepEqual(parseQuery("tapi").text, []);
    assert.equal(parseQuery("tapioca").reply, undefined);
    assert.equal(parseQuery("tapi status:online").reply, undefined);
    assert.equal(parseQuery("sudo make me a sandwich status:online").reply, undefined);
});
