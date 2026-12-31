// node --test（Node 會直接拿掉型別）。/ Run with `npm test` (Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { answerTo, finishedFor, follow, isCut, LongRequestLost, newRequestId, REQUEST_HEADER, silence, stepFor, type Answer } from "./longRequest.ts";

test("a proxy's timeout is a cut; a backend that is down and an answer of Telepy's own are not", () => {
    for (const status of [502, 504, 520, 522, 524]) {
        assert.equal(isCut({ status, ours: false }), true, String(status));
        assert.equal(isCut({ status, ours: true }), false, `${status} of its own`);
    }
    for (const status of [200, 400, 404, 409, 500, 503, 525]) assert.equal(isCut({ status, ours: false }), false, String(status));
});

test("an answer counts once it was read in full; a proxy's own error page isn't waited for", { timeout: 5000 }, async () => {
    /** 內容怎麼結束。/ How the body ends. */
    type End = "whole" | "breaks off" | "never ends";
    const sent = (text: string, end: End) =>
        new ReadableStream({
            start(to) {
                to.enqueue(new TextEncoder().encode(text));
                if (end === "whole") to.close();
                else if (end === "breaks off") to.error(new TypeError("network error"));
            },
        });
    const cases: { name: string; status: number; ours: boolean; text: string; end: End; want: unknown }[] = [
        { name: "the answer", status: 200, ours: true, text: '{"a":1}', end: "whole", want: { a: 1 } },
        { name: "an error of Telepy's own", status: 409, ours: true, text: '{"code":"busy"}', end: "whole", want: { code: "busy" } },
        { name: "it says that it worked, and breaks off", status: 200, ours: true, text: '{"a":', end: "breaks off", want: LongRequestLost },
        { name: "it breaks off, and nobody says so", status: 200, ours: true, text: '{"a":', end: "whole", want: LongRequestLost },
        { name: "an error that breaks off", status: 409, ours: true, text: '{"code":', end: "breaks off", want: LongRequestLost },
        { name: "a proxy's error page that never ends", status: 504, ours: false, text: "<h1>504", end: "never ends", want: null },
        { name: "somebody else's page", status: 403, ours: false, text: "<h1>No</h1>", end: "whole", want: null },
    ];
    for (const { name, status, ours, text, end, want } of cases) {
        const res = new Response(sent(text, end), { status, headers: ours ? { [REQUEST_HEADER]: "r-1" } : {} });
        const got = await answerTo("r-1", res).catch((e: unknown) => e);
        if (want === LongRequestLost) assert.ok(got instanceof LongRequestLost, `${name}: ${JSON.stringify(got)}`);
        else assert.deepEqual(got, { status, ours, body: want }, name);
    }
});

test("the result is whichever comes first; a cut request is waited for as long as the server is heard of", async (t) => {
    t.mock.timers.enable({ apis: ["setTimeout"] });
    /** 一次請求裡發生的事；`offline` 是通知那條連線斷著，`NOTICES-MISSED` 是伺服器說它漏了幾則。/ What happens during a request. `offline`: the connection for notices is down; `NOTICES-MISSED`: the server says that it left some out. */
    type Happens = { told: string } | { finished: number } | { answer: Answer } | "dropped" | "offline" | "NOTICES-MISSED" | { quietFor: number };
    const begun = { told: "begun" };
    const telepy = (status: number) => ({ answer: { status, body: "answer", ours: true } });
    const proxy = (status: number) => ({ answer: { status, body: { message: "Gateway Timeout" }, ours: false } });
    const result = (status: number, body: unknown, cut: boolean) => ({ ok: status === 200, status, body, cut });
    const cases: { name: string; silentWork?: boolean; happens: Happens[]; want: object | typeof LongRequestLost | "dropped"; cuts?: number[] }[] = [
        { name: "the answer", happens: [begun, telepy(200)], want: result(200, "answer", false) },
        { name: "an error of Telepy's own", happens: [begun, telepy(502)], want: result(502, "answer", false) },
        { name: "the finish, though the answer never comes", happens: [begun, { finished: 200 }], want: result(200, "finish", false) },
        { name: "a proxy gave up", happens: [begun, proxy(504), { finished: 409 }], want: result(409, "finish", true), cuts: [504] },
        { name: "the connection dropped", happens: [begun, "dropped", { finished: 200 }], want: result(200, "finish", true), cuts: [0] },
        { name: "a proxy gave up before it arrived", happens: [proxy(504)], want: result(504, { message: "Gateway Timeout" }, false) },
        { name: "dropped before it arrived", happens: ["dropped"], want: "dropped" },
        { name: "a proxy gave up, and its arrival may have been missed", happens: ["offline", proxy(504)], want: LongRequestLost },
        { name: "dropped, and its arrival may have been missed", happens: ["NOTICES-MISSED", "dropped"], want: LongRequestLost },
        { name: "answered, whatever was missed", happens: ["offline", telepy(200)], want: result(200, "answer", false) },
        { name: "an answer nobody waits for more of, whatever was missed", happens: ["NOTICES-MISSED", { answer: { status: 503, body: null, ours: false } }], want: result(503, null, false) },
        { name: "its arrival was missed, and it is heard of later", happens: ["offline", { told: "read" }, proxy(504), { finished: 200 }], want: result(200, "finish", true), cuts: [504] },
        { name: "work that doesn't say what it does", silentWork: true, happens: [proxy(504), { finished: 200 }], want: result(200, "finish", true), cuts: [504] },
        { name: "heard of now and then", happens: [begun, proxy(504), { quietFor: 900 }, { told: "read" }, { quietFor: 900 }, { finished: 200 }], want: result(200, "finish", true), cuts: [504] },
        { name: "silent for too long", happens: [begun, proxy(504), { quietFor: 1000 }], want: LongRequestLost, cuts: [504] },
    ];
    for (const { name, silentWork, happens, want, cuts = [] } of cases) {
        const [heard, cutAt]: [string[], number[]] = [[], []];
        const { hear, missed, result } = follow<unknown>("r-1", { onCut: (status) => cutAt.push(status), onStep: silentWork ? undefined : ({ step }) => heard.push(step), waitMs: 1000 });
        let [answer, drop]: [(a: Answer) => void, (e: Error) => void] = [() => {}, () => {}];
        const came = result(new Promise<Answer>((yes, no) => ([answer, drop] = [yes, no]))).catch((e: unknown) => e);
        for (const it of happens) {
            if (it === "dropped") drop(new TypeError("dropped"));
            else if (it === "offline") missed();
            else if (it === "NOTICES-MISSED") hear({ action: it });
            else if ("told" in it) hear({ action: "REQUEST-PROGRESS", request: "r-1", told: { step: it.told } });
            else if ("finished" in it) hear({ action: "REQUEST-FINISHED", request: "r-1", status: it.finished, body: "finish" });
            else if ("answer" in it) answer(it.answer);
            else t.mock.timers.tick(it.quietFor);
            await new Promise((next) => setImmediate(next));
        }
        const got = await came;
        if (want === LongRequestLost) assert.ok(got instanceof LongRequestLost, name);
        else if (want === "dropped") assert.equal((got as Error).message, want, name);
        else assert.deepEqual(got, want, name);
        assert.deepEqual(cutAt, cuts, name);
        assert.deepEqual(heard, silentWork ? [] : happens.flatMap((it) => (typeof it === "object" && "told" in it ? [it.told] : [])), name);
    }
});

