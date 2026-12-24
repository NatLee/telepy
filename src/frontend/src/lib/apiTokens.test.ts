import { test } from "node:test";
import assert from "node:assert/strict";
import { CHANGING_SCOPES, DANGER_SCOPES, DANGER_TEXT, OAUTH_SCOPES, TOKEN_SCOPES, confirmedScopes, scopeAbilities, scopeSummary, sortTokens, toggleTokenScope, tokenExamples, tokenExpiryPresets, tokenExpiryValue, tokenLanes, tokenLife, lifeKindFor, proxyReach, proxyUsable, tokenRefusal, tokenState, tokenWorks, unlistedScopes, type ApiToken } from "./apiTokens.ts";
import { oauth } from "../locales/en/oauth.ts";

const NOW = new Date(2026, 9, 27, 10, 0, 0); // local 2026-10-27 10:00

test("expiry presets end at the end of a local day; never has to be said and the site may forbid it", () => {
    assert.equal(tokenExpiryValue("30", "", NOW), new Date(2026, 10, 26, 23, 59, 59).toISOString());
    assert.equal(tokenExpiryValue("custom", "2026-12-31", NOW), new Date(2026, 11, 31, 23, 59, 59).toISOString());
    assert.equal(tokenExpiryValue("custom", "", NOW), undefined);
    assert.equal(tokenExpiryValue("custom", "2026-10-26", NOW), undefined, "the past");
    assert.ok(tokenExpiryValue("custom", "2031-12-01", NOW), "years away is fine without a site limit");
    assert.ok(tokenExpiryValue("365", "", NOW));
    assert.equal(tokenExpiryValue("never", "", NOW), "never");
    // 站台設了 90 天。/ The site allows 90 days.
    assert.equal(tokenExpiryValue("never", "", NOW, 90), undefined);
    assert.equal(tokenExpiryValue("365", "", NOW, 90), undefined);
    assert.ok(tokenExpiryValue("90", "", NOW, 90));
    assert.equal(tokenExpiryValue("custom", "2027-03-01", NOW, 90), undefined);
    assert.deepEqual(tokenExpiryPresets(0), ["7", "30", "90", "365", "custom", "never"]);
    assert.deepEqual(tokenExpiryPresets(90), ["7", "30", "90", "custom"]);
    assert.deepEqual(tokenExpiryPresets(10), ["7", "custom"]);
    assert.deepEqual(tokenExpiryPresets(3), ["custom"]);
    // 站台關掉「可以不到期」：只少了 never。/ The site turned "never" off: only "never" goes.
    assert.deepEqual(tokenExpiryPresets(0, false), ["7", "30", "90", "365", "custom"]);
    assert.equal(tokenExpiryValue("never", "", NOW, 0, false), undefined);
    assert.ok(tokenExpiryValue("365", "", NOW, 0, false));
});

test("a token that never expires is never soon or expired; the diagram shows it has no end of its own", () => {
    const never = { revoked_at: null, expires_at: null, never_expires: true };
    assert.equal(tokenState(never, NOW.getTime()), "active");
    assert.equal(tokenState({ ...never, revoked_at: "x" }, NOW.getTime()), "revoked");
    assert.equal(tokenWorks(never, NOW.getTime()), true);
    assert.equal(tokenWorks({ ...never, revoked_at: "x" }, NOW.getTime()), false);
    // 代理走得通：token 有效、通道沒被刪光、通道 token 的帳號還在。/ The proxy is usable: live, tunnels not all gone, the account still there.
    assert.equal(proxyUsable({ ...never, tunnels: null }, NOW.getTime()), true);
    assert.equal(proxyUsable({ ...never, tunnels: [{ id: 1, name: "a" }] }, NOW.getTime()), true);
    assert.equal(proxyUsable({ ...never, tunnels: [] }, NOW.getTime()), false, "its only tunnel was deleted");
    assert.equal(proxyUsable({ ...never, tunnels: null, revoked_at: "x" }, NOW.getTime()), false);
    assert.equal(proxyUsable({ ...never, tunnels: [{ id: 1, name: "a" }], account_missing: true }, NOW.getTime()), false);
    assert.equal(proxyUsable({ ...never, tunnels: [{ id: 1, name: "a" }], step_up: true }, NOW.getTime()), false, "the tunnel asks to confirm first");
    assert.equal(proxyUsable({ ...never, tunnels: null, owner_disabled: true }, NOW.getTime()), false, "its owner is disabled");
    // 為什麼被拒絕：一次一個，越上面越是整把都不行。/ Why it is refused: one reason, the broadest first.
    assert.equal(tokenRefusal({ tunnels: null }), null);
    assert.equal(tokenRefusal({ tunnels: null, owner_disabled: false, step_up: false, account_missing: false }), null);
    assert.equal(tokenRefusal({ tunnels: [] }), "no_tunnels");
    assert.equal(tokenRefusal({ tunnels: [{ id: 1, name: "a" }], account_missing: true }), "account_missing");
    assert.equal(tokenRefusal({ tunnels: [{ id: 1, name: "a" }], account_missing: true, step_up: true }), "step_up");
    assert.equal(tokenRefusal({ tunnels: [], owner_disabled: true, step_up: true }), "owner_disabled");
    const dated = tokenLife("dated");
    assert.deepEqual(dated.spots.map((s) => s.id), ["made", "used", "expires"]);
    assert.equal(dated.spots.at(-1)?.state, "failed", "the date is where it stops");
    assert.ok(dated.endsByItself);
    const open = tokenLife("never");
    assert.deepEqual(open.spots.map((s) => s.id), ["made", "used", "unused", "revoke"]);
    assert.ok(!open.endsByItself);
    assert.ok(open.spots.every((s) => s.state !== "failed"), "nothing ends it");
    assert.equal(open.spots.at(-1)?.state, "waiting", "the revoke waits for a person");
    assert.equal(lifeKindFor(null), "dated");
    assert.equal(lifeKindFor({ never_expires: true }), "never");
});

