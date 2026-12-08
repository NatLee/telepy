/**
 * 偏好設定的連結：任何一頁的網址加 `?prefs=<分頁>`（例如 `/tunnels?prefs=security`）就打開偏好設定的那一頁。
 * `telepy mfa passkey add` 用它把人帶到「安全性」新增 passkey（終端機做不了 WebAuthn）。打開後參數從網址拿掉，
 * 重新整理或分享網址不會又跳出來。
 * A link into Preferences: `?prefs=<tab>` on any page's address (e.g. `/tunnels?prefs=security`) opens Preferences at
 * that tab. `telepy mfa passkey add` sends people to Security this way (a terminal can't do WebAuthn). The parameter
 * leaves the address once it is opened, so a reload or a shared address doesn't open it again.
 */

/** 偏好設定的分頁。/ The tabs of Preferences. */
export const PREFS_TABS = ["general", "notify", "appearance", "terminal", "desktop", "security", "logins", "apps", "install"] as const;
export type PrefsTab = (typeof PREFS_TABS)[number];

/** 網址參數的名稱。/ The query parameter. */
export const PREFS_PARAM = "prefs";

/** `?prefs=` 指的分頁；沒有或不認得 = null。純函式。/ The tab `?prefs=` names; none or unknown = null. Pure. */
export function prefsTabFromSearch(search: string): PrefsTab | null {
    const value = new URLSearchParams(search).get(PREFS_PARAM)?.trim().toLowerCase() ?? "";
    return (PREFS_TABS as readonly string[]).includes(value) ? (value as PrefsTab) : null;
}

/** 拿掉 `prefs` 參數之後的網址（路徑 + 其他參數 + hash）。純函式。/ The address without `prefs` (path, other parameters, hash). Pure. */
export function withoutPrefsParam(pathname: string, search: string, hash = ""): string {
    const params = new URLSearchParams(search);
    params.delete(PREFS_PARAM);
    const rest = params.toString();
    return `${pathname}${rest ? `?${rest}` : ""}${hash}`;
}
