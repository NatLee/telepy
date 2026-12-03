import { test } from "node:test";
import assert from "node:assert/strict";
import { SCOPE_WHERE, deviceUses, scopeBeyond, whereNote } from "./scopeWhere.ts";

test("every scope says where it acts", () => {
    for (const s of ["tunnels:read", "tunnels:manage", "ssh:exec", "ssh:files", "network:scan", "browser:use", "proxy:use"]) {
        assert.ok(SCOPE_WHERE[s], s);
        assert.ok(whereNote(s), s);
    }
    assert.equal(whereNote("made:up"), null);
});

test("only scan, the browser and the proxy go past the device", () => {
    assert.equal(scopeBeyond("tunnels:read"), null);
    assert.equal(scopeBeyond("ssh:exec"), null);
    assert.equal(scopeBeyond("ssh:files"), null);
    assert.equal(scopeBeyond("network:scan"), "lan");
    assert.equal(scopeBeyond("browser:use"), "internet");
    assert.equal(scopeBeyond("proxy:use"), "internet");
});

test("what happens on the device, in a fixed order", () => {
    assert.deepEqual(deviceUses(["tunnels:read"]), []);
    assert.deepEqual(deviceUses(["tunnels:read", "proxy:use"]), ["forwarding"]);
    assert.deepEqual(deviceUses(["proxy:use", "ssh:files", "ssh:exec", "network:scan"]), ["commands", "files", "forwarding"]);
    assert.deepEqual(deviceUses(["tunnels:manage"]), [], "managing tunnels happens in Telepy");
});
