import { test } from "node:test";
import assert from "node:assert/strict";
import { TUNNEL_TABS, attentionItems, isTunnelPagePath, parseTunnelId, parseTunnelTab, rowNotes, rowNotesTarget, tunnelAttention, tunnelPageUrl, type AttentionKind } from "./tunnelPage.ts";
import { en } from "../locales/en.ts";
import type { TunnelEndpoint } from "../types/tunnel";

test("tabs and URLs", () => {
    assert.equal(TUNNEL_TABS[0], "overview");
    assert.equal(parseTunnelTab(null), "overview");
    assert.equal(parseTunnelTab("connection"), "connection");
    // 你連到裝置（connect）排在裝置連 Telepy（connection）前面，兩個是不同的分頁。/ You → device comes before device → Telepy; two tabs.
    assert.equal(parseTunnelTab("connect"), "connect");
    assert.ok(TUNNEL_TABS.indexOf("connect") < TUNNEL_TABS.indexOf("connection"));
    assert.equal(tunnelPageUrl(12, "connect"), "/tunnels/12?tab=connect");
    assert.equal(parseTunnelTab("pigeon"), "overview");
    // 舊的詳細資訊分頁名稱。/ The old details dialog's tab names.
    assert.equal(parseTunnelTab("general"), "settings");
    assert.equal(parseTunnelTab("connections"), "history");
    assert.equal(tunnelPageUrl(12), "/tunnels/12");
    assert.equal(tunnelPageUrl(12, "overview"), "/tunnels/12");
    assert.equal(tunnelPageUrl(12, "access"), "/tunnels/12?tab=access");
    for (const tab of TUNNEL_TABS) assert.ok(`tunnelPage.tab.${tab}` in en, tab);
});

test("only positive integer ids", () => {
    assert.equal(parseTunnelId("12"), 12);
    assert.equal(parseTunnelId(["7"]), 7);
    for (const bad of ["0", "-1", "1.5", "abc", "12abc", "", undefined, null, "9999999999999"]) assert.equal(parseTunnelId(bad as string), null, String(bad));
});

test("a tunnel page path is /tunnels/<digits> only", () => {
    assert.equal(isTunnelPagePath("/tunnels/12"), true);
    assert.equal(isTunnelPagePath("/tunnels/12/"), true);
    for (const p of ["/tunnels", "/tunnels/keys", "/tunnels/12/x", "/tunnels/terminal"]) assert.equal(isTunnelPagePath(p), false, p);
});

test("the overview flags the most urgent things first, each with its tab", () => {
    assert.deepEqual(attentionItems({}), []);
    const all = attentionItems({ hostKeyChanged: true, left: true, degraded: true, deviceWarnings: 2, olderInstall: 1, nameOk: false, accessRequests: 3 });
    assert.deepEqual(all.map((a) => [a.kind, a.tab]), [
        ["host_key", "identity"],
        // 在裝置上被移除了：去設定分頁（刪除在那裡）。/ Removed on the device: the settings tab, where delete is.
        ["left", "settings"],
        ["degraded", "device"],
        ["device_warning", "device"],
        ["older_install", "connection"],
        ["old_name", "settings"],
        ["access_requests", "access"],
    ]);
    // 機器是別人的就不再說主機金鑰；多出來的服務比舊名稱要緊。/ Claimed replaces the host-key line; an extra copy beats an old name.
    assert.deepEqual(attentionItems({ deviceClaimed: true, hostKeyChanged: true, extraInstall: 1, olderInstall: 2 }).map((a) => a.kind), ["claimed", "extra_install"]);
    for (const a of attentionItems({ deviceClaimed: true, left: true, degraded: true, deviceWarnings: 1, extraInstall: 1, nameOk: false, accessRequests: 1 })) assert.ok(a.key in en, a.key);
    assert.equal(attentionItems({ nameOk: true }).length, 0);
});

