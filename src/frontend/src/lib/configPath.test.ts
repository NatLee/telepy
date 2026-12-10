import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";

import { configPath } from "./configPath.ts";

test("every config URL asks for the automatic way in", () => {
    assert.equal(configPath(7), "/tunnels/server/config/7?transport=auto");
    assert.equal(configPath(7, { username_id: 3 }), "/tunnels/server/config/7?username_id=3&transport=auto");
    assert.equal(configPath(null, { accounts: "all", pick: "" }), "/tunnels/server/config?accounts=all&transport=auto");
});

test("no page builds the config URL by hand", () => {
    // 每一頁都經過 configPath，才不會有哪一頁又只走 SSH 的 port。/ Every page goes through configPath, so none falls back to the SSH port only.
    const root = new URL("..", import.meta.url).pathname;
    const walk = (dir: string): string[] => readdirSync(dir).flatMap((n) => (statSync(join(dir, n)).isDirectory() ? walk(join(dir, n)) : [join(dir, n)]));
    const offenders = walk(root)
        .filter((f) => /\.(ts|tsx)$/.test(f) && !f.endsWith(".test.ts") && !f.endsWith("configPath.ts"))
        .filter((f) => /apiFetch\(\s*`\/tunnels\/server\/config/.test(readFileSync(f, "utf8")));
    assert.deepEqual(offenders.map((f) => f.slice(root.length)), []);
});
