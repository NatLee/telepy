import { test } from "node:test";
import assert from "node:assert/strict";
import { RECIPES, RECIPE_BY_ID, TELEPY_EXAMPLE, TELEPY_RSYNC_EXAMPLE, buildSegments, segmentsToString, shellSegments, telepyJumpTarget, type ConnectTarget, type ForwardOptions } from "./forwardRecipes.ts";
import { CLI_EXAMPLES } from "./cliExamples.gen.ts";
import { fillExample } from "./cliGuide.ts";

const OFF: ForwardOptions = { background: false, keepAlive: false, exitOnFailure: false };
const target = (mode: ConnectTarget["mode"]): ConnectTarget => ({ tunnel: "box", alias: "box", username: "pi", serverHost: "telepy.example.com", serverPort: "2222", reversePort: 32001, mode });
const cmd = (id: (typeof RECIPES)[number]["id"], mode: ConnectTarget["mode"], params?: Record<string, string>) =>
    segmentsToString(buildSegments(id, params ?? RECIPE_BY_ID[id].defaults, target(mode), OFF));

test("the telepy way is the CLI's own examples (src/cli/src/examples/catalogue.rs), not a third copy", () => {
    const context = { base: "", tunnel: "box", account: "pi", other: null, label: null, group: null, snippet: null };
    for (const [recipe, exampleId] of Object.entries(TELEPY_EXAMPLE)) {
        const ex = CLI_EXAMPLES.find((e) => e.id === exampleId);
        assert.ok(ex, `example ${exampleId}`);
        assert.equal(cmd(recipe as keyof typeof RECIPE_BY_ID, "telepy"), fillExample(ex.lines, context)[0], `${recipe} = ${exampleId}`);
    }
    // 搬檔案選 rsync：`telepy rsync` 那個範例。/ The copy task with rsync: the `telepy rsync` example.
    const rsync = CLI_EXAMPLES.find((e) => e.id === TELEPY_RSYNC_EXAMPLE)!;
    assert.equal(cmd("copy", "telepy", { ...RECIPE_BY_ID.copy.defaults, tool: "rsync" }), fillExample(rsync.lines, context)[0]);
    // VPN 是兩個任務：全部流量（`--all`）和一個網段，各是一個範例。/ The VPN is two tasks, everything (`--all`) and one network, one example each.
    assert.equal(cmd("vpn", "telepy"), "telepy vpn box@pi --all");
    assert.equal(cmd("vpnNet", "telepy", { network: "10.0.0.0/16" }), "telepy vpn box@pi 10.0.0.0/16");
    assert.equal(cmd("vpnNet", "direct"), "telepy vpn box@pi 192.168.1.0/24", "only telepy does it, whichever way was picked");
    // 每個任務都對到一個 CLI 範例（那邊的 clap 測試保證它跑得動）。/ Every task maps to a CLI example (whose clap test proves it parses).
    for (const r of RECIPES) assert.ok(TELEPY_EXAMPLE[r.id], `${r.id} has a CLI example`);
});

