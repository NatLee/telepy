import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { prefsTabFromSearch, withoutPrefsParam, PREFS_TABS } from "./prefsLink.ts";

test("?prefs= names a tab of Preferences", () => {
    assert.equal(prefsTabFromSearch("?prefs=security"), "security");
    assert.equal(prefsTabFromSearch("prefs=Security"), "security");
    assert.equal(prefsTabFromSearch("?tab=cli&prefs=apps"), "apps");
    assert.equal(prefsTabFromSearch("?prefs=nope"), null);
    assert.equal(prefsTabFromSearch("?prefs="), null);
    assert.equal(prefsTabFromSearch(""), null);
});

test("the parameter leaves the address, everything else stays", () => {
    assert.equal(withoutPrefsParam("/tunnels", "?prefs=security"), "/tunnels");
    assert.equal(withoutPrefsParam("/tunnels/api", "?tab=cli&prefs=security", "#x"), "/tunnels/api?tab=cli#x");
    assert.equal(withoutPrefsParam("/tunnels", ""), "/tunnels");
});

test("the CLI's link opens a tab that exists", () => {
    // `telepy mfa passkey add` 開的網址（src/cli/src/account.rs `security_url`）。/ The address `telepy mfa passkey add` opens.
    const rs = readFileSync(new URL("../../../cli/src/account.rs", import.meta.url), "utf8");
    const m = rs.match(/\/tunnels\?prefs=([a-z]+)/);
    assert.ok(m, "security_url in account.rs");
    assert.ok((PREFS_TABS as readonly string[]).includes(m[1]));
    assert.equal(prefsTabFromSearch(`?prefs=${m[1]}`), "security");
});
