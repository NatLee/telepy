import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ACCOUNT_NAME_FORBIDDEN, ACCOUNT_NAME_MAX, ACCOUNT_PROBLEM_KEY, accountNameProblem, accountNameUsable, badAccountChars } from "./accountName.ts";
import { en } from "../locales/en.ts";

// 後端與這裡讀同一個案例檔。/ The backend and this file read the same cases.
const shared = JSON.parse(readFileSync(new URL("../../../backend-api/tests/data/account_names.json", import.meta.url), "utf8")) as {
    max_len: number;
    forbidden: string;
    codes: string[];
    cases: { name: string; problem: string | null }[];
};

test("account names follow OpenSSH user names, like the backend", () => {
    assert.equal(shared.max_len, ACCOUNT_NAME_MAX);
    assert.equal(shared.forbidden, ACCOUNT_NAME_FORBIDDEN);
    assert.deepEqual(Object.keys(ACCOUNT_PROBLEM_KEY), shared.codes);
    assert.ok(shared.cases.length > 40);
    for (const c of shared.cases) {
        assert.equal(accountNameProblem(c.name), c.problem, JSON.stringify(c.name));
        assert.equal(accountNameUsable(c.name), c.problem === null, JSON.stringify(c.name));
    }
    assert.equal(accountNameProblem("x".repeat(ACCOUNT_NAME_MAX)), null);
    assert.equal(accountNameProblem("x".repeat(ACCOUNT_NAME_MAX + 1)), "account_too_long");
    assert.equal(accountNameProblem("字".repeat(ACCOUNT_NAME_MAX)), null, "the limit counts characters");
    for (const ch of ACCOUNT_NAME_FORBIDDEN) assert.equal(accountNameProblem(`a${ch}b`), "account_chars", ch);
    // 跟 Rust 測試同一組碼位。/ The same code points as the Rust test.
    const points = [...Array.from({ length: 0x20 }, (_, i) => i), 0x7f, 0x85, 0xa0, 0x2028, 0x2029, 0x202e, 0x3000, 0xfeff];
    for (const p of points) assert.equal(accountNameProblem(`a${String.fromCodePoint(p)}b`), "account_control", `U+${p.toString(16)}`);
});

test("the same rule as the Rust module", () => {
    const rust = readFileSync(new URL("../../../backend-api/src/account_name.rs", import.meta.url), "utf8");
    assert.match(rust, new RegExp(`pub const MAX_LEN: usize = ${ACCOUNT_NAME_MAX};`));
    for (const code of Object.keys(ACCOUNT_PROBLEM_KEY)) assert.ok(rust.includes(`"${code}"`), code);
    assert.ok(rust.includes("'\\u{200B}'..='\\u{200F}' | '\\u{202A}'..='\\u{202E}' | '\\u{2060}'..='\\u{2069}' | '\\u{FEFF}'"), "the same invisible ranges");
});

test("untrimmed names are not usable; the message can list the characters", () => {
    assert.ok(!accountNameUsable(" pi") && !accountNameUsable("pi ") && accountNameUsable("pi"));
    assert.deepEqual(badAccountChars("a;b|c;d"), [";", "|"]);
    assert.deepEqual(badAccountChars("John Doe"), []);
    for (const key of Object.values(ACCOUNT_PROBLEM_KEY)) assert.ok(en[key], key);
});