test("state and ordering", () => {
    const now = NOW.getTime();
    const day = 86_400_000;
    const tok = (id: number, expiresIn: number, revoked = false) => ({ id, revoked_at: revoked ? "x" : null, expires_at: new Date(now + expiresIn).toISOString() }) as ApiToken;
    assert.equal(tokenState(tok(1, 30 * day), now), "active");
    assert.equal(tokenState(tok(1, 3 * day), now), "soon");
    assert.equal(tokenState(tok(1, -day), now), "expired");
    assert.equal(tokenState(tok(1, 30 * day, true), now), "revoked");
    const sorted = sortTokens([tok(1, 30 * day), tok(2, -day), tok(3, 2 * day), tok(4, day, true)], now).map((t) => t.id);
    assert.deepEqual(sorted, [3, 1, 4, 2]);
});

test("a revoke cuts only the token lane", () => {
    const live = tokenLanes(false);
    assert.deepEqual(live.map((l) => l.id), ["token", "web", "apps"]);
    assert.ok(live.every((l) => !l.cut && l.devices === "ok"));
    const cut = tokenLanes(true);
    assert.equal(cut[0].credential, "failed");
    assert.equal(cut[0].devices, "waiting");
    assert.ok(cut[0].cut);
    assert.ok(cut.slice(1).every((l) => l.credential === "ok" && !l.cut), "web sign-in and MCP apps keep working");
});

test("abilities keep the canonical order; examples", () => {
    assert.deepEqual(scopeAbilities(["tunnels:manage", "tunnels:read", "bogus"]), ["tunnels:read", "tunnels:manage"]);
    const ex = tokenExamples("https://t.example/", "tpt_abc");
    assert.equal(ex.cli, "telepy login https://t.example --token tpt_abc");
    assert.ok(ex.curl.includes("Bearer tpt_abc") && ex.curl.endsWith("/api/reverse/server/dashboard"));
    assert.equal(JSON.parse(ex.mcp).mcpServers.telepy.url, "https://t.example/mcp");
});

test("scope summary: everything, read only, n of total", () => {
    assert.deepEqual(scopeSummary([...TOKEN_SCOPES], TOKEN_SCOPES), { kind: "all" });
    assert.deepEqual(scopeSummary(["tunnels:read"], TOKEN_SCOPES), { kind: "readOnly" });
    assert.deepEqual(scopeSummary(["tunnels:read", "network:scan"], TOKEN_SCOPES), { kind: "readOnly" });
    assert.deepEqual(scopeSummary(["tunnels:read", "ssh:exec"], TOKEN_SCOPES), { kind: "some", count: 2, total: 10 });
    // 只有管理、沒有分享與刪除的 token 不是「全部」。/ A token that may manage but neither share nor delete is not "everything".
    assert.deepEqual(scopeSummary(TOKEN_SCOPES.filter((s) => s !== "tunnels:share"), TOKEN_SCOPES), { kind: "some", count: 9, total: 10 });
    // CLI 登入沒有 tunnels:manage：九項都有就是全部；預設登入沒勾 tunnels:join、tunnels:share 與 tunnels:delete（要明說才給，
    // 後兩個還要再確認一次），是九項中的六項。
    // A CLI sign-in can't hold tunnels:manage: all nine = everything; the default one leaves tunnels:join, tunnels:share
    // and tunnels:delete unticked (given only when asked for by name, the last two after a second confirmation), six of nine.
    const sixDefaults = ["tunnels:read", "ssh:exec", "ssh:files", "network:scan", "browser:use", "proxy:use"];
    assert.deepEqual(scopeSummary([...sixDefaults, "tunnels:join", "tunnels:share", "tunnels:delete"], OAUTH_SCOPES), { kind: "all" });
    assert.deepEqual(scopeSummary([...sixDefaults, "tunnels:join"], OAUTH_SCOPES), { kind: "some", count: 7, total: 9 });
    assert.deepEqual(scopeSummary(sixDefaults, OAUTH_SCOPES), { kind: "some", count: 6, total: 9 });
    assert.deepEqual(scopeSummary(["mystery"], OAUTH_SCOPES), { kind: "some", count: 0, total: 9 });
});

