import { test } from "node:test";
import assert from "node:assert/strict";
import { opensShellOnArrival, pickedTerminalUrl } from "./tunnelUrls.ts";

test("only an address that asks for the terminal opens a shell on arrival", () => {
    const cases: [string | null, boolean, boolean][] = [
        // mainView, toolbox, opens a shell
        [null, false, true],
        ["terminal", false, true],
        ["nonsense", false, true],
        ["files", false, false],
        ["browser", false, false],
        // 工具箱要把指令送進 shell。/ The toolbox sends its commands into a shell.
        ["files", true, true],
        [null, true, true],
    ];
    for (const [mainView, toolbox, opens] of cases) assert.equal(opensShellOnArrival(mainView, toolbox), opens, `${mainView} toolbox=${toolbox}`);
});

test("the picker's address names the account that was picked, on the device and for the hop", () => {
    const tunnel = { id: 7, reverse_port: 1024 };
    const at = "/tunnels/terminal?serverId=7&port=1024";
    const cases: [Parameters<typeof pickedTerminalUrl>[1], string][] = [
        [{ account: "root" }, `${at}&account=root`],
        [{ account: "" }, at],
        [{ account: "svc deploy", lan: { host: 3, login: "admin" } }, `${at}&lanHost=3&lanUser=admin&lanAccount=svc%20deploy`],
        [{ account: "root", lan: { host: 3, login: "", auth: "password" } }, `${at}&lanHost=3&lanAuth=password&lanAccount=root`],
    ];
    for (const [pick, url] of cases) assert.equal(pickedTerminalUrl(tunnel, pick), url);
});
