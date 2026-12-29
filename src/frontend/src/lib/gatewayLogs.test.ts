import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { categoryOf, countByCategory, EVENT_KINDS, filterLogs } from "./gatewayLogs.ts";

const log = (id: number, event: string, message: string, day: string) => ({ id, event, message, day, at: `${day}T10:00:0${id % 10}+08:00`, time: "10:00:00", date: day });

const logs = [
    log(1, "refused_forward", "Refused tcpip-forward 0.0.0.0:9999", "2026-10-24"),
    log(2, "accepted", "Accepted publickey for telepy from 203.0.113.7", "2026-10-24"),
    log(3, "terminal_open", "admin opened a terminal as root", "2026-10-23"),
    log(4, "lan_scan", "Scan of 192.168.1.0/24 finished", "2026-10-23"),
    log(5, "something_new", "A kind this build does not know", "2026-10-22"),
];

test("categories", () => {
    assert.equal(categoryOf("host_key_mismatch"), "problem");
    assert.equal(categoryOf("forward"), "connection");
    assert.equal(categoryOf("desktop_close"), "session");
    assert.equal(categoryOf("command_blocked"), "problem");
    assert.equal(categoryOf("command_held"), "session");
    assert.equal(categoryOf("command_rule"), "change");
    assert.equal(categoryOf("lan_scan"), "change");
    assert.equal(categoryOf("share"), "change");
    assert.equal(categoryOf("health_ack"), "change");
    assert.equal(categoryOf("audit_reseal"), "change");
    assert.equal(categoryOf("password_changed"), "change");
    assert.equal(categoryOf("password_link"), "change");
    assert.equal(categoryOf("password_temporary"), "change");
    assert.equal(categoryOf("user_created"), "change");
    assert.equal(categoryOf("registration"), "change");
    assert.equal(categoryOf("google_link"), "change");
    assert.equal(categoryOf("something_new"), null);
});

/** 後端原始碼裡的一份種類清單。/ A list of kinds in the server's source. */
function kindsIn(file: string, name: string): string[] {
    const rust = readFileSync(new URL(`../../../backend-api/src/${file}`, import.meta.url), "utf8");
    const list = rust.split(`pub const ${name}`)[1].split("];")[0];
    const kinds = [...list.matchAll(/^ *"(\w+)",/gm)].map((found) => found[1]);
    // 一行一種，後面有沒有註解都算；讀漏了就在這裡停。/ One kind to a line, with or without a comment after it; one that wasn't read stops here.
    assert.equal(kinds.length, list.replace(/\/\/.*$/gm, "").split('"').length >> 1);
    return kinds;
}

// 伺服器寫得出來的每一種都要有標籤（名稱由 `TranslationKey` 保證三種語言都有）；這裡多出來的只有舊紀錄裡還看得到的。
// Every kind the server can write has a badge (its name is in all three languages by `TranslationKey`); the only ones extra here are still seen in old logs.
test("each kind the server writes has a badge", () => {
    const old = ["service_key_migrated"];
    assert.deepEqual(Object.keys(EVENT_KINDS).sort(), [...kindsIn("gateway/kinds.rs", "KINDS"), ...old].sort());
});

// 健康頁數「有問題的」，跟這裡的「需要注意」是同一份。/ What the health page counts as problems is what needs attention here.
test("the health page counts the same kinds as problems", () => {
    const problems = Object.keys(EVENT_KINDS).filter((kind) => categoryOf(kind) === "problem");
    assert.deepEqual(kindsIn("api/health_stats.rs", "PROBLEM_KINDS").sort(), problems.sort());
});

test("filter by category and query", () => {
    assert.deepEqual(filterLogs(logs, { query: "", category: "all" }).map((x) => x.id), [1, 2, 3, 4, 5]);
    assert.deepEqual(filterLogs(logs, { query: "", category: "problem" }).map((x) => x.id), [1]);
    assert.deepEqual(filterLogs(logs, { query: "", category: "change" }).map((x) => x.id), [4]);
    assert.deepEqual(filterLogs(logs, { query: "  203.0.113  ", category: "all" }).map((x) => x.id), [2]);
    assert.deepEqual(filterLogs(logs, { query: "ROOT", category: "all" }).map((x) => x.id), [3]);
    assert.deepEqual(filterLogs(logs, { query: "root", category: "problem" }).map((x) => x.id), []);
    // 日期與翻譯後的標籤也能搜。/ Dates and translated badge labels match too.
    assert.deepEqual(filterLogs(logs, { query: "2026-10-22", category: "all" }).map((x) => x.id), [5]);
    const label = (e: string) => (e === "accepted" ? "登入成功" : e);
    assert.deepEqual(filterLogs(logs, { query: "登入", category: "all", label }).map((x) => x.id), [2]);
});

test("counts follow the search", () => {
    assert.deepEqual(countByCategory(logs, ""), { all: 5, problem: 1, connection: 1, session: 1, change: 1 });
    assert.deepEqual(countByCategory(logs, "terminal"), { all: 1, problem: 0, connection: 0, session: 1, change: 0 });
});
