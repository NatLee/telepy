/**
 * 機器 token（屬於一條通道、不屬於任何人的 API token）的純函式：型別、能勾的 scope、每個 scope 到得了哪裡（裝置、它的區網、網際網路）、
 * 說明圖的兩條路（個人 token / 機器 token）在「建立的人離開」與「通道刪除」時各自怎麼樣、外部系統的用法範例。
 * `machineTokens.test.ts` 有測試。
 * Pure helpers for machine tokens (API tokens that belong to one tunnel, not to a person): the types, the scopes on
 * offer, how far each of them reaches (the device, its network, the internet), the explainer's two lanes (a personal token / a machine token) when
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

/** `GET /api/reverse/machine-tokens`：我管理的每一條通道上的機器 token。/ The machine tokens on every tunnel I manage. */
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
    /** 要求確認身分的通道不發機器 token。/ A step-up tunnel takes no machine tokens. */
    step_up: boolean;
    can_create: boolean;
    limits: TokenLimits;
}

/** 新機器 token 預設勾的：看狀態 + 跑指令（外部系統最常要的）。/ Ticked by default: status and commands, what an external system mostly needs. */
export const MACHINE_DEFAULT_SCOPES = ["tunnels:read", "ssh:exec"];

/** 一定會有的 scope：看不到通道，機器 token 什麼都做不了（後端也會強制加上）。
 *  Always granted: without seeing its tunnel a machine token can do nothing (the backend adds it too). */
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

/** 這個 scope 會讓 token 從裝置再往外到哪裡：區網，或區網加網際網路。沒列的只到裝置為止。
 *  How far past the device a scope lets the token go: its network, or its network and the internet. Unlisted = the device only. */
export const SCOPE_REACH: Readonly<Record<string, "lan" | "internet">> = { "network:scan": "lan", "browser:use": "internet", "proxy:use": "internet" };

export interface MachineReach {
    /** 裝置這一站：只看得到狀態，還是會用帳號登入。/ The device stop: status only, or a login as the account. */
    device: "view" | "login";
    lan: boolean;
    internet: boolean;
}

/** 勾的 scope 合起來到得了哪裡（建立對話框的路徑圖）。/ Where the ticked scopes reach together (the create dialog's path diagram). */
export function machineReach(scopes: readonly string[]): MachineReach {
    const beyond = scopes.map((s) => SCOPE_REACH[s]).filter(Boolean);
    return {
        device: scopes.some((s) => !MACHINE_REQUIRED_SCOPES.includes(s)) ? "login" : "view",
        lan: beyond.length > 0,
        internet: beyond.includes("internet"),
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
 * - 擁有者離開（帳號停用）：個人 token 那條斷（它就是那個人），他建的機器 token 照常（ADMIN 分享對象建的則跟著
 *   那個人的 ADMIN 結束，除非擁有者留下：`api::machine_tokens::sweep`）。
 * - 通道刪除：機器 token 那條斷（它只為這條通道存在），個人 token 還能到那個人的其他通道。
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
        // 機器 token 的 VPN 一律經裝置代理（不用 SSH 金鑰）。/ A machine token's VPN always goes through the device proxy (no SSH key).
        ...(scopes.includes("proxy:use") ? [`telepy vpn ${t}`] : []),
    ];
    return {
        cli: [`export TELEPY_URL=${base}`, `export TELEPY_TOKEN=${secret}`, ...(commands.length ? commands : [`telepy whoami`])].join("\n"),
        curl: `curl -H "Authorization: Bearer ${secret}" ${base}/api/reverse/server/keys`,
        mcp: JSON.stringify({ mcpServers: { telepy: { url: `${base}/mcp`, headers: { Authorization: `Bearer ${secret}` } } } }, null, 2),
    };
}
