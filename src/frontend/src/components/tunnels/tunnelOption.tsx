/**
 * 下拉選單裡的一條通道。全站的通道選單都用這一個，所以同名的裝置在哪裡都分得出來：
 * 名稱前是連線狀態的點（知道才畫），名稱後的灰字是 `:連接埠`（不知道連接埠時是 `#編號`）、擁有者、補充說明。
 * 搜尋框也會找這些灰字，所以打連接埠或擁有者就找得到。
 *
 * One tunnel in a dropdown. Every tunnel menu on the site uses this, so devices with the same name can
 * be told apart anywhere: a status dot before the name (only when known), and after it in grey the
 * `:port` (`#id` when the port is not known), the owner and a note. The search box looks at the grey
 * text too, so typing a port or an owner finds it.
 */
import * as React from "react";

export interface TunnelOptionInput {
    id: number;
    name: string | null;
    port?: number | null;
    owner?: string | null;
    /** undefined / null = 不知道，不畫點。/ undefined / null = not known, no dot. */
    online?: boolean | null;
    /** 接在最後的補充（例如「離線」「不允許」）。/ A last word (e.g. "offline", "not allowed"). */
    note?: string | null;
    /** 名稱後面接的字（例如數量）。/ Text that follows the name (e.g. a count). */
    suffix?: string;
}

export function tunnelHint({ id, port, owner, note }: Pick<TunnelOptionInput, "id" | "port" | "owner" | "note">): string {
    return [port ? `:${port}` : `#${id}`, owner, note].filter(Boolean).join(" · ");
}

export function tunnelOption(tunnel: TunnelOptionInput, value: string | number = tunnel.id): React.ReactElement {
    return (
        <option key={tunnel.id} value={value} data-online={tunnel.online ?? undefined} data-hint={tunnelHint(tunnel)}>
            {tunnel.name ?? `#${tunnel.id}`}
            {tunnel.suffix ?? ""}
        </option>
    );
}
