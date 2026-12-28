import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { authorizeKeysCommand, bareKey, checkPublicKey, oneTimeCommand } from "./tunnelSetup.ts";

const KEY = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHAgjb8hhCbQ4/2TIVTp6pRlUi97oIezKoHrwtI5hIDU";

test("bareKey drops the comment and pasted line breaks, like the backend's comparison", () => {
    assert.equal(bareKey(`${KEY} alice@mac`), KEY);
    assert.equal(bareKey(`  ssh-ed25519\n  AAAAC3NzaC1lZDI1NTE5AAAAIHAgjb8hhCbQ4/2TIVTp6pRlUi97oIezKoHrwtI5hIDU   other comment `), KEY);
    assert.equal(bareKey(KEY), KEY);
    assert.equal(bareKey(""), "");
});

test("a pasted key matches a personal key under another comment", () => {
    const pasted = checkPublicKey(`${KEY} laptop`);
    assert.equal(pasted.kind, "valid");
    if (pasted.kind === "valid") assert.equal(bareKey(pasted.normalized), bareKey(`${KEY} mac-key`));
});

const A = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl a@b";
const B = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJm c@d";

test("windows: the whole file is read and written back as UTF-8 without a BOM", () => {
    const ps = authorizeKeysCommand([B], "windows");
    assert.match(ps, /\[IO\.File\]::ReadAllBytes\(\$f\)/);
    assert.match(ps, /New-Object Text\.UnicodeEncoding\(\$false, \$false, \$true\)/, "strict UTF-16: malformed input throws");
    assert.match(ps, /^& \{\n\$ErrorActionPreference = 'Stop'/, "one script block that stops on any error");
    assert.match(ps, /WriteAllText\(\$f, .*New-Object Text\.UTF8Encoding \$false\)/);
    assert.doesNotMatch(ps, /Add-Content/, "Add-Content appends in its own encoding");
});

// PowerShell：有 PWSH（pwsh 的路徑，Windows 上是內建的 powershell.exe）時才跑。/ PowerShell: runs only with PWSH set to a
// pwsh binary (on Windows, its own powershell.exe).
const PWSH = process.env.PWSH;
const ANY_SCRIPT = process.platform === "win32" ? ["-ExecutionPolicy", "Bypass"] : [];

function runWith(existing: Buffer | null, after?: (file: string) => void): Buffer {
    const home = mkdtempSync(join(tmpdir(), "telepy-authorize-"));
    mkdirSync(join(home, ".ssh"));
    const file = join(home, ".ssh", "authorized_keys");
    if (existing) writeFileSync(file, existing);
    after?.(file);
    // 寫死這個暫存目錄裡的路徑（Windows 上 PowerShell 的 $HOME 來自 USERPROFILE，不能拿它來指）。.NET 在非 Windows 不認 \。
    // The path inside this temporary folder, spelled out (PowerShell's $HOME comes from USERPROFILE on Windows, so it
    // can't be used to point here). .NET off Windows ignores \.
    const script = authorizeKeysCommand([B], "windows").replace("$env:USERPROFILE\\.ssh\\authorized_keys", file.replace(/\\/g, "/"));
    assert.notEqual(script, authorizeKeysCommand([B], "windows"), "the path was replaced");
    writeFileSync(join(home, "run.ps1"), script);
    execFileSync(PWSH!, ["-NoProfile", "-NonInteractive", ...ANY_SCRIPT, "-File", join(home, "run.ps1")], { env: { ...process.env, HOME: home } });
    return readFileSync(file);
}

const utf16 = (s: string) => Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(s, "utf16le")]);

