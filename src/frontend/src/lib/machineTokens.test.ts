import { test } from "node:test";
import assert from "node:assert/strict";
import { filterAccounts, firstAccount, machineExamples, machineLanes, machineReach, shellWord, toggleMachineScope } from "./machineTokens.ts";

test("the ticked scopes say how far the token reaches", () => {
    assert.deepEqual(machineReach(["tunnels:read"]), { device: "view", lan: false, internet: false });
    assert.deepEqual(machineReach(["tunnels:read", "ssh:exec"]), { device: "login", lan: false, internet: false });
    assert.deepEqual(machineReach(["tunnels:read", "network:scan"]), { device: "login", lan: true, internet: false });
    assert.deepEqual(machineReach(["tunnels:read", "ssh:files", "proxy:use"]), { device: "login", lan: true, internet: true });
    assert.deepEqual(machineReach(["browser:use"]), { device: "login", lan: true, internet: true });
});

test("the first account is the tunnel's default, else the only one", () => {
    assert.equal(firstAccount(["pi", "root"], "root"), "root");
    assert.equal(firstAccount(["pi", "root"], "gone"), "", "a default that is no longer an account is not picked");
    assert.equal(firstAccount(["pi"], null), "pi");
    assert.equal(firstAccount(["pi", "root"], null), "");
    assert.equal(firstAccount([], null), "");
});

test("a person leaving cuts only the personal lane; deleting the tunnel cuts only the machine lane", () => {
    const now = machineLanes("now");
    assert.deepEqual(now.map((l) => l.id), ["personal", "machine"]);
    assert.ok(now.every((l) => !l.cut && l.target === "ok"));
    const [personal, machine] = machineLanes("person");
    assert.ok(personal.cut && personal.credential === "failed" && personal.target === "waiting");
    assert.ok(!machine.cut && machine.target === "ok", "the machine token outlives the person who made it");
    const [p2, m2] = machineLanes("tunnel");
    assert.ok(!p2.cut, "the person still has their other tunnels");
    assert.ok(m2.cut && m2.credential === "failed");
});

test("examples: environment for telepy, quoting, curl and MCP", () => {
    const ex = machineExamples("https://t.example.com/", "tpt_abc", "build box");
    assert.equal(ex.cli, "export TELEPY_URL=https://t.example.com\nexport TELEPY_TOKEN=tpt_abc\ntelepy exec 'build box' -- uptime");
    assert.ok(ex.curl.includes("Bearer tpt_abc") && ex.curl.endsWith("https://t.example.com/api/reverse/server/keys"));
    assert.equal(JSON.parse(ex.mcp).mcpServers.telepy.url, "https://t.example.com/mcp");
    assert.equal(machineExamples("https://t", "tpt_x", "box", ["tunnels:read", "proxy:use"]).cli.split("\n").at(-1), "telepy vpn box", "proxy:use = the VPN, through the device proxy");
    assert.equal(machineExamples("https://t", "tpt_x", "box", ["tunnels:read", "ssh:exec", "proxy:use"]).cli.split("\n").slice(2).join(" | "), "telepy exec box -- uptime | telepy vpn box");
    assert.equal(machineExamples("https://t", "tpt_x", "box", ["tunnels:read"]).cli.split("\n").at(-1), "telepy whoami");
    assert.equal(shellWord("box-1"), "box-1");
    assert.equal(shellWord("it's"), "'it'\\''s'");
});

test("accounts are searched without case, in their order; seeing the tunnel can't be unticked", () => {
    const accounts = ["deploy", "Deploy-Staging", "root", "backup"];
    assert.deepEqual(filterAccounts(accounts, ""), accounts);
    assert.deepEqual(filterAccounts(accounts, " DEP "), ["deploy", "Deploy-Staging"]);
    assert.deepEqual(filterAccounts(accounts, "zzz"), []);
    const all = ["tunnels:read", "ssh:exec", "ssh:files"];
    assert.deepEqual(toggleMachineScope(all, ["tunnels:read"], "ssh:files"), ["tunnels:read", "ssh:files"]);
    assert.deepEqual(toggleMachineScope(all, ["tunnels:read", "ssh:exec"], "ssh:exec"), ["tunnels:read"]);
    assert.deepEqual(toggleMachineScope(all, ["tunnels:read", "ssh:exec"], "tunnels:read"), ["tunnels:read", "ssh:exec"], "the required scope stays");
    assert.deepEqual(toggleMachineScope(all, [], "ssh:exec"), ["tunnels:read", "ssh:exec"]);
});
