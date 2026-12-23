/**
 * 隧道在裝置上的名稱（安裝代號）與足跡：型別與純函式。後端見 `device_install/`。
 * - 盤點到的東西依種類分組，標出「用代號取的新名稱」或「舊名稱」（舊名稱可能看得出是誰裝的）。
 * - 改名是「先接上再拆舊的」七步：盤點 → 裝新服務 → 新服務連上當備援 → 經備援登入確認 → 備援接手 → 移除舊的 → 再確認。
 *   每一步的狀態、圖上「舊服務 / 新服務」兩條線現在是什麼樣子，都從回報的步驟算出來。
 * A tunnel's install names and footprint on its device: types and pure helpers (backend: `device_install/`). Parts
 * are grouped and marked private (named after the install id) or older; the make-before-break rename has seven steps,
 * and both the step list and the old / new lanes of the diagram are derived from the reported steps.
 */
import type { SpotState } from "@/lib/flow";
import type { JoinFacts, JoinKind } from "@/lib/joinScript";
import type { TranslationKey } from "@/locales/en";

export type InstallMethod = "systemd" | "systemd_user" | "launchd_daemon" | "launchd_agent" | "loop" | "procd";

export type RenameBlocker = "not_surveyed" | "look_failed" | "windows" | "nothing_to_rename" | "no_process" | "unparsed" | "needs_root" | "unknown_owner" | "odd_command" | "unsupported" | "extra" | "nothing_extra" | "dbclient" | "windows_sign_in" | "container";

export interface InstallPart {
    kind: "service" | "process" | "cron" | "container" | "script" | "file";
    what: string;
    name: string;
    account: string;
    private: boolean;
    /** Telepy 以前的標準名稱（不帶人名，可以留著）。/ One of Telepy's earlier standard names (fine to keep). */
    earlier: boolean;
    /**
     * 多出來的一份：隧道已經由用代號取名的服務在跑，這個也用同一把金鑰連這台伺服器（開機時會搶）。看證據，不看名字。
     * An extra copy: the tunnel already runs from its install-id service, and this one dials this server with the same
     * key too (they fight on boot). Decided from evidence, not the name.
     */
    extra?: boolean;
    /** 名稱裡的代號屬於一條刪掉的隧道（帳本）。/ The id in the name belongs to a deleted tunnel (the ledger). */
    retired?: RetiredRef;
}

export interface RetiredRef {
    install_id: string;
    /** 只有同一個擁有者才有。/ Only for the same owner. */
    tunnel_id: number | null;
    tunnel_name: string | null;
    retired_at: string;
}

