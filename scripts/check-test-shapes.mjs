#!/usr/bin/env node
// scripts/check-test-shapes.mjs — no two tests are the same code with other values in it.
// 兩個測試不該是「同一段程式、換幾個值」：那是一張情境表該做的事。
//
//   node scripts/check-test-shapes.mjs          exit 1 with one line per group of same-shaped tests
//   node scripts/check-test-shapes.mjs --near   also list pairs that are nearly the same (never fails)
//
// A test's shape is the token sequence of its body with comments dropped and every string, number, char and
// regular-expression literal replaced by a placeholder. Two tests of the same shape differ only in their values:
// write one test that loops over a table of cases (a `what` column in the assertion message says which row failed).
//
// Looked at: Rust `#[test]` / `#[tokio::test]` functions in the tracked and untracked (not ignored) `.rs` files under
// src/, read with a lexer that follows the Rust reference (nested block comments, raw / byte / C strings, chars vs
// lifetimes, numbers vs `..` and `.field`); and the frontend's `test(…)` / `it(…)` calls (with `.skip` / `.only` /
// `.each(…)`, inside `describe` too) in *.test.ts(x), read with the TypeScript compiler from src/frontend's
// node_modules (needs `npm ci` there; scripts/check runs this after the frontend's node_modules are ready).
// Bodies under MIN_TOKENS tokens are skipped: three-line checks of a pure function look alike without being copies.

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const MIN_TOKENS = 25;
const NEAR = 0.8;

const files = execFileSync("git", ["ls-files", "--cached", "--others", "--exclude-standard", "--deduplicate", "-z", "src"], { cwd: ROOT, encoding: "utf8" })
    .split("\0")
    .filter((f) => f && !f.includes("/vendor/") && existsSync(join(ROOT, f)))
    .filter((f) => f.endsWith(".rs") || /\.test\.tsx?$/.test(f));

// ── Rust ─────────────────────────────────────────────────────────────────────────────────────────

const IDENT_START = /[\p{XID_Start}_]/u;
const IDENT_CONT = /[\p{XID_Continue}]/u;

