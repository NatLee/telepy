import { test } from "node:test";
import assert from "node:assert/strict";
import { chosenCount, toggleChosen } from "./keyPlacement.ts";

test("picker helpers: counts and toggling", () => {
    const allowed = [
        { id: 1, username: "ubuntu" },
        { id: 2, username: "root" },
        { id: 3, username: "nat" },
    ];
    assert.deepEqual(chosenCount(null, allowed), { chosen: 3, total: 3, all: true });
    assert.deepEqual(chosenCount([1, 99], allowed), { chosen: 1, total: 3, all: false });
    // 全選狀態取消一個 → 其餘兩個。/ Unticking one from "all" leaves the other two.
    assert.deepEqual(toggleChosen(null, allowed, 2, false), [1, 3]);
    // 勾回最後一個 → 回到 null（全部）。/ Ticking the last one back = all (null).
    assert.equal(toggleChosen([1, 3], allowed, 2, true), null);
    // 不能取消到零個。/ Never down to zero.
    assert.deepEqual(toggleChosen([1], allowed, 1, false), [1]);
    // 保留 allowed 的順序、丟掉不認識的 id。/ Keeps the allowed order and drops unknown ids.
    assert.deepEqual(toggleChosen([3, 99], allowed, 1, true), [1, 3]);
});
