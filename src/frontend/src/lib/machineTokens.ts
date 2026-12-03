/**
 * 通道 token（屬於一條通道、不屬於任何人的 API token）的純函式：型別、能勾的 scope、每個 scope 到得了哪裡（裝置、它的區網、網際網路）、
 * 說明圖的兩條路（個人 token / 通道 token）在「建立的人離開」與「通道刪除」時各自怎麼樣、外部系統的用法範例。
 * `machineTokens.test.ts` 有測試。
 * Pure helpers for tunnel tokens (API tokens that belong to one tunnel, not to a person): the types, the scopes on
 * offer, how far each of them reaches (the device, its network, the internet), the explainer's two lanes (a personal token / a tunnel token) when
 * the person who made it leaves and when the tunnel is deleted, and the examples for the external system.
 */
import type { ApiToken, TokenLimits } from "./apiTokens.ts";
import type { SpotState } from "./flow.ts";

export interface MachineToken extends ApiToken {
    machine: true;
    /** 只能用這個帳號登入裝置。/ The one account it logs in to the device as. */
    account: string | null;
    /** 那個帳號已經從通道拿掉：token 登不進去了。/ That account was removed from the tunnel: the token can no longer log in. */
    account_missing: boolean;
    created_by: { id: number; username: string } | null;
    /** 它的通道（`GET /api/reverse/machine-tokens`，跨通道的清單才有）。/ Its tunnel (only in the list across tunnels). */
    tunnel?: { id: number; name: string };
}

/** `GET /api/reverse/machine-tokens`：我管理的每一條通道上的通道 token。/ The tunnel tokens on every tunnel I manage. */
export interface ManagedMachineTokens {
    tokens: MachineToken[];
    scopes: string[];
    unused_days: number;
}

/** `GET /api/reverse/server/{id}/machine-tokens`。 */
export interface MachineTokenRules {
    tokens: MachineToken[];
    accounts: string[];
    default_account: string | null;
    scopes: string[];
    /** 要求確認身分的通道不發通道 token。/ A step-up tunnel takes no tunnel tokens. */
    step_up: boolean;
    can_create: boolean;
    limits: TokenLimits;
}

/** 新通道 token 預設勾的：看狀態 + 跑指令（外部系統最常要的）。/ Ticked by default: status and commands, what an external system mostly needs. */
export const MACHINE_DEFAULT_SCOPES = ["tunnels:read", "ssh:exec"];

/** 一定會有的 scope：看不到通道，通道 token 什麼都做不了（後端也會強制加上）。
 *  Always granted: without seeing its tunnel a tunnel token can do nothing (the backend adds it too). */
export const MACHINE_REQUIRED_SCOPES: readonly string[] = ["tunnels:read"];

/** 帳號超過這個數目就改用可搜尋、可換頁的清單。/ Beyond this many accounts a searchable, paged list replaces the segmented control. */
export const ACCOUNT_SEGMENTS_UP_TO = 4;

/** 搜尋帳號：不分大小寫的子字串；空字串 = 全部。順序照舊。/ Search accounts: a case-insensitive substring; empty = all, order kept. */
export function filterAccounts(accounts: readonly string[], query: string): string[] {
    const q = query.trim().toLowerCase();
    return q === "" ? [...accounts] : accounts.filter((a) => a.toLowerCase().includes(q));
}

/** 勾選 scope 之後的結果：照後端的順序，必有的永遠在。/ The scopes after a toggle: in the backend's order, the required ones always in. */
export function toggleMachineScope(all: readonly string[], selected: readonly string[], scope: string): string[] {
    const want = (s: string) => MACHINE_REQUIRED_SCOPES.includes(s) || (s === scope ? !selected.includes(s) : selected.includes(s));
    return all.filter(want);
}


/** 往外的一站：到不了、到得了，或只到 token 清單上的目的地（只有代理受清單限制）。
 *  An onward stop: not reached, reached, or only the token's listed destinations (only the proxy follows the list). */
export type Onward = false | "open" | "listed";

export interface MachineReach {
    /** 裝置這一站：只看得到狀態，還是會用帳號登入。/ The device stop: status only, or a login as the account. */
    device: "view" | "login";
    lan: Onward;
    internet: Onward;
}

/**
 * 勾的 scope 合起來到得了哪裡（建立對話框的路徑圖）。`listed` = 代理設了目的地清單：代理只到清單上的，
 * 但瀏覽器（`browser:use`）與掃描（`network:scan`）不受清單限制，照樣到得了。
 * Where the ticked scopes reach together (the create dialog's path diagram). `listed` = the proxy has a destination
 * list: the proxy reaches only those, while the browser (`browser:use`) and scans (`network:scan`) are not limited.
 */
