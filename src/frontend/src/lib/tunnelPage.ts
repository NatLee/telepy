/**
 * 通道頁面（`/tunnels/<id>`）的純函式：有哪些分頁、網址怎麼組、舊的詳細資訊分頁名稱對到哪裡，以及「總覽」上要提醒的事
 * （每一件帶它該去的分頁）。不碰 React。
 * Pure helpers for a tunnel's page (`/tunnels/<id>`): its tabs, how the URL is built, where the old details dialog's
 * tab names land, and what the overview should flag (each with the tab that deals with it). No React.
 */
import type { TranslationKey } from "../locales/en.ts";
import type { Tunnel, TunnelHealth } from "../types/tunnel";
import { warningKinds } from "./deviceFacts.ts";
import { sshSafeName } from "./tunnelName.ts";

/**
 * 分頁，左側欄的順序。`connect` = 你從自己的電腦連到這台裝置；`connection` = 裝置連到 Telepy（相反方向的另一段路）。
 * The tabs, in rail order. `connect` = you, from your computer, to this device; `connection` = the device to Telepy
 * (the other leg, in the other direction).
 */
export const TUNNEL_TABS = ["overview", "connect", "connection", "device", "identity", "access", "sessions", "history", "settings"] as const;
export type TunnelTab = (typeof TUNNEL_TABS)[number];

/** 舊的詳細資訊對話框分頁名稱（書籤、舊連結）。/ The old details dialog's tab names (bookmarks, old links). */
const LEGACY_TABS: Record<string, TunnelTab> = { general: "settings", connections: "history" };

export function isTunnelTab(v: string | null | undefined): v is TunnelTab {
    return !!v && (TUNNEL_TABS as readonly string[]).includes(v);
}

/** `?tab=` → 分頁；不認得 = 總覽。/ `?tab=` → a tab; unknown = the overview. */
export function parseTunnelTab(raw: string | null | undefined): TunnelTab {
    if (isTunnelTab(raw)) return raw;
    return (raw && LEGACY_TABS[raw]) || "overview";
}

/** 網址裡的 id：只收正整數。/ The id in the URL: positive integers only. */
export function parseTunnelId(raw: string | string[] | null | undefined): number | null {
    const s = Array.isArray(raw) ? raw[0] : raw;
    if (!s || !/^\d{1,12}$/.test(s)) return null;
    const n = Number(s);
    return n > 0 ? n : null;
}

/** 通道頁面的網址；總覽不帶 `?tab=`。/ A tunnel page's URL; the overview carries no `?tab=`. */
export function tunnelPageUrl(id: number, tab?: TunnelTab | null): string {
    return !tab || tab === "overview" ? `/tunnels/${id}` : `/tunnels/${id}?tab=${tab}`;
}

/** `/tunnels/<數字>`（側欄把它算在「通道」底下）。/ `/tunnels/<digits>` (the sidebar counts it under Tunnels). */
export function isTunnelPagePath(pathname: string): boolean {
    return /^\/tunnels\/\d+\/?$/.test(pathname);
}

export type AttentionKind = "claimed" | "host_key" | "left" | "degraded" | "device_warning" | "extra_install" | "older_install" | "old_name" | "access_requests";

export interface AttentionItem {
    kind: AttentionKind;
    tab: TunnelTab;
    key: TranslationKey;
    tone: "danger" | "warning" | "info";
    count?: number;
}

export interface AttentionInput {
    hostKeyChanged?: boolean;
    deviceClaimed?: boolean;
    degraded?: boolean;
    /** 裝置說通道的服務在它那邊被移除了（而且現在沒連著）。/ The device said its tunnel service was removed there (and it is not connected now). */
    left?: boolean;
    /** 裝置資訊的警告數。/ How many device-facts warnings. */
    deviceWarnings?: number;
    extraInstall?: number;
    olderInstall?: number;
    /** 名稱符合 ssh 主機名稱的規則。/ The name follows the ssh host-name rule. */
    nameOk?: boolean;
    /** 等我決定的存取申請（擁有者 / Admin）。/ Access requests waiting for me. */
    accessRequests?: number;
}

/**
 * 總覽上的「需要處理」：最要緊的在前（機器是別人的 > 主機金鑰變了 > 在裝置上被移除了 > sshd 沒回應 > 裝置警告 > 多出來的服務 > 舊名稱的
 * 服務 > 舊的通道名稱 > 等我決定的申請），每件帶它該去的分頁。
 * The overview's "needs attention", most urgent first, each with the tab that deals with it.
 */
