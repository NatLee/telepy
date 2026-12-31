// node --test（Node 23 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DELETE_STEPS, deletePlan, deleteQuery, deleteSteps, deleteVerdict, deviceStateChanged, flowStates, onlyWatching, planDiffers, reportBeforeWatch, stepLine, unseenDevice, verdictSoFar, waitingOnDevice, type DeleteStepEvent } from "./deleteTunnel.ts";
import { NOTIFICATION_ACTIONS } from "../types/notification.ts";
import { activeNumber, countdown, stepViews } from "./progressSteps.ts";

const states = (v: { state: string }[]) => v.map((s) => s.state);
const ev = (step: DeleteStepEvent["step"], state: DeleteStepEvent["state"], extra: Partial<DeleteStepEvent> = {}): DeleteStepEvent => ({ step, state, ...extra });

test("the step order matches the backend's DeleteSteps", () => {
    const rust = readFileSync(new URL("../../../backend-api/src/api/tunnels.rs", import.meta.url), "utf8");
    const order = /const DELETE_STEPS: \[&str; \d+\] = (\[[^\]]*\]);/.exec(rust)?.[1] ?? "[]";
    assert.deepEqual(JSON.parse(order), [...DELETE_STEPS]);
    // 每一步的名字都在 destroy 裡送出。/ Every step id is sent by destroy.
    for (const id of DELETE_STEPS) assert.ok(rust.includes(`"${id}"`), id);
});

test("the plan skips the device steps when offline or not chosen", () => {
    assert.deepEqual(deletePlan(true, true).map((p) => p.run), [true, true, true, true, true, true]);
    assert.deepEqual(deletePlan(true, false).map((p) => [p.run, p.reason]), [[false, "off"], [true, undefined], [false, "off"], [true, undefined], [true, undefined], [false, "off"]]);
    assert.deepEqual(deletePlan(false, true).map((p) => p.reason), ["offline", "offline", "offline", undefined, undefined, "offline"]);
    assert.deepEqual(states(deleteSteps(true, false, [], "idle")), ["skipped", "waiting", "skipped", "waiting", "waiting", "skipped"]);
});

test("live events drive the list; a lost start still shows the next step in progress", () => {
    const events = [ev("service", "active"), ev("service", "done", { found: 3 }), ev("keys", "active")];
    assert.deepEqual(states(deleteSteps(true, true, events, "running")), ["done", "active", "waiting", "waiting", "waiting", "waiting"]);
    assert.equal(activeNumber(deleteSteps(true, true, events, "running")), 2);
    // keys 的結束到了、stop 的開始掉了：stop 仍算進行中。/ keys ended, stop's start was lost: stop is still in progress.
    const lost = [...events, ev("keys", "done", { removed: 1 })];
    assert.deepEqual(states(deleteSteps(true, true, lost, "running")), ["done", "done", "active", "waiting", "waiting", "waiting"]);
    // 晚到的開始不會蓋掉結束。/ A late start never replaces an end.
    assert.equal(stepViews(DELETE_STEPS, deletePlan(true, true), [ev("service", "done"), ev("service", "active")], "running")[0].state, "done");
});

test("a failed request marks the step in progress, a finished report fills the rest", () => {
    const events = [ev("service", "skipped", { reason: "off" }), ev("keys", "done"), ev("stop", "skipped"), ev("telepy", "active")];
    assert.deepEqual(states(deleteSteps(true, false, events, "failed")), ["skipped", "done", "skipped", "failed", "waiting", "skipped"]);
    // 一步自己報了失敗，請求也失敗：只標那一步。/ A step reported its failure and the request failed: only that step.
    assert.deepEqual(states(deleteSteps(true, true, [ev("service", "failed")], "failed")), ["failed", "waiting", "waiting", "waiting", "waiting", "waiting"]);
    // 舊後端沒回報 steps：計畫要做的算做完。/ An older backend without steps: planned ones count as done.
    assert.deepEqual(states(deleteSteps(false, false, [], "done")), ["skipped", "skipped", "skipped", "done", "done", "skipped"]);
});