// 列表的一列（與卡片）只有一個「幾項待處理」的記號：它算的是列上沒有用別的方式說出來的事。
// A list row (and a card) has one "N to check" marker: it counts what the row does not already say another way.
const quietTunnel = { host_friendly_name: "web-01", endpoint: null, device_install: null };
// 裝置回報的警告（伺服器給什麼種類就照收，所以這裡也放得進不認得的種類）。/ What a device reports (kinds as the server sends them, an unknown one included).
const warned = (...kinds: string[]) => ({ ip: "203.0.113.9", live: true, connected_at: "2026-12-01T00:00:00Z", last_seen_at: null, facts: { warnings: kinds.map((kind) => ({ kind })) } }) as unknown as TunnelEndpoint;

test("a tunnel's attention list is built in one place, for its page and for the list", () => {
    assert.deepEqual(tunnelAttention(quietTunnel, "online"), []);
    const busy = {
        host_friendly_name: "my box",
        host_key_changed: true,
        left_at: "2026-12-01T00:00:00Z",
        access_requests: 2,
        endpoint: warned("disk", "reboot"),
        device_install: { id: "x", older: ["autossh-a", "autossh-b"], extra: [] },
    };
    // 連著的時候「在裝置上被移除」已經過時，不算。/ While connected, "removed on the device" is out of date.
    assert.deepEqual(tunnelAttention(busy, "degraded").map((a) => [a.kind, a.count ?? null]), [
        ["host_key", null],
        ["degraded", null],
        ["device_warning", 2],
        ["older_install", 2],
        ["old_name", null],
        ["access_requests", 2],
    ]);
    assert.deepEqual(tunnelAttention(busy, "offline").map((a) => a.kind).slice(0, 2), ["host_key", "left"]);
});

test("the row's marker lists what the row does not say another way", () => {
    const cases: [string, Parameters<typeof rowNotes>[0], Parameters<typeof rowNotes>[1], [AttentionKind, string, string][], string][] = [
        ["nothing to say", quietTunnel, "online", [], "overview"],
        // 紅框、狀態、存取欄已經說了的不再算一次。/ The red chip, the status and the access column already say theirs.
        ["said elsewhere", { ...quietTunnel, host_key_changed: true, device_claimed: true, access_requests: 3, left_at: "2026-12-01T00:00:00Z" }, "offline", [], "overview"],
        ["degraded is the status", quietTunnel, "degraded", [], "overview"],
        ["one device warning goes to its tab", { ...quietTunnel, endpoint: warned("disk") }, "online", [["device_warning", "deviceFacts.chip.disk", "warning"]], "device"],
        // 每一種警告一行，順序固定；不認得的種類不算。/ One line per warning kind, in a fixed order; unknown kinds are left out.
        ["each warning kind is a line", { ...quietTunnel, endpoint: warned("reboot", "disk", "disk", "pigeon") }, "online", [["device_warning", "deviceFacts.chip.disk", "warning"], ["device_warning", "deviceFacts.chip.reboot", "warning"]], "device"],
        ["an extra copy beats older names", { ...quietTunnel, device_install: { id: "x", older: ["a"], extra: ["b"] } }, "online", [["extra_install", "deviceInstall.chipExtra", "warning"]], "connection"],
        ["an older service name is a quiet note", { ...quietTunnel, device_install: { id: "x", older: ["a"] } }, "online", [["older_install", "deviceInstall.chip", "info"]], "connection"],
        ["an old tunnel name is a quiet note", { ...quietTunnel, host_friendly_name: "my box" }, "online", [["old_name", "tunnelName.old.chip", "info"]], "settings"],
        // 分屬不同分頁時去總覽（那裡每件事有自己的按鈕）。/ Notes of different tabs go to the overview, which has a button for each.
        ["several tabs go to the overview", { host_friendly_name: "my box", endpoint: warned("load"), device_install: null }, "online", [["device_warning", "deviceFacts.chip.load", "warning"], ["old_name", "tunnelName.old.chip", "info"]], "overview"],
    ];
    for (const [name, tunnel, health, want, tab] of cases) {
        const notes = rowNotes(tunnel, health);
        assert.deepEqual(notes.map((n) => [n.kind, n.key, n.tone]), want, name);
        assert.equal(rowNotesTarget(notes), tab, name);
        for (const n of notes) assert.ok(n.key in en, n.key);
    }
});
