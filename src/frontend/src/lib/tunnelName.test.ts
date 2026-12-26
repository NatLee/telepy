import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { NAME_PROBLEM_KEY, REFUSED_CODE, REFUSED_MESSAGE, TUNNEL_NAME_MAX, badChars, serverNameErrorKey, sshSafeName, suggestTunnelName, tunnelNameProblem } from "./tunnelName.ts";

test("names follow OpenSSH host names, like the backend", () => {
    for (const ok of ["box", "MyBox", "pi-4", "nas_01", "web.prod", "3d-printer", "a", "x".repeat(63)]) {
        assert.equal(tunnelNameProblem(ok), null, ok);
        assert.ok(sshSafeName(ok));
    }
    assert.equal(tunnelNameProblem(""), "name_empty");
    assert.equal(tunnelNameProblem("x".repeat(64)), "name_too_long");
    for (const first of ["-box", ".box", "_box"]) assert.equal(tunnelNameProblem(first), "name_first_char", first);
    for (const bad of ["My Box", "a\tb", "box*", "box?", "!box", "a,b", "100%", "a#b", "a$b", "a;b", "a|b", "a'b", 'a"b', "a`b", "a(b)", "a{b}", "a<b>", "a&b", "a\\b", "pi@box", "box:22", "a/b", "客廳NAS", "café"]) {
        assert.equal(tunnelNameProblem(bad), "name_chars", bad);
    }
    // 只有數字：新名稱不收，但能當主機名稱（規則之前就有的不提示改名）。/ Digits alone: refused as a new name, yet a host name (one from before the rule is not asked to be renamed).
    for (const digits of ["42", "0", "007", "9".repeat(63)]) {
        assert.equal(tunnelNameProblem(digits), "name_digits", digits);
        assert.ok(sshSafeName(digits), digits);
    }
    for (const ok of ["42a", "4-2", "1e3", "v1.2", "1.2.3.4.5", "0xg", "10.0.0.5a", "ten.0.0.5"]) assert.equal(tunnelNameProblem(ok), null, ok);
    // 讀起來像位址：新名稱不收，既有的不提示改名。/ Reads as an address: refused as a new name, one from before is not asked to be renamed.
    for (const address of ["4.2", "0x1F", "0X1f", "1.2.3", "10.0.0.5", "192.168.1.1", "255.255.255.255", "01.2.3.4", "0x.1", "300.1", "1.2.3.999"]) {
        assert.equal(tunnelNameProblem(address), "name_address", address);
        assert.ok(sshSafeName(address), address);
    }
    // 不是字母或數字結尾、叫 localhost：新名稱不收，既有的不提示改名。/ Not ending with a letter or digit, and localhost: refused as a new name, one from before is not asked to be renamed.
    for (const [name, problem] of [["box-", "name_last_char"], ["github.com-", "name_last_char"], ["box.", "name_last_char"], ["box_", "name_last_char"], ["localhost", "name_localhost"], ["LocalHost", "name_localhost"]] as const) {
        assert.equal(tunnelNameProblem(name), problem, name);
        assert.ok(sshSafeName(name), name);
    }
    assert.equal(tunnelNameProblem("localhost2"), null);
    assert.equal(tunnelNameProblem("9".repeat(64)), "name_too_long");
    for (const flagged of ["my box", "-box", "x".repeat(64)]) assert.ok(!sshSafeName(flagged), flagged);
});

