/**
 * 裝置自己在聽的 port（遠端瀏覽器面板的「這台裝置上」）：分成瀏覽器打得開的和不是網頁的、每個 port 叫什麼、
 * 旁邊那句說明用哪個字串。純函式，資料來自 `GET /api/reverse/server/{id}/remote-browser/ports`。
 * The device's own listening ports (the remote browser panel's "On this device"): split into what the browser can open
 * and what isn't a web page, each port's name, and which string explains it. Pure; data from
 * `GET /api/reverse/server/{id}/remote-browser/ports`.
 */
import type { TranslationKey } from "../locales/en.ts";

export type PortWeb = "seen" | "usual" | "maybe" | "no";

export interface DevicePort {
    port: number;
    web: PortWeb;
    scheme: "http" | "https" | null;
    /** 瀏覽器要開的網址（一律 localhost：瀏覽器是從裝置連出去的）。/ What the browser opens (always localhost). */
    url: string | null;
    title: string | null;
    proto: string | null;
    loopback_only: boolean;
    /** `scheme` 是照 port 號猜的（還沒有人連過）。舊後端沒有這欄。/ `scheme` is guessed from the port number (older backends omit it). */
    guess?: boolean;
    /** 確認的結果：`page` = 有網頁回應、`silent` = 沒有。/ A check's outcome: `page` = a page answered, `silent` = none did. */
    check?: "page" | "silent" | null;
}

/**
 * 確認一個 port 的答案（`GET …/remote-browser/ports/{port}/check`）：Telepy 用這個人的帳號從裝置連 localhost，
 * 看回的是 http 還是 https。`scheme` = null：沒有網頁回應。
 * One port's check (`GET …/remote-browser/ports/{port}/check`): Telepy connects to localhost from the device as this
 * person's account and sees whether http or https answers. `scheme` null = no page answered.
 */
export interface PortCheckResult {
    port: number;
    scheme: "http" | "https" | null;
    url: string | null;
    title: string | null;
}

export interface DevicePortsData {
    tunnel_id: number;
    username: string;
    /** false = 裝置上沒有列得出 port 的工具。/ false = no tool on the device could list its ports. */
    listed: boolean;
    /** 有沒有掃描看過裝置自己（名稱從那裡來）。/ Whether a scan has looked at the device itself (names come from it). */
    scanned: boolean;
    ports: DevicePort[];
}

/** 確認結果留多久（同一頁裡再打開面板不再連一次；「重新整理」會重新確認）。/ How long a check is reused (refresh re-checks). */
export const CHECK_TTL_MS = 10 * 60_000;

/**
 * 套上確認結果（跟後端 `BrowsePort::apply` 一樣）：有網頁 → 不再是猜的、換成它的 scheme / 網址 / 標題、算「網頁」；
 * 沒有 → 照舊是猜的，記下沒回應。
 * Apply a check (as the backend's `BrowsePort::apply`): a page → no longer a guess, its scheme / URL / title, counted as
 * a web page; none → still the guess, marked silent.
 */
export function applyCheck(p: DevicePort, c: PortCheckResult): DevicePort {
    if (c.scheme && c.url) return { ...p, web: "seen", scheme: c.scheme, url: c.url, title: c.title ?? p.title, guess: false, check: "page" };
    return { ...p, check: "silent" };
}

const RANK: Record<PortWeb, number> = { seen: 0, usual: 1, maybe: 2, no: 3 };

/** 後端的順序：網頁（看過的、通常是、可能是），不是網頁的最後；同類照 port。/ The backend's order. */
export function sortPorts(ports: DevicePort[]): DevicePort[] {
    return [...ports].sort((a, b) => RANK[a.web] - RANK[b.web] || a.port - b.port);
}

/** 把已知的確認結果套上去再排好（打開面板時用快取的，分類一開始就對）。/ Apply known checks and re-sort (cached ones on open). */
export function withChecks(ports: DevicePort[], checks: ReadonlyMap<number, PortCheckResult>): DevicePort[] {
    return sortPorts(ports.map((p) => (checks.has(p.port) ? applyCheck(p, checks.get(p.port)!) : p)));
}

/** 還要確認的：猜的、而且還沒有答案。/ What still needs a check: guesses without an answer. */
export function portsToCheck(ports: DevicePort[], known: ReadonlyMap<number, PortCheckResult>): number[] {
    return ports.filter((p) => p.guess && p.url !== null && !known.has(p.port)).map((p) => p.port);
}

/** 格子上的 scheme 狀態：確定、猜的、確認中、確認過但沒回應。/ A tile's scheme state: sure, guessed, being checked, checked with no answer. */
export type SchemeState = "sure" | "guess" | "checking" | "silent";

