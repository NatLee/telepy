import { test } from "node:test";
import assert from "node:assert/strict";
import { askedFor, codeKinds, secondStepWhy, type CodeKind, type Confirmer, type MfaMethod } from "./mfa.ts";

const google: Confirmer = { kind: "google", name: "Google", client_id: "x.apps.googleusercontent.com" };
const corp: Confirmer = { kind: "sso", id: 3, name: "公司帳號" };

test("what the server's refusal asks for", () => {
    const cases: [number, unknown, ReturnType<typeof askedFor>][] = [
        [403, { code: "reauth_required", methods: ["passkey", "totp"] }, { kind: "factor", methods: ["passkey", "totp"] }],
        [403, { code: "reauth_required" }, { kind: "factor", methods: [] }],
        [403, { code: "password_required", error: "…", providers: [google, corp] }, { kind: "password", providers: [google, corp] }],
        [403, { code: "password_required", error: "…", providers: [] }, { kind: "password", providers: [] }],
        [403, { code: "password_required", error: "…" }, { kind: "password", providers: [] }],
        [403, { code: "recent_sign_in_required", error: "…", providers: [corp] }, { kind: "provider", providers: [corp] }],
        // 一個都沒有：對話框說要找誰。/ None at all: the dialog says whom to ask.
        [403, { code: "recent_sign_in_required", error: "…", providers: [] }, { kind: "provider", providers: [] }],
        // 舊的伺服器沒說誰能確認：不是在問，它自己的那句話會被說出來。
        // An older server doesn't say who can: not a question, its own sentence is what gets said.
        [403, { code: "recent_sign_in_required", error: "…" }, null],
        // 別的拒絕就是拒絕，不是在問什麼。/ Any other refusal is a refusal, not a question.
        [403, { code: "permission_denied" }, null],
        [400, { code: "wrong_password" }, null],
        [400, { code: "password_required" }, null],
        [429, { code: "too_many_attempts", retry_after: 60 }, null],
        [200, { code: "password_required" }, null],
        [0, null, null],
        [403, null, null],
        [403, "Forbidden", null],
    ];
    for (const [status, body, want] of cases) assert.deepEqual(askedFor(status, body), want, `${status} ${JSON.stringify(body)}`);
});

test("a way to confirm this page doesn't know is left out", () => {
    const odd = [{ kind: "saml", id: 9, name: "Old" }, "Okta", null, { kind: "sso", name: "no id" }, { kind: "google", name: "no client" }];
    const cases: [string, unknown[], ReturnType<typeof askedFor>][] = [
        ["password_required", [corp, ...odd, google], { kind: "password", providers: [corp, google] }],
        ["password_required", odd, { kind: "password", providers: [] }],
        ["recent_sign_in_required", [...odd, corp], { kind: "provider", providers: [corp] }],
        // 有，只是這一頁不會用：說「沒有」就錯了，說伺服器的那句。/ There are some, this page just can't use them: "none" would be wrong; the server's sentence is said.
        ["recent_sign_in_required", odd, null],
    ];
    for (const [code, providers, want] of cases) assert.deepEqual(askedFor(403, { code, error: "…", providers }), want, `${code} ${JSON.stringify(providers)}`);
});

test("the second step offers and names only what the account has, and can use here", () => {
    const cases: [MfaMethod[], boolean, CodeKind[], ReturnType<typeof secondStepWhy>][] = [
        // 只有 passkey 的帳號：一種代碼，沒有東西可切換。/ A passkey only: one kind of code, nothing to switch.
        [["passkey", "recovery_code"], true, ["recovery_code"], "login.mfaWhyPasskey"],
        [["totp", "recovery_code"], true, ["totp", "recovery_code"], "login.mfaWhyTotp"],
        [["passkey", "totp", "recovery_code"], true, ["totp", "recovery_code"], "login.mfaWhyBoth"],
        // 伺服器怎麼排都一樣：天天用的那一種在前。/ Whatever order the server names them in: the everyday one first.
        [["recovery_code", "totp", "passkey"], true, ["totp", "recovery_code"], "login.mfaWhyBoth"],
        // 這裡用不了 passkey：不叫人用它。/ Passkeys don't work here: nobody is told to use one.
        [["passkey", "recovery_code"], false, ["recovery_code"], "login.mfaWhyNoPasskeyHere"],
        [["passkey", "totp", "recovery_code"], false, ["totp", "recovery_code"], "login.mfaWhyTotp"],
        [["totp", "recovery_code"], false, ["totp", "recovery_code"], "login.mfaWhyTotp"],
        // 復原碼用光了，伺服器就不列。/ Used-up recovery codes aren't listed by the server.
        [["passkey"], true, [], "login.mfaWhyPasskey"],
        [["totp"], true, ["totp"], "login.mfaWhyTotp"],
        [["passkey", "totp"], false, ["totp"], "login.mfaWhyTotp"],
        // 這裡沒有一樣用得了：不叫人用復原碼，說該去哪裡、找誰。/ Nothing works here: nobody is told to use a recovery code; it says where to go and whom to ask.
        [["passkey"], false, [], "login.mfaWhyNothingHere"],
    ];
    for (const [methods, passkeysWork, codes, why] of cases) {
        assert.deepEqual(codeKinds(methods), codes, methods.join());
        assert.equal(secondStepWhy(methods, passkeysWork), why, `${methods.join()} ${passkeysWork}`);
    }
});