/** Rust tokens: { k: "id" | "lit" | "num" | "life" | "p", t, at }. Comments and whitespace are dropped. */
export function lexRust(src) {
    const out = [];
    const n = src.length;
    let i = 0;
    const ch = (j) => (j < n ? String.fromCodePoint(src.codePointAt(j)) : "");
    const identEnd = (j) => {
        while (j < n && IDENT_CONT.test(ch(j))) j += ch(j).length;
        return j;
    };
    // A quoted body from the opening quote at `j`, backslash escapes allowed; returns the index after the close.
    const quoted = (j, q) => {
        j++;
        while (j < n && src[j] !== q) j += src[j] === "\\" ? 2 : 1;
        return Math.min(j + 1, n);
    };
    const raw = (j) => {
        // `j` at the first `#` or `"` after the `r`.
        let hashes = 0;
        while (src[j] === "#") (hashes++, j++);
        if (src[j] !== '"') return -1;
        const close = '"' + "#".repeat(hashes);
        const e = src.indexOf(close, j + 1);
        return e < 0 ? n : e + close.length;
    };
    while (i < n) {
        const c = src[i];
        const at = i;
        if (/\s/.test(c)) {
            i++;
            continue;
        }
        if (c === "/" && src[i + 1] === "/") {
            const e = src.indexOf("\n", i);
            i = e < 0 ? n : e;
            continue;
        }
        if (c === "/" && src[i + 1] === "*") {
            let depth = 0;
            while (i < n) {
                if (src[i] === "/" && src[i + 1] === "*") (depth++, (i += 2));
                else if (src[i] === "*" && src[i + 1] === "/") {
                    i += 2;
                    if (--depth === 0) break;
                } else i++;
            }
            continue;
        }
        if (IDENT_START.test(ch(i))) {
            const e = identEnd(i);
            const word = src.slice(i, e);
            // String prefixes: b"…" b'…' c"…" r"…" r#"…"# br"…" cr#"…"#; r#ident is a raw identifier.
            if ((word === "b" || word === "c") && src[e] === '"') {
                out.push({ k: "lit", t: "S", at });
                i = quoted(e, '"');
                continue;
            }
            if (word === "b" && src[e] === "'") {
                out.push({ k: "lit", t: "S", at });
                i = quoted(e, "'");
                continue;
            }
            if ((word === "r" || word === "br" || word === "cr") && (src[e] === '"' || src[e] === "#")) {
                const end = raw(e);
                if (end > 0) {
                    out.push({ k: "lit", t: "S", at });
                    i = end;
                    continue;
                }
                if (word === "r" && src[e] === "#" && IDENT_START.test(ch(e + 1))) {
                    const e2 = identEnd(e + 1);
                    out.push({ k: "id", t: src.slice(e + 1, e2), at });
                    i = e2;
                    continue;
                }
            }
            out.push({ k: "id", t: word, at });
            i = e;
            continue;
        }
        if (c === '"') {
            out.push({ k: "lit", t: "S", at });
            i = quoted(i, '"');
            continue;
        }
        if (c === "'") {
            // A char literal is one char or one escape between quotes; otherwise this is a lifetime or label.
            if (src[i + 1] === "\\") {
                out.push({ k: "lit", t: "S", at });
                i = quoted(i, "'");
                continue;
            }
            const one = ch(i + 1);
            if (one && src[i + 1 + one.length] === "'") {
                out.push({ k: "lit", t: "S", at });
                i += 2 + one.length;
                continue;
            }
            const e = identEnd(i + 1);
            out.push({ k: "life", t: src.slice(i, e), at });
            i = Math.max(e, i + 1);
            continue;
        }
        const dot = out[out.length - 1];
        const owner = out[out.length - 2];
        if (/[0-9]/.test(c) && dot && dot.t === "." && owner && (owner.k === "id" || [")", "]", "?"].includes(owner.t))) {
            // A tuple field (`size.0`, `p.0.1`, `f()?.0`): part of the code's structure, not a value.
            let j = i;
            while (j < n && /[0-9]/.test(src[j])) j++;
            out.push({ k: "id", t: src.slice(i, j), at });
            i = j;
            continue;
        }
        if (/[0-9]/.test(c)) {
            let j = i;
            if (c === "0" && /[xob]/.test(src[i + 1] ?? "")) {
                j += 2;
                while (j < n && /[0-9a-fA-F_]/.test(src[j])) j++;
            } else {
                while (j < n && /[0-9_]/.test(src[j])) j++;
                // A fraction only when a digit follows the dot: `0..10`, `p.0.len()` and `1.max(2)` stay apart.
                if (src[j] === "." && /[0-9]/.test(src[j + 1] ?? "")) {
                    j++;
                    while (j < n && /[0-9_]/.test(src[j])) j++;
                } else if (src[j] === "." && src[j + 1] !== "." && !IDENT_START.test(ch(j + 1))) {
                    j++; // `1.` is a float
                }
                if (/[eE]/.test(src[j] ?? "") && /[0-9]|[+-][0-9]/.test(src.slice(j + 1, j + 3))) {
                    j += /[+-]/.test(src[j + 1]) ? 2 : 1;
                    while (j < n && /[0-9_]/.test(src[j])) j++;
                }
            }
            if (j < n && IDENT_START.test(ch(j))) j = identEnd(j); // suffix: u8, i64, f32
            out.push({ k: "num", t: "N", at });
            i = j;
            continue;
        }
        out.push({ k: "p", t: c, at });
        i++;
    }
    return out;
}

