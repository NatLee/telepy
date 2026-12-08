import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
    CLOSED_MESSAGE,
    DECLINED_KEEP_DAYS,
    NOTE_MAX,
    SIGN_UP_MESSAGES,
    canSignUp,
    clipNote,
    daysUntilDeleted,
    decisionConflict,
    modeFromSettings,
    noteLength,
    offersSignUp,
    parseRegistrationMode,
    parseSignUpQueue,
    requestMatches,
    settingsForMode,
    signInHref,
    signUpBody,
    signUpOutcome,
    signUpProblems,
    splitQueue,
    type SignUpDraft,
    type SignUpRequest,
} from "./registration.ts";
import { en } from "../locales/en.ts";
import type { TranslationKey } from "../locales/en.ts";

const t = (key: TranslationKey, vars?: Record<string, string | number>) =>
    Object.entries(vars ?? {}).reduce<string>((s, [k, v]) => s.split(`{${k}}`).join(String(v)), en[key]);

const draft = (over: Partial<SignUpDraft> = {}): SignUpDraft => ({ username: "alice", password: "correct horse", confirm: "correct horse", email: "", note: "", ...over });

test("the mode: the public field, the two settings, and back", () => {
    assert.equal(parseRegistrationMode("approval"), "approval");
    assert.equal(parseRegistrationMode("open"), "open");
    assert.equal(parseRegistrationMode("closed"), "closed");
    assert.equal(parseRegistrationMode("maybe"), null);
    assert.equal(parseRegistrationMode(undefined), null, "an older backend");
    assert.equal(offersSignUp("approval"), true);
    assert.equal(offersSignUp("open"), true);
    assert.equal(offersSignUp("closed"), false);
    assert.equal(offersSignUp(null), false);

    assert.equal(modeFromSettings({ allow_registration: false, registration_approval: false }), "closed");
    assert.equal(modeFromSettings({ allow_registration: false, registration_approval: true }), "closed");
    assert.equal(modeFromSettings({ allow_registration: true, registration_approval: true }), "approval");
    assert.equal(modeFromSettings({ allow_registration: true, registration_approval: false }), "open");
    // 每個選擇都寫兩個欄位；關閉也把「要核准」打開，之後再開預設是要核准。/ Both fields, always; closing arms approval.
    assert.deepEqual(settingsForMode("closed"), { allow_registration: false, registration_approval: true });
    assert.deepEqual(settingsForMode("approval"), { allow_registration: true, registration_approval: true });
    assert.deepEqual(settingsForMode("open"), { allow_registration: true, registration_approval: false });
    for (const m of ["closed", "approval", "open"] as const) assert.equal(modeFromSettings(settingsForMode(m)), m);
});

test("the note is counted and cut like the backend (code points)", () => {
    assert.equal(noteLength("é🙂"), 2);
    assert.equal(clipNote("x".repeat(NOTE_MAX)), "x".repeat(NOTE_MAX));
    assert.equal(noteLength(clipNote("🙂".repeat(NOTE_MAX + 5))), NOTE_MAX);
});

test("the form's checks", () => {
    assert.deepEqual(signUpProblems(draft()), { username: null, email: null, password: null, mismatch: false });
    assert.equal(canSignUp(draft()), true);
    assert.equal(signUpProblems(draft({ username: "al ice" })).username, "space");
    assert.equal(signUpProblems(draft({ username: "al!ce" })).username, "chars");
    assert.equal(signUpProblems(draft({ username: "" })).username, "empty");
    assert.equal(signUpProblems(draft({ email: "nope" })).email, "invalid");
    assert.equal(signUpProblems(draft({ email: "  a@b.example " })).email, null);
    assert.equal(signUpProblems(draft({ password: "short", confirm: "short" })).password, "too_short");
    assert.equal(signUpProblems(draft({ username: "Alice", password: "alice", confirm: "alice" })).password, "too_short");
    assert.equal(signUpProblems(draft({ username: "longername", password: "LONGERNAME", confirm: "LONGERNAME" })).password, "same_as_username");
    assert.equal(signUpProblems(draft({ confirm: "correct hors" })).mismatch, true);
    assert.equal(signUpProblems(draft({ confirm: "" })).mismatch, false, "nothing typed yet");
    assert.equal(canSignUp(draft({ confirm: "" })), false);
    assert.equal(canSignUp(draft({ email: "nope" })), false);
});

test("the request body leaves empty optional fields out", () => {
    assert.deepEqual(signUpBody(draft({ username: "  alice " })), { username: "alice", password: "correct horse" });
    assert.deepEqual(signUpBody(draft({ email: " a@b.example ", note: "  for the lab  " })), { username: "alice", password: "correct horse", email: "a@b.example", note: "for the lab" });
});

