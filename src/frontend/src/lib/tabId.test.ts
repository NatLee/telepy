// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { fromElsewhere, tabId } from "./tabId.ts";

test("a tab keeps one id made of what the backend accepts", () => {
    const id = tabId();
    assert.equal(tabId(), id);
    assert.match(id, /^[A-Za-z0-9-]{1,64}$/);
});

test("only this tab's own change is skipped", () => {
    const mine = tabId();
    assert.equal(fromElsewhere({ tab: mine }, mine), false);
    assert.equal(fromElsewhere({ tab: "another-tab" }, mine), true);
    // CLI / MCP 的寫入沒有分頁代號。/ A write by the CLI or over MCP carries no tab id.
    assert.equal(fromElsewhere({ tab: null }, mine), true);
    assert.equal(fromElsewhere({}, mine), true);
});
