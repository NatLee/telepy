import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { addEntries, checkName, draftText, joinEntries, parseStored, refusedBy, tidyEntry, REFUSED_DEFAULT, REFUSED_ENTRY_MAX, REFUSED_MAX } from "./tunnelNamesRefused.ts";

const rust = readFileSync(new URL("../../../backend-api/src/tunnel_names_refused.rs", import.meta.url), "utf8");

test("the same limits and starting list as the Rust module", () => {
    assert.match(rust, new RegExp(`pub const MAX: usize = ${REFUSED_MAX};`));
    assert.match(rust, new RegExp(`pub const ENTRY_MAX: usize = ${REFUSED_ENTRY_MAX};`));
    assert.ok(rust.includes(`pub const DEFAULT: &str = "${joinEntries(REFUSED_DEFAULT)}";`), "the starting list");
});

test("a name is refused by the entry that matches all of it, like the backend", () => {
    // Rust 測試裡的名單與它下面那張 (名稱, 擋下它的那一筆) 表，這裡要給一樣的答案。
    // The Rust test's list and the table of (name, the entry that refuses it) right under it: the same answers here.
    const block = rust.match(/let list = "(localhost,[^"]*)";\s*\n([\s\S]*?)\n\s*\]\s*\{/);
    const list = parseStored(block?.[1] ?? "");
    assert.ok(list.includes("*.corp.example"), "the Rust test's list was found");
    const rows = [...(block?.[2] ?? "").matchAll(/\(\s*"([^"]*)"\s*,\s*(None|Some\(\s*"([^"]*)"\s*\))\s*\)\s*,/g)].map((m) => [m[1], m[2] === "None" ? null : m[3]] as const);
    // 表裡有幾列就要讀到幾列（一列一行，以 `("` 開頭）：少讀一列，測試就不能照樣綠。/ As many rows are read as the table has (a row is
    // a line that starts with `("`): one row fewer and this test must not stay green.
    const written = ((block?.[2] ?? "").match(/^\s*\(\s*"/gm) ?? []).length;
    assert.ok(written >= 21 && rows.length === written, `every row of the Rust table was read (${rows.length} of ${written})`);
    for (const [name, by] of rows) assert.equal(refusedBy(list, name), by, name);
    const cases: [list: string, name: string, by: string | null][] = [
        ["", "localhost", null],
        ["*.example.com", "example.com", null],
        ["*.example.com", ".example.com", "*.example.com"],
        ["*.example.com", "a.b.example.com", "*.example.com"],
        ["GitHub.com\n  *.Internal ", "git.internal", "*.Internal"],
        ["github.com", "GitHub.Com", "github.com"],
        ["*a".repeat(40), "a".repeat(63), "*a".repeat(40)],
        [`${"*a".repeat(39)}b`, "a".repeat(63), null],
        ["prod-*", "prod-", "prod-*"],
        ["db*01", "db011", null],
    ];
    for (const [stored, name, by] of cases) assert.equal(refusedBy(parseStored(stored), name), by, `${stored}: ${name}`);
});

test("what is typed is tidied, and a batch with a bad entry adds nothing", () => {
    const tidy: [raw: string, want: string | { problem: string }][] = [
        ["GitHub.com", "github.com"],
        ["**.corp***", "*.corp*"],
        ["  prod-*  ", "prod-*"],
        ["a@b", { problem: "chars" }],
        ["a/b", { problem: "chars" }],
        ["客廳", { problem: "chars" }],
        ["***", { problem: "everything" }],
        // 轉小寫會變成 ASCII 的字（克耳文符號 → k）：後端不收，這裡也不收。/ A character that lower-cases into ASCII (the Kelvin sign → k): refused like the backend does.
        ["\u212Aiosk", { problem: "chars" }],
        ["İstanbul", { problem: "chars" }],
        ["x".repeat(81), { problem: "tooLong" }],
    ];
    for (const [raw, want] of tidy) assert.deepEqual(tidyEntry(raw), typeof want === "string" ? { entry: want } : want, raw);

    const base = ["github.com"];
    const ok = addEntries(base, "GitLab.com, github.com;nas.home\n*.corp.example  gitlab.com");
    assert.deepEqual(ok.list, ["github.com", "gitlab.com", "nas.home", "*.corp.example"]);
    assert.deepEqual([ok.added, ok.duplicates, ok.rejected, ok.full], [["gitlab.com", "nas.home", "*.corp.example"], ["github.com", "gitlab.com"], [], false]);
    // 一筆不行，整批不加。/ One bad entry and nothing of the batch is added.
    const bad = addEntries(base, "nas.home my@box *");
    assert.deepEqual([bad.list, bad.added], [base, []]);
    assert.deepEqual(bad.rejected, [{ value: "my@box", reason: "chars" }, { value: "*", reason: "everything" }]);
    // 加了會太長，也是整批不加。/ Too long with the batch: nothing is added either.
    const many = Array.from({ length: 400 }, (_, i) => `name-${i}`).join(" ");
    const full = addEntries(base, many);
    assert.deepEqual([full.list, full.added, full.full], [base, [], true]);
    // 貼上非常大的一段也很快有答案（不是每一筆跟每一筆比）。/ A very large paste is answered at once (not every entry against every other).
    const huge = Array.from({ length: 20000 }, (_, i) => `name-${i}`).join("\n");
    const started = performance.now();
    assert.deepEqual([addEntries(base, huge).full, addEntries(base, huge).list], [true, base]);
    assert.ok(performance.now() - started < 500, `two passes over 20000 entries took ${Math.round(performance.now() - started)} ms`);
    // 放回輸入框的樣子：換行變成空白，兩筆不會黏在一起。/ What goes back into the input: line breaks become spaces, so two entries are not glued.
    assert.equal(draftText("nas.home\nbad@host,  x ;y\r\n"), "nas.home bad@host x y");
    assert.deepEqual(addEntries(base, draftText("nas.home\nbad-host")).added, ["nas.home", "bad-host"]);
    assert.deepEqual(parseStored(joinEntries(ok.list)), ok.list);
});

test("trying a name says whether the rule, the list or neither refuses it", () => {
    const list = ["github.com", "*.corp.example"];
    const cases: [name: string, want: unknown][] = [
        ["office-pi", { kind: "passes" }],
        ["GitHub.com", { kind: "listed", entry: "github.com" }],
        ["git.corp.example", { kind: "listed", entry: "*.corp.example" }],
        ["10.0.0.5", { kind: "rule", problem: "name_address" }],
        ["github.com-", { kind: "rule", problem: "name_last_char" }],
        ["localhost", { kind: "rule", problem: "name_localhost" }],
        ["my box", { kind: "rule", problem: "name_chars" }],
        ["42", { kind: "rule", problem: "name_digits" }],
    ];
    for (const [name, want] of cases) assert.deepEqual(checkName(list, name), want, name);
});
