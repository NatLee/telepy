import { test } from "node:test";
import assert from "node:assert/strict";
import { codeChars, codeProblem, deviceDecisionBody, deviceErrorKey, formatCode, typedCode, type CodeProblem, type DeviceErrorBody } from "./deviceCode.ts";

test("a typed or pasted code is cleaned up and shown as XXXX-XXXX", () => {
    const cases: [string, string, string][] = [
        // what, typed, shown
        ["lower case", "bcdfghjk", "BCDF-GHJK"],
        ["as shown", "BCDF-GHJK", "BCDF-GHJK"],
        ["pasted with spaces", "  bcdf ghjk \n", "BCDF-GHJK"],
        ["other dashes", "BCDF–GHJK", "BCDF-GHJK"],
        ["full-width (Japanese input)", "ＢＣＤＦ－ＧＨＪＫ", "BCDF-GHJK"],
        ["half typed", "bcd", "BCD"],
        ["four, no dash yet", "bcdf", "BCDF"],
        ["five", "bcdfg", "BCDF-G"],
        ["too long is cut at 8", "BCDF-GHJK-LMNP", "BCDF-GHJK"],
        ["unknown letters stay visible", "bcdf-ghja", "BCDF-GHJA"],
        ["empty", "", ""],
    ];
    for (const [what, typed, shown] of cases) assert.equal(formatCode(codeChars(typed)), shown, what);
});

test("codeProblem says why a code can't be sent yet", () => {
    const cases: [string, CodeProblem | null][] = [
        ["", "empty"],
        ["BCD", "short"],
        ["BCDFGHJK", null],
        // 母音、數字不在代碼裡：打到一半就提醒。/ Vowels and digits are never in a code: said while typing.
        ["BCA", "letters"],
        ["BCDFGHJ0", "letters"],
        ["BCDF:GHJ", "letters"],
    ];
    for (const [chars, want] of cases) assert.equal(codeProblem(chars), want, JSON.stringify(chars));
});

test("typedCode keeps the caret after the same character", () => {
    const cases: [string, string, number, string, number][] = [
        // what, raw input, caret in it, shown, caret in shown
        ["typing at the end", "bcdfg", 5, "BCDF-G", 6],
        ["fourth letter: before the dash", "bcdf", 4, "BCDF", 4],
        ["inserting in the first group", "BCxDF-GHJK", 3, "BCXD-FGHJ", 3],
        ["deleting the dash", "BCDFGHJK", 4, "BCDF-GHJK", 4],
        ["inserting in the second group", "BCDF-GzHJK", 7, "BCDF-GZHJ", 7],
        ["a paste longer than a code", "bcdfghjklmnp", 12, "BCDF-GHJK", 9],
        ["caret at the start", "bcdf", 0, "BCDF", 0],
    ];
    for (const [what, raw, caret, value, at] of cases) assert.deepEqual(typedCode(raw, caret), { value, caret: at }, what);
});

test("the decision body: a denial names the request only, an approval adds the choices", () => {
    const req = { request_id: "r1", user_code: "BCDF-GHJK" };
    const choices = { scopes: ["tunnels:read", "tunnels:join"], opt_in: ["tunnels:join"], tunnel_ids: [1, 2] };
    assert.deepEqual(deviceDecisionBody(req, true, choices), { request_id: "r1", user_code: "BCDF-GHJK", approve: true, scopes: ["tunnels:read", "tunnels:join"], opt_in: ["tunnels:join"], tunnel_ids: [1, 2] });
    assert.deepEqual(deviceDecisionBody(req, true, { ...choices, tunnel_ids: null }).tunnel_ids, null, "every tunnel = null, sent as such");
    assert.deepEqual(deviceDecisionBody(req, false, choices), { request_id: "r1", user_code: "BCDF-GHJK", approve: false });
});

test("deviceErrorKey: known errors get this page's words, others the server's", () => {
    const cases: [string, DeviceErrorBody | null, string | null][] = [
        ["unknown code", { error: "invalid_code", error_description: "x" }, "oauth.device.invalidCode"],
        ["too many wrong codes", { error: "too_many_attempts" }, "oauth.device.tooManyAttempts"],
        ["slow down", { error: "slow_down" }, "oauth.device.tooManyAttempts"],
        ["turned off", { error: "unauthorized_client" }, "oauth.device.turnedOff"],
        ["settings unreadable", { error: "temporarily_unavailable", error_description: "try again shortly" }, "oauth.device.unavailable"],
        // 功能權限：說明在 error、代碼在 code。/ The feature gate: the message in `error`, the code in `code`.
        ["feature turned off for the account", { error: "Connecting apps is turned off for your account.", code: "feature_disabled" }, "oauth.device.featureOff"],
        ["no scope", { error: "invalid_scope", error_description: "Select at least one permission" }, "oauth.needOneScope"],
        ["no tunnel", { error: "invalid_request", error_description: "Select at least one tunnel" }, "oauth.needOneTunnel"],
        ["a picked tunnel is gone", { error: "invalid_request", error_description: "Unknown tunnel: 7" }, "oauth.device.tunnelGone"],
        ["a step-up problem stays with the step-up messages", { error: "Wrong code", code: "mfa_invalid" }, null],
        ["unknown error", { error: "server_error" }, null],
        ["a prototype name", { error: "toString" }, null],
        ["no body", null, null],
    ];
    for (const [what, body, key] of cases) assert.equal(deviceErrorKey(body), key, what);
});
