import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ALSO, alsoOf, firstNames, marked, writtenNames, type WrittenName } from "./hostNames.ts";

const n = (alias: string, also: WrittenName["also"] = null, username = "root"): WrittenName => ({ alias, username, also });

test("the names a command writes are its device blocks, with what the response says of each", () => {
    const hosts = [
        { alias: "pi", username: "root" },
        { alias: "10.0.0.5", username: "ubuntu", also: "address" },
        { alias: "github.com", username: "git", also: "listed" },
        { alias: "localhost", username: "me", also: "localhost" },
        // 新一點的伺服器說了這裡不認得的字：當成沒說。/ A word a newer server says and this page doesn't know: nothing.
        { alias: "later", username: "x", also: "homograph" },
        { alias: "none", username: "x", also: null },
        // 回應列了、區塊卻沒通過檢查：不會被寫，不列。/ Listed by the response, its block dropped: not written, not shown.
        { alias: "dropped", username: "x", also: "listed" },
    ];
    assert.deepEqual(writtenNames(["pi", "10.0.0.5", "github.com", "localhost", "later", "none", "unlisted", "pi"], hosts), [
        n("pi"),
        n("10.0.0.5", "address", "ubuntu"),
        n("github.com", "listed", "git"),
        n("localhost", "localhost", "me"),
        n("later", null, "x"),
        n("none", null, "x"),
        n("unlisted", null, ""),
    ]);
    assert.deepEqual(writtenNames([], hosts), []);
    assert.deepEqual([alsoOf("address"), alsoOf("listed"), alsoOf("localhost"), alsoOf(""), alsoOf(null), alsoOf(undefined), alsoOf("toString")], ["address", "listed", "localhost", null, null, null, null]);
});

test("a row shows every marked name, then the others up to its limit", () => {
    const plain = (count: number, from = 0) => Array.from({ length: count }, (_, i) => n(`box-${from + i}`));
    const aliases = (list: WrittenName[]) => list.map((x) => x.alias);
    // (名稱, 上限, 列出來的, 沒列的) / (the names, the limit, shown, left out)
    const cases: [WrittenName[], number, string[], number][] = [
        [[], 6, [], 0],
        [plain(3), 6, ["box-0", "box-1", "box-2"], 0],
        [plain(6), 6, aliases(plain(6)), 0],
        // 只多一個就全列。/ One over the limit: all of them.
        [plain(7), 6, aliases(plain(7)), 0],
        [plain(8), 6, aliases(plain(6)), 2],
        // 有話要說的排前面，而且一個都不藏。/ Marked ones first, none of them hidden.
        [[...plain(9), n("10.0.0.5", "address"), n("github.com", "listed")], 6, ["10.0.0.5", "github.com", "box-0", "box-1", "box-2", "box-3"], 5],
        [[...plain(2), ...Array.from({ length: 9 }, (_, i) => n(`10.0.0.${i}`, "address"))], 6, [...Array.from({ length: 9 }, (_, i) => `10.0.0.${i}`)], 2],
    ];
    for (const [names, limit, shown, rest] of cases) {
        const got = firstNames(names, limit);
        assert.deepEqual([aliases(got.shown), got.rest], [shown, rest], `${names.length} names, limit ${limit}`);
        assert.equal(got.shown.length + got.rest, names.length);
    }
    assert.deepEqual(aliases(marked([n("a"), n("b", "listed"), n("c", "address")])), ["b", "c"]);
});

test("the words are the backend's (tunnel_names_refused.rs, Also::code)", () => {
    const rust = readFileSync(new URL("../../../backend-api/src/tunnel_names_refused.rs", import.meta.url), "utf8");
    const body = rust.slice(rust.indexOf("impl Also {"), rust.indexOf("pub fn also("));
    const words = [...body.matchAll(/Also::\w+ => "([a-z]+)"/g)].map((m) => m[1]);
    assert.deepEqual(words, [...ALSO]);
});