test("answers become outcomes", () => {
    const fb = "fallback";
    assert.deepEqual(signUpOutcome(t, 201, { status: "success", data: { user: { id: 3, username: "alice" } } }, "alice", fb), { kind: "created", username: "alice" });
    assert.deepEqual(signUpOutcome(t, 202, { status: "pending", data: { user: { id: 3, username: "alice" } } }, " alice ", fb), { kind: "pending", username: "alice" });
    assert.deepEqual(signUpOutcome(t, 400, { error: CLOSED_MESSAGE }, "alice", fb), { kind: "closed" });
    assert.deepEqual(signUpOutcome(t, 400, { username: ["This name is taken."] }, "alice", fb), { kind: "failed", errors: { username: en["signUp.err.taken"] } });
    assert.deepEqual(signUpOutcome(t, 400, { username: ["Use letters, digits and . @ + - _ only, at most 150."] }, "a!", fb), {
        kind: "failed",
        errors: { username: t("createUser.name.rule", { n: 150 }) },
    });
    assert.deepEqual(signUpOutcome(t, 400, { email: ["Enter a valid email address."] }, "alice", fb), { kind: "failed", errors: { email: en["createUser.err.emailInvalid"] } });
    assert.deepEqual(signUpOutcome(t, 400, { error: "Too short", code: "password_rule", rule: "too_short", min: 8, max: 1024 }, "alice", fb), {
        kind: "failed",
        errors: { password: t("password.problem.too_short", { n: 8 }) },
    });
    assert.deepEqual(signUpOutcome(t, 429, { error: "x", code: "too_many_signups", retry_after: 1810 }, "alice", fb), { kind: "failed", errors: { general: t("signUp.err.tooMany", { minutes: 31 }) } });
    assert.deepEqual(signUpOutcome(t, 429, { error: "x", code: "too_many_signups", retry_after: 5 }, "alice", fb), { kind: "failed", errors: { general: t("signUp.err.tooMany", { minutes: 1 }) } });
    assert.deepEqual(signUpOutcome(t, 429, { error: "x", code: "too_many_pending" }, "alice", fb), { kind: "failed", errors: { general: en["signUp.err.queueFull"] } });
    assert.deepEqual(signUpOutcome(t, 400, { error: "Something new." }, "alice", fb), { kind: "failed", errors: { general: "Something new." } });
    assert.deepEqual(signUpOutcome(t, 500, null, "alice", fb), { kind: "failed", errors: { general: fb } });
    assert.equal(signInHref("a b@c"), "/login?username=a%20b%40c");
});

test("every mapped server sentence is still the server's", () => {
    const rust = readFileSync(new URL("../../../backend-api/src/api/auth.rs", import.meta.url), "utf8");
    for (const m of SIGN_UP_MESSAGES) {
        assert.ok(rust.includes(m.source), `api/auth.rs no longer says: ${m.source}`);
        assert.ok(en[m.key], m.key);
    }
    assert.ok(rust.includes(CLOSED_MESSAGE), "the closed sentence moved");
    for (const code of ["too_many_signups", "too_many_pending", "registration_pending", "registration_declined"]) assert.ok(rust.includes(`"${code}"`), code);
    const queue = readFileSync(new URL("../../../backend-api/src/api/registrations.rs", import.meta.url), "utf8");
    assert.ok(queue.includes('"not_pending"'));
});

const req = (over: Partial<SignUpRequest>): SignUpRequest => ({
    user_id: 1,
    username: "alice",
    email: "",
    method: "password",
    note: "",
    ip: null,
    requested_at: "2026-12-08T10:00:00Z",
    status: "pending",
    decided_by: null,
    decided_at: null,
    reason: "",
    ...over,
});

test("the admin list parses, splits and searches", () => {
    assert.equal(parseSignUpQueue(null), null);
    assert.equal(parseSignUpQueue({ pending: 1 }), null);
    const q = parseSignUpQueue({
        registrations: [
            { user_id: 2, username: "bob", email: "bob@corp.example", method: "google", note: "", ip: "203.0.113.9", requested_at: "2026-12-08T09:00:00Z", status: "pending", decided_by: null, decided_at: null, reason: "" },
            { user_id: 3, username: "eve", email: "", method: "password", note: "let me in", ip: null, requested_at: "2026-12-01T09:00:00Z", status: "declined", decided_by: "root", decided_at: "2026-12-02T09:00:00Z", reason: "who?" },
            { username: "broken" },
        ],
        pending: 1,
    })!;
    assert.equal(q.registrations.length, 2);
    assert.equal(q.pending, 1);
    assert.equal(q.registrations[1].decided_by, "root");
    const { pending, declined } = splitQueue(q.registrations);
    assert.deepEqual(pending.map((r) => r.username), ["bob"]);
    assert.deepEqual(declined.map((r) => r.username), ["eve"]);
    assert.equal(parseSignUpQueue({ registrations: [{ user_id: 1, status: "pending" }] })!.pending, 1, "counted when the field is missing");

    assert.equal(requestMatches(req({ email: "alice@corp.example" }), "CORP"), true);
    assert.equal(requestMatches(req({ note: "for the build lab" }), "build lab"), true);
    assert.equal(requestMatches(req({ ip: "198.51.100.4" }), "198.51"), true);
    assert.equal(requestMatches(req({}), "bob"), false);
    assert.equal(requestMatches(req({}), "  "), true);
});

test("declined requests are deleted a week after the decision", () => {
    assert.equal(DECLINED_KEEP_DAYS, 7);
    const decided = "2026-12-01T00:00:00Z";
    assert.equal(daysUntilDeleted(decided, Date.parse("2026-12-01T00:00:00Z")), 7);
    assert.equal(daysUntilDeleted(decided, Date.parse("2026-12-07T12:00:00Z")), 1, "half a day left = 1");
    assert.equal(daysUntilDeleted(decided, Date.parse("2026-12-09T00:00:00Z")), 0, "overdue: the next sweep");
    assert.equal(daysUntilDeleted(null, 0), null);
    assert.equal(daysUntilDeleted("soon", 0), null);
    assert.equal(decisionConflict(409, { code: "not_pending" }), true);
    assert.equal(decisionConflict(409, { code: "other" }), false);
    assert.equal(decisionConflict(404, null), false);
});