test("windows: a UTF-16 or BOM file Windows PowerShell wrote comes out as plain UTF-8 with both keys", { skip: PWSH ? false : "set PWSH to run" }, () => {
    const cases: [string, Buffer | null][] = [
        ["none yet", null],
        ["UTF-8", Buffer.from(`${A}\n`)],
        ["UTF-8 without a last newline", Buffer.from(A)],
        ["UTF-8 with a BOM", Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from(`${A}\r\n`)])],
        ["UTF-16LE with a BOM", utf16(`${A}\r\n`)],
        ["UTF-16LE without a BOM", Buffer.from(`${A}\r\n`, "utf16le")],
        ["UTF-16BE without a BOM", Buffer.from(`${A}\r\n`, "utf16le").swap16()],
    ];
    for (const [name, existing] of cases) {
        const out = runWith(existing);
        assert.notDeepEqual([...out.subarray(0, 3)], [0xef, 0xbb, 0xbf], `${name}: no BOM`);
        assert.ok(!out.includes(0), `${name}: no UTF-16`);
        assert.deepEqual(out.toString("utf8").split("\n").filter(Boolean), existing ? [A, B] : [B], name);
    }
    assert.equal(runWith(Buffer.from(`${A}\n${B}\n`)).toString("utf8"), `${A}\n${B}\n`, "nothing added twice");
});

test("windows: a file in mixed encodings is refused and left as it was", { skip: PWSH ? false : "set PWSH to run" }, () => {
    const hidden = Buffer.concat([utf16("# last"), Buffer.from(`\r\n${A}\r\n`)]);
    for (const mixed of [Buffer.concat([utf16(`${A}\r\n`), Buffer.from(`${A}\r\n`)]), Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from(`${A}\n`), Buffer.from(`${A}\n`, "utf16le")]), hidden]) {
        let path = "";
        assert.throws(() => runWith(mixed, (f) => (path = f)));
        assert.deepEqual(readFileSync(path), mixed, "the file is untouched");
    }
});

test("windows one-time: each tunnel downloads to a file of its own and runs that file", () => {
    const url = "https://telepy.test/tunnels/server/script/one-time/abc";
    for (const id of ["k7m2q9xd", "a1b2c3d4"]) {
        const cmd = oneTimeCommand("powershell", url, id);
        assert.ok(cmd.includes(`-OutFile 'telepy-tunnel-${id}.ps1' -ErrorAction Stop } catch { throw }; & '.\\telepy-tunnel-${id}.ps1'`), cmd);
        assert.ok(!cmd.includes("$"), `nothing a PowerShell it is pasted into would expand: ${cmd}`);
    }
});

// 下載失敗就停：同一個資料夾裡上次留下的舊檔不會被執行（對照組：不下載直接跑，那個檔確實會跑）。
// A failed download stops there: an old file left in the folder is not run (the control: run without the download,
// and the file does run).
test("windows one-time: a failed download never runs the file an earlier one left", { skip: PWSH ? false : "set PWSH to run" }, () => {
    const inner = oneTimeCommand("powershell", "http://127.0.0.1:9/nothing-here", "k7m2q9xd").match(/-Command "(.*)"$/)?.[1] ?? "";
    assert.ok(inner.startsWith("try { Invoke-WebRequest "), inner);
    const run = (command: string) => {
        const home = mkdtempSync(join(tmpdir(), "telepy-one-time-"));
        writeFileSync(join(home, "telepy-tunnel-k7m2q9xd.ps1"), "Set-Content -LiteralPath 'ran' 'yes'\n");
        let failed = false;
        try {
            execFileSync(PWSH!, ["-NoProfile", "-NonInteractive", ...ANY_SCRIPT, "-Command", command], { cwd: home, env: { ...process.env, HOME: home }, stdio: "pipe" });
        } catch {
            failed = true;
        }
        return { failed, ran: readdirSync(home).includes("ran") };
    };
    assert.deepEqual(run(inner), { failed: true, ran: false });
    assert.deepEqual(run(inner.replace(/^try \{[^}]*\} catch \{ throw \}; /, "")), { failed: false, ran: true }, "the control runs the old file");
});

test("compose one-time: a sh like the others (the server's script writes the files and starts its own project)", () => {
    const url = "https://telepy.test/tunnels/server/script/one-time/abc";
    assert.equal(oneTimeCommand("docker-compose", url, "k7m2q9xd"), `curl -fsSL '${url}' | bash`);
    assert.ok(oneTimeCommand("powershell", url, "x'; rm -rf ~").includes("telepy-tunnel-tunnel.ps1"), "only letters and digits go into a file name");
    assert.ok(oneTimeCommand("powershell", url, "12").includes("telepy-tunnel-12.ps1"), "a tunnel id when the server sent no install id");
});
