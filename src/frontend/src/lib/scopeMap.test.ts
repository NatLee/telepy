import { test } from "node:test";
import assert from "node:assert/strict";
import { scopeMap } from "./scopeMap.ts";

test("each permission sits at the stop where it acts", () => {
    const m = scopeMap(["tunnels:read", "ssh:exec", "ssh:files", "network:scan", "browser:use", "proxy:use", "tunnels:manage"]);
    assert.deepEqual(m.telepy.codes, ["tunnels:read", "tunnels:manage"]);
    assert.deepEqual(m.device.codes, ["ssh:exec", "ssh:files"]);
    assert.deepEqual(m.lan.codes, ["network:scan", "browser:use", "proxy:use"]);
    assert.deepEqual(m.internet.codes, ["browser:use", "proxy:use"]);
});

test("managing tunnels never lights the device", () => {
    const m = scopeMap(["tunnels:read", "tunnels:manage"]);
    assert.equal(m.device.lit, false);
    assert.equal(m.lan.lit || m.internet.lit, false);
});

test("deleting tunnels acts in Telepy and on the device it cleans", () => {
    const m = scopeMap(["tunnels:read", "tunnels:delete"]);
    assert.deepEqual([m.telepy.codes, m.device.codes], [["tunnels:read", "tunnels:delete"], ["tunnels:delete"]]);
    assert.deepEqual([m.device.lit, m.device.forwardOnly, m.lan.lit], [true, false, false]);
    assert.equal(scopeMap(["proxy:use", "tunnels:delete"]).device.forwardOnly, false, "cleaning runs commands there");
});

test("the proxy alone logs in but only forwards", () => {
    const m = scopeMap(["tunnels:read", "proxy:use"]);
    assert.deepEqual([m.device.lit, m.device.forwardOnly, m.device.codes], [true, true, []]);
    assert.equal(scopeMap(["proxy:use", "ssh:exec"]).device.forwardOnly, false);
});

test("a destination list narrows only the proxy", () => {
    assert.deepEqual([scopeMap(["proxy:use"], true).lan.listed, scopeMap(["proxy:use"], true).internet.listed], [true, true]);
    const scan = scopeMap(["proxy:use", "network:scan"], true);
    assert.deepEqual([scan.lan.listed, scan.internet.listed], [false, true], "the scan still reaches the whole network");
    const browser = scopeMap(["proxy:use", "browser:use"], true);
    assert.deepEqual([browser.lan.listed, browser.internet.listed], [false, false]);
    assert.equal(scopeMap(["proxy:use"]).lan.listed, false, "no list, no narrowing");
});
