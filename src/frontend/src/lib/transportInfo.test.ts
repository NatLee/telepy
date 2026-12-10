import { test } from "node:test";
import assert from "node:assert/strict";
import { COMPARE_ROWS, deviceCounts, deviceLinkState, deviceLinkText, laptopAddresses } from "./transportInfo.ts";
import { en } from "../locales/en.ts";

test("device counts sort connected devices by how they came in", () => {
    const c = deviceCounts([
        { online: true, transport: "tcp" },
        { online: true, transport: "websocket" },
        { online: true, transport: null },
        { online: false, transport: "tcp" },
        { online: null, transport: undefined },
        { online: null, transport: "websocket" },
    ]);
    assert.deepEqual(c, { ssh: 1, web: 2, unknown: 1, offline: 2 });
    assert.equal(deviceLinkState(c), "ok");
    assert.equal(deviceLinkState({ ssh: 0, web: 0, unknown: 0, offline: 3 }), "waiting");
});

test("one device says how it came in; many list the non-zero counts", () => {
    assert.deepEqual(deviceLinkText(deviceCounts([{ online: true, transport: "websocket" }])), [{ key: "config.ti.devWeb", count: 1 }]);
    assert.deepEqual(deviceLinkText(deviceCounts([{ online: false, transport: null }])), [{ key: "config.ti.devOffline", count: 1 }]);
    assert.deepEqual(deviceLinkText({ ssh: 3, web: 0, unknown: 0, offline: 2 }), [
        { key: "config.ti.devManySsh", count: 3 },
        { key: "config.ti.devManyOffline", count: 2 },
    ]);
});

test("the laptop tries the SSH port, then the web port", () => {
    const server = { host: "telepy.example", port: "24242" };
    assert.deepEqual(laptopAddresses(server, "wss://telepy.example/ws/gateway/"), { ssh: "telepy.example:24242", web: "wss://telepy.example/ws/gateway/" });
    assert.deepEqual(laptopAddresses({ host: "h", port: "" }, null), { ssh: "h", web: "wss://…/ws/gateway/" });
    assert.equal(laptopAddresses(null, null).ssh, "…");
});

test("every comparison key exists in the dictionary", () => {
    for (const row of COMPARE_ROWS) for (const k of [row.label, row.mine, row.device]) assert.ok(k in en, k);
});
