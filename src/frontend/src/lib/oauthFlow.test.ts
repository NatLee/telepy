import { test } from "node:test";
import assert from "node:assert/strict";
import { authorizeQuery, choicesReady, decisionChoices, isAuthorizePath, isSafePath, keptChoices, loginPathFor, matchesTunnel, parseCliDone, returnAfterSignIn, startingChoices, startingScopes, type ConsentChoiceState, type HeldAccess } from "./oauthFlow.ts";

const consent = "/oauth/authorize?response_type=code&client_id=abc&state=x%26y";

test("isAuthorizePath recognises the consent page only", () => {
    assert.equal(isAuthorizePath(consent), true);
    assert.equal(isAuthorizePath("/oauth/authorize"), true);
    assert.equal(isAuthorizePath("/oauth/authorize/"), true);
    assert.equal(isAuthorizePath("/oauth/authorizex?a=1"), false);
    assert.equal(isAuthorizePath("/tunnels"), false);
    assert.equal(isAuthorizePath("//evil.example/oauth/authorize"), false);
    assert.equal(isAuthorizePath("https://evil.example/oauth/authorize"), false);
    assert.equal(isAuthorizePath(null), false);
});

test("authorizeQuery returns the request query", () => {
    assert.equal(authorizeQuery(consent), "response_type=code&client_id=abc&state=x%26y");
    assert.equal(authorizeQuery("/oauth/authorize"), "");
    assert.equal(authorizeQuery("/oauth/authorize?a=1#frag"), "a=1");
    assert.equal(authorizeQuery("/tunnels?a=1"), null);
});

test("loginPathFor sends the consent page to the OAuth sign-in", () => {
    assert.equal(loginPathFor(consent), `/oauth/login?next=${encodeURIComponent(consent)}`);
    assert.equal(loginPathFor("/tunnels/keys"), `/login?next=${encodeURIComponent("/tunnels/keys")}`);
    assert.equal(loginPathFor(undefined), "/login");
    assert.equal(loginPathFor("//evil.example"), "/login");
    assert.equal(loginPathFor("/\\evil.example"), "/login");
});

test("returnAfterSignIn keeps the consent request and the code page, nothing else", () => {
    const cases: [string, string | null | undefined, string | undefined][] = [
        ["consent request", consent, consent],
        ["code page", "/oauth/device", "/oauth/device"],
        ["code page with a slash", "/oauth/device/", "/oauth/device"],
        // 代碼一定要自己打：網址上帶的代碼不跟著回來。/ The code is always typed: one in the URL is dropped.
        ["code page with a code in the URL", "/oauth/device?user_code=BCDF-GHJK", "/oauth/device"],
        ["another page", "/tunnels/keys", undefined],
        ["a look-alike path", "/oauth/devices", undefined],
        ["another site", "//evil.example/oauth/device", undefined],
        ["nothing", null, undefined],
    ];
    for (const [what, here, want] of cases) assert.equal(returnAfterSignIn(here), want, what);
    assert.equal(loginPathFor(returnAfterSignIn("/oauth/device")), "/login?next=%2Foauth%2Fdevice", "the code page signs in on /login");
});

