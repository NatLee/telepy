/**
 * 裝置換公網 IP 的通知（`TUNNEL-IP-CHANGED`）要說哪一句：後端已經用離線 GeoIP 分過輕重（`change`）——
 * 同一家業者換發的新位址不會送來（只記在日誌），所以這裡只有「換了業者」「換了國家」與「分不出來」三種。
 * 位址後面附上地點（國家 · 業者），沒有資料就只有位址。純函式，`ipChange.test.ts` 有測試。
 * Which sentence a device's IP-change notification gets. The backend has already graded the change with its
 * offline GeoIP (`change`): a new address from the same network never arrives here (it is only logged), so there
 * are three cases: another network, another country, and unknown. Each address carries its place when known.
 */
import { placeLabel, type IpGeo } from "./geo.ts";

export type IpChangeKey = "tunnels.ipChangedToast" | "tunnels.ipChangedNetworkToast" | "tunnels.ipChangedCountryToast";

/** 通知的 payload（`{tunnel_name, ip, previous_ip, change, geo, previous_geo}`）；欄位都當不可信的輸入檢查。/ The notification payload, checked as untrusted input. */
export type IpChangePayload = Record<string, unknown>;

const geoOf = (v: unknown): IpGeo | null => (v && typeof v === "object" ? (v as IpGeo) : null);
const withPlace = (ip: string, geo: unknown, locale: string): string => [ip, placeLabel(geoOf(geo), locale)].filter(Boolean).join(", ");

/** 沒有新舊位址（舊後端 / 壞掉的訊息）= null：不提示。/ null without both addresses: nothing to say. */
export function ipChangeNotice(msg: IpChangePayload, locale: string): { key: IpChangeKey; vars: { name: string; ip: string; previous: string } } | null {
    if (typeof msg.ip !== "string" || typeof msg.previous_ip !== "string") return null;
    const key: IpChangeKey = msg.change === "country" ? "tunnels.ipChangedCountryToast" : msg.change === "network" ? "tunnels.ipChangedNetworkToast" : "tunnels.ipChangedToast";
    return {
        key,
        vars: {
            name: typeof msg.tunnel_name === "string" ? msg.tunnel_name : "",
            ip: withPlace(msg.ip, msg.geo, locale),
            previous: withPlace(msg.previous_ip, msg.previous_geo, locale),
        },
    };
}