export function attentionItems(a: AttentionInput): AttentionItem[] {
    const out: AttentionItem[] = [];
    if (a.deviceClaimed) out.push({ kind: "claimed", tab: "identity", key: "tunnelPage.attn.claimed", tone: "danger" });
    else if (a.hostKeyChanged) out.push({ kind: "host_key", tab: "identity", key: "tunnelPage.attn.hostKey", tone: "danger" });
    // 不會自己回來：留著等它被裝回去，或到設定分頁刪掉。/ It will not come back by itself: keep it for a new install, or delete it on the settings tab.
    if (a.left) out.push({ kind: "left", tab: "settings", key: "tunnelPage.attn.left", tone: "warning" });
    if (a.degraded) out.push({ kind: "degraded", tab: "device", key: "tunnelPage.attn.degraded", tone: "warning" });
    if (a.deviceWarnings) out.push({ kind: "device_warning", tab: "device", key: "tunnelPage.attn.deviceWarning", tone: "warning", count: a.deviceWarnings });
    if (a.extraInstall) out.push({ kind: "extra_install", tab: "connection", key: "tunnelPage.attn.extraInstall", tone: "warning", count: a.extraInstall });
    else if (a.olderInstall) out.push({ kind: "older_install", tab: "connection", key: "tunnelPage.attn.olderInstall", tone: "info", count: a.olderInstall });
    if (a.nameOk === false) out.push({ kind: "old_name", tab: "settings", key: "tunnelPage.attn.oldName", tone: "info" });
    if (a.accessRequests) out.push({ kind: "access_requests", tab: "access", key: "tunnelPage.attn.accessRequests", tone: "info", count: a.accessRequests });
    return out;
}

/** 「需要處理」要看的通道欄位。/ The tunnel fields "needs attention" reads. */
export type AttentionTunnel = Pick<Tunnel, "host_friendly_name"> & Partial<Pick<Tunnel, "host_key_changed" | "device_claimed" | "left_at" | "endpoint" | "device_install" | "access_requests">>;

/**
 * 一條通道的「需要處理」：通道頁面的總覽與列表的記號都從這裡來，兩邊不會說出不同的事。
 * A tunnel's "needs attention": the tunnel page's overview and the list's marker both start here, so the two never disagree.
 */
export function tunnelAttention(tunnel: AttentionTunnel, health: TunnelHealth): AttentionItem[] {
    const extra = tunnel.device_install?.extra?.length ?? 0;
    return attentionItems({
        hostKeyChanged: tunnel.host_key_changed,
        deviceClaimed: tunnel.device_claimed,
        degraded: health === "degraded",
        left: health === "offline" && !!tunnel.left_at,
        deviceWarnings: tunnel.endpoint?.facts?.warnings?.length ?? 0,
        extraInstall: extra,
        olderInstall: tunnel.device_install?.older?.length ?? 0,
        nameOk: sshSafeName(tunnel.host_friendly_name),
        accessRequests: tunnel.access_requests ?? 0,
    });
}

/**
 * 列表的一列（或卡片）上那個「幾項待處理」記號裡的一行。機器是別人的 / 主機金鑰變了是紅框，被移除 / 降級是狀態本身，
 * 存取申請在存取那一欄：列上已經說了，這裡不再算一次。
 * One line of the list row's (or card's) "N to check" marker. A claimed machine / changed host key is the red chip,
 * removed / degraded is the status itself, access requests sit in the access column: the row already says those.
 */
export interface RowNote {
    kind: AttentionKind;
    /** 短的說法（記號的提示裡一行一件）。/ The short wording (one per line in the marker's hint). */
    key: TranslationKey;
    tab: TunnelTab;
    tone: "warning" | "info";
}

/** 每一種都要在這裡決定：`null` = 列上已經用別的方式說了（裝置警告是每一種一行，見下）。/ Every kind is decided here: `null` = the row says it another way (device warnings get a line per kind, below). */
const ROW_NOTE_KEY: Record<AttentionKind, TranslationKey | null> = {
    claimed: null,
    host_key: null,
    left: null,
    degraded: null,
    device_warning: null,
    extra_install: "deviceInstall.chipExtra",
    older_install: "deviceInstall.chip",
    old_name: "tunnelName.old.chip",
    access_requests: null,
};

export function rowNotes(tunnel: AttentionTunnel, health: TunnelHealth): RowNote[] {
    const out: RowNote[] = [];
    for (const item of tunnelAttention(tunnel, health)) {
        const tone = item.tone === "info" ? "info" : "warning";
        if (item.kind === "device_warning") {
            // 每一種警告一行（磁碟快滿、等著重開機…）。/ One line per warning kind (disk almost full, reboot pending…).
            for (const kind of warningKinds(tunnel.endpoint)) out.push({ kind: item.kind, key: `deviceFacts.chip.${kind}`, tab: item.tab, tone });
            continue;
        }
        const key = ROW_NOTE_KEY[item.kind];
        if (key) out.push({ kind: item.kind, key, tab: item.tab, tone });
    }
    return out;
}

/** 點記號去哪：都在同一個分頁就去那裡，不然去總覽（每件事在那裡有自己的按鈕）。/ Where the marker leads: the one tab they share, else the overview. */
export function rowNotesTarget(notes: RowNote[]): TunnelTab {
    const tabs = new Set(notes.map((n) => n.tab));
    return tabs.size === 1 ? notes[0].tab : "overview";
}
