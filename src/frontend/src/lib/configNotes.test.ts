import { test } from "node:test";
import assert from "node:assert/strict";
import { lineNote, reachedByPort, type ConfigPart, type NoteContext } from "./configNotes.ts";
import { compactMarked, markedBlocks, parseStanzas, type ConfigStanza } from "./sshConfig.ts";
import { en } from "../locales/en.ts";

const SERVER = "telepy-telepy.example-24242";
/**
 * 後端寫的裝置區塊：名稱寫法是 `HostName <名稱>` / `Port 22`，埠寫法是 `HostName localhost` / `Port <通道的埠>`。
 * A device block as the backend writes it: `HostName <name>` / `Port 22`, or `HostName localhost` / `Port <the tunnel's port>`.
 */
const device = (alias: string, tunnel: number, port?: string): ConfigStanza => ({
    alias,
    options: [
        { key: "HostName", value: port ? "localhost" : alias },
        { key: "Port", value: port ?? "22" },
        { key: "Compression", value: "yes" },
        { key: "User", value: "root" },
        { key: "StrictHostKeyChecking", value: "accept-new" },
        { key: "UserKnownHostsFile", value: "~/.ssh/telepy_known_hosts" },
        { key: "HostKeyAlias", value: `${SERVER}-device-${tunnel}` },
        { key: "ProxyCommand", value: `ssh -W %h:%p ${SERVER}` },
    ],
});

const BY_NAME = "config.line.devicePort";
const BY_PORT = "config.line.devicePortByPort";
const EITHER = "config.line.devicePortEither";
const END = "config.line.deviceHostNameByPort";

test("a device block is in the by-port form when its HostName is localhost", () => {
    const cases: [what: string, block: ConfigStanza, want: boolean][] = [
        ["the name form", device("office-pi", 1), false],
        ["the by-port form", device("42", 7, "50001"), true],
        ["keyword and value in any case", { alias: "x", options: [{ key: "hostname", value: "LOCALHOST" }] }, true],
        ["a block without HostName", { alias: "x", options: [{ key: "Port", value: "50001" }] }, false],
    ];
    for (const [what, block, want] of cases) assert.equal(reachedByPort(block), want, what);
});

test("the note beside a line says what the line means in that block's form", () => {
    const name = device("office-pi", 1);
    const port = device("42", 7, "50001");
    // 簡化版裡只剩自己那一行 Port 的區塊，與列出幾台裝置的共用區塊。/ A block left with its own Port line in the compact layout, and a shared one.
    const bare: ConfigStanza = { alias: "42", options: [{ key: "Port", value: "50001" }] };
    const shared: ConfigStanza = { alias: "office-pi 42", options: [] };
    const cases: [what: string, part: ConfigPart, key: string, value: string, ctx: NoteContext, want: string | undefined][] = [
        ["name form: HostName is the tunnel's name", "device", "HostName", "office-pi", { block: name }, "config.line.deviceHostName"],
        ["name form: the port does not matter", "device", "Port", "22", { block: name }, BY_NAME],
        ["name form beside a by-port device keeps its note", "device", "Port", "22", { block: name, written: [name, port] }, BY_NAME],
        ["name form: a by-port tunnel elsewhere that uses 22 says nothing about this block", "device", "Port", "22", { block: name, written: [name, device("1.2", 9, "22")] }, BY_NAME],
        ["by port: localhost is Telepy's end", "device", "HostName", "localhost", { block: port }, END],
        ["by port: the port is the tunnel's", "device", "Port", "50001", { block: port }, BY_PORT],
        ["by port: keyword and value in any case", "device", "hostname", "LocalHost", {}, END],
        ["by port: the block's HostName has moved away, the written block still says which form", "device", "Port", "50001", { block: bare, written: [name, port] }, BY_PORT],
        ["without the written blocks a bare Port line is all that is known", "device", "Port", "50001", { block: bare }, BY_NAME],
        ["a line with no block around it gets the keyword's note", "device", "Port", "50001", {}, BY_NAME],
        ["a shared block that holds the by-port HostName", "device", "HostName", "localhost", { shared: true, block: shared, written: [name, port] }, END],
        ["a shared block that holds a tunnel's port", "device", "Port", "50001", { shared: true, block: shared, written: [name, port] }, BY_PORT],
        ["a shared block: Port 22 is for its name-form devices", "device", "Port", "22", { shared: true, block: shared, written: [name, port] }, BY_NAME],
        ["a shared block: one Port line for both forms", "device", "Port", "22", { shared: true, block: { alias: "office-pi 1.2", options: [] }, written: [name, device("1.2", 9, "22")] }, EITHER],
        ["a shared block none of whose devices use the line: every device written with that port", "device", "Port", "50001", { shared: true, block: { alias: "office-pi", options: [] }, written: [name, port] }, BY_PORT],
        ["a shared block: Host is a list of names", "device", "Host", "a b", { shared: true }, "tidy.line.sharedHost"],
        ["a shared block: %h is the typed name", "device", "HostName", "%h", { shared: true, block: shared, written: [name, port] }, "tidy.line.hostnameH"],
        ["a device's own block: Host is the shortcut", "device", "Host", "office-pi", { block: name }, "config.line.deviceHost"],
        ["the server block's HostName is never read as by port", "server", "HostName", "localhost", {}, "config.line.serverHostName"],
        ["the server block's Port is Telepy's ssh port", "server", "Port", "50001", { block: port, written: [port] }, "config.line.serverPort"],
        ["a pinned device key", "device", "StrictHostKeyChecking", "yes", {}, "config.line.deviceStrictYes"],
        ["a device key not pinned yet", "device", "StrictHostKeyChecking", "accept-new", {}, "config.line.deviceStrictAcceptNew"],
        ["the server's pinned key", "server", "StrictHostKeyChecking", "yes", {}, "config.line.strictHostKeyCheckingYes"],
        ["a StrictHostKeyChecking value without its own note", "server", "StrictHostKeyChecking", "no", {}, "config.line.strictHostKeyChecking"],
        ["a keyword without a note", "device", "IdentityFile", "~/.ssh/id", {}, undefined],
    ];
    for (const [what, part, key, value, ctx, want] of cases) {
        const got = lineNote(part, key, value, ctx);
        assert.equal(got, want, what);
        if (got) assert.ok(en[got], `${what}: ${got} is a text`);
    }
});

