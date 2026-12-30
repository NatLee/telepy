import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { CLIPBOARD_VALUES, clipboardAllowed, clipboardWithin, isClipboardPolicy, isWslKernel, rdpSecurityLabel, sessionFailure, socketFailure, soundAvailable, startFailure } from "./desktop.ts";

test("the site limit caps the user's clipboard choice like the backend does", () => {
    assert.equal(clipboardWithin("both", "both"), "both");
    assert.equal(clipboardWithin("both", "to_remote"), "to_remote");
    assert.equal(clipboardWithin("both", "off"), "off");
    assert.equal(clipboardWithin("to_remote", "both"), "to_remote");
    assert.equal(clipboardWithin("to_remote", "off"), "off");
    assert.equal(clipboardWithin("off", "both"), "off");
    // 上限以下的選項都能選，以上的關掉。/ Choices at or under the limit stay enabled.
    assert.deepEqual(CLIPBOARD_VALUES.filter((v) => clipboardAllowed(v, "to_remote")), ["to_remote", "off"]);
    assert.deepEqual(CLIPBOARD_VALUES.filter((v) => clipboardAllowed(v, "off")), ["off"]);
    assert.ok(isClipboardPolicy("to_remote") && !isClipboardPolicy("sideways") && !isClipboardPolicy(null));
});

test("a refused port explains Direct IP Access in RustDesk mode", () => {
    const vars = { account: "natlee", address: "127.0.0.1:21118" };
    assert.equal(startFailure("target_unreachable", 502, vars, "rustdesk").key, "desktop.err.rdDirectIpOff");
    assert.equal(startFailure("target_unreachable", 502, vars, "rdp").key, "desktop.err.targetUnreachable");
    assert.equal(startFailure("target_unreachable", 502, vars).key, "desktop.err.targetUnreachable", "RDP / VNC wording by default");
    assert.deepEqual(startFailure("target_unreachable", 502, vars, "rustdesk").vars, { address: "127.0.0.1:21118" });
    assert.equal(startFailure("device_auth", 502, vars, "rustdesk").key, "desktop.err.deviceAuth", "other codes are the same in every mode");
});

test("a drop after the picture showed is not called a rejected login", () => {
    assert.equal(sessionFailure(0x0203)?.key, "desktop.err.loginRejected");
    assert.deepEqual(sessionFailure(0x0203, "Aborted. See logs.", null, true), { key: "desktop.err.dropped", at: "target" });
    assert.equal(sessionFailure(0x0207, undefined, null, true)?.key, "desktop.err.dropped");
    assert.equal(sessionFailure(4014, undefined, null, true)?.key, "desktop.err.stopped", "our own close codes keep their reason");
    assert.equal(sessionFailure(4024, undefined, null, true)?.key, "desktop.err.deviceChanged");
});

test("a WebSocket that ended by itself is the browser's connection, not the desktop", () => {
    for (const [what, code, shown, key, lost] of [
        ["cut (1006), as iOS does to a locked phone", 0x0207, true, "desktop.err.lost", true],
        ["going away, a proxy restarted (1001, 1012)", 0x0208, true, "desktop.err.lost", true],
        ["15 s without data", 0x0202, true, "desktop.err.lost", true],
        ["any other close code", 0x0200, true, "desktop.err.lost", true],
        ["it never opened", 0x0207, false, "desktop.err.network", undefined],
        ["our own code keeps its reason", 4014, true, "desktop.err.stopped", undefined],
        ["signed out elsewhere", 4010, true, "desktop.err.signedOut", undefined],
        ["the socket hung while opening", 0x0202, false, "desktop.err.network", undefined],
        ["ended by an administrator: the reason is \"4009 <who>\"", parseInt("4009 alice"), true, "desktop.err.stopped", undefined],
        ["a proxy restarting, with words for a reason", parseInt("Service Restart"), true, "desktop.err.lost", true],
    ] as const) {
        const f = socketFailure(code, undefined, shown);
        assert.deepEqual([f?.key, f?.lost], [key, lost], what);
    }
    assert.equal(socketFailure(1000, undefined, true), null);
});

test("a VNC sign-in Telepy could not finish says which part was missing", () => {
    assert.deepEqual(sessionFailure(4020), { key: "desktop.err.vncNeedsUser", at: "target" });
    assert.deepEqual(sessionFailure(4021), { key: "desktop.err.vncSecurity", at: "target" });
    assert.deepEqual(sessionFailure(4022), { key: "desktop.err.loginRejected", at: "target" });
});

