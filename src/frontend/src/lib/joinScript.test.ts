import { test } from "node:test";
import assert from "node:assert/strict";
import { builtinClient, carrierLabel, compatNoServerAlive, factChips, joinCommands, scriptProgress, SCRIPT_STEPS, kindOfFacts, shownCommand } from "./joinScript.ts";

test("command variants carry the token once and the download forms check syntax first", () => {
    const c = joinCommands("https://t.example/api/join/install.sh", "tpj_abc", { sudo: true, transport: "ssh" });
    // 一張只走 SSH 的 port 的舊票：明寫 --via-ssh，因為腳本的預設已經是自動。/ An older SSH-port-only ticket says --via-ssh: the script defaults to automatic.
    assert.equal(c.pipe, "curl -fsSL 'https://t.example/api/join/install.sh' | sudo sh -s -- --token tpj_abc --via-ssh");
    assert.equal(c.download, "curl -fsSL 'https://t.example/api/join/install.sh' -o /tmp/telepy-join.sh && sh -n /tmp/telepy-join.sh && sudo sh /tmp/telepy-join.sh --token tpj_abc --via-ssh");
    assert.equal(c.wget, "wget -O /tmp/telepy-join.sh 'https://t.example/api/join/install.sh' && sh -n /tmp/telepy-join.sh && sudo sh /tmp/telepy-join.sh --token tpj_abc --via-ssh");
    assert.ok(!c.check.includes("tpj_abc") && c.check.endsWith("--check"), "the preflight never carries the token");
    const noSudo = joinCommands("http://x/api/join/install.sh", "tpj_x", { sudo: false, transport: "websocket" });
    assert.ok(!noSudo.pipe.includes("sudo") && noSudo.pipe.endsWith("--token tpj_x --via-web"));
    assert.ok(noSudo.checkWget?.startsWith("wget -O /tmp/telepy-join.sh") && noSudo.checkWget.endsWith("sh /tmp/telepy-join.sh --check"));
    const auto = joinCommands("https://t.example/api/join/install.sh", "tpj_a", { sudo: true, transport: "auto" });
    assert.ok(auto.pipe.endsWith("--token tpj_a --auto") && auto.download.endsWith("--token tpj_a --auto"), auto.pipe);
    // 容器版：同一支腳本加 --service，平常不帶 sudo，預檢也是容器的。/ A container: the same script with --service, no
    // sudo unless it replaces a system service, and its preflight is the container's.
    for (const kind of ["docker", "compose"] as const) {
        const d = joinCommands("https://t.example/api/join/install.sh", "tpj_d", { sudo: false, transport: "auto", kind });
        assert.equal(d.pipe, `curl -fsSL 'https://t.example/api/join/install.sh' | sh -s -- --token tpj_d --auto --service ${kind}`);
        assert.ok(d.check.endsWith(`sh /tmp/telepy-join.sh --check --service ${kind}`) && ![d.download, d.wget, d.check, d.checkWget].some((x) => x?.includes("sudo")), d.check);
        const system = joinCommands("https://t.example/api/join/install.sh", "tpj_d", { sudo: true, transport: "auto", kind });
        assert.ok(system.wget?.endsWith(`sudo sh /tmp/telepy-join.sh --token tpj_d --auto --service ${kind}`), system.wget);
    }
    // OpenWrt：原廠映像沒有 curl 也沒有 sudo，所以沒有一種變體用到它們。/ OpenWrt: a stock image has neither curl nor sudo, so
    // no variant uses them.
    const router = joinCommands("https://t.example/api/join/install.sh", "tpj_r", { sudo: true, transport: "auto", kind: "openwrt" });
    assert.equal(router.pipe, "wget -O- 'https://t.example/api/join/install.sh' | sh -s -- --token tpj_r --auto");
    assert.ok(Object.values(router).every((c) => !/curl|sudo/.test(c)) && !router.check.includes("tpj_r"), JSON.stringify(router));
    assert.deepEqual(Object.keys(router), ["pipe", "download", "check"], "every form is wget already: no second wget variant");
});