export interface DeviceInstallView {
    install_id: string;
    names: { systemd: string; launchd: string; loop: string; known_hosts: string; container: string; description: string };
    online: boolean;
    busy: boolean;
    surveyed_at: string | null;
    survey_error: string | null;
    accounts: { account: string; platform: "posix" | "windows" | null; os: string | null; error: string | null }[];
    parts: InstallPart[];
    /** 要改名的（可能看得出是誰裝的）。/ To rename (may show who set the device up). */
    older: string[];
    /** Telepy 以前的標準名稱：可以留著，要改也行。/ Earlier standard names: fine to keep, may be renamed. */
    earlier: string[];
    /** 多出來的那份（要拿掉，不是改名）。/ Extra copies (to remove, not to rename). */
    extra?: string[];
    /** 裝置上連到別台伺服器的東西（從不碰）。/ Things dialing another server (never touched). */
    others: OtherServerPart[];
    /** 別台伺服器的通道也在用的金鑰檔（刪除時留著）。/ The key file another server's tunnel uses too (kept on delete). */
    shared_key: string | null;
    /** 這台伺服器的 gateway port。/ This server's gateway port. */
    server_port: string;
    rename: { possible: boolean; blocker: RenameBlocker | null; method?: InstallMethod; account?: string; run_user?: string; new_name?: string; old: string[] };
    /** 拿掉多出來的那份。/ Removing the extra copies. */
    tidy?: { possible: boolean; blocker: RenameBlocker | null; names: string[] };
    /** 換連線方式（例如改成自動）；舊後端沒有。/ Switching how it connects (e.g. to automatic); absent on older backends. */
    switch?: { possible: boolean; blocker: RenameBlocker | null; way_in: WayInSetup | null; old?: string[] };
    /**
     * 裝置上的檔案是哪一種格式：`settings` = 值都收在一個設定檔，`earlier` = 較早的格式（值寫在好幾個檔案裡），null = 還沒盤點；舊後端沒有。
     * The files' layout on the device: `settings` = every value in one settings file, `earlier` = the earlier layout
     * (values written into several files), null = not surveyed yet; absent on older backends.
     */
    layout?: "settings" | "earlier" | null;
    /** 上次盤點看到的服務層級（重新加入要不要 sudo）。/ The service level the last survey saw. */
    level?: "system" | "user" | null;
    /** 重新加入要用哪一種指令（伺服器的 `rejoin_service`，跟重新加入的回答同一個欄位）：null = 一般的 sh 指令。
     * Which kind of command a rejoin needs (the server's `rejoin_service`, the rejoin answer's field): null = the usual sh one. */
    service?: Exclude<JoinKind, "posix"> | null;
    /** 更新檔案：換成設定檔格式，怎麼連照舊。/ Updating the files: to the settings layout, the way it connects unchanged. */
    update?: { possible: boolean; blocker: RenameBlocker | null; old?: string[] };
    renamed_at: string | null;
    renamed_from: string[];
    /** 一鍵加入腳本回報的環境（沒有一鍵加入過 = null）。/ What the join script found (null when never joined that way). */
    join?: { facts: JoinFacts; summary: string; at: string | null } | null;
    /** 裝置上載體最近一次檢查 / 更新（沒檢查過 = null；舊後端沒有）。/ The carrier's latest check (null = never). */
    carrier?: CarrierCheck | null;
    carrier_checked_at?: string | null;
}

/** 裝置上的載體：最近一次檢查的結果（後端 `device_install::CarrierResult`）。/ The device's carrier, latest check. */
export interface CarrierCheck {
    state: "current" | "updated" | "failed" | "skipped";
    kind?: "binary" | "python";
    file?: string;
    version?: string;
    previous?: string;
    skip?: "not_surveyed" | "no_carrier" | "windows" | "needs_root" | "unknown" | "no_build" | "not_cached" | "container" | "look_failed";
    error?: string;
    by?: string;
}

/**
 * 載體那一列要說什麼：哪一種（`telepy-carrier 2.30.0` / python3 版）、結果的那句話、語氣。純函式。
 * What the carrier row says: which carrier, the result sentence and its tone. Pure.
 */
export function carrierLine(c: CarrierCheck | null | undefined): { what: { key: TranslationKey; vars: Record<string, string> } | null; result: { key: TranslationKey; vars: Record<string, string> }; tone: "ok" | "warn" | "muted" } {
    if (!c) return { what: null, result: { key: "deviceInstall.carrier.never", vars: {} }, tone: "muted" };
    const none: Record<string, string> = {};
    const what: { key: TranslationKey; vars: Record<string, string> } | null =
        c.kind === "binary" ? { key: c.version ? "deviceInstall.carrier.binary" : "deviceInstall.carrier.binaryNoVersion", vars: { version: c.version ?? "" } } : c.kind === "python" ? { key: "deviceInstall.carrier.python", vars: none } : null;
    switch (c.state) {
        case "current":
            return { what, result: { key: "deviceInstall.carrier.current", vars: {} }, tone: "ok" };
        case "updated":
            return { what, result: { key: c.previous ? "deviceInstall.carrier.updatedFrom" : "deviceInstall.carrier.updated", vars: { previous: c.previous ?? "" } }, tone: "ok" };
        case "failed":
            return { what, result: { key: "deviceInstall.carrier.failed", vars: { error: c.error ?? "" } }, tone: "warn" };
        default:
            return { what, result: { key: CARRIER_SKIP_KEY[c.skip ?? "unknown"], vars: {} }, tone: "muted" };
    }
}