test("each step's line: plan before, reason when skipped, result after", () => {
    const ctx = { keys: 2, lanHosts: 0 };
    const [service, keys, stop, telepy, , watch] = deleteSteps(false, true, [], "idle");
    assert.equal(stepLine(service, ctx).key, "deleteTunnel.line.serviceOffline");
    assert.deepEqual(stepLine(keys, ctx), { key: "deleteTunnel.line.keysOffline", vars: { count: 2 } });
    assert.deepEqual(stepLine(keys, { keys: 0, lanHosts: 0 }), { key: "deleteTunnel.line.keysOfflineNone" }, "no \"0 keys stay\"");
    assert.equal(stepLine(stop, ctx).key, "deleteTunnel.line.stopOffline");
    assert.equal(stepLine(watch, ctx).key, "deleteTunnel.line.watchOffline");
    assert.equal(stepLine(telepy, { keys: 0, lanHosts: 3 }).key, "deleteTunnel.plan.telepyLan");
    // 裝置說過服務已經移除：服務那一行說這件事；它裝的金鑰照樣留在那邊。連著的裝置不受影響。
    // The device said its service was removed: the service's line says so; the keys Telepy installed still stay
    // there. A connected device is not affected.
    const gone = { ...ctx, left: true };
    assert.equal(stepLine(service, gone).key, "deleteTunnel.line.serviceLeft");
    assert.deepEqual(stepLine(keys, gone), { key: "deleteTunnel.line.keysOffline", vars: { count: 2 } });
    assert.equal(stepLine(stop, gone).key, "deleteTunnel.line.stopOffline");
    assert.deepEqual(stepLine(keys, { keys: 0, lanHosts: 0, left: true }), { key: "deleteTunnel.line.keysLeftNone" });
    assert.equal(stepLine(deleteSteps(true, false, [], "idle")[0], gone).key, "deleteTunnel.line.serviceOff");
    // 離線時刪完，伺服器回報的是「選項關閉」（這邊沒請它收服務）：每一行仍然說離線，跟刪之前一樣。
    // After a delete of an offline device the server reports "the option is off" (it was not asked to remove the
    // service): every line still says offline, as before the delete.
    const after = deleteSteps(false, true, [ev("service", "skipped", { reason: "off" }), ev("keys", "skipped", { reason: "offline" }), ev("stop", "skipped", { reason: "off" }), ev("watch", "skipped", { reason: "off" })], "done");
    assert.deepEqual(after.filter((v) => v.state === "skipped").map((v) => stepLine(v, ctx).key), ["deleteTunnel.line.serviceOffline", "deleteTunnel.line.keysOffline", "deleteTunnel.line.stopOffline", "deleteTunnel.line.watchOffline"]);
    assert.equal(stepLine(after[0], gone).key, "deleteTunnel.line.serviceLeft");
    // 連著、自己把選項關掉的，照樣是「關閉」。/ Connected with the option turned off by hand stays "off".
    assert.equal(stepLine(deleteSteps(true, false, [ev("service", "skipped", { reason: "off" })], "done")[0], ctx).key, "deleteTunnel.line.serviceOff");
    const done = deleteSteps(true, true, [ev("service", "warn", { found: 0 }), ev("keys", "done", { removed: 2, service_key: true }), ev("stop", "warn", { reason: "not_found" }), ev("watch", "skipped", { reason: "not_stopped" }), ev("telepy", "done", { revoked: 1 }), ev("disconnect", "done", { was_connected: true })], "done");
    assert.deepEqual(done.map((v) => stepLine(v, ctx).key), [
        "deleteTunnel.line.serviceNone",
        "deleteTunnel.line.keysDoneShared",
        "deleteTunnel.line.stopNothing",
        "deleteTunnel.line.telepyMore",
        "deleteTunnel.line.disconnectDone",
        "deleteTunnel.line.watchNotStopped",
    ]);
    // 請求失敗、這一步沒回報結果：還是說它要做什麼。/ The request failed with no result for the step: its plan.
    assert.equal(stepLine(deleteSteps(true, true, [ev("service", "active")], "failed")[0], ctx).key, "deleteTunnel.plan.service");
});

