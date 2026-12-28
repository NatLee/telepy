import { test } from "node:test";
import assert from "node:assert/strict";
import { TOKEN_SCOPES } from "./apiTokens.ts";
import { SCOPE_WHERE, deviceUses, scopeBeyond, whereNote } from "./scopeWhere.ts";

test("every scope says where it acts", () => {
    for (const s of TOKEN_SCOPES) {
        assert.ok(SCOPE_WHERE[s], s);
        assert.ok(whereNote(s), s);
    }
    assert.equal(whereNote("made:up"), null);
});

test("a permission that also does something on the device doesn't say it stays in Telepy", () => {
    // 刪除通道之前會先清理裝置；給指令列的「查看通道」會讓 Telepy 在 ssh 之前到裝置上看金鑰，app 沒有這個檢查。
    // Deleting a tunnel cleans its device first; for the CLI, seeing tunnels has Telepy look at the key on the device before ssh, which no app can ask for.
    const inTelepyOnly = ["tunnels:join", "tunnels:share", "tunnels:manage"];
    for (const cli of [false, true]) {
        for (const s of inTelepyOnly) assert.equal(whereNote(s, cli), "oauth.where.telepy", s);
        assert.equal(whereNote("tunnels:delete", cli), "oauth.where.clean");
    }
    assert.equal(whereNote("tunnels:read"), "oauth.where.telepy");
    assert.equal(whereNote("tunnels:read", true), "oauth.where.check");
    assert.equal(whereNote("ssh:exec", true), "oauth.where.shell");
});

test("only scan, the browser and the proxy go past the device", () => {
    assert.equal(scopeBeyond("tunnels:read"), null);
    assert.equal(scopeBeyond("tunnels:delete"), null);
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