test("where a token's proxy reaches: nothing to say without proxy:use, anywhere without a list, the list, or nothing", () => {
    assert.equal(proxyReach(["tunnels:read", "ssh:exec"], null), null, "no proxy at all");
    assert.equal(proxyReach(["tunnels:read"], ["db:5432"]), null, "a list means nothing without the scope");
    // 沒清單 = 哪裡都行：清單上要標出來，不能跟有限制的看起來一樣。/ No list = anywhere, and the row has to say so.
    assert.deepEqual(proxyReach(["tunnels:read", "proxy:use"], null), { kind: "any" });
    assert.deepEqual(proxyReach(["proxy:use"], undefined), { kind: "any" }, "an older answer without the field");
    assert.deepEqual(proxyReach(["proxy:use"], ["db:5432", "cache:*"]), { kind: "only", list: ["db:5432", "cache:*"] });
    // 空清單不是「不限」：後端把讀不出來的清單當成空的，一律拒絕。/ An empty list is not "anywhere": the backend refuses everything.
    assert.deepEqual(proxyReach(["proxy:use"], []), { kind: "none" });
    // 清單只管代理。/ The list is the proxy's only.
    assert.deepEqual(unlistedScopes(["tunnels:read", "proxy:use", "browser:use", "network:scan"]), ["browser:use", "network:scan"]);
    assert.deepEqual(unlistedScopes(["tunnels:read", "proxy:use", "ssh:exec"]), []);
});

test("sharing and deleting are never part of manage; each asks once more in words of its own and is named again when a token is made", () => {
    assert.deepEqual(DANGER_SCOPES, ["tunnels:share", "tunnels:delete"]);
    const said = new Set<string>();
    for (const s of DANGER_SCOPES) {
        assert.ok((TOKEN_SCOPES as readonly string[]).includes(s) && CHANGING_SCOPES.includes(s), s);
        for (const key of Object.values(DANGER_TEXT[s])) {
            assert.ok(oauth[key as keyof typeof oauth], `${s}: ${key}`);
            said.add(oauth[key as keyof typeof oauth]);
        }
    }
    assert.equal(said.size, DANGER_SCOPES.length * 4, "sharing is not explained in the words of deleting");
    assert.deepEqual(toggleTokenScope(["tunnels:read"], "tunnels:manage"), ["tunnels:read", "tunnels:join", "tunnels:manage"], "manage brings join, nothing else");
    assert.deepEqual(toggleTokenScope(toggleTokenScope(["tunnels:read", "tunnels:manage", "tunnels:join"], "tunnels:delete"), "tunnels:share"), ["tunnels:read", "tunnels:join", "tunnels:share", "tunnels:delete", "tunnels:manage"], "the backend's order");
    assert.deepEqual(confirmedScopes(["tunnels:read", "tunnels:share", "tunnels:delete", "tunnels:manage"]), ["tunnels:share", "tunnels:delete"]);
    assert.deepEqual(confirmedScopes(["tunnels:read", "tunnels:manage"]), []);
});

test("ticking tunnels:manage ticks the tunnels:join it includes, and unticking join unticks manage", () => {
    assert.deepEqual(toggleTokenScope(["tunnels:read"], "tunnels:manage"), ["tunnels:read", "tunnels:join", "tunnels:manage"]);
    assert.deepEqual(toggleTokenScope(["tunnels:read", "tunnels:join", "tunnels:manage"], "tunnels:join"), ["tunnels:read"]);
    assert.deepEqual(toggleTokenScope(["tunnels:read", "tunnels:join", "tunnels:manage"], "tunnels:manage"), ["tunnels:read", "tunnels:join"]);
    assert.deepEqual(toggleTokenScope(["ssh:exec"], "tunnels:read"), ["tunnels:read", "ssh:exec"], "canonical order");
});