test("the verdict follows the worst step", () => {
    const all = (extra: DeleteStepEvent[]) => deleteSteps(true, true, extra, "done");
    assert.equal(deleteVerdict(all([])).key, "deleteTunnel.verdict.clean");
    assert.equal(deleteVerdict(all([ev("watch", "failed", { reason: "came_back" })])).tone, "danger");
    assert.equal(deleteVerdict(all([ev("keys", "warn")])).key, "deleteTunnel.verdict.keysLeft");
    assert.equal(deleteVerdict(all([ev("stop", "warn", { reason: "still_connected" })])).key, "deleteTunnel.verdict.serviceLeft");
    assert.equal(deleteVerdict(deleteSteps(true, false, [], "done")).key, "deleteTunnel.verdict.serviceKept");
    assert.equal(deleteVerdict(deleteSteps(false, true, [], "done")).key, "deleteTunnel.verdict.offline");
    // 已經在裝置上移除的：不再叫人去跑移除腳本；連著時刪的照原樣。/ Removed on its device already: nobody is sent to run
    // the uninstall script; a delete while connected reads as before.
    assert.deepEqual(deleteVerdict(deleteSteps(false, true, [], "done"), { left: true, keys: 0 }), { tone: "tip", key: "deleteTunnel.verdict.left" });
    assert.equal(deleteVerdict(all([]), { left: true, keys: 0 }).key, "deleteTunnel.verdict.clean");
    // 裝置上的移除不碰 Telepy 替人裝的金鑰：還有的話結論仍是警告，並說幾把。/ An uninstall on the device never touches
    // the keys Telepy installed for people: with some left the verdict is still a warning and says how many.
    assert.deepEqual(deleteVerdict(deleteSteps(false, true, [], "done"), { left: true, keys: 2 }), { tone: "warning", key: "deleteTunnel.verdict.leftKeys", vars: { count: 2 } });
    assert.equal(deleteVerdict(deleteSteps(false, true, [], "done"), { left: false, keys: 2 }).key, "deleteTunnel.verdict.offline");
});

test("what is left to do by hand is known before the device is watched, for whoever does not stay", () => {
    // 伺服器在開始看的那一刻先說一次報告。/ The server tells the report the moment the watch begins.
    const report = { deleted: true, keys_left: 1 };
    assert.deepEqual(reportBeforeWatch({ step: "watch", state: "active", secs: 11, report }), report);
    for (const msg of [{ step: "watch", state: "active", secs: 11 }, { step: "watch", state: "done", report }, { step: "keys", state: "active", report }, { step: "watch", state: "active", report: "x" }, { step: "watch", state: "active", report: null }]) {
        assert.equal(reportBeforeWatch(msg), null, JSON.stringify(msg));
    }
    // 還在看的時候只說已經確定的事：警告不會變好，「全部清乾淨」還不能說。/ While it is watched only what is certain is
    // said: a warning cannot get better, and "all cleaned up" cannot be said yet.
    const ended = [ev("service", "done", { found: 2 }), ev("stop", "done"), ev("telepy", "done"), ev("disconnect", "done"), ev("watch", "active", { secs: 11 })];
    const watching = (keys: DeleteStepEvent) => deleteSteps(true, true, [keys, ...ended], "running");
    assert.equal(verdictSoFar(watching(ev("keys", "done"))), null);
    assert.deepEqual(verdictSoFar(watching(ev("keys", "warn", { failed: 1, keys_left: 2 }))), { tone: "warning", key: "deleteTunnel.verdict.keysLeft" });
    assert.deepEqual(verdictSoFar(watching(ev("keys", "skipped", { reason: "forced" }))), { tone: "warning", key: "deleteTunnel.verdict.forced" });
    // 看到一半請求斷了：那一步被標成失敗，但沒有人看到裝置又來。/ The request was lost during the watch: the step is
    // marked failed, yet nobody saw the device come back.
    const lost = (keys: DeleteStepEvent) => deleteSteps(true, true, [keys, ...ended], "failed");
    assert.equal(lost(ev("keys", "done")).find((v) => v.id === "watch")?.state, "failed");
    assert.equal(verdictSoFar(lost(ev("keys", "done"))), null);
    assert.deepEqual(verdictSoFar(lost(ev("keys", "warn", { failed: 1, keys_left: 2 }))), { tone: "warning", key: "deleteTunnel.verdict.keysLeft" });
    // 做完之後就是原本的結論。/ Once finished it is the verdict itself.
    const done = deleteSteps(true, true, [ev("keys", "done"), ...ended.slice(0, 4), ev("watch", "done")], "done");
    assert.deepEqual(verdictSoFar(done), deleteVerdict(done));
});

