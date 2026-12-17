"use client";

/**
 * 問裝置「你現在在聽哪些 port」（遠端瀏覽器面板用）。`enabled` 變 true 時問一次，`refresh()` 再問；換裝置 / 帳號時
 * 舊的回應丟掉。清單回來後，照 port 號猜 http / https 的那些在背景一個一個確認（同時 3 個；Telepy 用這個人的帳號
 * 從裝置連過去），答案回來就原地換上；分類在這一次打開裡不動，免得格子在眼前跳。確認過的留 10 分鐘（同一頁再打開
 * 面板直接用，分類一開始就對），`refresh()` 會重新確認。點一個還在猜的 port 時 `ensure` 先等它的答案。
 * Asks the device which ports it listens on (for the remote browser panel): once when `enabled` turns true, again on
 * `refresh()`; a late answer for another device / account is dropped. Once the list is in, the ports whose http / https
 * is guessed from the number are checked in the background (3 at once; Telepy connects from the device as this
 * person's account) and each answer is swapped in place; the kinds stay put for this opening so tiles don't jump. Answers
 * are kept for 10 minutes (reopening the panel on the same page uses them, already sorted); `refresh()` checks again.
 * Clicking a port that is still a guess waits for its answer through `ensure`.
 *
 * `ensure` 答 `undefined` = 這次點擊已經作廢（換了帳號 / 裝置、面板收起來、瀏覽器停了）：什麼都不要開。
 * `ensure` answering `undefined` = the click is void (account / device changed, the panel closed, the browser stopped): open nothing.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { CHECK_TTL_MS, portsErrorKey, portsToCheck, withChecks, type DevicePortsData, type PortCheckResult } from "@/lib/devicePorts";
import { useI18n } from "@/lib/i18n";

/** 同時確認幾個 port。/ Ports checked at once. */
const CHECK_CONCURRENCY = 3;
/** 點了以後最多等確認多久，之後照猜的網址開。/ The longest a click waits for a check, then the guess opens. */
const ENSURE_WAIT_MS = 12_000;
/** 一次確認最多等多久：卡住的請求不能一直佔著位子（之後再問會重新送）。/ The longest one check request is waited for. */
const CHECK_GIVE_UP_MS = 20_000;

type Cached = { at: number; result: PortCheckResult };
// 模組層級：面板收起來再打開（popover、換頁回來）也還在；不同裝置 / 帳號用不同的 key。
// Module level, so it outlives the popover closing; keyed by device and account.
const cache = new Map<string, Cached>();
const inflight = new Map<string, Promise<PortCheckResult | null>>();
// 每個 port 最新那次請求的號碼：只有最新的答案進快取、也只有它收得掉 `inflight`。/ The latest request's number per port.
const tickets = new Map<string, number>();
const keyOf = (serverId: number | string, username: string, port: number) => `${serverId}|${username}|${port}`;

/**
 * 重新整理：這台裝置 + 帳號之前的答案和還在問的請求都作廢（之後才回來的舊答案不進快取，也沒人再跟它）。
 * A refresh voids this device + account's earlier answers and requests in flight (late old answers aren't cached or joined).
 */
function forget(serverId: number | string, username: string) {
    const prefix = `${serverId}|${username}|`;
    for (const key of [...cache.keys(), ...inflight.keys()]) {
        if (!key.startsWith(prefix)) continue;
        cache.delete(key);
        inflight.delete(key);
        tickets.set(key, (tickets.get(key) ?? 0) + 1);
    }
}

function cachedChecks(serverId: number | string, username: string, ports: number[]): Map<number, PortCheckResult> {
    const now = Date.now();
    const out = new Map<number, PortCheckResult>();
    for (const port of ports) {
        const hit = cache.get(keyOf(serverId, username, port));
        if (hit && now - hit.at < CHECK_TTL_MS) out.set(port, hit.result);
    }
    return out;
}

/**
 * 問一個 port（同一個 port 正在問就等那一次）；失敗或 20 秒沒答案 = null，不進快取（之後才到的也不進）。
 * Check one port (joins a check in flight); failure or no answer in 20 s = null, not cached (nor when it arrives later).
 */
function runCheck(serverId: number | string, username: string, port: number): Promise<PortCheckResult | null> {
    const key = keyOf(serverId, username, port);
    const running = inflight.get(key);
    if (running) return running;
    const ticket = (tickets.get(key) ?? 0) + 1;
    tickets.set(key, ticket);
    const request = (async () => {
        try {
            const res = await apiFetch(`/api/reverse/server/${serverId}/remote-browser/ports/${port}/check?username=${encodeURIComponent(username)}`);
            if (!res.ok) return null;
            const body = (await readJson(res)) as PortCheckResult | null;
            if (!body || body.port !== port) return null;
            // 重新整理後才回來的舊答案不覆蓋新的。/ An old answer arriving after a refresh doesn't overwrite the new one.
            if (tickets.get(key) === ticket) cache.set(key, { at: Date.now(), result: body });
            return body;
        } catch {
            return null;
        }
    })();
    const gaveUp = new Promise<null>((done) =>
        setTimeout(() => {
            // 放棄了：之後才回來的答案不算數。/ Given up: an answer arriving later doesn't count.
            if (tickets.get(key) === ticket) tickets.set(key, ticket + 1);
            done(null);
        }, CHECK_GIVE_UP_MS),
    );
    const p = Promise.race([request, gaveUp]).finally(() => {
        if (inflight.get(key) === p) inflight.delete(key);
    });
    inflight.set(key, p);
    return p;
}

