import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { CLI_SIGNIN_LIMIT, grantHost, grantLabel, isCliGrant, overflowOnNext, signInLabel, splitGrants, type GrantLike } from "./cliSignIns.ts";

const g = (id: number, client_name: string, used: string | null, extra: Partial<GrantLike> = {}): GrantLike => ({ id, client_name, created_at: "2026-10-01T00:00:00Z", last_used_at: used, ...extra });

test("the backend's kind wins; older backends fall back to the CLI's registered name", () => {
    assert.equal(isCliGrant({ client_name: "Claude Code", kind: "cli" }), true);
    assert.equal(isCliGrant({ client_name: "telepy CLI (mac)", kind: "app" }), false);
    assert.equal(isCliGrant({ client_name: "telepy CLI (mac)" }), true);
    assert.equal(isCliGrant({ client_name: "Cursor" }), false);
    assert.equal(grantHost({ client_name: "telepy CLI (mac)", kind: "cli", cli_host: "mac.local" }), "mac.local");
    assert.equal(grantHost({ client_name: "telepy CLI" }), "");
    assert.equal(grantHost({ client_name: "Cursor", kind: "app" }), null);
});

test("CLI sign-ins and MCP apps are split, the most recently used sign-in first", () => {
    const list = [g(1, "Cursor", null), g(2, "telepy CLI (a)", "2026-10-05T00:00:00Z"), g(3, "telepy CLI (b)", null), g(4, "telepy CLI (c)", "2026-10-20T00:00:00Z")];
    const { cli, apps } = splitGrants(list);
    assert.deepEqual(cli.map((x) => x.id), [4, 2, 3], "never used = its sign-in time (Oct 1)");
    assert.deepEqual(apps.map((x) => x.id), [1]);
});

test("one more sign-in signs out the least recently used ones beyond the limit", () => {
    const many = Array.from({ length: 12 }, (_, i) => g(i + 1, `telepy CLI (pc${i + 1})`, `2026-10-${String(i + 10).padStart(2, "0")}T00:00:00Z`));
    assert.deepEqual(overflowOnNext(many).map((x) => x.id), [3, 2, 1], "9 most recent stay next to the new one");
    assert.deepEqual(overflowOnNext(many.slice(0, 9)), [], "nine leave room for the tenth");
    assert.deepEqual(overflowOnNext(many.slice(0, 10)).map((x) => x.id), [1]);
});

test("the limit matches the backend", () => {
    const rust = readFileSync(new URL("../../../backend-api/src/oauth/mod.rs", import.meta.url), "utf8");
    const m = /pub const MAX_CLI_SIGNINS: usize = (\d+);/.exec(rust);
    assert.ok(m, "MAX_CLI_SIGNINS in oauth/mod.rs");
    assert.equal(Number(m[1]), CLI_SIGNIN_LIMIT);
});

test("sign-ins of one name read differently in a menu", () => {
    const t = (key: string, vars?: Record<string, string | number>) => (key === "apiPage.calls.cliWho" ? `CLI · ${vars?.host}` : key === "prefs.signInNumber" ? `sign-in ${vars?.id}` : key);
    const mac = g(1, "telepy CLI (mac)", null);
    const code = (id: number) => g(id, "telepy CLI (mac)", null, { device: true });
    const menu = [mac, code(2), code(3), g(4, "Cursor", null)];
    const cases: [string, GrantLike, GrantLike[], string][] = [
        ["by browser", mac, menu, "CLI · mac"],
        ["with a code, twice", code(2), menu, "CLI · mac · cliSignIns.withCode · sign-in 2"],
        ["with a code, once", code(2), [mac, code(2)], "CLI · mac · cliSignIns.withCode"],
        ["outside a menu", code(3), [], "CLI · mac · cliSignIns.withCode"],
        ["no name", g(5, "telepy CLI", null), menu, "CLI · cliSignIns.unnamed"],
    ];
    for (const [what, x, all, want] of cases) assert.equal(signInLabel(t, x, all), want, what);
    // MCP app 也是：同名的才加編號，跟紀錄、通知稱呼它的一樣。/ MCP apps too: numbered only where two share a name, as the log and the notices call them.
    const [first, second] = [g(6, "Cursor", null), g(4, "Cursor", null)];
    assert.deepEqual([first, second, g(7, "notes", null)].map((x) => grantLabel(t, x, [mac, first, second, g(7, "notes", null)])), ["Cursor · sign-in 6", "Cursor · sign-in 4", "notes"]);
});

test("in the delete dialog a CLI sign-in is not named like an app", () => {
    const t = (key: string, vars?: Record<string, string | number>) => (vars ? `${key}(${Object.values(vars).join(",")})` : key);
    const one = { id: 1, client_name: "telepy CLI (mac)", kind: "cli", cli_host: "mac" };
    const coded = { ...one, id: 2, device: true };
    const old = { id: 3, client_name: "telepy CLI (nas)" };
    const app = { id: 4, client_name: "Notes", kind: "app", cli_host: null };
    const all = [one, coded, old, app];
    assert.deepEqual(all.map((g) => isCliGrant(g)), [true, true, true, false], "an older backend without `kind` is read by the name");
    assert.deepEqual(all.map((g) => grantLabel(t as never, g, all)), ["apiPage.calls.cliWho(mac)", "apiPage.calls.cliWho(mac) · cliSignIns.withCode", "apiPage.calls.cliWho(nas)", "Notes"]);
    assert.equal(grantLabel(t as never, coded, [...all, { ...coded, id: 9 }]), "apiPage.calls.cliWho(mac) · cliSignIns.withCode · prefs.signInNumber(2)");
});