test("the service and the keys run side by side; once deleted, only the device is watched and nobody has to stay", () => {
    const both = deleteSteps(true, true, [ev("service", "active"), ev("keys", "active")], "running");
    assert.deepEqual(states(both), ["active", "active", "waiting", "waiting", "waiting", "waiting"]);
    assert.equal(onlyWatching(both), false);
    const ended = [ev("service", "done", { found: 2 }), ev("keys", "done"), ev("stop", "done"), ev("telepy", "done")];
    assert.equal(onlyWatching(deleteSteps(true, true, [...ended, ev("disconnect", "active")], "running")), false);
    const last = deleteSteps(true, true, [...ended, ev("disconnect", "done"), ev("watch", "active", { secs: 11 })], "running");
    assert.equal(onlyWatching(last), true);
    assert.equal(waitingOnDevice(last), false, "nothing is left to skip");
    // 還在看的時候，服務那一格還沒有定論；Telepy 與連線已經是最後的樣子。/ While it is watched, the service has no verdict
    // yet; Telepy and the link are already what they will be.
    assert.deepEqual(flowStates(last), { service: "active", keys: "done", telepy: "done", link: "done" });
});

test("the diagram merges the three service steps", () => {
    assert.equal(flowStates(deleteSteps(true, false, [], "idle")).service, "skipped");
    assert.equal(flowStates(deleteSteps(true, true, [], "idle")).service, "waiting");
    // 找完、還沒停：服務那一格還在進行中。/ Found, not stopped yet: the service is still in progress.
    assert.equal(flowStates(deleteSteps(true, true, [ev("service", "done"), ev("keys", "active")], "running")).service, "active");
    assert.equal(flowStates(deleteSteps(true, true, [ev("watch", "failed")], "done")).service, "failed");
    assert.equal(flowStates(deleteSteps(true, true, [ev("stop", "warn")], "done")).service, "warn");
    assert.deepEqual(flowStates(deleteSteps(true, true, [], "done")), { service: "done", keys: "done", telepy: "done", link: "done" });
});

test("countdown of a waiting step", () => {
    assert.equal(countdown(undefined, 0), null);
    assert.equal(countdown({ secs: 25 }, 0), null);
    assert.deepEqual(countdown({ secs: 25, at: 1000 }, 11_500), { elapsed: 10, left: 15, progress: 0.42 });
    assert.deepEqual(countdown({ secs: 10, at: 0 }, 60_000), { elapsed: 60, left: 0, progress: 1 });
});

test("skipping the device: the lines and the verdict say so, and only device steps can be skipped", () => {
    const ctx = { keys: 2, lanHosts: 0 };
    const forced = (step: DeleteStepEvent["step"]) => ev(step, "skipped", { reason: "forced" });
    const running = deleteSteps(true, true, [ev("service", "active")], "running");
    assert.equal(waitingOnDevice(running), true);
    assert.equal(waitingOnDevice(deleteSteps(true, true, [forced("service"), forced("keys"), forced("stop"), forced("watch"), ev("telepy", "active")], "running")), false);
    const done = deleteSteps(true, true, [forced("service"), ev("keys", "skipped", { reason: "forced", keys_left: 3 }), forced("stop"), forced("watch"), ev("telepy", "done"), ev("disconnect", "done")], "done");
    assert.deepEqual(done.filter((v) => v.state === "skipped").map((v) => stepLine(v, ctx).key), ["deleteTunnel.line.serviceForced", "deleteTunnel.line.keysForced", "deleteTunnel.line.stopForced", "deleteTunnel.line.watchForced"]);
    assert.deepEqual(stepLine(done[1], ctx).vars, { count: 3 });
    assert.deepEqual(deleteVerdict(done), { tone: "warning", key: "deleteTunnel.verdict.forced" });
});

test("the request carries what was chosen, whatever the check said when the dialog opened", () => {
    // 開視窗時裝置離線、按下刪除前連回來：送出去的仍是「移除服務」，由伺服器在那一刻判斷。
    // Offline when the dialog opened, back before Delete was pressed: "remove the service" is still what is sent, and
    // the server judges at that moment.
    assert.equal(deleteQuery({ removeDeviceKeys: true, removeService: true }, []).toString(), "remove_device_keys=true&remove_service=true&revoke_grants=false&revoke_grant_ids=&stop_when_unseen=true");
    assert.equal(deleteQuery({ removeDeviceKeys: false, removeService: false }, [4, 9]).toString(), "remove_device_keys=false&remove_service=false&revoke_grants=false&revoke_grant_ids=4%2C9&stop_when_unseen=true");
});