test("each kind of device is shown its own line of the ticket", () => {
    const built = joinCommands("https://t.example/api/join/install.sh", "tpj_t", { sudo: true, transport: "auto" });
    const ticket = { command: "sudo line", command_no_sudo: "plain line", command_openwrt: "wget line", command_docker: "docker line", command_compose: "compose line", command_windows: "powershell line" };
    const older = { command: "sudo line", command_no_sudo: "plain line" };
    for (const [from, kind, sudo, want] of [
        [ticket, "posix", true, "sudo line"],
        [ticket, "posix", false, "plain line"],
        [ticket, "openwrt", true, "wget line"],
        [ticket, "docker", false, "docker line"],
        [ticket, "compose", false, "compose line"],
        [ticket, "windows", true, "powershell line"],
        // 比這個頁面舊的伺服器：網頁自己組；Windows 的組不出來。/ A server older than this page: the page's own line; none can be built for Windows.
        [older, "openwrt", true, built.pipe],
        [older, "docker", false, built.pipe],
        [older, "windows", true, null],
    ] as const) assert.equal(shownCommand(from, kind, sudo, built), want, `${kind} ${sudo}`);
});

test("the script's seven steps follow the ticket phase", () => {
    assert.equal(SCRIPT_STEPS.length, 7);
    assert.deepEqual(scriptProgress("waiting", false), { current: 1, done: false, failed: false, now: "join.flow.now.waiting" });
    assert.equal(scriptProgress("waiting", false, true).current, 0, "an expired command lights nothing");
    assert.equal(scriptProgress("registered", true).current, 5, "registration is step 4; the device is on step 5 (authorize)");
    assert.equal(scriptProgress("connected", true).current, 7, "the tunnel is up: the login check is running");
    assert.deepEqual(scriptProgress("verified", true), { current: 8, done: true, failed: false, now: "join.flow.now.verified" });
    assert.deepEqual(scriptProgress("failed", true), { current: 7, done: false, failed: true, now: "join.flow.now.failedLogin" });
    assert.deepEqual(scriptProgress("failed", false), { current: 4, done: false, failed: true, now: "join.flow.now.failedRegister" });
});

test("facts become chips, compat mode is detected", () => {
    assert.deepEqual(factChips(null), []);
    const chips = factChips({ shell: "ash (BusyBox v1.36.1)", client: "dbclient 2022.82", server: "Dropbear 2022.82", init: "procd", keepalive: "ssh (-K 30)", http: "uclient-fetch" });
    assert.deepEqual(chips.map((c) => `${c.key}=${c.value}`), ["client=dbclient 2022.82", "server=Dropbear 2022.82", "init=procd", "shell=ash (BusyBox v1.36.1)", "keepalive=ssh (-K 30)"]);
    assert.equal(factChips({ init: "loop" })[0].value, "reconnect loop");
    // 內建的 SSH client：翻譯成「內建 client」，括號裡的版本照樣帶著。/ The built-in client is translated, its version kept.
    const bi = factChips({ client: "builtin (telepy-carrier 2.12.0 (mips-unknown-linux-musl, checksum verified))" })[0];
    assert.deepEqual(bi.text, { key: "join.facts.clientBuiltinOf", vars: { carrier: "telepy-carrier 2.12.0 (mips-unknown-linux-musl, checksum verified)" } });
    assert.equal(builtinClient("builtin"), "");
    assert.equal(builtinClient("OpenSSH_9.6"), undefined);
    assert.equal(factChips({ client: "builtin" })[0].text?.key, "join.facts.clientBuiltin");
    assert.equal(factChips({ client: "dbclient 2022.82" })[0].text, undefined);
    // 小幫手：預編的寫成 telepy-carrier (target)，python3 照樣，none 不列。/ The helper chip: prebuilt as telepy-carrier (target), python3 as is, none hidden.
    assert.equal(carrierLabel("binary x86_64-unknown-linux-musl"), "telepy-carrier (x86_64-unknown-linux-musl)");
    assert.equal(carrierLabel("python3"), "python3");
    assert.equal(carrierLabel("none"), undefined);
    assert.deepEqual(factChips({ carrier: "none" }), []);
    assert.equal(factChips({ carrier: "python3" })[0].label, "join.facts.carrier");
    assert.ok(compatNoServerAlive({ compat: ["no_server_alive"] }));
    assert.ok(!compatNoServerAlive({ compat: [] }) && !compatNoServerAlive(undefined));
});

test("the kind shown after the join is the one the device reported", () => {
    for (const [facts, kind] of [
        [null, null],
        [{}, null],
        [{ os: "Windows 11 Pro", init: "task scheduler (starts at boot)" }, "windows"],
        [{ os: "Debian GNU/Linux 13", init: "compose" }, "compose"],
        [{ os: "Debian GNU/Linux 13", init: "docker" }, "docker"],
        [{ os: "OpenWrt 25.12.0", init: "procd" }, "posix"],
        [{ os: "macOS 15", init: "launchd" }, "posix"],
    ] as const) assert.equal(kindOfFacts(facts), kind, JSON.stringify(facts));
});
