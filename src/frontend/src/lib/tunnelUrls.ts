/**
 * Terminal page URL builder and shared types.
 * Centralizes URL construction for terminal/browser/files entry points.
 */

/** The three possible main views on the terminal page. */
export type TerminalMainView = "terminal" | "browser" | "files";

/**
 * 這個網址一進終端機頁就要開 shell 嗎：來看檔案或瀏覽器的不開（終端機那邊有「啟動終端機」），其他都開；工具箱要把指令
 * 送進 shell，所以也開。
 * Whether arriving at the terminal page with this address opens a shell: not when it asks for the files or the
 * browser (the terminal view then has its own start button), otherwise yes; the toolbox sends into a shell, so it does.
 */
export function opensShellOnArrival(mainView: string | null, toolbox: boolean): boolean {
    return toolbox || (mainView !== "files" && mainView !== "browser");
}

/**
 * Build the URL for the terminal page.
 * @param tunnel - Object with tunnel id and reverse_port.
 * @param options - Optional mainView to open a specific tab; `lanHost` (+ `lanUser`, `lanAuth` = how that hop
 *   logs in, see lib/lanAuth.ts, `lanAccount` = the device account the hop goes through) opens the shell on a machine of the device's LAN, reached through the device.
 *   `browserUrl` (with `mainView: "browser"`) starts the remote browser on that page at once (a LAN host's web page);
 *   `account` = the device account to start with when no LAN host is given.
 */
export function getTerminalPageUrl(
    tunnel: { id: number; reverse_port: number },
    options?: { mainView?: TerminalMainView; lanHost?: number; lanUser?: string; lanAuth?: string; lanAccount?: string; browserUrl?: string; account?: string }
): string {
    let url = `/tunnels/terminal?serverId=${tunnel.id}&port=${tunnel.reverse_port}`;
    if (options?.mainView && options.mainView !== "terminal") {
        url += `&mainView=${options.mainView}`;
    }
    if (options?.lanHost !== undefined) {
        url += `&lanHost=${options.lanHost}`;
        if (options.lanUser) url += `&lanUser=${encodeURIComponent(options.lanUser)}`;
        if (options.lanAuth) url += `&lanAuth=${encodeURIComponent(options.lanAuth)}`;
        if (options.lanAccount) url += `&lanAccount=${encodeURIComponent(options.lanAccount)}`;
    } else if (options?.account) {
        url += `&account=${encodeURIComponent(options.account)}`;
    }
    if (options?.browserUrl && options.mainView === "browser") url += `&browserUrl=${encodeURIComponent(options.browserUrl)}`;
    return url;
}

/**
 * 連線選擇器選好之後的網址：選的裝置帳號一定帶上（區網主機時是經過裝置那一跳的帳號），不然終端機頁會改用預設帳號。
 * The address for what the connect picker holds. The picked device account always goes along (for a LAN host it is the
 * account of the hop through the device); without it the terminal page would log in with the default one.
 */
export function pickedTerminalUrl(
    tunnel: { id: number; reverse_port: number },
    pick: { account: string; lan?: { host: number; login: string; auth?: string } },
): string {
    const account = pick.account || undefined;
    if (!pick.lan) return getTerminalPageUrl(tunnel, { account });
    return getTerminalPageUrl(tunnel, { lanHost: pick.lan.host, lanUser: pick.lan.login || undefined, lanAuth: pick.lan.auth, lanAccount: account });
}
