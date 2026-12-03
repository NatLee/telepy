import { test } from "node:test";
import assert from "node:assert/strict";
import { MAX_DESTINATIONS, destinationsShort, destinationsValue, normalizeDestination, parseDestinations } from "./proxyDestinations.ts";

test("an entry is host:port or host:*, normalized like the backend", () => {
    assert.equal(normalizeDestination("Postgres:5432"), "postgres:5432");
    assert.equal(normalizeDestination(" db.lan.:* "), "db.lan:*");
    assert.equal(normalizeDestination("[FD00::5]:022"), "[fd00::5]:22");
    for (const bad of ["postgres", "postgres:", ":5432", "postgres:0", "postgres:70000", "postgres:abc", "-oProxyCommand=x:22", "fd00::5:22", "[::1]22"]) {
        assert.equal(normalizeDestination(bad), null, bad);
    }
});

test("a text box splits on lines, commas and spaces, and drops duplicates", () => {
    assert.deepEqual(parseDestinations("postgres:5432\nPOSTGRES:5432, cache:*  nope"), { list: ["postgres:5432", "cache:*"], invalid: ["nope"], tooMany: false });
    const many = Array.from({ length: MAX_DESTINATIONS + 1 }, (_, i) => `db:${i + 1}`).join("\n");
    assert.equal(parseDestinations(many).tooMany, true);
});

test("what is sent: null for anywhere, a list when it is all valid", () => {
    assert.equal(destinationsValue("any", "garbage"), null);
    assert.equal(destinationsValue("only", ""), undefined);
    assert.equal(destinationsValue("only", "db:5432 nope"), undefined);
    assert.deepEqual(destinationsValue("only", "db:5432"), ["db:5432"]);
});

test("the diagram shows two and counts the rest", () => {
    assert.deepEqual(destinationsShort(["a:1"]), { shown: "a:1", more: 0 });
    assert.deepEqual(destinationsShort(["a:1", "b:2", "c:3", "d:4"]), { shown: "a:1, b:2", more: 2 });
});
