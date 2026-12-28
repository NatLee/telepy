import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DEFAULT_LINK_SECONDS, LINK_PRESETS, TEMPORARY_PASSWORD_DAYS, linkStanding, linkUrl, passwordErrorMessage, resetLanes, temporaryHappens, temporaryState, tokenFromHash } from "./passwordReset.ts";
import { en } from "../locales/en.ts";
import type { TranslationKey } from "../locales/en.ts";

const t = (key: TranslationKey, vars?: Record<string, string | number>) =>
    Object.entries(vars ?? {}).reduce<string>((s, [k, v]) => s.split(`{${k}}`).join(String(v)), en[key]);

test("link presets: the backend's range and default", () => {
    assert.ok(LINK_PRESETS.some((p) => p.seconds === DEFAULT_LINK_SECONDS));
    for (const p of LINK_PRESETS) {
        assert.ok(p.seconds >= 3600 && p.seconds <= 604800, String(p.seconds));
        assert.ok(en[p.key], p.key);
    }
});

test("the full link URL falls back to this origin", () => {
    assert.equal(linkUrl({ url: "https://t.example/account-setup#abc", path: "/account-setup#abc" }, "http://x"), "https://t.example/account-setup#abc");
    assert.equal(linkUrl({ url: null, path: "/account-setup#abc" }, "https://telepy.example/"), "https://telepy.example/account-setup#abc");
    assert.equal(tokenFromHash("#abc-DEF_1"), "abc-DEF_1");
    assert.equal(tokenFromHash(""), "");
    assert.equal(tokenFromHash("#%zz"), "%zz");
});

test("lanes follow what is pending", () => {
    const base = { link: null, pending: { password: false, factor: false } };
    assert.deepEqual(resetLanes(null).now, "idle");
    assert.deepEqual(resetLanes(base), { now: "idle", link: ["ok", "ok", "ok", "ok"], temporary: ["ok", "ok", "ok", "ok"] });
    const link = { created_at: "2026-12-08T00:00:00Z", expires_at: "2026-12-11T00:00:00Z", created_by: "admin" };
    assert.deepEqual(resetLanes({ ...base, link }).link, ["ok", "ok", "active", "waiting"]);
    assert.deepEqual(resetLanes({ ...base, pending: { password: true, factor: true } }), {
        now: "password",
        link: ["ok", "ok", "ok", "ok"],
        temporary: ["ok", "ok", "ok", "active"],
    });
    assert.deepEqual(resetLanes({ ...base, pending: { password: false, factor: true } }).temporary, ["ok", "ok", "ok", "active"]);
    // 臨時密碼蓋過連結（設臨時密碼會撤掉連結）。/ A temporary password wins (setting one revokes the link).
    assert.equal(resetLanes({ link, pending: { password: true, factor: false } }).now, "password");
});

test("error codes map to the dictionary", () => {
    assert.equal(passwordErrorMessage(t, 400, { code: "wrong_password", error: "x" }, "f"), en["password.err.wrongPassword"]);
    assert.equal(passwordErrorMessage(t, 400, { code: "password_rule", rule: "too_short", min: 8, max: 1024 }, "f"), t("password.problem.too_short", { n: 8 }));
    assert.equal(passwordErrorMessage(t, 400, { code: "password_rule", rule: "too_long", min: 8, max: 1024 }, "f"), t("password.problem.too_long", { n: 1024 }));
    assert.equal(passwordErrorMessage(t, 429, { detail: "x", code: "too_many_attempts", retry_after: 61 }, "f"), t("login.tooManyAttempts", { minutes: 2 }));
    assert.equal(passwordErrorMessage(t, 400, { code: "password_managed_elsewhere", kind: "scim", provider: "Okta" }, "f"), t("password.managed.scim", { provider: "Okta" }));
    assert.equal(passwordErrorMessage(t, 400, { code: "password_managed_elsewhere", kind: "sso", provider: "Keycloak" }, "f"), t("password.managed.sso", { provider: "Keycloak" }));
    assert.equal(passwordErrorMessage(t, 400, { new_password: ["This field is required."] }, "f"), "This field is required.");
    assert.equal(passwordErrorMessage(t, 400, { code: "new_thing", error: "Server says" }, "f"), "Server says");
    assert.equal(passwordErrorMessage(t, 500, null, "fallback"), "fallback");
    assert.equal(passwordErrorMessage(t, 403, { code: "step_up_required", error: "\"nas\" asks you to confirm" }, "f"), en["stepUp.notConfirmed"], "asked, and not confirmed");
    for (const code of ["link_invalid", "link_expired", "link_used", "self", "bad_expiry", "recent_sign_in_required"]) {
        assert.notEqual(passwordErrorMessage(t, 400, { code, error: "server" }, "f"), "server", code);
    }
});

