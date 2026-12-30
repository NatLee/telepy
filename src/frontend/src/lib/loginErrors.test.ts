import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { loginErrorMessage } from "./loginErrors.ts";
import { ssoErrorKey } from "./sso.ts";
import { en } from "../locales/en.ts";

const t = ((key: keyof typeof en) => en[key]) as Parameters<typeof loginErrorMessage>[0];
const server = (path: string) => readFileSync(new URL(`../../../backend-api/src/${path}`, import.meta.url), "utf8");
const all = (text: string, re: RegExp) => [...new Set([...text.matchAll(re)].map((m) => m[1]))].sort();

test("whatever Google's answer is refused with has a sentence of its own", () => {
    const codes = all(server("api/auth.rs"), /google_error\(\s*StatusCode::[A-Z_]+,\s*"([a-z_]+)"/g);
    assert.ok(codes.includes("google_other_account") && codes.includes("google_expired"), codes.join());
    for (const code of codes) assert.ok(loginErrorMessage(t, { code, detail: "server" }), code);
});

test("whatever single sign-on is refused with has a sentence of its own", () => {
    const rs = server("api/oidc.rs");
    // 活動紀錄的名稱也長這樣（`event`，或寫在改動裡的 `tell`）。/ The names of activity records look the same (`event`, or `tell` inside a change).
    const records = all(rs, /\.(?:event|tell)\("([a-z_]+)"/g);
    const codes = all(rs, /"(sso_[a-z_]+)"/g).filter((c) => !records.includes(c));
    assert.ok(codes.includes("sso_other_account") && codes.includes("sso_denied"), codes.join());
    for (const code of codes) assert.ok(code === "sso_failed" || ssoErrorKey(code) !== "sso.err.failed", code);
});