export const CARRIER_SKIP_KEY: Record<NonNullable<CarrierCheck["skip"]>, TranslationKey> = {
    not_surveyed: "deviceInstall.carrier.skip.notSurveyed",
    no_carrier: "deviceInstall.carrier.skip.noCarrier",
    windows: "deviceInstall.carrier.skip.windows",
    needs_root: "deviceInstall.carrier.skip.needsRoot",
    unknown: "deviceInstall.carrier.skip.unknown",
    no_build: "deviceInstall.carrier.skip.noBuild",
    not_cached: "deviceInstall.carrier.skip.notCached",
    container: "deviceInstall.carrier.skip.container",
    look_failed: "deviceInstall.carrier.skip.lookFailed",
};

export interface OtherServerPart {
    name: string;
    port: number | null;
    process: boolean;
    account: string;
}

/** 一個服務的標記：多出來的優先（不管名字長怎樣）。/ A service's note: an extra copy wins, whatever its name. */
export function noteOf(p: Pick<InstallPart, "private" | "earlier" | "extra">): "private" | "earlier" | "older" | "extra" {
    return p.private ? "private" : p.extra ? "extra" : p.earlier ? "earlier" : "older";
}

/** 關係圖的一列：裝置上的服務 ─ 連到哪台伺服器。/ One row of the device map: services ─ the server they dial. */
export interface MapRow {
    kind: "this" | "other";
    /** 別台的 port（this = 這台的）。/ The port dialed. */
    port: string;
    services: { name: string; note: "private" | "earlier" | "older" | "extra" | "process" | "other" }[];
}

/**
 * 裝置上的東西依「連到哪台伺服器」分列：先這條通道（這台伺服器），再每個別台的 port 一列。
 * 正在跑的 ssh 只在那一列沒有別的名字時才列出（unit / 腳本比較好認）。
 * Rows of the device map by the server each thing dials: this tunnel first, then one row per other port. A running ssh
 * is listed only when its row has no named service (a unit or script is easier to recognise).
 */
export function mapRows(view: Pick<DeviceInstallView, "parts" | "others" | "server_port">): MapRow[] {
    const mine = view.parts.filter((p) => p.kind === "service" || p.kind === "container");
    const thisRow: MapRow = {
        kind: "this",
        port: view.server_port,
        services: mine.map((p) => ({ name: p.name, note: noteOf(p) })),
    };
    if (thisRow.services.length === 0 && view.parts.some((p) => p.kind === "process")) thisRow.services.push({ name: "ssh", note: "process" });
    const byPort = new Map<string, OtherServerPart[]>();
    for (const o of view.others) {
        const key = o.port == null ? "?" : String(o.port);
        byPort.set(key, [...(byPort.get(key) ?? []), o]);
    }
    const rows: MapRow[] = [thisRow];
    for (const [port, list] of byPort) {
        const named = list.filter((o) => !o.process);
        const shown = named.length > 0 ? named : list.slice(0, 1);
        rows.push({ kind: "other", port, services: shown.map((o) => ({ name: o.process ? "ssh" : o.name, note: o.process ? "process" : "other" })) });
    }
    return rows;
}

export const RENAME_STEPS = ["survey", "install", "standby", "check", "switch", "remove", "confirm"] as const;
export type RenameStep = (typeof RENAME_STEPS)[number];
/** 拿掉多出來那份的三步（經現在的連線，不換手）。/ The three steps of removing an extra copy (over the current connection). */
export const TIDY_STEPS = ["survey", "remove", "confirm"] as const satisfies readonly RenameStep[];

export interface ReportedStep {
    id: RenameStep;
    state: "done" | "failed";
    detail?: string;
}

/** 裝置設定成怎麼連 Telepy。/ How the device is set up to reach Telepy. */
export type WayInSetup = "ssh" | "websocket" | "auto";