test("the telepy way for the rest: a LAN shell through the device, scp / rsync, a shell", () => {
    // port 一律寫出來：沒寫的話 CLI 會用那台主機存的 port，表單上的 22 就不算數了。
    // The port is always written: without it the CLI uses the port saved for that host, and the form's 22 would not count.
    assert.equal(cmd("jump", "telepy"), "telepy ssh box@pi/ubuntu@192.168.1.20:22");
    assert.equal(cmd("jump", "telepy", { lanUser: "root", lanHost: "10.0.0.5", lanPort: "2200" }), "telepy ssh box@pi/root@10.0.0.5:2200");
    assert.equal(cmd("jump", "telepy", { lanUser: "root", lanHost: "[fd00::5]", lanPort: "22" }), "telepy ssh 'box@pi/root@[fd00::5]:22'");
    // 斜線的寫法說不了的，照舊用裝置自己的 ssh：主機是名稱（CLI 只收位址和它清單裡的主機，名稱要在裝置那邊才查得到），或哪一段裡有
    // `/`（那個 `/` 會被讀成主機的開頭，或整個字讀成那台裝置）。
    // What the slash form can't say goes through the device's own ssh as before: a host given by name (the CLI takes an address or a
    // host on its list; a name is found on the device's side), or a `/` in any part (it would be read as where the host begins, or
    // the whole word as that device).
    const jump = (params: Record<string, string>, over: Partial<ConnectTarget> = {}) => {
        const to = { ...target("telepy"), ...over };
        const filled = { ...RECIPE_BY_ID.jump.defaults, ...params };
        return [segmentsToString(buildSegments("jump", filled, to, OFF)), telepyJumpTarget(filled, to) !== null];
    };
    for (const [params, over, want] of [
        [{ lanHost: "nas.lan" }, {}, "telepy ssh box@pi --ssh-opt -t -- ssh ubuntu@nas.lan"],
        [{ lanHost: "nas", lanPort: "2222" }, {}, "telepy ssh box@pi --ssh-opt -t -- ssh -p 2222 ubuntu@nas"],
        [{ lanHost: "10.0.0.300" }, {}, "telepy ssh box@pi --ssh-opt -t -- ssh ubuntu@10.0.0.300"],
        [{}, { tunnel: "lab/nas" }, "telepy ssh lab/nas@pi --ssh-opt -t -- ssh ubuntu@192.168.1.20"],
        [{}, { username: "team/user" }, "telepy ssh box@team/user --ssh-opt -t -- ssh ubuntu@192.168.1.20"],
        [{ lanUser: "corp/alice" }, {}, "telepy ssh box@pi --ssh-opt -t -- ssh corp/alice@192.168.1.20"],
    ] as [Record<string, string>, Partial<ConnectTarget>, string][]) {
        assert.deepEqual(jump(params, over), [want, false]);
    }
    assert.deepEqual(jump({}), ["telepy ssh box@pi/ubuntu@192.168.1.20:22", true]);
    assert.equal(cmd("copy", "telepy"), "telepy scp -r ./project box@pi:~/");
    assert.equal(cmd("copy", "telepy", { direction: "download", tool: "scp", localPath: "./logs", remotePath: "/var/log/my app" }), "telepy scp -r box@pi:'/var/log/my app' ./logs");
    assert.equal(cmd("copy", "telepy", { direction: "download", tool: "rsync", localPath: "./logs", remotePath: "/var/log/my app" }), "telepy rsync -az box@pi:'/var/log/my app' ./logs");
    assert.equal(segmentsToString(shellSegments(target("telepy"))), "telepy ssh box@pi");
    assert.equal(segmentsToString(shellSegments(target("telepy"), "uptime")), "telepy ssh box@pi -- uptime");
    // 名字要引號就整個 <通道>@<帳號> 一起包。/ A name that needs quoting quotes the whole target.
    const odd = { ...target("telepy"), tunnel: "my box" };
    assert.equal(segmentsToString(buildSegments("socks", RECIPE_BY_ID.socks.defaults, odd, OFF)), "telepy ssh 'my box@pi' -N -D 1080");
});

test("OpenSSH ways are unchanged", () => {
    assert.equal(cmd("local", "alias"), "ssh -N -L 8080:localhost:80 box");
    assert.equal(cmd("local", "direct"), "ssh -N -L 8080:localhost:80 -J telepy@telepy.example.com:2222 -p 32001 pi@localhost");
    assert.equal(cmd("copy", "alias", { direction: "upload", tool: "rsync", localPath: "./a", remotePath: "~/" }), "rsync -avz --progress ./a box:~/");
});

test("every segment explains itself with a short label", () => {
    for (const mode of ["telepy", "alias", "direct"] as const) {
        for (const r of RECIPES) {
            for (const seg of buildSegments(r.id, r.defaults, target(mode), OFF)) assert.ok(seg.explain, `${mode} ${r.id}: ${seg.tokens.map((t) => t.text).join(" ")}`);
        }
    }
});