test("request ids are what the backend accepts", () => {
    const id = newRequestId();
    assert.match(id, /^[A-Za-z0-9_-]{1,64}$/);
    assert.notEqual(newRequestId(), newRequestId());
    assert.equal(newRequestId(() => 0), "r-0000000000000000");
});

test("only this request's finish is taken", () => {
    assert.deepEqual(finishedFor({ action: "REQUEST-FINISHED", request: "r-1", status: 200, body: { deleted: true } }, "r-1"), { status: 200, body: { deleted: true } });
    assert.equal(finishedFor({ action: "REQUEST-FINISHED", request: "r-2", status: 200 }, "r-1"), null);
    assert.equal(finishedFor({ action: "TUNNEL-DELETE-PROGRESS", request: "r-1" }, "r-1"), null);
    assert.deepEqual(finishedFor({ action: "REQUEST-FINISHED", request: "r-1" }, "r-1"), { status: 500, body: null });
});

test("only what this request says about itself is taken", () => {
    const told = { step: "look", account: "root", n: 1, of: 2 };
    const cases: [object, unknown][] = [
        [{ action: "REQUEST-PROGRESS", request: "r-1", told }, told],
        [{ action: "REQUEST-PROGRESS", request: "r-2", told }, null],
        [{ action: "REQUEST-FINISHED", request: "r-1", told }, null],
        [{ action: "REQUEST-PROGRESS", request: "r-1" }, null],
        [{ action: "REQUEST-PROGRESS", request: "r-1", told: null }, null],
        [{ action: "REQUEST-PROGRESS", request: "r-1", told: { n: 1 } }, null],
    ];
    for (const [msg, step] of cases) assert.deepEqual(stepFor(msg, "r-1"), step, JSON.stringify(msg));
});

test("the wait after a cut ends only once nothing was heard for that long", async (t) => {
    t.mock.timers.enable({ apis: ["setTimeout"] });
    const { over, heard } = silence(1000);
    let ended = false;
    void over.then(() => (ended = true));
    const after = async (ms: number) => {
        t.mock.timers.tick(ms);
        await Promise.resolve();
        return ended;
    };
    assert.equal(await after(900), false);
    heard();
    assert.equal(await after(900), false, "heard of in between: counted from there");
    assert.equal(await after(100), true);
});

test("the header and the notification match the backend", () => {
    const backend = (path: string) => readFileSync(new URL(`../../../backend-api/src/${path}`, import.meta.url), "utf8");
    const rs = backend("api/detached.rs");
    assert.ok(rs.includes(`REQUEST_HEADER: &str = "${REQUEST_HEADER.toLowerCase()}"`), "header name");
    assert.ok(rs.includes('"action": "REQUEST-FINISHED"'), "notification action");
    assert.ok(rs.includes('"action": "REQUEST-PROGRESS", "request": request, "told": step'), "what is told while it runs");
    assert.ok(backend("ws/notifications.rs").includes('"action": "NOTICES-MISSED"'), "what the server left out");
});
