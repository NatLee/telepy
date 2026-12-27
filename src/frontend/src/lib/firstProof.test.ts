import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { backToSetup, FRESH_MINUTES, passwordRefusal, readConfirmation, withoutConfirmation, type Confirmation } from "./firstProof.ts";
import { prefsTabFromSearch } from "./prefsLink.ts";

test("the provider sends them back to where the setup was started", () => {
    const cases: [Parameters<typeof backToSetup>[0], string, string][] = [
        // 偏好設定：同一頁，打開「安全性」。/ Preferences: the same page with Security open.
        ["preferences", "/tunnels", "/tunnels?prefs=security"],
        ["preferences", "/tunnels/keys?tab=mine", "/tunnels/keys?tab=mine&prefs=security"],
        ["preferences", "/tunnels?prefs=apps#x", "/tunnels?prefs=security#x"],
        // 上一次的結果不跟著走。/ The last answer doesn't travel along.
        ["preferences", "/tunnels?confirm_error=sso_denied&confirm_by=corp", "/tunnels?prefs=security"],
        // 要求確認的通道：同一頁，再問一次。/ A tunnel that asks to confirm: the same page, asking again.
        ["stepUp", "/tunnels/terminal?id=7", "/tunnels/terminal?id=7&stepUp=1"],
        // 登入後的關卡擋在每一頁前面；核可頁回到同一個請求，代碼那頁不帶代碼。
        // The gate stands in front of every page; the consent page comes back to its request, the code page without a code.
        ["gate", "/tunnels/keys?tab=mine", "/tunnels/keys?tab=mine"],
        ["gate", "/oauth/authorize?client_id=a&state=b", "/oauth/authorize?client_id=a&state=b"],
        ["gate", "/oauth/device?user_code=ABCD", "/oauth/device"],
    ];
    for (const [place, here, want] of cases) assert.equal(backToSetup(place, here), want, `${place} ${here}`);
});

test("an address the server would not send them back to is replaced, the setup still opens", () => {
    // 太長的網址伺服器不收（`oidc::safe_next`）。/ The server drops an address this long (`oidc::safe_next`).
    const long = `/tunnels/logs?q=${"x".repeat(3000)}`;
    for (const [place, want] of [
        ["preferences", "/tunnels?prefs=security"],
        ["stepUp", "/tunnels?stepUp=1"],
        ["gate", "/tunnels"],
    ] as const) assert.equal(backToSetup(place, long), want);
});

test("Preferences opens at Security after that", () => {
    assert.equal(prefsTabFromSearch(new URL(backToSetup("preferences", "/tunnels/keys"), "http://x").search), "security");
});

test("what the address says about the provider's answer is read once and taken off", () => {
    const cases: [string, Confirmation | null, string][] = [
        ["/tunnels?prefs=security&confirmed=corp", { by: "corp", error: null }, "/tunnels?prefs=security"],
        ["/tunnels?confirmed=corp", { by: "corp", error: null }, "/tunnels"],
        ["/tunnels?stepUp=1&confirm_error=sso_denied&confirm_by=corp#top", { by: "corp", error: "sso_denied" }, "/tunnels?stepUp=1#top"],
        // 應用程式的請求原封不動。/ The app's request stays as it is.
        ["/oauth/authorize?state=a%2Bb&confirmed=corp&scope=x+y", { by: "corp", error: null }, "/oauth/authorize?state=a%2Bb&scope=x+y"],
        // 出了錯、沒說是哪一家：照樣是沒成功。/ An error without saying whose: it still didn't work.
        ["/tunnels?confirm_error=sso_failed", { by: "", error: "sso_failed" }, "/tunnels"],
        ["/tunnels?confirmed=corp&confirm_error=sso_failed&confirm_by=corp", { by: "corp", error: "sso_failed" }, "/tunnels"],
        ["/tunnels?confirmed=", null, "/tunnels"],
        ["/tunnels/keys?tab=mine#k", null, "/tunnels/keys?tab=mine#k"],
        ["/tunnels", null, "/tunnels"],
    ];
    for (const [here, said, left] of cases) {
        assert.deepEqual(readConfirmation(here), said, here);
        assert.equal(withoutConfirmation(here), left, here);
    }
});

test("the names in the address are the ones the server writes", () => {
    const rs = readFileSync(new URL("../../../backend-api/src/api/oidc.rs", import.meta.url), "utf8");
    const written = [...rs.matchAll(/back_with\(next, &\[(.+?)\]\)/g)].flatMap((m) => [...m[1].matchAll(/\("([a-z_]+)"/g)].map((n) => n[1]));
    assert.deepEqual([...new Set(written)].sort(), ["confirm_by", "confirm_error", "confirmed"]);
    assert.equal(withoutConfirmation(`/tunnels?${written.map((name) => `${name}=x`).join("&")}`), "/tunnels");
});

test("the page says the same number of minutes as the server means", () => {
    const rs = readFileSync(new URL("../../../backend-api/src/api/first_proof.rs", import.meta.url), "utf8");
    const m = rs.match(/pub const FRESH_SECS: i64 = (\d+) \* 60;/);
    assert.ok(m, "FRESH_SECS in first_proof.rs");
    assert.equal(FRESH_MINUTES, Number(m[1]));
});

test("a refused password is said at the field, anything else is not about it", () => {
    const t = (key: string, vars?: Record<string, string | number>) => (vars ? `${key} ${JSON.stringify(vars)}` : key);
    const cases: [number, unknown, string | null][] = [
        [400, { code: "wrong_password", error: "…" }, "security.prove.wrongPassword"],
        // 等多久照伺服器說的，進位到分鐘。/ The wait is the server's, rounded up to minutes.
        [429, { code: "too_many_attempts", retry_after: 61 }, 'login.tooManyAttempts {"minutes":2}'],
        // 第二因素剛在別的分頁打開、已經設定好、網址用不了 passkey、成功。
        // A second factor was just set up in another tab, it is set up already, no passkeys at this address, it worked.
        [403, { code: "reauth_required", methods: [] }, null],
        [400, { code: "already_enabled" }, null],
        [400, { code: "passkey_unavailable" }, null],
        [200, { secret: "…" }, null],
        [502, null, null],
        // 沒送出去：說出來，打好的密碼留著。/ It never went out: said there, and the typed password stays.
        [0, null, "security.failed"],
    ];
    for (const [status, body, want] of cases) assert.equal(passwordRefusal(t, status, body), want, `${status} ${JSON.stringify(body)}`);
});
