import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
    FIELD_MESSAGES,
    USERNAME_MAX,
    badUsernameChars,
    canCreate,
    cleanEmail,
    createUserBody,
    createUserErrors,
    createdView,
    draftProblems,
    emailDomain,
    usernameProblem,
    waitingEmails,
    type CreateUserDraft,
    type DraftContext,
} from "./createUser.ts";
import { en } from "../locales/en.ts";
import type { TranslationKey } from "../locales/en.ts";

const t = (key: TranslationKey, vars?: Record<string, string | number>) =>
    Object.entries(vars ?? {}).reduce<string>((s, [k, v]) => s.split(`{${k}}`).join(String(v)), en[key]);

const none = new Set<string>();

test("account names follow clean_username: letters of any script, digits, . @ + - _", () => {
    for (const ok of ["alice", "Alice.Smith", "bob@corp", "a+b", "x_y-z", "王小明", "ユーザー1", "été", "a-b", "١٢٣"]) assert.equal(usernameProblem(ok, none), null, ok);
    assert.equal(usernameProblem("  alice  ", none), null, "trimmed first");
    assert.equal(usernameProblem("", none), "empty");
    assert.equal(usernameProblem("   ", none), "empty");
    assert.equal(usernameProblem("john doe", none), "space");
    assert.equal(usernameProblem("a\tb", none), "space");
    assert.equal(usernameProblem("a/b", none), "chars");
    assert.equal(usernameProblem("o'neil", none), "chars");
    for (const blank of ["\u115F", "\u1160", "\u3164", "\uFFA0"]) assert.equal(usernameProblem(`ali${blank}ce`, none), "chars", blank);
    assert.equal(usernameProblem("CORP\\alice", none), "chars");
    assert.equal(usernameProblem("-alice", none), "dash");
    assert.equal(usernameProblem("alice-", none), "dash");
    assert.equal(usernameProblem("a".repeat(USERNAME_MAX), none), null);
    assert.equal(usernameProblem("a".repeat(USERNAME_MAX + 1), none), "too_long");
    // 字元數，不是 UTF-16 長度。/ Characters, not UTF-16 length.
    assert.equal(usernameProblem("𝒜".repeat(USERNAME_MAX), none), null);
    assert.deepEqual(badUsernameChars("a/b c/d#"), ["/", "#"]);
    assert.deepEqual(badUsernameChars("ali\u3164ce\u3164"), ["U+3164"]);
});

test("a name another account has is taken, exactly (case matters, as on the server)", () => {
    const taken = new Set(["alice"]);
    assert.equal(usernameProblem("alice", taken), "taken");
    assert.equal(usernameProblem(" alice ", taken), "taken");
    assert.equal(usernameProblem("Alice", taken), null);
});

test("emails follow users::clean_email", () => {
    assert.equal(cleanEmail(" a@b.co "), "a@b.co");
    assert.equal(cleanEmail("a@b"), null, "no dot");
    assert.equal(cleanEmail("@b.co"), null, "no local part");
    assert.equal(cleanEmail("a@.b.co"), null);
    assert.equal(cleanEmail("a@b.co."), null);
    assert.equal(cleanEmail("a@b@c.co"), null);
    assert.equal(cleanEmail("a b@c.co"), null);
    assert.equal(cleanEmail("alice"), null);
    assert.equal(cleanEmail(`${"a".repeat(243)}@example.co`), `${"a".repeat(243)}@example.co`, "254 bytes");
    assert.equal(cleanEmail(`${"a".repeat(244)}@example.co`), null, "255 bytes");
    // 位元組，不是字元。/ Bytes, not characters.
    assert.equal(cleanEmail(`${"é".repeat(122)}@example.co`), null);
    assert.equal(emailDomain(" Alice@Example.COM "), "example.com");
});

const draft = (over: Partial<CreateUserDraft> = {}): CreateUserDraft => ({
    username: "alice",
    email: "",
    signIn: "link",
    expiresIn: 259200,
    password: "",
    isSuperuser: false,
    roles: [],
    groups: [],
    ...over,
});
const ctx = (over: Partial<DraftContext> = {}): DraftContext => ({ taken: none, waiting: none, domains: null, googleOn: true, ...over });

test("a setup link needs only a name; the email is optional", () => {
    const p = draftProblems(draft(), ctx());
    assert.deepEqual(p, { username: null, email: null, password: null, googleOff: false });
    assert.ok(canCreate(p));
    assert.equal(draftProblems(draft({ email: "nope" }), ctx()).email, "invalid");
    assert.ok(!canCreate(draftProblems(draft({ username: "" }), ctx())));
});