test("the consent choices: opt-in scopes start unticked and are named again; every tunnel is null", () => {
    const offered = [{ name: "tunnels:read" }, { name: "ssh:exec", opt_in: false }, { name: "tunnels:join", opt_in: true }];
    assert.deepEqual(startingScopes(offered), ["tunnels:read", "ssh:exec"]);
    const cases: [string, ConsentChoiceState, ReturnType<typeof decisionChoices>, boolean][] = [
        ["defaults", { selectedScopes: ["tunnels:read", "ssh:exec"], tunnelMode: "all", tunnelIds: [] }, { scopes: ["tunnels:read", "ssh:exec"], opt_in: [], tunnel_ids: null }, true],
        ["join ticked", { selectedScopes: ["tunnels:read", "tunnels:join"], tunnelMode: "all", tunnelIds: [3] }, { scopes: ["tunnels:read", "tunnels:join"], opt_in: ["tunnels:join"], tunnel_ids: null }, true],
        ["some tunnels", { selectedScopes: ["ssh:exec"], tunnelMode: "some", tunnelIds: [1, 2] }, { scopes: ["ssh:exec"], opt_in: [], tunnel_ids: [1, 2] }, true],
        ["some, none ticked", { selectedScopes: ["ssh:exec"], tunnelMode: "some", tunnelIds: [] }, { scopes: ["ssh:exec"], opt_in: [], tunnel_ids: [] }, false],
        ["no scope", { selectedScopes: [], tunnelMode: "all", tunnelIds: [] }, { scopes: [], opt_in: [], tunnel_ids: null }, false],
    ];
    for (const [what, c, body, ready] of cases) {
        assert.deepEqual(decisionChoices(offered, c), body, what);
        assert.equal(choicesReady(c), ready, what);
    }
});

test("signing in again starts from what is held now: its tunnels, never more, and what has to be ticked again is named", () => {
    const offered = [{ name: "tunnels:read" }, { name: "ssh:exec" }, { name: "tunnels:share", opt_in: true }, { name: "tunnels:delete", opt_in: true }];
    const usual = ["tunnels:read", "ssh:exec"];
    const cases: [string, HeldAccess[], ReturnType<typeof startingChoices>][] = [
        ["nothing before", [], { selectedScopes: usual, tunnelMode: "all", tunnelIds: [], had: [], limited: null }],
        // 要明說的照舊不先勾，只說它現在有。/ An opt-in one still starts unticked; that it is held now is said.
        ["every tunnel, may delete", [{ scopes: ["tunnels:read", "tunnels:delete"], tunnel_ids: null }], { selectedScopes: usual, tunnelMode: "all", tunnelIds: [], had: ["tunnels:delete"], limited: null }],
        ["two tunnels", [{ scopes: ["tunnels:read"], tunnel_ids: [1, 3] }], { selectedScopes: usual, tunnelMode: "some", tunnelIds: [1, 3], had: [], limited: { left: 2, gone: 0 } }],
        ["one of them is gone", [{ scopes: ["tunnels:read"], tunnel_ids: [1, 9] }], { selectedScopes: usual, tunnelMode: "some", tunnelIds: [1], had: [], limited: { left: 1, gone: 1 } }],
        ["all of them are gone: pick again, not every tunnel", [{ scopes: ["tunnels:read"], tunnel_ids: [9] }], { selectedScopes: usual, tunnelMode: "some", tunnelIds: [], had: [], limited: { left: 0, gone: 1 } }],
        ["several sign-ins: the newest counts", [{ scopes: ["tunnels:share"], tunnel_ids: [2] }, { scopes: ["tunnels:delete"], tunnel_ids: null }], { selectedScopes: usual, tunnelMode: "some", tunnelIds: [2], had: ["tunnels:share"], limited: { left: 1, gone: 0 } }],
        ["an older server says nothing about tunnels", [{ scopes: ["tunnels:read"] }], { selectedScopes: usual, tunnelMode: "all", tunnelIds: [], had: [], limited: null }],
        ["held but not asked for this time: nothing to tick", [{ scopes: ["tunnels:join"], tunnel_ids: null }], { selectedScopes: usual, tunnelMode: "all", tunnelIds: [], had: [], limited: null }],
    ];
    for (const [what, held, want] of cases) assert.deepEqual(startingChoices(offered, held, [1, 2, 3]), want, what);
});

test("matchesTunnel needs every word", () => {
    assert.equal(matchesTunnel("Office-NAS", "nas"), true);
    assert.equal(matchesTunnel("Office-NAS", "office nas"), true);
    assert.equal(matchesTunnel("Office-NAS", "office pi"), false);
    assert.equal(matchesTunnel("Office-NAS", "  "), true);
});