test("the same rule as the Rust module", () => {
    // 兩邊的規則必須一樣：長度上限與錯誤代碼直接比對 Rust 原始碼。/ Both sides agree: the limit and codes from the Rust source.
    const rust = readFileSync(new URL("../../../backend-api/src/tunnel_name.rs", import.meta.url), "utf8");
    assert.match(rust, new RegExp(`pub const MAX_LEN: usize = ${TUNNEL_NAME_MAX};`));
    for (const code of Object.keys(NAME_PROBLEM_KEY)) assert.ok(rust.includes(`"${code}"`), code);
    assert.ok(rust.includes("c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')"), "the same character set");
    assert.ok(rust.includes('const PREFIX: &str = "device-";'), "the same word in front of digits");
    // 管理員的名單擋下名稱時的訊息與代碼。/ The message and the code when the administrators' list refuses a name.
    const listRust = readFileSync(new URL("../../../backend-api/src/tunnel_names_refused.rs", import.meta.url), "utf8");
    assert.ok(listRust.includes(`pub const MESSAGE: &str = "${REFUSED_MESSAGE}`), "the message starts the same");
    assert.ok(listRust.includes(`pub const CODE: &str = "${REFUSED_CODE}";`), "the same code");
    const message = listRust.match(/pub const MESSAGE: &str = "([^"]*)";/)?.[1] ?? "";
    for (const [said, key] of [[REFUSED_CODE, "tunnelName.err.refused"], [message, "tunnelName.err.refused"], [`--name: ${message}`, null], ["name_digits", null], ["reverse server key with this Host Friendly Name already exists.", null], ["", null], [null, null]] as const) {
        assert.equal(serverNameErrorKey(said), key, String(said));
    }
    // Rust 測試裡的建議與這裡的一致。/ The suggestions in the Rust tests match ours.
    const suggestions = [...rust.matchAll(/assert_eq!\(\s*suggest\(\s*"([^"\\]*)"\s*\)\s*,\s*"([^"]*)"\s*\)\s*;/g)].map((m) => [m[1], m[2]]);
    // 讀到幾筆要數：Rust 那邊換了寫法、這裡一筆都讀不到的話，測試不能照樣綠。/ The number read is counted: if the Rust
    // side were written differently and nothing were read here, this test must not stay green.
    assert.ok(suggestions.length >= 12, `the suggestions of the Rust tests were found (${suggestions.length})`);
    for (const [raw, want] of suggestions) assert.equal(suggestTunnelName(raw), want, raw);
    // Rust 測試裡「像位址」與「可以用」的表，這裡的判斷一樣。/ The Rust test's tables of names that read as an address and of fine names: the same answers here.
    // 陣列裡每一個字串都讀（不管換行或空白怎麼排）；`&"x".repeat(63)` 這種算式裡的不算。/ Every string literal of an
    // array is read (however it is laid out), except the one inside an expression such as `&"x".repeat(63)`.
    const tables = (loop: string) =>
        [...rust.matchAll(new RegExp(`for ${loop} in \\[([^\\]]*)\\]`, "g"))].map((m) => {
            const names = [...m[1].matchAll(/"([^"]*)"(?!\.repeat)/g)].map((n) => n[1]);
            const literals = (m[1].match(/"/g) ?? []).length / 2 - (m[1].match(/"\.repeat/g) ?? []).length;
            assert.equal(names.length, literals, `every name of the Rust array was read: ${m[1].slice(0, 40)}`);
            return names;
        });
    const addresses = tables("address").flat();
    const fine = tables("ok").flat();
    assert.ok(addresses.length >= 11 && addresses.includes("10.0.0.5") && addresses.includes("0x1F"), `the Rust table of addresses was found (${addresses.length})`);
    for (const name of addresses) assert.equal(tunnelNameProblem(name), "name_address", name);
    assert.ok(fine.length >= 14 && fine.includes("box") && fine.includes("1.2.3.4.5"), `the Rust tables of fine names were found (${fine.length})`);
    for (const name of fine) assert.equal(tunnelNameProblem(name), null, name);
});

test("suggestions are always valid", () => {
    assert.equal(suggestTunnelName("My Box!"), "My-Box");
    assert.equal(suggestTunnelName("  Nat's MacBook Pro  "), "Nat-s-MacBook-Pro");
    assert.equal(suggestTunnelName("客廳 NAS"), "NAS");
    assert.equal(suggestTunnelName("客廳"), "device");
    assert.equal(suggestTunnelName(`${"x".repeat(62)}-tail`), "x".repeat(62));
    assert.equal(suggestTunnelName("7".repeat(80)), `device-${"7".repeat(56)}`);
    assert.equal(suggestTunnelName("10.0.0.5"), "device-10.0.0.5");
    assert.equal(suggestTunnelName(`${"1".repeat(61)}.1`), `device-${"1".repeat(56)}`);
    for (const raw of ["My Box!", "  ", "-", "x".repeat(200), "a.b_c-d", "%%%", "我的 Mac (2)", "42", "0", " 12 34 ", "9".repeat(200), "1.2", "10.0.0.5", "0x.1", "192.168.001.001", "localhost", "box-", "github.com-.", "10.0.0.5-"]) {
        assert.equal(tunnelNameProblem(suggestTunnelName(raw)), null, raw);
    }
});

test("the offending characters", () => {
    assert.deepEqual(badChars("my box @ home"), [" ", "@"]);
    assert.deepEqual(badChars("ok-name"), []);
    assert.deepEqual(badChars("客廳"), ["客", "廳"]);
});
