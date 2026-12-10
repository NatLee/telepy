import { test } from "node:test";
import assert from "node:assert/strict";
import { CLI_EXAMPLES } from "./cliExamples.gen.ts";
import { CLI_PARTS, explains, linePieces, lineParts } from "./cliParts.ts";
import { fillExample, type CliContext } from "./cliGuide.ts";
import { en } from "../locales/en.ts";

const text = (line: string) => lineParts(line).map((p) => `${line.slice(p.start, p.end)} = ${p.label ? p.label.key : "-"}`);

test("every part of every CLI example has a label", () => {
    const problems: string[] = [];
    for (const ex of CLI_EXAMPLES) {
        for (const line of ex.lines) {
            const parts = lineParts(line);
            for (const p of parts) if (p.unknown) problems.push(`${ex.id}: ${p.unknown}`);
            // 每一行都拆解，只有指令本身的 `telepy ls` 也是；每一段都要有說明。/ Every line is explained, a bare `telepy ls` too; every part has a label.
            if (!explains(parts)) problems.push(`${ex.id}: nothing explained in: ${line}`);
            for (const p of parts) if (!p.label) problems.push(`${ex.id}: no label for "${line.slice(p.start, p.end)}" in: ${line}`);
            for (const p of parts) if (p.label) assert.ok(p.label.key in en, `${p.label.key} exists`);
        }
    }
    assert.deepEqual(problems, []);
});

test("parts are in order, never overlap and stay inside the line", () => {
    for (const ex of CLI_EXAMPLES) {
        for (const line of ex.lines) {
            let at = 0;
            for (const p of lineParts(line)) {
                assert.ok(p.start >= at && p.end > p.start && p.end <= line.length, `${ex.id}: ${line}`);
                at = p.end;
            }
        }
    }
});

test("a flag takes its value along, and what follows -- is one part", () => {
    assert.deepEqual(text("telepy vpn box@pi --all --check --probe 192.168.1.20:22"), [
        "telepy vpn = sheet.part.telepyVpn",
        "box@pi = sheet.part.telepyTarget",
        "--all = sheet.part.vpnAll",
        "--check = cli.part.vpnCheck",
        "--probe 192.168.1.20:22 = cli.part.vpnProbe",
    ]);
    assert.deepEqual(text("telepy exec box nas -- df -h /"), ["telepy exec = cli.part.exec", "box = cli.part.tunnel", "nas = cli.part.tunnel", "-- df -h / = sheet.part.remoteCommand"]);
    assert.deepEqual(text("telepy ssh box@pi --ssh-opt -t -- ssh ubuntu@192.168.1.20").slice(2), ["--ssh-opt -t = sheet.part.telepyTty", "-- ssh ubuntu@192.168.1.20 = sheet.part.telepyHop"]);
    // 可有可無的值：下一個詞是旗標就不算。/ An optional value: not when the next word is a flag.
    assert.deepEqual(text("telepy proxy box --browser --port 8118").slice(2), ["--browser = cli.part.proxyBrowser", "--port 8118 = cli.part.proxyPort"]);
    assert.deepEqual(text("telepy proxy box --browser http://localhost:3000/").slice(2), ["--browser http://localhost:3000/ = cli.part.proxyBrowser"]);
});

test("forwarding flags say which port goes where", () => {
    const parts = lineParts("telepy ssh box@pi -N -L 8080:localhost:80 -D 1080 -R 9000:localhost:3000");
    assert.deepEqual(parts[3].label, { key: "sheet.part.localForward", vars: { localPort: "8080", host: "localhost", remotePort: "80" } });
    assert.deepEqual(parts[4].label, { key: "sheet.part.dynamicForward", vars: { port: "1080" } });
    assert.deepEqual(parts[5].label, { key: "sheet.part.remoteForward", vars: { devicePort: "9000", localPort: "3000" } });
});

test("names with quotes and spaces stay one part, and text around telepy is kept", () => {
    const line = "telepy lan edit 'my box' nas --note \"top shelf, UPS on the left\"";
    assert.deepEqual(text(line), ["telepy lan edit = cli.part.lanEdit", "'my box' = cli.part.tunnel", "nas = cli.part.lanHost", "--note \"top shelf, UPS on the left\" = cli.part.hostNote"]);
    const id = "ID=$(telepy browse box http://192.168.1.1/)";
    assert.deepEqual(text(id), ["ID=$( = cli.part.keepOutput", "telepy browse = cli.part.browse", "box = cli.part.tunnel", "http://192.168.1.1/ = cli.part.pageUrl"]);
    assert.deepEqual(lineParts(id)[0].label?.vars, { name: "ID" });
    assert.deepEqual(text("TELEPY_LAN_PASSWORD=… telepy cp ./backup.tgz box/nas:/srv/backup/")[0], "TELEPY_LAN_PASSWORD=… = cli.part.envLanPassword");
    assert.deepEqual(text("export TELEPY_URL=https://telepy.example.com"), ["export TELEPY_URL=https://telepy.example.com = cli.part.serverUrl"]);
    assert.deepEqual(text("curl -x http://127.0.0.1:8118 https://ifconfig.me"), ["-x http://127.0.0.1:8118 = cli.part.curlProxy"]);
});

test("a bare command is explained too, and an unknown flag is reported", () => {
    assert.deepEqual(text("telepy ls"), ["telepy ls = cli.part.ls"]);
    assert.deepEqual(text("telepy sessions"), ["telepy sessions = cli.part.sessions"]);
    assert.equal(explains(lineParts("telepy doctor")), true);
    assert.deepEqual(Object.entries(CLI_PARTS).filter(([, spec]) => !(spec.is in en)).map(([path]) => path), []);
    assert.match(lineParts("telepy vpn box --nonsense")[2].unknown ?? "", /unknown flag --nonsense/);
    assert.match(lineParts("telepy nonsense box")[0].unknown ?? "", /unknown command/);
});

test("the lines as the page fills them are explained too", () => {
    const context: CliContext = { base: "https://telepy.example.com", tunnel: "office pi", account: "pi", other: "nas-box", label: "env=prod", group: "lab", snippet: { name: "restart service", vars: ["svc"] } };
    for (const ex of CLI_EXAMPLES) {
        for (const line of fillExample(ex.lines, context)) {
            for (const p of lineParts(line)) assert.equal(p.unknown, undefined, `${ex.id}: ${line}`);
        }
    }
});

test("every command path in the table is one the examples use", () => {
    const used = new Set<string>();
    for (const ex of CLI_EXAMPLES) for (const line of ex.lines) for (const path of Object.keys(CLI_PARTS)) if (new RegExp(`(^|[ (])telepy ${path}( |$|\\))`).test(line)) used.add(path);
    assert.deepEqual(Object.keys(CLI_PARTS).filter((p) => !used.has(p)), []);
});

test("the pieces of a line join back into the line", () => {
    const join = (line: string) => linePieces(line).map((p, i) => (i > 0 && p.space ? " " : "") + p.text).join("");
    for (const ex of CLI_EXAMPLES) for (const line of ex.lines) assert.equal(join(line), line, ex.id);
    const id = linePieces("ID=$(telepy browse box http://192.168.1.1/)");
    assert.deepEqual(id.map((p) => [p.text, p.space]), [["ID=$(", false], ["telepy browse", false], ["box", true], ["http://192.168.1.1/", true], [")", false]]);
    assert.deepEqual(linePieces("curl -x http://127.0.0.1:8118 https://ifconfig.me").map((p) => p.text), ["curl", "-x http://127.0.0.1:8118", "https://ifconfig.me"]);
});
