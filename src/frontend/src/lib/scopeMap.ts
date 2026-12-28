/**
 * 建立 token 對話框的「權限地圖」：勾的權限各自畫在它作用的那一站——Telepy、裝置、裝置的區網、網際網路。
 * 裝置那一站只有真的會在裝置上做事時才亮（`tunnels:manage` 只在 Telepy，不算；`tunnels:delete` 會先清理裝置，算）。代理有目的地清單時，往外兩站標成
 * `listed`（瀏覽器與掃描不受清單限制，所以有它們時照樣是一般的「到得了」）。`scopeMap.test.ts` 有測試。
 * The token dialogs' permission map: each ticked permission is drawn at the stop where it acts — Telepy, the device,
 * the device's network, the internet. The device stop is lit only when something really happens on the device
 * (`tunnels:manage` acts in Telepy only; `tunnels:delete` cleans the device first, so it counts). With a proxy destination list the onward stops are `listed` (the browser and
 * scans are not limited by it, so with them a stop is plainly reached). Tested in `scopeMap.test.ts`.
 */
import { SCOPE_WHERE, deviceUses, type ScopeWhere } from "./scopeWhere.ts";

export interface MapStop {
    /** 在這一站作用的權限，照勾選清單的順序。/ The permissions acting at this stop, in the ticked order. */
    codes: string[];
    lit: boolean;
}

export interface ScopeMap {
    telepy: MapStop;
    /** `forwardOnly` = 會登入裝置，但只轉發連線、不開 shell。/ Logs in to the device but only forwards, no shell. */
    device: MapStop & { forwardOnly: boolean };
    lan: MapStop & { listed: boolean };
    internet: MapStop & { listed: boolean };
}

export function scopeMap(scopes: readonly string[], listed = false): ScopeMap {
    const at = (...where: ScopeWhere[]) => scopes.filter((s) => where.includes(SCOPE_WHERE[s]));
    const forwards = deviceUses(scopes).includes("forwarding");
    const device = at("shell", "sftp", "clean");
    const lan = at("scan", "browser", "proxy");
    const internet = at("browser", "proxy");
    // 只有代理受清單限制；同一站還有瀏覽器或掃描時，這一站就不只到清單上的。
    // Only the proxy follows the list; with the browser or a scan at the same stop, it reaches more than the list.
    const onlyListed = (codes: string[]) => listed && codes.length > 0 && codes.every((c) => c === "proxy:use");
    return {
        telepy: { codes: at("telepy", "clean"), lit: true },
        device: { codes: device, lit: forwards || device.length > 0, forwardOnly: forwards && device.length === 0 },
        lan: { codes: lan, lit: lan.length > 0, listed: onlyListed(lan) },
        internet: { codes: internet, lit: internet.length > 0, listed: onlyListed(internet) },
    };
}
