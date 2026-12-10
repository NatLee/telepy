/**
 * ssh config 端點的網址：單台 `/tunnels/server/config/{id}`、多台 `/tunnels/server/config`。一律帶 `transport=auto`
 * ——每個地方拿到的伺服器區塊都一樣：先走 Telepy 的 SSH port，連不上改走網頁 port（筆電上的 telepy-carrier），
 * 沒有哪一頁可以另外選。後端沒給 transport 時只走 SSH 的 port，那是留給舊版 CLI 的。
 * The ssh config endpoint's URL: one device `/tunnels/server/config/{id}`, several `/tunnels/server/config`. Always
 * with `transport=auto`, so every page gets the same server stanza: Telepy's SSH port first, its web port when that
 * doesn't answer (telepy-carrier on the laptop); no page picks another way. Without transport the backend keeps to the
 * SSH port, which is left for older CLIs.
 */
export function configPath(tunnelId: number | null, params: Record<string, string | number | undefined> = {}): string {
    const q = new URLSearchParams();
    for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== "") q.set(k, String(v));
    q.set("transport", "auto");
    return `/tunnels/server/config${tunnelId === null ? "" : `/${tunnelId}`}?${q.toString()}`;
}
