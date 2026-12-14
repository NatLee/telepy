/**
 * 「金鑰去哪」的路徑圖（一把金鑰 × 一台裝置）的純計算：每一條把它帶到這台的路徑（直接加入、每一筆金鑰群組授予——直接
 * 授予這台或經由通道群組），各自涵蓋我在這台能用的哪些帳號；每個帳號被哪幾條路徑涵蓋（取聯集），以及實際裝上了沒有。
 * `KeyReachDiagram` 照這個畫線。`keyReach.test.ts` 有測試。
 * Pure: the "where a key goes" path map (one key × one device). Every path that brings the key here (added directly,
 * each key group grant — to this device or through a tunnel group) and which of my accounts here it covers; for each
 * account the paths that cover it (the union) and whether the key is really installed. `KeyReachDiagram` draws it.
 */
import type { NamedRef } from "../types/groups";

export const USER_FILE = "~/.ssh/authorized_keys";

/** 一條路徑。/ One path. */
export interface ReachPath {
    /** 穩定的鍵（畫線、亮起來用）。/ A stable key (for lines and highlighting). */
    id: string;
    kind: "direct" | "group";
    /** 金鑰群組名稱（直接加入是 null）。/ The key group's name (null for a direct add). */
    group: string | null;
    /** 經由哪個通道群組授予（null = 直接授予這台）。/ The tunnel group it is granted through (null = to this device). */
    tunnelGroup: string | null;
    /** 這條路徑涵蓋的帳號（我在這台能用的；照帳號順序）。/ The accounts it covers (those I may use here, in order). */
    covers: string[];
    /** 涵蓋我能用的每個帳號。/ Covers every account I may use here. */
    all: boolean;
}

/** 有路徑：installed / pending / error（裝置上的實際狀態）。沒有路徑：removing = Telepy 正在拿掉、present = 還在檔案裡
 *  （最近一次讀檔確實看到；手動加的或別處留下的）、none = 不在或沒看到。/ With a path: the state on the device. Without: removing = Telepy is taking it
 *  off, present = seen in the file at the last read (added by hand or left by something else), none = not there or not seen. */
export type ReachState = "installed" | "pending" | "error" | "removing" | "present" | "none";

/** 一個帳號。/ One account. */
export interface ReachAccount {
    username: string;
    file: string;
    windowsAdmin: boolean;
    /** 涵蓋它的路徑 id。/ The paths that cover it. */
    via: string[];
    /** none = 沒有路徑給它；其餘是裝置上的實際狀態。/ none = no path gives it; else the state on the device. */
    state: ReachState;
}

export interface ReachMap {
    paths: ReachPath[];
    accounts: ReachAccount[];
    /** 有幾個帳號被涵蓋。/ How many accounts are covered. */
    reached: number;
}

export interface ReachInput {
    keyId: number;
    /** 直接在清單上；`directAccounts` = 只到這些帳號 id（null = 全部）。/ On the list directly; chosen ids (null = all). */
    direct: boolean;
    directAccounts: number[] | null;
    /** 經由的金鑰群組授予（`accounts` = 帳號名稱，null = 全部）。/ Key group grants (account names; null = all). */
    groups: { id: number; name: string; tunnel_group: NamedRef | null; accounts: string[] | null }[];
    /** 我在這台能用的帳號。/ The accounts I may use here. */
    allowed: { id: number; username: string }[];
    /** 裝置上每個帳號的實際內容（`view.accounts`）。/ What each account holds on the device. */
    view: { username: string; file: string; windows_admin: boolean; rows: { user_key_id: number | null; state: string; verified?: boolean }[] }[];
}

export function keyReach(input: ReachInput): ReachMap {
    // 帳號順序：裝置讀到的順序，再補上還沒讀到的。只畫我能用的。/ Order: as read from the device, then the rest; only mine.
    const allowedNames = new Set(input.allowed.map((a) => a.username));
    const order: { username: string; file: string; windowsAdmin: boolean }[] = [];
    for (const a of input.view) if (allowedNames.has(a.username)) order.push({ username: a.username, file: a.file, windowsAdmin: a.windows_admin });
    for (const a of input.allowed) if (!order.some((o) => o.username === a.username)) order.push({ username: a.username, file: USER_FILE, windowsAdmin: false });
    const names = order.map((a) => a.username);

    const paths: ReachPath[] = [];
    if (input.direct) {
        const ids = input.directAccounts;
        const covers = ids === null ? names : names.filter((n) => input.allowed.some((a) => a.username === n && ids.includes(a.id)));
        paths.push({ id: "direct", kind: "direct", group: null, tunnelGroup: null, covers, all: covers.length === names.length && names.length > 0 });
    }
    for (const g of input.groups) {
        const id = `g${g.id}:${g.tunnel_group?.id ?? "t"}`;
        if (paths.some((p) => p.id === id)) continue;
        const acc = g.accounts;
        const covers = acc === null ? names : names.filter((n) => acc.includes(n));
        paths.push({ id, kind: "group", group: g.name, tunnelGroup: g.tunnel_group?.name ?? null, covers, all: covers.length === names.length && names.length > 0 });
    }

    const accounts: ReachAccount[] = order.map((a) => {
        const via = paths.filter((p) => p.covers.includes(a.username)).map((p) => p.id);
        const row = input.view.find((v) => v.username === a.username)?.rows.find((r) => r.user_key_id === input.keyId);
        // 有沒有路徑跟裝置上實際有沒有分開看：沒有路徑但檔案裡還在，照實說。/ Coverage and presence apart: no path yet still in the file is said so.
        const state: ReachState =
            via.length > 0
                ? row?.state === "installed"
                    ? "installed"
                    : row?.state === "error"
                      ? "error"
                      : "pending"
                : row?.state === "removing"
                  ? "removing"
                  : row && row.state !== "error" && row.verified
                    ? "present"
                    : "none";
        return { ...a, via, state };
    });
    return { paths, accounts, reached: accounts.filter((a) => a.via.length > 0).length };
}

/**
 * 說明用的例子（跟總覽圖同一台 pi-lab，結果也一樣：只有 ubuntu）：bob 能用 ubuntu 與 deploy（不能用 root）；他的 laptop
 * 直接加入、只選了 ubuntu，又在金鑰群組 Team 裡，Team 經由通道群組 Lab 也只授予 ubuntu——兩條路徑的聯集還是 ubuntu，
 * deploy 他能用但沒有路徑給。
 * The explainer's example (the same pi-lab as its overview, with the same outcome: ubuntu only): bob may use ubuntu and
 * deploy (not root); his laptop key is added directly for ubuntu only and is also in key group Team, which tunnel
 * group Lab grants ubuntu only too — the union is still ubuntu; deploy he may use, but no path gives it.
 */
export function exampleReach(): ReachMap {
    return keyReach({
        keyId: 1,
        direct: true,
        directAccounts: [1],
        groups: [{ id: 1, name: "Team", tunnel_group: { id: 1, name: "Lab" }, accounts: ["ubuntu"] }],
        allowed: [
            { id: 1, username: "ubuntu" },
            { id: 2, username: "deploy" },
        ],
        view: [
            { username: "ubuntu", file: USER_FILE, windows_admin: false, rows: [{ user_key_id: 1, state: "installed" }] },
            { username: "deploy", file: USER_FILE, windows_admin: false, rows: [] },
        ],
    });
}
