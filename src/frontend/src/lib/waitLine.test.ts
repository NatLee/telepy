import { test } from "node:test";
import assert from "node:assert/strict";
import { HINT_AFTER, SHOW_AFTER, waitStage } from "./waitLine.ts";

test("a fast answer shows nothing, a slow one says what it waits for, a very slow one why", () => {
    const cases: [number, string][] = [[0, "none"], [SHOW_AFTER - 1, "none"], [SHOW_AFTER, "line"], [HINT_AFTER - 1, "line"], [HINT_AFTER, "hint"], [600_000, "hint"]];
    for (const [waited, stage] of cases) assert.equal(waitStage(5000, 5000 + waited), stage, `${waited} ms`);
    assert.equal(waitStage(5000, 4000), "none", "a clock that was set back");
});
