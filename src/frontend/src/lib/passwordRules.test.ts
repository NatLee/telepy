import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
    GENERATED_ALPHABET,
    MAX_PASSWORD_LENGTH,
    MIN_PASSWORD_LENGTH,
    PASSWORD_PROBLEM_KEY,
    charCount,
    generatePassword,
    passwordChecks,
    passwordProblem,
    passwordStrength,
} from "./passwordRules.ts";
import { en } from "../locales/en.ts";

// 後端與這裡讀同一個案例檔。/ The backend and this file read the same cases.
const shared = JSON.parse(readFileSync(new URL("../../../backend-api/tests/data/password_rules.json", import.meta.url), "utf8")) as {
    min: number;
    max: number;
    cases: { password?: string; repeat?: string; count?: number; username: string; current: string | null; problem: string | null }[];
};

test("password rules match the backend's shared cases", () => {
    assert.equal(shared.min, MIN_PASSWORD_LENGTH);
    assert.equal(shared.max, MAX_PASSWORD_LENGTH);
    assert.ok(shared.cases.length >= 20);
    for (const c of shared.cases) {
        const password = c.password ?? (c.repeat ?? "").repeat(c.count ?? 0);
        const label = JSON.stringify({ ...c, password: password.length > 40 ? `${password.slice(0, 8)}… (${charCount(password)})` : password });
        assert.equal(passwordProblem(password, c.username, c.current), c.problem, label);
    }
});

test("the same limits and codes as the Rust module", () => {
    const rust = readFileSync(new URL("../../../backend-api/src/password_rules.rs", import.meta.url), "utf8");
    assert.match(rust, new RegExp(`pub const MIN_CHARS: usize = ${MIN_PASSWORD_LENGTH};`));
    assert.match(rust, new RegExp(`pub const MAX_CHARS: usize = ${MAX_PASSWORD_LENGTH};`));
    for (const code of Object.keys(PASSWORD_PROBLEM_KEY)) assert.ok(rust.includes(`"${code}"`), code);
    for (const key of Object.values(PASSWORD_PROBLEM_KEY)) assert.ok(en[key], key);
});

test("characters are code points, not UTF-16 units", () => {
    assert.equal(charCount("🔑🔑🔑🔑"), 4);
    assert.equal("🔑🔑🔑🔑".length, 8);
    assert.equal(passwordProblem("🔑🔑🔑🔑", "alice"), "too_short");
    // 沒有目前的密碼 = 不檢查 unchanged。/ No current password = no unchanged check.
    assert.equal(passwordProblem("correct horse", "bob"), null);
    assert.equal(passwordProblem("correct horse", "bob", null), null);
});

test("each rule on its own for the form", () => {
    assert.deepEqual(passwordChecks("", "alice"), { length: "short", notUsername: false, changed: true });
    assert.deepEqual(passwordChecks("alicealice", " AliceAlice "), { length: "ok", notUsername: false, changed: true });
    assert.deepEqual(passwordChecks("x".repeat(1025), "alice"), { length: "long", notUsername: true, changed: true });
    assert.deepEqual(passwordChecks("same-old-pw", "bob", "same-old-pw"), { length: "ok", notUsername: true, changed: false });
    assert.deepEqual(passwordChecks("", "bob", "same-old-pw"), { length: "short", notUsername: false, changed: false });
});

test("strength is a hint by length and character classes", () => {
    assert.equal(passwordStrength(""), 0);
    assert.equal(passwordStrength("abc"), 1);
    assert.equal(passwordStrength("abcdefgh"), 1);
    assert.equal(passwordStrength("abcdefg1"), 2);
    assert.equal(passwordStrength("Abcdefghij1!"), 3);
    assert.equal(passwordStrength("a".repeat(20)), 3);
    // 七個表情符號還不到八個字元。/ Seven emoji are fewer than eight characters.
    assert.equal(passwordStrength("🔑".repeat(7)), 1);
});

test("generated passwords pass the rules and use the unambiguous alphabet", () => {
    const seen = new Set<string>();
    for (let i = 0; i < 200; i++) {
        const p = generatePassword("alice");
        assert.match(p, /^[^-]{4}-[^-]{4}-[^-]{4}-[^-]{4}$/);
        for (const ch of p.replace(/-/g, "")) assert.ok(GENERATED_ALPHABET.includes(ch), ch);
        assert.equal(passwordProblem(p, "alice"), null);
        seen.add(p);
    }
    assert.equal(seen.size, 200);
    for (const ch of "0Oo1lI") assert.ok(!GENERATED_ALPHABET.includes(ch), ch);
});