/** `#[test]` / `#[tokio::test(…)]` functions: { name, at, body: tokens of the `{ … }` block }. */
export function rustTests(tokens) {
    const found = [];
    const is = (j, k, t) => tokens[j] && tokens[j].k === k && (t === undefined || tokens[j].t === t);
    // Index after the `]` that closes the attribute whose `[` is at `j`.
    const attrEnd = (j) => {
        let depth = 0;
        for (; j < tokens.length; j++) {
            if (is(j, "p", "[")) depth++;
            else if (is(j, "p", "]") && --depth === 0) return j + 1;
        }
        return tokens.length;
    };
    for (let i = 0; i < tokens.length; i++) {
        if (!is(i, "p", "#") || !is(i + 1, "p", "[")) continue;
        let j = i + 2;
        if (is(j, "id", "tokio") && is(j + 1, "p", ":") && is(j + 2, "p", ":")) j += 3;
        if (!is(j, "id", "test") || !(is(j + 1, "p", "]") || is(j + 1, "p", "("))) continue;
        j = attrEnd(i + 1);
        while (is(j, "p", "#") && is(j + 1, "p", "[")) j = attrEnd(j + 1);
        for (;;) {
            if (is(j, "id", "pub") && is(j + 1, "p", "(")) {
                // pub(crate), pub(super), pub(in path)
                while (j < tokens.length && !is(j, "p", ")")) j++;
                j++;
            } else if (tokens[j] && tokens[j].k === "id" && ["pub", "async", "unsafe", "const", "extern"].includes(tokens[j].t)) j++;
            else break;
        }
        if (!is(j, "id", "fn") || !is(j + 1, "id")) continue; // `fn $name` in a macro: no name to report
        const name = tokens[j + 1].t;
        let k = j + 2;
        while (k < tokens.length && !is(k, "p", "{")) k++;
        let depth = 0;
        let end = k;
        for (; end < tokens.length; end++) {
            if (is(end, "p", "{")) depth++;
            else if (is(end, "p", "}") && --depth === 0) break;
        }
        found.push({ name, at: tokens[i].at, body: tokens.slice(k, end + 1).map((t) => t.t) });
        i = end;
    }
    return found;
}

// ── TypeScript ───────────────────────────────────────────────────────────────────────────────────

function loadTypeScript() {
    try {
        return createRequire(join(ROOT, "src/frontend/package.json"))("typescript");
    } catch {
        return null;
    }
}

/** `test(…)` / `it(…)` calls (also `.skip`, `.only`, `.todo`, `.each(…)(…)`): { name, at, body: tokens }. */
function tsTests(ts, file, src) {
    const sf = ts.createSourceFile(file, src, ts.ScriptTarget.Latest, true, file.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS);
    const found = [];
    const isTestCallee = (e) => {
        if (ts.isIdentifier(e)) return e.text === "test" || e.text === "it";
        if (ts.isPropertyAccessExpression(e)) {
            // node:test subtests: `t.test(name, fn)` on the parent test's context.
            if (e.name.text === "test" && ts.isIdentifier(e.expression)) return true;
            return ["skip", "only", "todo", "each"].includes(e.name.text) && isTestCallee(e.expression);
        }
        if (ts.isCallExpression(e)) return isTestCallee(e.expression); // test.each(table)(name, fn)
        return false;
    };
    const leaves = (node, out) => {
        if (ts.isJSDoc(node)) return out;
        const kids = node.getChildren(sf);
        if (kids.length === 0) {
            if (!ts.isToken(node)) return out; // an empty list, not a token of the source
            const k = node.kind;
            if (
                k === ts.SyntaxKind.StringLiteral ||
                k === ts.SyntaxKind.NoSubstitutionTemplateLiteral ||
                k === ts.SyntaxKind.TemplateHead ||
                k === ts.SyntaxKind.TemplateMiddle ||
                k === ts.SyntaxKind.TemplateTail ||
                k === ts.SyntaxKind.RegularExpressionLiteral
            )
                out.push("S");
            else if (k === ts.SyntaxKind.NumericLiteral || k === ts.SyntaxKind.BigIntLiteral) out.push("N");
            else if (k !== ts.SyntaxKind.EndOfFileToken) out.push(node.getText(sf));
            return out;
        }
        for (const kid of kids) leaves(kid, out);
        return out;
    };
    const visit = (node) => {
        if (ts.isCallExpression(node) && isTestCallee(node.expression)) {
            const fn = [...node.arguments].reverse().find((a) => ts.isArrowFunction(a) || ts.isFunctionExpression(a));
            if (fn) {
                const first = node.arguments[0];
                const name = first && (ts.isStringLiteral(first) || ts.isNoSubstitutionTemplateLiteral(first)) ? first.text : "(computed name)";
                found.push({ name, at: node.getStart(sf), body: leaves(fn.body, []) });
            }
        }
        ts.forEachChild(node, visit);
    };
    visit(sf);
    return found;
}

