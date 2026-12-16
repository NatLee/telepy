import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DEFAULT_PROXY_CONNECTIONS, DEFAULT_PROXY_SESSIONS, MAX_CELLS, connectionCells, exampleTunnels, proxyLimits } from "./proxyLimits.ts";

test("the limits multiply into what one credential can hold", () => {
    assert.deepEqual(proxyLimits({ proxy_enabled: true, proxy_max_sessions: 8, proxy_max_connections: 128 }), { enabled: true, sessions: 8, connections: 128, total: 1024 });
    assert.equal(proxyLimits({ proxy_enabled: false, proxy_max_sessions: 2, proxy_max_connections: 3 }).enabled, false);
    assert.equal(proxyLimits({ proxy_max_sessions: "4", proxy_max_connections: 10 }).total, 40);
});

test("missing or unusable values use the backend defaults", () => {
    const l = proxyLimits({ proxy_max_sessions: 0, proxy_max_connections: "x" });
    assert.deepEqual([l.sessions, l.connections, l.enabled], [DEFAULT_PROXY_SESSIONS, DEFAULT_PROXY_CONNECTIONS, true]);
});

test("the defaults match the backend's schema", () => {
    const schema = readFileSync(new URL("../../../backend-api/src/db/schema/columns.rs", import.meta.url), "utf8");
    const def = (col: string) => Number(schema.match(new RegExp(`"${col}", "integer NOT NULL DEFAULT (\\d+)"`))?.[1]);
    assert.equal(def("proxy_max_sessions"), DEFAULT_PROXY_SESSIONS);
    assert.equal(def("proxy_max_connections"), DEFAULT_PROXY_CONNECTIONS);
});

test("the diagram never draws more than the limit allows", () => {
    assert.deepEqual(exampleTunnels(1), ["A"]);
    assert.deepEqual(exampleTunnels(8), ["A", "B"]);
    assert.deepEqual(connectionCells(2), { cells: 2, more: false });
    assert.deepEqual(connectionCells(MAX_CELLS), { cells: MAX_CELLS, more: false });
    assert.deepEqual(connectionCells(128), { cells: MAX_CELLS, more: true });
});