test("a temporary password: none, still good, or run out; the days are the backend's", () => {
    assert.equal(temporaryState({ password: false, factor: false }), "none");
    assert.equal(temporaryState({ password: false, factor: true, expired: false }), "none", "only two-step is left to do");
    assert.equal(temporaryState({ password: true, factor: false }), "live", "an older backend sends no end");
    assert.equal(temporaryState({ password: true, factor: true, expires_at: "2026-12-15T10:00:00Z", expired: false }), "live");
    assert.equal(temporaryState({ password: true, factor: false, expires_at: "2026-12-01T10:00:00Z", expired: true }), "expired");
    const rust = readFileSync(new URL("../../../backend-api/src/api/passwords.rs", import.meta.url), "utf8");
    assert.ok(rust.includes(`pub const TEMPORARY_PASSWORD_DAYS: i64 = ${TEMPORARY_PASSWORD_DAYS};`), "the backend's constant");
    // 登入頁對得到後端的代碼。/ The sign-in page knows the backend's code.
    const auth = readFileSync(new URL("../../../backend-api/src/api/auth.rs", import.meta.url), "utf8");
    assert.ok(auth.includes('"temporary_password_expired"'));
    assert.ok(en["login.temporaryExpired"]);
});

test("setting a temporary password: what the person is told happens", () => {
    const link = { created_at: "2026-12-08T00:00:00Z", expires_at: "2026-12-11T00:00:00Z", created_by: "admin" };
    const none = { password: false, factor: false };
    const signedOut = "password.temp.whatSignedOut", expires = "password.temp.whatExpires";
    assert.deepEqual(temporaryHappens({ second_factor: false, link: null, pending: none }), [signedOut, "password.temp.whatNext", expires, "password.temp.whatTokens"]);
    assert.deepEqual(temporaryHappens({ second_factor: true, link, pending: none }), [
        "password.temp.whatFactors",
        signedOut,
        "password.temp.whatLink",
        "password.temp.whatNextBoth",
        expires,
        "password.temp.whatTokensBoth",
    ]);
    // 兩步驟上次就移除了、還沒設回來：現在沒有可移除的，但下次登入還是要重設（後端不會因為再設一組密碼就免了）。
    // Two-step went with the last one and isn't set up again yet: nothing to remove now, but the next sign-in still has
    // to set it up (the backend doesn't waive it because another password is set).
    assert.deepEqual(temporaryHappens({ second_factor: false, link: null, pending: { password: true, factor: true } }), [signedOut, "password.temp.whatNextBoth", expires, "password.temp.whatTokensBoth"]);
});

test("a reset link: none, usable, or waiting for the provider to be off", () => {
    const link = { created_at: "2026-12-08T00:00:00Z", expires_at: "2026-12-11T00:00:00Z", created_by: "admin" };
    const managed_by = { kind: "sso", provider: "Keycloak" };
    assert.equal(linkStanding({ link: null, managed_by: null }), "none");
    assert.equal(linkStanding({ link: null, managed_by }), "none");
    assert.equal(linkStanding({ link, managed_by: null }), "live");
    // 提供者又開了：連結還在，只是先不能用；看得到才作廢得了。/ The provider is on again: the link is still there, only not
    // usable for now; it has to be seen to be cancelled.
    assert.equal(linkStanding({ link, managed_by }), "waits");
});