export interface PortChecks {
    /** 這次打開以後才回來的答案（原地換上，不重新分類）。/ Answers that came back during this opening (swapped in place). */
    results: ReadonlyMap<number, PortCheckResult>;
    /** 正在確認的 port。/ Ports being checked. */
    pending: ReadonlySet<number>;
    /**
     * 點了還在猜的 port：等它的答案（最多 12 秒；等不到 = null）；`undefined` = 這次點擊已經作廢，什麼都不要開。
     * A click on a guess: wait for its answer (≤ 12 s; null = none); `undefined` = the click is void, open nothing.
     */
    ensure: (port: number) => Promise<PortCheckResult | null | undefined>;
}

export function useDevicePorts(serverId: number | string, username: string, enabled: boolean) {
    const { t } = useI18n();
    const [data, setData] = useState<DevicePortsData | null>(null);
    const [loading, setLoading] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [results, setResults] = useState<ReadonlyMap<number, PortCheckResult>>(new Map());
    const [pending, setPending] = useState<ReadonlySet<number>>(new Set());
    const gen = useRef(0);
    // 確認用的帳號：後端回來的那個（沒指定時是預設帳號）。/ The account checks use: the one the backend answered with.
    const accountRef = useRef(username);

    const remember = useCallback((mine: number, port: number, r: PortCheckResult | null) => {
        if (mine !== gen.current) return;
        if (r) setResults((m) => new Map(m).set(port, r));
        setPending((s) => {
            if (!s.has(port)) return s;
            const n = new Set(s);
            n.delete(port);
            return n;
        });
    }, []);

    const load = useCallback(async (fresh = false): Promise<boolean> => {
        const mine = ++gen.current;
        // 重新整理一按下去就作廢舊的（清單還沒回來前點的也不會跟到舊的請求）。/ Void the old ones at once on refresh.
        if (fresh) forget(serverId, accountRef.current);
        setLoading(true);
        try {
            const res = await apiFetch(`/api/reverse/server/${serverId}/remote-browser/ports?username=${encodeURIComponent(username)}`);
            const body = await readJson(res);
            if (mine !== gen.current) return true;
            if (!res.ok) {
                const key = portsErrorKey((body as { code?: unknown } | null)?.code);
                setError(key ? t(key) : t("browser.ports.failed", { error: responseError(res, body, t("browser.unknownError")) }));
                return false;
            }
            const d = body as DevicePortsData;
            const account = d.username || username;
            accountRef.current = account;
            const guessed = d.ports.filter((p) => p.guess).map((p) => p.port);
            // 後端回的帳號可能跟按下去時以為的不同（預設帳號）：也作廢它的。/ The account answered may differ (the default one): void it too.
            if (fresh) forget(serverId, account);
            const known = cachedChecks(serverId, account, guessed);
            const ports = withChecks(d.ports, known);
            const todo = portsToCheck(ports, known);
            setData({ ...d, ports });
            setResults(new Map());
            setPending(new Set(todo));
            setError(null);
            // 背景確認：同時 CHECK_CONCURRENCY 個；面板換了裝置 / 收起來就不再開新的（已經在問的照樣進快取）。
            // Background checks, CHECK_CONCURRENCY at once; no new ones once the panel moved on (those in flight still fill the cache).
            const queue = [...todo];
            const worker = async () => {
                for (let port = queue.shift(); port !== undefined && mine === gen.current; port = queue.shift()) {
                    remember(mine, port, await runCheck(serverId, account, port));
                }
            };
            for (let i = 0; i < CHECK_CONCURRENCY; i++) void worker();
            return true;
        } catch {
            if (mine === gen.current) setError(t("browser.ports.failed", { error: t("browser.unknownError") }));
            return false;
        } finally {
            if (mine === gen.current) setLoading(false);
        }
    }, [serverId, username, t, remember]);

    const ensure = useCallback(async (port: number): Promise<PortCheckResult | null | undefined> => {
        const account = accountRef.current;
        const hit = cachedChecks(serverId, account, [port]).get(port);
        if (hit) return hit;
        const mine = gen.current;
        setPending((s) => (s.has(port) ? s : new Set(s).add(port)));
        const r = await Promise.race([runCheck(serverId, account, port), new Promise<null>((done) => setTimeout(() => done(null), ENSURE_WAIT_MS))]);
        // 等的時候面板換了裝置 / 帳號、收起來或重新整理：這次點擊作廢。/ The panel moved on while waiting: the click is void.
        if (mine !== gen.current) return undefined;
        remember(mine, port, r);
        return r;
    }, [serverId, remember]);

    useEffect(() => {
        if (!enabled) return;
        setData(null);
        setError(null);
        setResults(new Map());
        setPending(new Set());
        void load();
        return () => {
            // 計數器不是 DOM ref：就是要在收掉時讓還沒回來的那次作廢。/ A counter, not a DOM ref: bumping it here is what drops the late answer.
            // eslint-disable-next-line react-hooks/exhaustive-deps
            gen.current++;
            // 收掉的那次不會再結束它的「載入中 / 確認中」：這裡清掉，藏在終端機後面的面板才不會一直轉。
            // The dropped run never ends its loading / checking: clear them here so a panel hidden behind the terminal stops moving.
            setLoading(false);
            setPending(new Set());
        };
    }, [enabled, load]);

    const refresh = useCallback(() => load(true), [load]);
    const checks: PortChecks = { results, pending, ensure };
    return { data, loading, error, refresh, checks };
}