export interface RenameReport {
    ok: boolean;
    /** 換連線方式時：換成哪種。/ When switching: the new way. */
    transport?: WayInSetup;
    /** 要自動、裝置卻沒有任何小幫手（預編的 telepy-carrier 或 python3）：裝成只走 SSH 的 port。/ Automatic asked, no helper at all: the SSH port only. */
    no_carrier?: boolean;
    steps: ReportedStep[];
    code?: string;
    error?: string;
    method?: InstallMethod;
    account?: string;
    new_name?: string;
    old: string[];
    log?: string;
}

/** 列表項目上的摘要（擁有者 / ADMIN）。/ The list item's summary for managers. */
export interface DeviceInstallSummary {
    id: string;
    older: string[];
    extra?: string[];
}

/** 列表上要不要標：有要改名的，或有多出來的。/ Should the list flag it: older names or extra copies. */
export function needsAttention(summary: DeviceInstallSummary | null | undefined): string[] {
    if (!summary) return [];
    return [...(summary.extra ?? []), ...summary.older];
}

/** 盤點到的東西分組（服務在最前）。/ Group the parts, services first. */
export function groupParts(parts: InstallPart[]): { kind: InstallPart["kind"]; parts: InstallPart[] }[] {
    const order: InstallPart["kind"][] = ["service", "container", "process", "cron", "script", "file"];
    return order.map((kind) => ({ kind, parts: parts.filter((p) => p.kind === kind) })).filter((g) => g.parts.length > 0);
}

/** 每一步現在的狀態：回報過的照回報、正在跑的下一步是進行中、其餘待命。/ Each step's state. */
export function stepStates(reported: ReportedStep[], running: boolean, order: readonly RenameStep[] = RENAME_STEPS): Record<RenameStep, SpotState> {
    const out = {} as Record<RenameStep, SpotState>;
    let next: RenameStep | null = null;
    const failed = reported.some((s) => s.state === "failed" && s.id !== "remove" && s.id !== "confirm");
    for (const id of order) {
        const r = reported.find((s) => s.id === id);
        if (r) out[id] = r.state === "done" ? "ok" : "failed";
        else {
            if (next === null && running && !failed) {
                next = id;
                out[id] = "active";
            } else out[id] = "waiting";
        }
    }
    return out;
}

/** 圖上兩條線：舊服務（現在帶著隧道的）與新服務（備援 → 接手）。/ The diagram's old and new lanes. */
export function lanes(reported: ReportedStep[], running: boolean): { old: SpotState; new: SpotState; carrying: "old" | "new" } {
    const s = stepStates(reported, running);
    const switched = s.switch === "ok";
    const undone = (["install", "standby", "check", "switch"] as const).some((k) => s[k] === "failed");
    // 切換前舊的一直帶著隧道；切換後它被拆掉（拆完 = 待命 / 不在了）。/ Before the switch the old one carries the tunnel.
    const oldLane: SpotState = !switched ? "ok" : s.remove === "ok" ? "waiting" : s.remove === "active" ? "active" : s.remove === "failed" ? "failed" : "ok";
    const newLane: SpotState = undone ? "failed" : switched ? "ok" : s.standby === "ok" ? "active" : s.install === "active" || s.standby === "active" ? "active" : "waiting";
    return { old: oldLane, new: newLane, carrying: switched ? "new" : "old" };
}

export const BLOCKER_KEY: Record<RenameBlocker, TranslationKey> = {
    not_surveyed: "deviceInstall.block.not_surveyed",
    look_failed: "deviceInstall.block.look_failed",
    windows: "deviceInstall.block.windows",
    nothing_to_rename: "deviceInstall.block.nothing_to_rename",
    no_process: "deviceInstall.block.no_process",
    unparsed: "deviceInstall.block.unparsed",
    needs_root: "deviceInstall.block.needs_root",
    unknown_owner: "deviceInstall.block.unknown_owner",
    odd_command: "deviceInstall.block.odd_command",
    unsupported: "deviceInstall.block.unsupported",
    extra: "deviceInstall.block.extra",
    nothing_extra: "deviceInstall.block.nothing_extra",
    dbclient: "deviceInstall.block.dbclient",
    windows_sign_in: "deviceInstall.block.windows",
    container: "deviceInstall.block.container",
};

