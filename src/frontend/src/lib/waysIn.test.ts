import { test } from "node:test";
import assert from "node:assert/strict";
import { canRemovePasskey, canResetTwoStep, type WaysIn } from "./waysIn.ts";

const none: WaysIn = { password: false, passkeys: 0, google: false, sso: [] };

test("the last passkey stays when nothing else signs in", () => {
    assert.equal(canRemovePasskey({ ...none, passkeys: 1 }), false);
    assert.equal(canRemovePasskey({ ...none, passkeys: 2 }), true);
    assert.equal(canRemovePasskey({ ...none, passkeys: 1, password: true }), true);
    assert.equal(canRemovePasskey({ ...none, passkeys: 1, google: true }), true);
    assert.equal(canRemovePasskey({ ...none, passkeys: 1, sso: [{ id: 3, name: "Corp" }] }), true);
    assert.equal(canRemovePasskey(none), true, "with no passkey there is no last one to keep");
    assert.equal(canRemovePasskey(undefined), true, "an older backend decides itself");
});

test("an admin's two-step reset keeps a way in", () => {
    assert.equal(canResetTwoStep({ ...none, passkeys: 2 }), false, "every passkey goes at once");
    assert.equal(canResetTwoStep({ ...none, passkeys: 2, password: true }), true);
    assert.equal(canResetTwoStep({ ...none, password: true }), true, "an authenticator app only");
    assert.equal(canResetTwoStep(null), true);
});
