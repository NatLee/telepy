/**
 * 每個權限（scope）在哪一段發生：只在 Telepy、在 Telepy 也順便清理裝置（刪除通道）、在裝置上（shell / SFTP），還是從
 * 裝置再往外連（區網 / 網際網路）。權限清單每一列的附註、通道 token 路徑圖的「裝置」那一站都從這裡來；
 * `scopeWhere.test.ts` 有測試。
 * Where each permission (scope) acts: in Telepy only, in Telepy and on the device it cleans (deleting a tunnel), on the
 * device (a shell / SFTP), or onwards from the device (its network / the internet). Every permission row's note and the
 * tunnel token diagram's device stop come from here; tested in `scopeWhere.test.ts`.
 */
import type { TranslationKey } from "../locales/en.ts";

export type ScopeWhere = "telepy" | "clean" | "shell" | "sftp" | "scan" | "browser" | "proxy";

export const SCOPE_WHERE: Readonly<Record<string, ScopeWhere>> = {
    "tunnels:read": "telepy",
    "tunnels:join": "telepy",
    "tunnels:share": "telepy",
    "tunnels:delete": "clean",
    "tunnels:manage": "telepy",
    "ssh:exec": "shell",
    "ssh:files": "sftp",
    "network:scan": "scan",
    "browser:use": "browser",
    "proxy:use": "proxy",
};

/** 每一列的附註。/ The note on each row. */
export const WHERE_NOTE: Readonly<Record<ScopeWhere, TranslationKey>> = {
    telepy: "oauth.where.telepy",
    clean: "oauth.where.clean",
    shell: "oauth.where.shell",
    sftp: "oauth.where.sftp",
    scan: "oauth.where.scan",
    browser: "oauth.where.browser",
    proxy: "oauth.where.proxy",
};

/** 會從裝置再往外到哪裡：區網，或區網加網際網路。其餘停在裝置（或根本不碰裝置）。
 *  How far past the device a scope goes: its network, or its network and the internet. The rest stop at the device (or never touch it). */
export function scopeBeyond(scope: string): "lan" | "internet" | null {
    const w = SCOPE_WHERE[scope];
    return w === "scan" ? "lan" : w === "browser" || w === "proxy" ? "internet" : null;
}

/** 這個 scope 的附註（不認得的 scope 沒有）。`cli` = 給指令列的登入：它的「查看通道」會讓 Telepy 在 `ssh` 之前到裝置上看
 *  你的金鑰還在不在（`telepy keys check` 那個檢查），app 沒有這件事。
 *  This scope's note (none for an unknown scope). `cli` = a sign-in for the command line: with it, seeing tunnels has
 *  Telepy look on the device for your key before `ssh` (the check of `telepy keys check`); an app has no such check. */
export function whereNote(scope: string, cli = false): TranslationKey | null {
    if (cli && scope === "tunnels:read") return "oauth.where.check";
    const w = SCOPE_WHERE[scope];
    return w ? WHERE_NOTE[w] : null;
}

/** 在裝置上會做的事，照固定順序：開 shell、走 SFTP、只轉發連線（掃描 / 瀏覽器 / 代理都是請裝置的 sshd 代為連線）。
 *  What happens on the device, in a fixed order: a shell, SFTP, forwarding only (scan / browser / proxy all have the
 *  device's sshd open connections for them). */
export type DeviceUse = "commands" | "files" | "forwarding";

export function deviceUses(scopes: readonly string[]): DeviceUse[] {
    const w = new Set(scopes.map((s) => SCOPE_WHERE[s]));
    const out: DeviceUse[] = [];
    if (w.has("shell")) out.push("commands");
    if (w.has("sftp")) out.push("files");
    if (w.has("scan") || w.has("browser") || w.has("proxy")) out.push("forwarding");
    return out;
}