export function machineReach(scopes: readonly string[], listed = false): MachineReach {
    const has = (s: string) => scopes.includes(s);
    const proxy: Onward = has("proxy:use") ? (listed ? "listed" : "open") : false;
    return {
        device: scopes.some((s) => !MACHINE_REQUIRED_SCOPES.includes(s)) ? "login" : "view",
        lan: has("network:scan") || has("browser:use") ? "open" : proxy,
        internet: has("browser:use") ? "open" : proxy,
    };
}

/** 建立時先選哪個帳號：通道的預設帳號，否則唯一的那個，否則還沒選。/ The account picked first: the tunnel's default, else the only one, else none. */
export function firstAccount(accounts: readonly string[], preferred: string | null): string {
    if (preferred && accounts.includes(preferred)) return preferred;
    return accounts.length === 1 ? accounts[0] : "";
}

// ---------------------------------------------------------------- explainer

export type MachineView = "now" | "person" | "tunnel";
export type MachineLaneId = "personal" | "machine";

export interface MachineLane {
    id: MachineLaneId;
    from: SpotState;
    credential: SpotState;
    telepy: SpotState;
    target: SpotState;
    /** 這條路在這個情況下斷了。/ This lane is cut in this view. */
    cut: boolean;
}

/**
 * 兩條路在三種情況下的樣子——這張圖要說的事：
 * - 擁有者離開（帳號停用）：個人 token 那條斷（它就是那個人），他建的通道 token 照常（ADMIN 分享對象建的則跟著
 *   那個人的 ADMIN 結束，除非擁有者留下：`api::machine_tokens::sweep`）。
 * - 通道刪除：通道 token 那條斷（它只為這條通道存在），個人 token 還能到那個人的其他通道。
 * The two lanes in three situations, which is the diagram's point: when the owner leaves (account disabled) the
 * personal lane is cut (the token is that person) and the machine lane keeps working (one an ADMIN sharee made ends
 * with their ADMIN unless the owner keeps it); when the tunnel is
 * deleted the machine lane is cut (it exists for this tunnel only) and the personal lane still reaches the person's
 * other tunnels.
 */
export function machineLanes(view: MachineView): MachineLane[] {
    const up = (id: MachineLaneId): MachineLane => ({ id, from: "ok", credential: "ok", telepy: "ok", target: "ok", cut: false });
    const down = (id: MachineLaneId): MachineLane => ({ id, from: "ok", credential: "failed", telepy: "waiting", target: "waiting", cut: true });
    return [view === "person" ? down("personal") : up("personal"), view === "tunnel" ? down("machine") : up("machine")];
}

// ---------------------------------------------------------------- examples

/** 引號：通道名稱有空白或特殊字元時。/ Quote a tunnel name with spaces or shell characters. */
export function shellWord(s: string): string {
    return /^[A-Za-z0-9_.@:-]+$/.test(s) ? s : `'${s.replace(/'/g, `'\\''`)}'`;
}

/**
 * 外部系統的三種用法：`telepy`（環境變數；照勾的 scope 給指令：跑指令、VPN）、curl、MCP 設定。
 * Three ways for the external system: `telepy` (environment; the commands follow the ticked scopes: exec, the VPN),
 * curl, an MCP config.
 */
export function machineExamples(origin: string, secret: string, tunnel: string, scopes: readonly string[] = ["tunnels:read", "ssh:exec"]): { cli: string; curl: string; mcp: string } {
    const base = origin.replace(/\/+$/, "");
    const t = shellWord(tunnel);
    const commands = [
        ...(scopes.includes("ssh:exec") ? [`telepy exec ${t} -- uptime`] : []),
        // 通道 token 的 VPN 一律經裝置代理（不用 SSH 金鑰）。/ A tunnel token's VPN always goes through the device proxy (no SSH key).
        ...(scopes.includes("proxy:use") ? [`telepy vpn ${t}`] : []),
    ];
    return {
        cli: [`export TELEPY_URL=${base}`, `export TELEPY_TOKEN=${secret}`, ...(commands.length ? commands : [`telepy whoami`])].join("\n"),
        curl: `curl -H "Authorization: Bearer ${secret}" ${base}/api/reverse/server/keys`,
        mcp: JSON.stringify({ mcpServers: { telepy: { url: `${base}/mcp`, headers: { Authorization: `Bearer ${secret}` } } } }, null, 2),
    };
}