test("an open dialog checks again when its own tunnel connects, drops or is removed on its device", () => {
    const status = NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS;
    const left = NOTIFICATION_ACTIONS.TUNNEL_LEFT;
    const cases: [string, Record<string, unknown>, boolean][] = [
        [status, { port: 1029, status: "connected", tunnels: [{ id: 6, name: "box" }] }, true],
        [status, { port: 1029, status: "disconnected", tunnels: [{ id: 2, name: "other" }, { id: 6, name: "box" }] }, true],
        [status, { port: 1030, status: "connected", tunnels: [{ id: 7, name: "other" }] }, false],
        [status, { port: 1029, status: "connected" }, false],
        [status, { tunnels: [null, 6, "6"] }, false],
        [left, { tunnel_id: 6, left_at: "2026-12-23T07:49:26Z" }, true],
        [left, { tunnel_id: 7 }, false],
        [NOTIFICATION_ACTIONS.UPDATE_TUNNEL_LATENCY, { tunnel_id: 6, tunnels: [{ id: 6 }] }, false],
    ];
    for (const [action, msg, want] of cases) assert.equal(deviceStateChanged(action, msg, 6), want, `${action} ${JSON.stringify(msg)}`);
    // 一份完整的在線清單：跟畫面上的不一樣才算。/ The whole list of who is online counts when it differs from what is shown.
    const list = NOTIFICATION_ACTIONS.UPDATE_TUNNEL_STATUS_DATA;
    const box = (online: boolean) => ({ online, tunnel: { reverse_port: 1029 } });
    const lists: [unknown, ReturnType<typeof box> | null, boolean][] = [
        [[1029, 1030], box(false), true],
        [[1030], box(true), true],
        [[1029], box(true), false],
        [[], box(false), false],
        ["1029", box(false), false],
        // 第一次檢查還沒回來。/ The first check is not back yet.
        [[1029], null, true],
        ["1029", null, false],
    ];
    for (const [data, shown, want] of lists) assert.equal(deviceStateChanged(list, { data }, 6, shown), want, `${JSON.stringify(data)} ${JSON.stringify(shown)}`);
    // 提示只在圖和計畫真的會不一樣時出現。/ The notice shows only when the diagram and the plan really differ.
    const at = "2026-12-23T07:49:26Z";
    assert.equal(planDiffers({ online: false, left_at: at }, { online: true, left_at: null }), true);
    assert.equal(planDiffers({ online: false }, { online: false, left_at: at }), true);
    assert.equal(planDiffers({ online: false, left_at: null }, { online: false }), false);
    assert.equal(planDiffers({ online: true }, { online: true, left_at: null }), false);
});

test("a look that broke off is asked about, and never read as nothing there", () => {
    const options = { removeDeviceKeys: true, removeService: true };
    assert.equal(deleteQuery(options, []).get("stop_when_unseen"), "true", "the first press lets the server stop and ask");
    assert.equal(deleteQuery(options, [], true).get("stop_when_unseen"), "false", "deleting anyway does not ask again");
    const accounts = [{ account: "pi", error: "the connection dropped" }];
    assert.deepEqual(unseenDevice(409, { code: "device_not_seen", accounts }), accounts);
    assert.deepEqual(unseenDevice(409, { code: "device_not_seen" }), []);
    for (const [status, body] of [[409, { error: "busy" }], [500, { code: "device_not_seen" }], [409, null]] as const) assert.equal(unseenDevice(status, body), null);
    for (const state of ["failed", "warn"] as const) {
        const events = [ev("service", state, { found: 0, errors: 1, reason: "look_failed" }), ev("keys", "failed", { failed: 1 }), ev("stop", "warn", { reason: "not_found" }), ev("watch", "skipped", { reason: "not_stopped" }), ev("telepy", "done"), ev("disconnect", "done")];
        const views = deleteSteps(true, true, events, "done");
        assert.equal(stepLine(views[0], { keys: 0, lanHosts: 0 }).key, "deleteTunnel.line.serviceUnseen");
        assert.deepEqual(deleteVerdict(views), { tone: "warning", key: "deleteTunnel.verdict.unseen" });
    }
});