test("Google needs an address on the allow-list that nobody else waits for, and Google sign-in set up", () => {
    const g = (email: string, c: Partial<DraftContext> = {}) => draftProblems(draft({ signIn: "google", email }), ctx(c));
    assert.equal(g("").email, "required");
    assert.equal(g("alice@gmail.com").email, null, "domain list unknown: the server decides");
    assert.equal(g("alice@gmail.com", { domains: [] }).email, null, "an empty list = gmail.com");
    assert.equal(g("alice@corp.example", { domains: [] }).email, "domain");
    assert.equal(g("alice@Corp.Example", { domains: ["corp.example"] }).email, null);
    assert.equal(g("alice@sub.corp.example", { domains: ["corp.example"] }).email, "domain", "exact domains only");
    const waiting = waitingEmails([{ sign_in_pending: { kind: "google", email: "Alice@gmail.com" } }, { sign_in_pending: { kind: "link" } }, { sign_in_pending: null }, {}]);
    assert.deepEqual([...waiting], ["alice@gmail.com"]);
    assert.equal(g("ALICE@gmail.com", { waiting }).email, "waiting");
    assert.equal(g("alice@gmail.com", { googleOn: false }).googleOff, true);
    assert.ok(!canCreate(g("alice@gmail.com", { googleOn: false })));
    assert.ok(canCreate(g("alice@gmail.com", { googleOn: null })), "unknown: the server decides");
    // 設定連結不管網域清單。/ A setup link ignores the domain list.
    assert.equal(draftProblems(draft({ email: "alice@corp.example" }), ctx({ domains: [] })).email, null);
});

test("a temporary password follows the password rules", () => {
    const p = (password: string) => draftProblems(draft({ signIn: "temporary", password }), ctx()).password;
    assert.equal(p("short"), "too_short");
    assert.equal(p("ALICE"), "too_short");
    assert.equal(p("Alice123"), null);
    assert.equal(draftProblems(draft({ username: "aliceSmith", signIn: "temporary", password: "ALICESMITH" }), ctx()).password, "same_as_username");
    assert.equal(draftProblems(draft({ password: "x" }), ctx()).password, null, "only for a temporary password");
});

test("the body carries only what the chosen way uses", () => {
    assert.deepEqual(createUserBody(draft({ username: " alice ", password: "ignored" })), { username: "alice", sign_in: "link", is_superuser: false, expires_in: 259200 });
    assert.deepEqual(createUserBody(draft({ signIn: "google", email: " a@gmail.com ", roles: [2, 2, 3], groups: [5] })), {
        username: "alice",
        sign_in: "google",
        is_superuser: false,
        email: "a@gmail.com",
        roles: [2, 3],
        groups: [5],
    });
    assert.deepEqual(createUserBody(draft({ signIn: "temporary", password: " p w ", isSuperuser: true })), { username: "alice", sign_in: "temporary", is_superuser: true, password: " p w " });
});

test("which result to show", () => {
    const link = { token: "x", path: "/account-setup#x", url: null, expires_at: "2026-12-11T00:00:00Z", signed_out: 0 };
    assert.deepEqual(createdView({ user: {}, link }), { kind: "link", link });
    assert.deepEqual(createdView({ user: {}, google: { email: "a@gmail.com" } }), { kind: "google", email: "a@gmail.com" });
    assert.deepEqual(createdView({ user: {}, temporary: true }), { kind: "temporary" });
    assert.equal(createdView({ user: {} }), null);
    assert.equal(createdView(null), null);
});

test("errors land under their fields", () => {
    const fb = "fallback";
    assert.deepEqual(createUserErrors(t, 400, { username: ["An account with this name already exists."] }, fb), { username: en["createUser.err.taken"] });
    assert.deepEqual(createUserErrors(t, 400, { username: ["Use letters, digits and . @ + - _ only, at most 150."] }, fb), { username: t("createUser.name.rule", { n: 150 }) });
    assert.deepEqual(
        createUserErrors(t, 400, { email: ["Google accounts from corp.example can't sign in here. Add the domain under Site settings → Registration & keys first."] }, fb),
        { email: t("createUser.err.domain", { domain: "corp.example" }) },
    );
    assert.deepEqual(createUserErrors(t, 400, { email: ["Something new."] }, fb), { email: "Something new." });
    assert.deepEqual(createUserErrors(t, 400, { error: "Too short", code: "password_rule", rule: "too_short", min: 8 }, fb), { password: t("password.problem.too_short", { n: 8 }) });
    assert.deepEqual(createUserErrors(t, 400, { error: "x", code: "google_not_configured" }, fb), { general: en["createUser.err.googleOff"] });
    assert.deepEqual(createUserErrors(t, 400, { error: "x", code: "bad_expiry" }, fb), { general: en["password.err.badExpiry"] });
    assert.deepEqual(createUserErrors(t, 400, { sign_in: ["Must be link, google or temporary."] }, fb), { general: "Must be link, google or temporary." });
    assert.deepEqual(createUserErrors(t, 403, { detail: "Permission denied." }, fb), { general: "Permission denied." });
    assert.deepEqual(createUserErrors(t, 500, null, fb), { general: fb });
});

test("every mapped server message is still the server's", () => {
    const rust = readFileSync(new URL("../../../backend-api/src/api/users.rs", import.meta.url), "utf8");
    for (const m of FIELD_MESSAGES) {
        assert.ok(rust.includes(m.source), `api/users.rs no longer says: ${m.source}`);
        assert.ok(en[m.key], m.key);
    }
});
