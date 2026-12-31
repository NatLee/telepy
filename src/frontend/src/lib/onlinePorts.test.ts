import { test } from "node:test";
import assert from "node:assert/strict";
import { answeredPorts, heardStatus, NONE_ONLINE, portsOf, withOnline, type OnlinePorts, type Ports } from "./onlinePorts.ts";

type Step = { answer: Ports; asked: number } | { port: number; status: string } | { data: number[] };

/** 照順序走一遍；通知的號碼是它的位置（1 起），答案帶著它是第幾號問的。/ Walk the steps in order: a notice's number is its place (from 1), an answer says which number asked it. */
function online(steps: Step[]): string[] {
    const s = steps.reduce<OnlinePorts>((now, step, i) => {
        if ("answer" in step) return answeredPorts(now, step.asked, step.answer);
        if ("data" in step) return heardStatus(now, i + 1, { action: "UPDATE-TUNNEL-STATUS-DATA", data: step.data });
        return heardStatus(now, i + 1, { action: "UPDATE-TUNNEL-STATUS", port: step.port, status: step.status });
    }, NONE_ONLINE);
    return Object.keys(s.ports).filter((p) => s.ports[p]);
}

test("what a page shows as online, whatever order things arrive in", () => {
    const up = (port: number): Step => ({ port, status: "connected" });
    const down = (port: number): Step => ({ port, status: "disconnected" });
    const cases: [string, Step[], string[]][] = [
        ["nothing asked, nothing heard", [], []],
        ["the answer", [{ answer: { 1: true, 2: false }, asked: 0 }], ["1"]],
        ["a notice after the answer", [{ answer: { 1: true }, asked: 0 }, down(1), up(2)], ["2"]],
        ["the whole list: what is not on it is offline", [{ answer: { 1: true }, asked: 0 }, { data: [2] }], ["2"]],
        ["an empty list: everything is offline", [{ answer: { 1: true }, asked: 0 }, { data: [] }], []],
        // 斷線時漏了通知，連回來重讀：之前聽到的都不算了。/ Notices were missed; the read after it wins over all heard before.
        ["read again after a gap: an old 'online' is over", [up(1), { answer: { 1: false }, asked: 2 }], []],
        ["read again after a gap: an old list is over", [{ data: [1] }, { answer: { 2: true }, asked: 2 }], ["2"]],
        // 問了以後、答案到之前聽到的比答案新。/ Heard after asking but before the answer came: newer than the answer.
        ["heard while the answer was on its way", [down(1), { answer: { 1: true, 2: true }, asked: 0 }], ["2"]],
        ["a list heard while the answer was on its way", [{ data: [2] }, down(2), { answer: { 1: true, 2: true }, asked: 0 }], []],
        ["one change before the question, one after", [down(1), down(2), { answer: { 1: true, 2: true }, asked: 1 }], ["1"]],
        ["an older question answered last does not count", [{ answer: { 1: false }, asked: 5 }, { answer: { 1: true }, asked: 3 }], []],
    ];
    for (const [what, steps, want] of cases) assert.deepEqual(online(steps), want, what);
});

test("a notice that names no port, or a list that is none, changes nothing", () => {
    const s = answeredPorts(NONE_ONLINE, 1, { 1: true });
    assert.equal(heardStatus(s, 2, { action: "UPDATE-TUNNEL-STATUS", status: "disconnected" }), s);
    assert.equal(heardStatus(s, 2, { action: "UPDATE-TUNNEL-STATUS-DATA", data: null }), s);
});

test("a list of devices carries what is online now", () => {
    const devices = [{ reverse_port: 1, online: true, name: "a" }, { reverse_port: 2, online: null, name: "b" }, { reverse_port: 3, online: true, name: "c" }];
    assert.deepEqual(portsOf(devices), { 1: true, 2: false, 3: true });
    const now = withOnline(devices, { 1: true, 2: true });
    assert.deepEqual(now.map((d) => [d.name, d.online]), [["a", true], ["b", true], ["c", false]]);
    assert.equal(now[0], devices[0], "the one that did not change is the same object");
});