/** 簡化版畫出來的每一行 HostName / Port 與它的說明，照 `SshConfigInstall` 給卡片的東西問。/ Every HostName / Port line of the compact layout with its note, asked the way `SshConfigInstall` feeds a card. */
function compactNotes(written: ConfigStanza[]): { block: string; shared: boolean; line: string; note: string | undefined }[] {
    return parseStanzas(compactMarked(markedBlocks(written))).flatMap((s) => {
        const shared = !written.some((d) => d.alias === s.alias);
        return s.options
            .filter((o) => ["hostname", "port"].includes(o.key.toLowerCase()))
            .map((o) => ({ block: s.alias, shared, line: `${o.key} ${o.value}`, note: lineNote("device", o.key, o.value, { shared, block: s, written }) }));
    });
}

test("the compact layout moves lines into shared blocks and every note still fits its line", () => {
    const names = (n: number) => Array.from({ length: n }, (_, i) => device(`older-name-of-a-lab-machine-${String(i).padStart(2, "0")}`, 100 + i, String(51000 + i)));
    const cases: { what: string; written: ConfigStanza[]; want: [block: string | RegExp, shared: boolean, line: string, note: string][]; sharedBlocks?: number }[] = [
        {
            what: "three accounts of one by-port tunnel: their Port and `HostName localhost` become the shared lines, and another by-port device keeps only its Port",
            written: [device("42-root", 7, "50001"), device("42-pi", 7, "50001"), device("42-nat", 7, "50001"), device("1.2", 9, "50002"), device("a", 1), device("b", 2)],
            want: [
                [/^42-root /, true, "HostName localhost", END],
                [/^42-root /, true, "Port 50001", BY_PORT],
                ["1.2", false, "Port 50002", BY_PORT],
                ["a", false, "HostName a", "config.line.deviceHostName"],
                ["a", false, "Port 22", BY_NAME],
            ],
        },
        {
            what: "a by-port tunnel whose port is 22 shares the `Port 22` line of the name-form devices",
            written: [device("1.2", 9, "22"), device("b", 2), device("c", 3)],
            want: [
                ["1.2", false, "HostName localhost", END],
                [/^1\.2 b c$/, true, "Port 22", EITHER],
                [/^1\.2 b c$/, true, "HostName %h", "tidy.line.hostnameH"],
            ],
        },
        {
            what: "a shared block too long for one Host line is written in parts, and the part whose devices all set their own Port repeats the line",
            written: [device("42-root", 7, "50001"), device("42-pi", 7, "50001"), ...names(60)],
            sharedBlocks: 2,
            want: [
                [/^42-root 42-pi /, true, "Port 50001", BY_PORT],
                [/^older-name-of-a-lab-machine-\d\d /, true, "Port 50001", BY_PORT],
                [/^older-name-of-a-lab-machine-\d\d /, true, "HostName localhost", END],
            ],
        },
    ];
    for (const c of cases) {
        const got = compactNotes(c.written);
        // 沒有一行靠埠的寫法被說成「填什麼埠都可以」。/ No line of a by-port device is told "any port works".
        for (const g of got) if (g.line === "HostName localhost" || /^Port 5\d{4}$/.test(g.line)) assert.ok(g.note === END || g.note === BY_PORT, `${c.what}: [${g.block}] ${g.line} → ${g.note}`);
        for (const [block, shared, line, note] of c.want) {
            const found = got.filter((g) => g.shared === shared && g.line === line && (typeof block === "string" ? g.block === block : block.test(g.block)));
            assert.ok(found.length > 0, `${c.what}: the compact text has [${block}] ${line}; it has ${JSON.stringify(got.map((g) => `[${g.block.slice(0, 24)}] ${g.line}`))}`);
            for (const f of found) assert.equal(f.note, note, `${c.what}: [${f.block}] ${line}`);
        }
        if (c.sharedBlocks) assert.ok(new Set(got.filter((g) => g.shared).map((g) => g.block)).size >= c.sharedBlocks, `${c.what}: the shared block came in parts`);
    }
});