export function schemeState(p: DevicePort, checking: boolean): SchemeState {
    if (!p.guess) return "sure";
    if (checking) return "checking";
    return p.check === "silent" ? "silent" : "guess";
}

/** 瀏覽器打得開的（有網址）與不是網頁的；各自維持後端的順序。/ What the browser can open vs the rest, in the backend's order. */
export function splitPorts(ports: DevicePort[]): { web: DevicePort[]; other: DevicePort[] } {
    return { web: ports.filter((p) => p.url !== null), other: ports.filter((p) => p.url === null) };
}

/**
 * 左側分類：掃描看過是網頁 / 通常是網頁 / 可能是網頁 / 不是網頁（瀏覽器打不開，沒有網址）。
 * The left-hand groups: seen as a web page / usually one / maybe one / not a web page (no URL, the browser can't open it).
 */
export type PortGroup = "seen" | "usual" | "maybe" | "no";
export const PORT_GROUPS: readonly PortGroup[] = ["seen", "usual", "maybe", "no"];

export function portGroup(p: DevicePort): PortGroup {
    return p.url === null ? "no" : p.web === "no" ? "maybe" : p.web;
}

/**
 * 搜尋：port 號碼（「80」找到 80、8080）或名稱，不分大小寫；空字串 = 全部。
 * Search: the port number ("80" finds 80 and 8080) or its name, case-insensitive; empty = everything.
 */
export function matchPort(p: DevicePort, query: string, name: string | null): boolean {
    const q = query.trim().toLowerCase().replace(/^:/, "");
    if (!q) return true;
    return String(p.port).includes(q) || (name ?? "").toLowerCase().includes(q) || (p.title ?? "").toLowerCase().includes(q);
}

/** 依分類分好（各自維持後端的順序）。/ Ports per group, each in the backend's order. */
export function groupPorts(ports: DevicePort[]): Record<PortGroup, DevicePort[]> {
    const out: Record<PortGroup, DevicePort[]> = { seen: [], usual: [], maybe: [], no: [] };
    for (const p of ports) out[portGroup(p)].push(p);
    return out;
}

/**
 * 要顯示哪一類：選的那類還有東西就是它，否則第一個有東西的（搜尋把它清空時跟著跳，網頁類優先）；全空 = 選的那類。
 * Which group to show: the chosen one while it has ports, else the first that has any (follows a search that empties it,
 * web groups first); all empty = the chosen one.
 */
export function shownGroup(groups: Record<PortGroup, DevicePort[]>, chosen: PortGroup | null): PortGroup {
    if (chosen && groups[chosen].length > 0) return chosen;
    return PORT_GROUPS.find((g) => groups[g].length > 0) ?? chosen ?? "seen";
}

/** 分類的名稱。/ A group's label. */
export function groupKey(g: PortGroup): TranslationKey {
    return g === "no" ? "browser.ports.groupNo" : g === "seen" ? "browser.ports.seen" : g === "usual" ? "browser.ports.usual" : "browser.ports.maybe";
}

const GENERIC = new Set(["HTTP", "HTTPS"]);

/**
 * 這個 port 叫什麼：掃描讀到的標題 → 掃描認出的協定（不是網頁的）→ 常見服務名稱。網頁 port 的「HTTP / HTTPS」
 * 不算名字（鎖頭和說明已經講了）。
 * A port's name: the scan's title → the protocol the scan recognised (non-web) → the well-known service name. "HTTP" /
 * "HTTPS" isn't a name for a web port (the lock and the hint already say so). A port whose scheme is still a guess gets
 * no name from the table either (8006 says Proxmox, and on a Raspberry Pi it is someone's noVNC): its address shows
 * until the check brings the page's real title. / 還在猜的 port 也不用常見名稱（8006 不一定是 Proxmox），確認後才有真的標題。
 */
export function portName(p: DevicePort, known: (port: number) => string | null): string | null {
    if (p.title) return p.title;
    if (p.proto && p.proto !== "http" && p.proto !== "https") return p.proto.toUpperCase();
    if (p.guess) return null;
    const name = known(p.port);
    if (!name || (p.url !== null && GENERIC.has(name))) return null;
    return name;
}

/** 列不出來時說什麼（後端的 `code`）；null = 用後端的訊息。/ What to say when listing failed (the backend's `code`); null = its message. */
export function portsErrorKey(code: unknown): TranslationKey | null {
    if (code === "device_offline") return "browser.ports.offline";
    if (code === "no_account") return "browser.ports.noAccount";
    return null;
}

/** 列表是空的時候說什麼。/ What an empty list means. */
export function emptyKey(d: Pick<DevicePortsData, "listed">): TranslationKey {
    return d.listed ? "browser.ports.empty" : "browser.ports.noTool";
}
