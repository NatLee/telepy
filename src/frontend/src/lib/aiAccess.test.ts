import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describeDetail, reachFor, REACH_BRANCHES, SCOPES, TOOL_LABELS, toolsFor } from "./aiAccess.ts";

const rust = (file: string) => readFileSync(new URL(`../../../backend-api/src/${file}`, import.meta.url), "utf8");

const t = (k: string, v?: Record<string, string | number>) => `${k}${v ? JSON.stringify(v) : ""}`;

test("reach follows the granted scopes", () => {
    const read = reachFor(["tunnels:read"]);
    assert.equal(read.branches.tunnels, true);
    assert.equal(read.device, false, "reading tunnel status never logs in to a device");
    const exec = reachFor(["ssh:exec"]);
    assert.deepEqual([exec.branches.exec, exec.branches.shell, exec.branches.files, exec.device, exec.web], [true, true, false, true, false]);
    const browser = reachFor(["browser:use"]);
    assert.deepEqual([browser.device, browser.beyond, browser.web], [true, true, true]);
    assert.equal(reachFor(["network:scan"]).beyond, true);
    assert.equal(reachFor(["network:scan"]).web, false);
    assert.equal(reachFor([]).device, false);
    // 只改 Telepy 裡的東西：不登入裝置。/ What only changes things in Telepy never logs in to a device.
    const share = reachFor(["tunnels:share"]);
    assert.deepEqual([share.branches.share, share.branches.delete, share.branches.tunnels, share.device], [true, false, false, false]);
    assert.deepEqual([reachFor(["tunnels:delete"]).branches.delete, reachFor(["tunnels:delete"]).device], [true, false]);
    assert.ok(Object.values(reachFor(null).branches).every(Boolean), "no app picked = everything possible");
});

test("the permissions are the server's, in its order, with the ones it gives only by name", () => {
    const code = rust("oauth/mod.rs");
    const all = [.../pub const SCOPES: [^=]*= &\[([\s\S]*?)\n\];/.exec(code)![1].matchAll(/^    \("([a-z:]+)",/gm)].map((m) => m[1]);
    assert.deepEqual(SCOPES.map((s) => s.scope), all);
    const byName = JSON.parse(/pub const OPT_IN_SCOPES: [^=]*= &(\[[^\]]*\]);/.exec(code)![1]);
    assert.deepEqual(SCOPES.filter((s) => s.byName).map((s) => s.scope), byName);
});

test("every tool of the server has a label, and the picture shows no tool its permission doesn't unlock", () => {
    const tools = ["mcp/tools.rs", "mcp/share/mod.rs"].flatMap((file) => [...rust(file).matchAll(/#\[tool\([\s\S]*?\n    async fn (\w+)/g)].map((m) => m[1]));
    assert.deepEqual([...tools].sort(), Object.keys(TOOL_LABELS).sort());
    for (const s of SCOPES) for (const tool of s.tools) assert.ok(TOOL_LABELS[tool], tool);
    for (const b of REACH_BRANCHES) for (const tool of b.tools) assert.ok(SCOPES.find((s) => s.scope === b.scope)?.tools.includes(tool), `${b.id}: ${tool}`);
    const shares = tools.filter((tool) => tool.startsWith("share_")).sort();
    assert.deepEqual([shares.length, [...SCOPES.find((s) => s.scope === "tunnels:share")!.tools].sort()], [5, shares]);
});

test("an app limited to some tunnels is shown without the tool it can't use, wherever its tools stand", () => {
    for (const { tools } of [...SCOPES, ...REACH_BRANCHES]) {
        assert.deepEqual(toolsFor(tools, false), tools);
        assert.deepEqual(toolsFor(tools, true), tools.filter((tool) => tool !== "share_group_members"));
    }
    // 群組也通得到別條通道，所以伺服器一律不讓它改。/ A group reaches other tunnels as well, so the server never lets it change one.
    assert.match(rust("mcp/share/members.rs"), /this app was limited to some of the person's tunnels when it was connected, and a group can reach others as well/);
    assert.deepEqual(REACH_BRANCHES.filter((b) => b.limitedDetail).map((b) => b.id), ["share"], "and it is said in words where groups are spoken of");
});

test("browser close details are translated", () => {
    assert.equal(describeDetail("browser_close", "reason: idle; actions: 4", t), 'activity.browserCloseDetail{"reason":"activity.reason.idle","count":4}');
    assert.equal(describeDetail("browser_close", "reason: closed_by_user; by: alice; actions: 2", t), 'activity.browserCloseDetail{"reason":"activity.endedBy{\\"user\\":\\"alice\\"}","count":2}');
    assert.equal(describeDetail("shell_close", "shell sh_1: reason: idle", t), "shell sh_1: reason: idle");
});