test("a sign-out elsewhere (4010) and an ended session (4009) get their own explanation", () => {
    assert.equal(sessionFailure(4010)?.key, "desktop.err.signedOut");
    assert.equal(sessionFailure(4009)?.key, "desktop.err.stopped");
    assert.deepEqual([soundAvailable("rdp"), soundAvailable("vnc"), soundAvailable("rustdesk")], [true, false, true]);
});

test("the RDP pre-flight's refusals say what answered, and WSL devices get the hint", () => {
    const at = { account: "natlee", address: "hd-notebook:3389" };
    const none = startFailure("rdp_no_answer", 502, at, "rdp", { wsl: false });
    assert.equal(none.key, "desktop.err.rdpNoAnswer");
    assert.equal(none.vars?.address, "hd-notebook:3389");
    assert.equal(none.at, "target");
    assert.equal(none.hint, undefined);
    assert.equal(startFailure("rdp_no_answer", 502, at, "rdp", { wsl: true }).hint?.key, "desktop.err.wslHint");
    assert.equal(startFailure("rdp_silent", 502, at).key, "desktop.err.rdpSilent");
    assert.equal(startFailure("rdp_not_rdp", 502, at, "rdp", { seen: "ssh" }).key, "desktop.err.seen.ssh");
    assert.equal(startFailure("rdp_not_rdp", 502, at, "rdp", { seen: "http" }).key, "desktop.err.seen.http");
    assert.equal(startFailure("rdp_not_rdp", 502, at, "rdp", { seen: "binary" }).key, "desktop.err.seen.other");
    assert.equal(startFailure("rdp_not_rdp", 502, at).key, "desktop.err.seen.other", "an older answer without seen");
});

test("a guacd 'no answer' after a passing pre-flight is a handshake problem, not a missing server", () => {
    assert.equal(sessionFailure(0x0207)?.key, "desktop.err.noAnswer");
    const handshake = sessionFailure(0x0207, "Server refused connection (wrong security type?)", { security: "nla_ex", failure: null });
    assert.equal(handshake?.key, "desktop.err.rdpHandshake");
    assert.equal(handshake?.vars?.security, "NLA");
    const refused = sessionFailure(0x0207, undefined, { security: "rdp", failure: "ssl_not_allowed_by_server" });
    assert.deepEqual([refused?.key, refused?.vars?.reason], ["desktop.err.rdpRefusedSecurity", "ssl_not_allowed_by_server"]);
    assert.equal(rdpSecurityLabel("tls"), "TLS");
});

test("WSL kernels are recognised like the backend recognises them", () => {
    assert.ok(isWslKernel("Linux 6.18.33.2-microsoft-standard-WSL2"));
    assert.ok(isWslKernel("Linux 4.4.0-19041-Microsoft"));
    assert.ok(!isWslKernel("Linux 6.8.0-45-generic"));
    assert.ok(!isWslKernel(null));
    // 跟 Rust 的 is_wsl 同一條規則（同樣三個子字串）。/ The same rule as Rust's is_wsl (the same three substrings).
    const rs = readFileSync(new URL("../../../backend-api/src/desktop/rdp_probe.rs", import.meta.url), "utf8");
    for (const needle of ['contains("microsoft-standard-wsl")', 'ends_with("-microsoft")', 'contains("-microsoft ")']) assert.ok(rs.includes(needle), needle);
});

// 工具列有兩顆「中斷連線」：窄的時候在第一行，寬的時候在最後。兩顆要在同一個寬度換手，不然中間那一段兩顆一起出現（59rem 對 56rem 時就是），
// 或一顆都沒有。
// The toolbar has two Disconnect buttons: in the first row when narrow, at the end when wide. Both have to change at the same width, or the widths in
// between show two of them (as 59rem against 56rem did), or none.
test("the remote desktop's toolbar shows one Disconnect at every width", () => {
    const source = readFileSync(new URL("../components/desktop/DesktopToolbar.tsx", import.meta.url), "utf8");
    const buttons = [...source.matchAll(/endButton\("([^"]*)"\)/g)].map((m) => m[1]);
    const hiddenFrom = buttons.flatMap((c) => [...c.matchAll(/@min-\[([\d.]+rem)\]:hidden/g)].map((m) => m[1]));
    const hiddenBelow = buttons.flatMap((c) => [...c.matchAll(/@max-\[([\d.]+rem)\]:hidden/g)].map((m) => m[1]));
    assert.equal(buttons.length, 2, buttons.join(" | "));
    assert.equal(buttons.filter((c) => /:hidden/.test(c)).length, 2, "each one is hidden somewhere");
    assert.deepEqual([hiddenFrom, hiddenBelow], [[hiddenFrom[0]], [hiddenFrom[0]]], `the narrow one goes at ${hiddenFrom}, the wide one comes at ${hiddenBelow}`);
});