const FAILURE_KEY: Record<string, TranslationKey> = {
    survey_failed: "deviceInstall.fail.survey_failed",
    login_failed: "deviceInstall.fail.login_failed",
    install_failed: "deviceInstall.fail.install_failed",
    standby_timeout: "deviceInstall.fail.standby_timeout",
    check_failed: "deviceInstall.fail.check_failed",
    switch_failed: "deviceInstall.fail.switch_failed",
    old_left: "deviceInstall.fail.old_left",
    old_came_back: "deviceInstall.fail.old_came_back",
    device_offline: "deviceInstall.fail.device_offline",
    connection_lost: "deviceInstall.fail.connection_lost",
    no_carrier: "deviceInstall.fail.no_carrier",
    already_settings: "deviceInstall.fail.already_settings",
    proxy_unreadable: "deviceInstall.fail.proxy_unreadable",
};

/** 「怎麼連 Telepy」的文字。/ The label of a way in. */
export const WAY_IN_KEY: Record<WayInSetup, TranslationKey> = {
    auto: "deviceInstall.switch.wayAuto",
    ssh: "deviceInstall.switch.waySsh",
    websocket: "deviceInstall.switch.wayWeb",
};

/**
 * 能不能在這裡換連線方式：盤點看得懂現在跑通道的服務就能換，換成哪一種（包括換回來、或重裝同一種）都一樣。
 * Whether the way in can be switched here: whenever the survey understood the service running the tunnel, to any of
 * the three ways (back again, or the same way reinstalled, included).
 */
export function canSwitch(view: Pick<DeviceInstallView, "switch" | "online">): boolean {
    return !!view.switch?.possible;
}

/** 失敗的說明：先看是不是盤點擋下（blocker），再看失敗代碼。/ Explain a failure: a blocker first, then the code. */
/**
 * 要不要提「更新檔案」：盤點到的是較早的格式、Telepy 看得懂現在的服務，而且沒有該先處理的事（要改名的舊名稱、多出來的那份——
 * 改名本身就會換成新格式）。
 * Whether to offer "Update the files": the survey found the earlier layout, Telepy understood the current service,
 * and nothing comes first (an older name to rename, an extra copy to remove; a rename moves to the new layout itself).
 */
export function canUpdateFiles(view: Pick<DeviceInstallView, "layout" | "update" | "older" | "extra">): boolean {
    return view.layout === "earlier" && !!view.update?.possible && view.older.length === 0 && (view.extra?.length ?? 0) === 0;
}

export function failureKey(code: string | undefined): TranslationKey {
    if (code && code in BLOCKER_KEY) return BLOCKER_KEY[code as RenameBlocker];
    return (code && FAILURE_KEY[code]) || "deviceInstall.fail.other";
}

/** 失敗之後舊服務還在不在帶隧道（切換之前失敗 = 一切照舊）。/ Did the old service keep the tunnel (failed before the switch)? */
export function untouched(report: RenameReport): boolean {
    return !report.ok && !report.steps.some((s) => s.id === "switch" && s.state === "done");
}

export const METHOD_KEY: Record<InstallMethod, TranslationKey> = {
    systemd: "deviceInstall.method.systemd",
    systemd_user: "deviceInstall.method.systemd_user",
    launchd_daemon: "deviceInstall.method.launchd_daemon",
    launchd_agent: "deviceInstall.method.launchd_agent",
    loop: "deviceInstall.method.loop",
    procd: "deviceInstall.method.procd",
};

/** 盤點結果裡要 root 才清得掉的指令（改名後回報）。/ Commands that still need root after a rename. */
export function rootCommands(report: RenameReport): string[] {
    const step = report.steps.find((s) => s.id === "remove");
    return step?.detail ? step.detail.split("\n").filter(Boolean) : [];
}
