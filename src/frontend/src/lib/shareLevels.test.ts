import { test } from "node:test";
import assert from "node:assert/strict";
import { accountsUpTo, levelsUpTo, stillHeld } from "./shareLevels.ts";

const FRIDAY = "2126-01-04T10:00:00Z";
const SUNDAY = "2126-01-06T10:00:00.500000Z";

test("with sharing turned off a permission can only be lowered, and a raise is not theirs to keep", () => {
    const cases: [string, Parameters<typeof levelsUpTo>[0], string[]][] = [
        ["view", { permission_type: "view" }, ["view"]],
        ["edit", { permission_type: "edit" }, ["view", "edit"]],
        ["admin", { permission_type: "admin", base_permission: null }, ["view", "edit", "admin"]],
        ["admin until Friday, view after that", { permission_type: "admin", base_permission: "view" }, ["view"]],
        ["admin until Friday, edit after that", { permission_type: "admin", base_permission: "edit" }, ["view", "edit"]],
        ["admin until Friday, view until Sunday", { permission_type: "admin", base_permission: "view", permission_until: FRIDAY, expires_at: SUNDAY }, ["view"]],
        ["admin until Sunday, and all of it only until Friday", { permission_type: "admin", base_permission: "view", permission_until: SUNDAY, expires_at: FRIDAY }, ["view", "edit", "admin"]],
        ["admin until the very moment all of it ends", { permission_type: "admin", base_permission: "view", permission_until: FRIDAY, expires_at: FRIDAY }, ["view", "edit", "admin"]],
        ["not told what it is", {}, ["view"]],
        ["a permission this page doesn't know", { permission_type: "owner" }, ["view"]],
    ];
    for (const [what, row, can] of cases) assert.deepEqual(levelsUpTo(row), can, what);
});

test("with sharing turned off the accounts can only be taken away, except from an admin, who has them all", () => {
    const stored = [{ id: 11 }, { id: 12 }];
    const cases: [string, Parameters<typeof accountsUpTo>[0], number[] | undefined][] = [
        ["view", { permission_type: "view", allowed_target_usernames: stored }, [11, 12]],
        ["admin", { permission_type: "admin", base_permission: null, allowed_target_usernames: stored }, undefined],
        ["admin until Friday, view after that", { permission_type: "admin", base_permission: "view", allowed_target_usernames: stored }, [11, 12]],
        ["admin until Friday, view until Sunday", { permission_type: "admin", base_permission: "view", permission_until: FRIDAY, expires_at: SUNDAY, allowed_target_usernames: stored }, [11, 12]],
        ["admin until Sunday, and all of it only until Friday", { permission_type: "admin", base_permission: "view", permission_until: SUNDAY, expires_at: FRIDAY, allowed_target_usernames: stored }, undefined],
        ["edit until Sunday, and all of it only until Friday", { permission_type: "edit", base_permission: "view", permission_until: SUNDAY, expires_at: FRIDAY, allowed_target_usernames: stored }, [11, 12]],
        ["none", { permission_type: "edit" }, []],
        ["gone by now", undefined, []],
    ];
    for (const [what, row, can] of cases) assert.deepEqual(accountsUpTo(row), can, what);
});

test("an account that was taken away while the dialog is open isn't asked for again", () => {
    const cases: [string, number[], number[] | undefined, number[]][] = [
        ["any can be chosen", [11, 12], undefined, [11, 12]],
        ["all of them still there", [11, 12], [11, 12, 13], [11, 12]],
        ["one gone meanwhile", [11, 12], [11], [11]],
        ["none left", [12], [], []],
    ];
    for (const [what, ticked, held, left] of cases) assert.deepEqual(stillHeld(ticked, held), left, what);
});
