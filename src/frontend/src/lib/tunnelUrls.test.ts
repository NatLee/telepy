import { test } from "node:test";
import assert from "node:assert/strict";
import { opensShellOnArrival } from "./tunnelUrls.ts";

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