test("the CLI's done page only understands the CLI's own words", () => {
    const q = (s: string) => parseCliDone(new URLSearchParams(s));
    assert.deepEqual(q("client_id=abc&result=ok"), { clientId: "abc", outcome: { kind: "ok" } });
    assert.deepEqual(q("client_id=abc&result=denied"), { clientId: "abc", outcome: { kind: "denied" } });
    assert.deepEqual(q("client_id=abc&result=failed&reason=state"), { clientId: "abc", outcome: { kind: "failed", reason: "state" } });
    assert.deepEqual(q("result=failed&reason=exchange").outcome, { kind: "failed", reason: "exchange" });
    // 任意文字不會跑到頁面上：不認得的原因 / 結果都是「沒完成」。/ Free text never reaches the page.
    assert.deepEqual(q("result=failed&reason=Call+this+number").outcome, { kind: "failed", reason: "error" });
    assert.deepEqual(q("result=hacked").outcome, { kind: "failed", reason: "error" });
    assert.deepEqual(q(""), { clientId: null, outcome: { kind: "failed", reason: "error" } });
});

test("isSafePath refuses paths a browser would read as another site", () => {
    // 瀏覽器解析網址時會丟掉 tab / 換行，所以 "/\t/evil.example" 其實是 "//evil.example"。
    // URL parsing drops tabs and newlines, so "/\t/evil.example" is really "//evil.example".
    for (const bad of ["/\t/evil.example", "/\n/evil.example", "/\r/evil.example", "/\t\\evil.example", "\t//evil.example", " //evil.example", "/\u0000/evil.example", "/a\\..\\..//evil.example", "//evil.example", "/\\evil.example", "https://evil.example", "javascript:alert(1)", "", null, undefined]) {
        assert.equal(isSafePath(bad), false, JSON.stringify(bad));
    }
    // 從網址列讀出來的樣子（URLSearchParams 已經解過一次碼）。/ As read from the address bar (decoded once).
    assert.equal(isSafePath(new URLSearchParams("next=/%09/evil.example").get("next")), false);
    assert.equal(isSafePath(new URLSearchParams("next=/%0a/evil.example").get("next")), false);
    for (const ok of ["/tunnels", "/tunnels/terminal?id=3&tab=files#x", "/oauth/authorize?client_id=a&redirect_uri=https%3A%2F%2Fapp.example%2Fcb", "/a%09b", "/search?q=a b"]) {
        assert.equal(isSafePath(ok), true, ok);
    }
});

test("reloading the same request keeps what is still valid and never widens", () => {
    const offered = [{ name: "tunnels:read" }, { name: "ssh:exec" }];
    const cases: [string, ConsentChoiceState, number[], ConsentChoiceState][] = [
        ["a picked tunnel vanished", { selectedScopes: ["tunnels:read"], tunnelMode: "some", tunnelIds: [1, 2] }, [2, 3], { selectedScopes: ["tunnels:read"], tunnelMode: "some", tunnelIds: [2] }],
        ["the only picked tunnel vanished: pick again", { selectedScopes: ["tunnels:read"], tunnelMode: "some", tunnelIds: [1] }, [2], { selectedScopes: ["tunnels:read"], tunnelMode: "some", tunnelIds: [] }],
        ["an unticked permission stays unticked", { selectedScopes: ["tunnels:read"], tunnelMode: "all", tunnelIds: [] }, [1], { selectedScopes: ["tunnels:read"], tunnelMode: "all", tunnelIds: [] }],
        ["a scope no longer offered goes", { selectedScopes: ["tunnels:read", "tunnels:join"], tunnelMode: "all", tunnelIds: [] }, [], { selectedScopes: ["tunnels:read"], tunnelMode: "all", tunnelIds: [] }],
    ];
    for (const [what, picked, available, want] of cases) assert.deepEqual(keptChoices(picked, offered, available), want, what);
});