// ── shapes ───────────────────────────────────────────────────────────────────────────────────────

function lineOf(src, at) {
    let line = 1;
    for (let i = 0; i < at; i++) if (src.charCodeAt(i) === 10) line++;
    return line;
}

const ts = files.some((f) => !f.endsWith(".rs")) ? loadTypeScript() : null;
const tests = [];
for (const file of files) {
    const src = readFileSync(join(ROOT, file), "utf8");
    const rust = file.endsWith(".rs");
    if (!rust && !ts) continue;
    const found = rust ? rustTests(lexRust(src)) : tsTests(ts, file, src);
    for (const t of found) tests.push({ where: `${file}:${lineOf(src, t.at)}`, name: t.name, rust, tok: t.body, shape: t.body.join(" ") });
}

const byShape = new Map();
for (const t of tests) {
    if (t.tok.length < MIN_TOKENS) continue;
    const key = `${t.rust}|${t.shape}`;
    byShape.set(key, [...(byShape.get(key) ?? []), t]);
}
const groups = [...byShape.values()].filter((g) => g.length > 1);
for (const g of groups) console.log(`same shape, other values: ${g.map((t) => `${t.where} ${t.name}`).join(" | ")}`);

if (process.argv.includes("--near")) {
    // Five-token shingles; pairs are found through shared shingles, so only overlapping tests are compared.
    const sets = tests.map((t) => {
        const s = new Set();
        for (let i = 0; i + 5 <= t.tok.length; i++) s.add(t.tok.slice(i, i + 5).join(" "));
        return s;
    });
    const index = new Map();
    tests.forEach((t, i) => {
        if (t.tok.length < 40) return;
        for (const s of sets[i]) index.set(s, [...(index.get(s) ?? []), i]);
    });
    const shared = new Map();
    for (const ids of index.values()) {
        if (ids.length > 40) continue;
        for (let a = 0; a < ids.length; a++)
            for (let b = a + 1; b < ids.length; b++) {
                const k = `${ids[a]},${ids[b]}`;
                shared.set(k, (shared.get(k) ?? 0) + 1);
            }
    }
    const near = [];
    for (const k of shared.keys()) {
        const [a, b] = k.split(",").map(Number);
        if (tests[a].rust !== tests[b].rust || tests[a].shape === tests[b].shape) continue;
        // Common shingles only find the candidates; the similarity counts every shingle.
        let n = 0;
        for (const x of sets[a]) if (sets[b].has(x)) n++;
        const j = n / (sets[a].size + sets[b].size - n);
        if (j >= NEAR) near.push([j, tests[a], tests[b]]);
    }
    near.sort((x, y) => y[0] - x[0]);
    for (const [j, a, b] of near) console.log(`nearly the same (${j.toFixed(2)}): ${a.where} ${a.name} | ${b.where} ${b.name}`);
    console.log(`${tests.length} tests looked at, ${near.length} near pairs (not a failure: read them)`);
}

if (!ts && files.some((f) => !f.endsWith(".rs"))) {
    console.log("the frontend's tests were not looked at: no typescript in src/frontend/node_modules (run 'npm ci' there)");
    process.exit(1);
}
if (groups.length) {
    console.log(`${groups.length} group(s) of tests that differ only in their values: make each one test over a table of cases`);
    process.exit(1);
}
