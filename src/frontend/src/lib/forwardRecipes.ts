/**
 * 指令速查的指令產生器（純函式，無 React）。每個情境把參數組成「片段」：片段 = 幾個 token + 一段說明 key，
 * 所以同一份資料可以同時拿來複製（純文字）、上色顯示、滑過看說明、以及列出「每一段是什麼意思」。
 * Command builder for the command sheet (pure, no React). Each recipe turns its parameters into *segments* —
 * a few tokens plus an explanation key — so one structure drives the copyable text, the coloured display, the
 * hover tooltips and the "what each part means" legend.
 *
 * 連線路徑：你的電腦 →(SSH)→ Telepy gateway →(反向隧道)→ 裝置 sshd。gateway 只允許 direct-tcpip 到
 * localhost:<reverse_port>，所以所有轉發（-L / -R / -D）都是建立在「SSH 到裝置本身」這條連線上。
 * Path: your computer →(SSH)→ Telepy gateway →(reverse tunnel)→ the device's sshd. The gateway only allows
 * direct-tcpip to localhost:<reverse_port>, so every forward (-L / -R / -D) rides an SSH session to the device.
 */
import type { TranslationKey } from "@/locales/en";

export type RecipeId = "local" | "lan" | "socks" | "remote" | "jump" | "copy" | "rustdesk" | "vpn" | "vpnNet";

/**
 * 怎麼跑：telepy = Telepy 的 CLI（`telepy forward` / `telepy ssh`，自己寫 ssh config，不碰 ~/.ssh/config）；
 * alias = 用 ~/.ssh/config 的 Host 別名；direct = 不需要 config 的單行指令（-J 經 Telepy）。
 * How it runs: telepy = Telepy's CLI (`telepy forward` / `telepy ssh`, writes its own ssh config, never touches
 * ~/.ssh/config); alias = the Host alias in ~/.ssh/config; direct = a one-line command needing no config (-J via Telepy).
 */
export type ConnectMode = "telepy" | "alias" | "direct";

export const CONNECT_MODES: readonly ConnectMode[] = ["telepy", "alias", "direct"];

export interface ConnectTarget {
    /** 通道名稱（`telepy` 的目標）。/ The tunnel's name (telepy's target). */
    tunnel: string;
    /** ~/.ssh/config 裡裝置的 Host 別名（後端 sanitize 過）。/ The device's Host alias in ~/.ssh/config. */
    alias: string;
    /** 裝置上的 OS 使用者（目標主機使用者）。/ OS user on the device (target server user). */
    username: string;
    /** Telepy 伺服器主機名稱。/ Telepy server hostname. */
    serverHost: string;
    /** REVERSE_SERVER_SSH_PORT；空字串 = 22。/ The gateway's SSH port; "" means 22. */
    serverPort: string;
    /** 這條隧道在伺服器上的反向埠。/ This tunnel's reverse port on the server. */
    reversePort: number;
    mode: ConnectMode;
}

export interface ForwardOptions {
    background: boolean;
    keepAlive: boolean;
    exitOnFailure: boolean;
}

export type TokenKind = "telepy" | "cmd" | "sub" | "flag" | "value" | "target" | "arg";

export interface Token {
    text: string;
    kind: TokenKind;
}

export interface Explain {
    key: TranslationKey;
    vars?: Record<string, string | number>;
}

export interface Segment {
    tokens: Token[];
    explain?: Explain;
}

export type RecipeParams = Record<string, string>;

export interface FieldDef {
    key: string;
    label: TranslationKey;
    kind: "port" | "text" | "choice";
    choices?: { value: string; label: TranslationKey }[];
}

/** 速查頁把任務分兩組：埠轉發，與連進去 / 搬檔案。/ The sheet groups tasks: port forwarding, and getting in / moving files. */
export type RecipeGroup = "forward" | "reach";

export interface RecipeDef {
    id: RecipeId;
    group: RecipeGroup;
    /** 轉發的方向（`ForwardKinds` 的哪一條）。/ Which way it forwards (the `ForwardKinds` lane). */
    direction?: "local" | "remote" | "socks";
    /** 情境卡片上的旗標徽章（-L / -D …）。/ Flag badge shown on the recipe tile. */
    flag: string;
    title: TranslationKey;
    /** 清單裡用的短名字（標題太長會換行的那幾個）。/ A short name for the list (for the titles long enough to wrap there). */
    short?: TranslationKey;
    fields: FieldDef[];
    defaults: RecipeParams;
    /** 是否為長駐轉發（可加 -f / keep-alive 等選項）。/ Long-running forward that accepts -f / keep-alive options. */
    forwarding: boolean;
    /** 只有 telepy CLI 做得到（單純的 ssh 沒有對應的寫法）。/ Only the telepy CLI can do it (plain ssh has no equivalent). */
    telepyOnly?: boolean;
}

/** 做一件事的兩種工具：Telepy 的 CLI，或系統的 ssh（~/.ssh/config 別名與單行指令都算）。/ The two tools: Telepy's CLI, or the system's ssh (alias or one-liner). */
export type Way = "telepy" | "ssh";

/** 這個任務哪些工具做得到。/ Which tools can do this task. */
export function recipeWays(def: RecipeDef): Way[] {
    return def.telepyOnly ? ["telepy"] : ["telepy", "ssh"];
}

export const RECIPES: RecipeDef[] = [
    {
        id: "local",
        group: "forward",
        direction: "local",
        flag: "-L",
        title: "sheet.recipe.local.title",
        short: "sheet.recipe.local.short",
        fields: [
            { key: "remotePort", label: "sheet.field.devicePort", kind: "port" },
            { key: "localPort", label: "sheet.field.localPort", kind: "port" },
        ],
        defaults: { remotePort: "80", localPort: "8080" },
        forwarding: true,
    },
    {
        id: "lan",
        group: "forward",
        direction: "local",
        flag: "-L",
        title: "sheet.recipe.lan.title",
        short: "sheet.recipe.lan.short",
        fields: [
            { key: "lanHost", label: "sheet.field.lanHost", kind: "text" },
            { key: "lanPort", label: "sheet.field.lanPort", kind: "port" },
            { key: "localPort", label: "sheet.field.localPort", kind: "port" },
        ],
        defaults: { lanHost: "192.168.1.1", lanPort: "443", localPort: "8443" },
        forwarding: true,
    },
    {
        id: "socks",
        group: "forward",
        direction: "socks",
        flag: "-D",
        title: "sheet.recipe.socks.title",
        fields: [{ key: "localPort", label: "sheet.field.proxyPort", kind: "port" }],
        defaults: { localPort: "1080" },
        forwarding: true,
    },
    {
        id: "remote",
        group: "forward",
        direction: "remote",
        flag: "-R",
        title: "sheet.recipe.remote.title",
        fields: [
            { key: "localPort", label: "sheet.field.yourServicePort", kind: "port" },
            { key: "devicePort", label: "sheet.field.deviceListenPort", kind: "port" },
        ],
        defaults: { localPort: "3000", devicePort: "9000" },
        forwarding: true,
    },
    {
        id: "jump",
        group: "reach",
        flag: "-J",
        title: "sheet.recipe.jump.title",
        fields: [
            { key: "lanUser", label: "sheet.field.lanUser", kind: "text" },
            { key: "lanHost", label: "sheet.field.lanHost", kind: "text" },
            { key: "lanPort", label: "sheet.field.lanSshPort", kind: "port" },
        ],
        defaults: { lanUser: "ubuntu", lanHost: "192.168.1.20", lanPort: "22" },
        forwarding: false,
    },
    {
        // VPN 分兩個任務：全部流量走裝置（找 VPN 的人多半要這個，不必先知道裝置後面是哪個網段），和只連一個網段。只有
        // telepy vpn 做得到（ssh 只轉單一埠或給 SOCKS；要這台電腦上的虛擬網卡），裝置上不跑任何東西。
        // The VPN is two tasks: everything through the device (what most people looking for a VPN want, without knowing
        // its subnet first), and one network only. Only telepy vpn does either (ssh forwards one port or gives SOCKS;
        // this needs a network device on this computer); nothing runs on the device.
        id: "vpn",
        group: "reach",
        flag: "--all",
        title: "sheet.recipe.vpn.title",
        short: "sheet.recipe.vpn.short",
        fields: [],
        defaults: {},
        forwarding: false,
        telepyOnly: true,
    },
    {
        id: "vpnNet",
        group: "reach",
        flag: "VPN",
        title: "sheet.recipe.vpnNet.title",
        short: "sheet.recipe.vpnNet.short",
        fields: [{ key: "network", label: "sheet.field.network", kind: "text" }],
        defaults: { network: "192.168.1.0/24" },
        forwarding: false,
        telepyOnly: true,
    },
    {
        id: "copy",
        group: "reach",
        flag: "scp",
        title: "sheet.recipe.copy.title",
        fields: [
            {
                key: "direction",
                label: "sheet.field.direction",
                kind: "choice",
                choices: [
                    { value: "upload", label: "sheet.field.upload" },
                    { value: "download", label: "sheet.field.download" },
                ],
            },
            {
                key: "tool",
                label: "sheet.field.tool",
                kind: "choice",
                choices: [
                    { value: "scp", label: "sheet.field.toolScp" },
                    { value: "rsync", label: "sheet.field.toolRsync" },
                ],
            },
            { key: "localPath", label: "sheet.field.localPath", kind: "text" },
            { key: "remotePath", label: "sheet.field.remotePath", kind: "text" },
        ],
        defaults: { direction: "upload", tool: "scp", localPath: "./project", remotePath: "~/" },
        forwarding: false,
    },
    {
        // RustDesk 的 Direct IP Access（21118）經隧道轉到本機，用 RustDesk 原生 client 連 127.0.0.1。
        // 主機 `localhost` = 裝置自己；區網主機填它的位址。/ RustDesk's Direct IP port forwarded for the native client.
        id: "rustdesk",
        group: "forward",
        direction: "local",
        flag: "-L",
        title: "sheet.recipe.rustdesk.title",
        fields: [
            { key: "lanHost", label: "sheet.field.rustdeskHost", kind: "text" },
            { key: "remotePort", label: "sheet.field.rustdeskPort", kind: "port" },
            { key: "localPort", label: "sheet.field.localPort", kind: "port" },
        ],
        defaults: { lanHost: "localhost", remotePort: "21118", localPort: "21118" },
        forwarding: true,
    },
];

export const RECIPE_BY_ID: Record<RecipeId, RecipeDef> = Object.fromEntries(RECIPES.map((r) => [r.id, r])) as Record<RecipeId, RecipeDef>;

/** -L 常用服務預設（裝置埠 → 本機埠；本機避開需要管理員權限的 <1024）。/ Common -L presets (device → local port). */
export const LOCAL_PRESETS: { label: string; remotePort: string; localPort: string }[] = [
    { label: "HTTP", remotePort: "80", localPort: "8080" },
    { label: "HTTPS", remotePort: "443", localPort: "8443" },
    { label: "Dev 3000", remotePort: "3000", localPort: "3000" },
    { label: "Jupyter", remotePort: "8888", localPort: "8888" },
    { label: "RustDesk", remotePort: "21118", localPort: "21118" },
    { label: "PostgreSQL", remotePort: "5432", localPort: "15432" },
    { label: "MySQL", remotePort: "3306", localPort: "13306" },
    { label: "Redis", remotePort: "6379", localPort: "16379" },
    { label: "RDP", remotePort: "3389", localPort: "13389" },
    { label: "VNC", remotePort: "5900", localPort: "15900" },
];

export function isValidPort(value: string): boolean {
    if (!/^\d{1,5}$/.test(value)) return false;
    const n = Number(value);
    return n >= 1 && n <= 65535;
}

export function isValidHost(value: string): boolean {
    return /^[A-Za-z0-9._:\[\]-]+$/.test(value);
}

/** 非法 / 空值時退回預設，指令永遠可以跑。/ Fall back to the default so the command always stays runnable. */
function port(params: RecipeParams, key: string, def: RecipeDef): string {
    const v = (params[key] ?? "").trim();
    return isValidPort(v) ? v : def.defaults[key];
}

function host(params: RecipeParams, key: string, def: RecipeDef): string {
    const v = (params[key] ?? "").trim();
    return v && isValidHost(v) ? v : def.defaults[key];
}

function text(params: RecipeParams, key: string, def: RecipeDef): string {
    const v = (params[key] ?? "").trim();
    return v || def.defaults[key];
}

/**
 * 把表單值換成「實際會用到的值」（非法 / 空值退回預設），流程圖與說明文字跟指令用同一套值。
 * Resolve form values to what the command actually uses (invalid / empty → default), so the diagram and hints match.
 */
export function resolveParams(id: RecipeId, params: RecipeParams): RecipeParams {
    const def = RECIPE_BY_ID[id];
    const out: RecipeParams = { ...def.defaults };
    for (const f of def.fields) {
        if (f.kind === "port") out[f.key] = port(params, f.key, def);
        else if (f.kind === "choice") out[f.key] = f.choices?.some((c) => c.value === params[f.key]) ? params[f.key] : def.defaults[f.key];
        else if (f.key === "lanHost") out[f.key] = host(params, f.key, def);
        else out[f.key] = text(params, f.key, def);
    }
    return out;
}

/** POSIX shell 引號：安全字元原樣輸出，其他用單引號包起來。/ POSIX quoting: safe words as-is, others single-quoted. */
export function shq(value: string): string {
    if (/^[A-Za-z0-9_@%+=:,./~-]+$/.test(value)) return value;
    return `'${value.replace(/'/g, `'\\''`)}'`;
}

const tok = (text: string, kind: TokenKind): Token => ({ text, kind });

/** `telepy@host[:port]`：-J 的 Telepy 伺服器跳板。/ The Telepy server as a -J hop. */
export function jumpServerSpec(target: ConnectTarget): string {
    return target.serverPort && target.serverPort !== "22"
        ? `telepy@${target.serverHost}:${target.serverPort}`
        : `telepy@${target.serverHost}`;
}

/** 連到裝置本身的目標片段（別名，或 -J … -p … user@localhost）。/ Segments that address the device itself. */
function deviceTarget(target: ConnectTarget): Segment[] {
    if (target.mode === "alias") {
        return [{ tokens: [tok(target.alias, "target")], explain: { key: "sheet.explain.alias", vars: { alias: target.alias, user: target.username } } }];
    }
    return [
        { tokens: [tok("-J", "flag"), tok(jumpServerSpec(target), "value")], explain: { key: "sheet.explain.jumpServer" } },
        {
            tokens: [tok("-p", "flag"), tok(String(target.reversePort), "value"), tok(`${target.username}@localhost`, "target")],
            explain: { key: "sheet.explain.directTarget", vars: { port: target.reversePort, user: target.username } },
        },
    ];
}

function forwardOptionSegments(options: ForwardOptions): Segment[] {
    const out: Segment[] = [{ tokens: [tok("-N", "flag")], explain: { key: "sheet.explain.noShell" } }];
    if (options.background) out.push({ tokens: [tok("-f", "flag")], explain: { key: "sheet.explain.background" } });
    if (options.keepAlive) out.push({ tokens: [tok("-o", "flag"), tok("ServerAliveInterval=30", "value")], explain: { key: "sheet.explain.keepAlive" } });
    if (options.exitOnFailure) out.push({ tokens: [tok("-o", "flag"), tok("ExitOnForwardFailure=yes", "value")], explain: { key: "sheet.explain.exitOnFailure" } });
    return out;
}

const SSH: Segment = { tokens: [tok("ssh", "cmd")], explain: { key: "sheet.explain.ssh" } };

/**
 * 轉發規格（-L / -R / -D 的參數）；背景執行時拿來給 `pkill -f` 比對。
 * The forward spec (the -L / -R / -D argument); also the `pkill -f` pattern for background runs.
 */
export function forwardSpec(id: RecipeId, params: RecipeParams): string | null {
    const def = RECIPE_BY_ID[id];
    switch (id) {
        case "local":
            return `${port(params, "localPort", def)}:localhost:${port(params, "remotePort", def)}`;
        case "lan":
            return `${port(params, "localPort", def)}:${host(params, "lanHost", def)}:${port(params, "lanPort", def)}`;
        case "socks":
            return `-D ${port(params, "localPort", def)}`;
        case "remote":
            return `${port(params, "devicePort", def)}:localhost:${port(params, "localPort", def)}`;
        case "rustdesk":
            return `${port(params, "localPort", def)}:${host(params, "lanHost", def)}:${port(params, "remotePort", def)}`;
        default:
            return null;
    }
}

/**
 * `telepy` 的目標：`<通道>@<帳號>`（shell 引號包過）。/ telepy's target: `<tunnel>@<account>`, shell-quoted.
 */
export function cliTarget(target: ConnectTarget): string {
    return shq(`${target.tunnel}@${target.username}`);
}

/** 搬檔案選 rsync 時對到的 CLI 範例。/ The CLI example the copy task equals when the tool is rsync. */
export const TELEPY_RSYNC_EXAMPLE = "rsync";

/** 用預設值時，`telepy` 跑法產生的就是這個 CLI 範例（`src/cli/src/examples/catalogue.rs`；測試比對）。/ The CLI example the telepy way equals with the defaults (tested). */
export const TELEPY_EXAMPLE: Partial<Record<RecipeId, string>> = {
    local: "forward",
    lan: "forwardLan",
    socks: "forwardSocks",
    remote: "forwardRemote",
    rustdesk: "forwardRustdesk",
    jump: "lanShell",
    copy: "scp",
    vpn: "vpnAll",
    vpnNet: "vpn",
};

const TELEPY: Segment = { tokens: [tok("telepy", "telepy")], explain: { key: "sheet.explain.telepy" } };

function telepyTarget(target: ConnectTarget): Segment {
    return { tokens: [tok(cliTarget(target), "target")], explain: { key: "sheet.explain.telepyTarget", vars: { tunnel: target.tunnel, user: target.username } } };
}

/** `telepy forward <目標> <主機>:<埠> --local <本機埠>`。/ `telepy forward <target> <host>:<port> --local <local port>`. */
function telepyForward(target: ConnectTarget, host: string, port: string, local: string): Segment[] {
    return [
        TELEPY,
        { tokens: [tok("forward", "sub")], explain: { key: "sheet.explain.telepyForward" } },
        telepyTarget(target),
        { tokens: [tok(`${host}:${port}`, "value")], explain: { key: "sheet.explain.telepyTo", vars: { host, port } } },
        { tokens: [tok("--local", "flag"), tok(local, "value")], explain: { key: "sheet.explain.telepyLocal", vars: { port: local } } },
    ];
}

/**
 * `telepy ssh` 連到裝置後面那台機器的目標：`<裝置那段>/<登入>@<主機>[:port]`（CLI 的 `target::ssh_target` 讀的寫法）。
 * 22 不寫（`writePort` = 一律寫：CLI 對沒寫 port 的主機會用它存的那個，表單上填的 22 不寫出來就可能變成別的）；
 * IPv6 加中括號；整段當成一個字加引號。沒有登入帳號就不寫 `<登入>@`（CLI 用那台主機存的，或 ssh 的預設）。
 * The target of `telepy ssh` for a machine behind the device: `<device part>/<login>@<host>[:port]` (what the CLI's
 * `target::ssh_target` reads). 22 is left out (`writePort` = always written: for a host without a written port the
 * CLI uses the one saved for it, so a 22 from a form that is not written may turn into another); IPv6 goes in
 * brackets; the whole is quoted as one word. Without a
 * login no `<login>@` is written (the CLI uses the one saved for that host, or ssh's default).
 * null = 寫不成這個形式：裝置那段或登入裡有 `/`，會被讀成主機的開頭，或整個字讀成那台裝置（CLI 的 `keeps_its_slash`）。
 * null = it can't be written so: a `/` in the device part or in the login would be read as where the host begins, or the
 * whole word as that device (the CLI's `keeps_its_slash`).
 */
export function lanShellTarget(devicePart: string, login: string, host: string, port: string | number, writePort = false): string | null {
    if (devicePart.includes("/") || login.includes("/")) return null;
    // 已經加了中括號的 IPv6 不再加一層。/ An IPv6 address already in brackets gets no second pair.
    const bare = host.replace(/^\[(.*)\]$/, "$1");
    const address = bare.includes(":") ? `[${bare}]` : bare;
    const at = `${login ? `${login}@` : ""}${address}${String(port) === "22" && !writePort ? "" : `:${port}`}`;
    return shq(`${devicePart}/${at}`);
}

/** 寫完整的 IP 位址（IPv6 加不加中括號都算）。/ An IP address written in full (IPv6 with or without its brackets). */
function isIpAddress(host: string): boolean {
    const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host);
    if (v4) return v4.slice(1).every((part) => String(Number(part)) === part && Number(part) <= 255);
    try {
        return host.includes(":") && new URL(`http://[${host.replace(/^\[(.*)\]$/, "$1")}]/`).hostname !== "";
    } catch {
        return false;
    }
}

/**
 * 「跳到區網主機」在 telepy 跑法裡的那一個字；null = 要走裝置自己的 ssh。CLI 認得的主機是位址和它清單裡的，這一頁不知道
 * 清單上有哪些：填的是名稱時，只有裝置那邊查得到它。
 * The one word of "hop to a LAN host" the telepy way; null = it takes the device's own ssh. The CLI knows a host by its
 * address or from its list, which this page doesn't have: a name typed here is found on the device's side only.
 */
export function telepyJumpTarget(params: RecipeParams, target: ConnectTarget): string | null {
    const def = RECIPE_BY_ID.jump;
    const h = host(params, "lanHost", def);
    return isIpAddress(h) ? lanShellTarget(`${target.tunnel}@${target.username}`, text(params, "lanUser", def), h, port(params, "lanPort", def), true) : null;
}

function telepySsh(target: ConnectTarget): Segment[] {
    return [TELEPY, { tokens: [tok("ssh", "sub")], explain: { key: "sheet.explain.telepySsh" } }, telepyTarget(target)];
}

/**
 * telepy 跑法：一個埠用 `telepy forward`（等到接得通、印出網址），SOCKS / 反向用 `telepy ssh -N`，區網主機用
 * `telepy ssh <通道>/<登入>@<位址>`（斜線的寫法說不了的用裝置自己的 ssh，`--ssh-opt -t` 給它一個終端機：[`telepyJumpTarget`]），
 * 搬檔案用 `telepy scp` 或 `telepy rsync`。轉發的選項（-f、keep-alive）在這裡不用：CLI 自己處理。
 * The telepy way: one port = `telepy forward` (waits until it answers, prints the address), SOCKS / reverse =
 * `telepy ssh -N`, a LAN host = `telepy ssh <tunnel>/<login>@<address>` (what the slash form can't say goes through the
 * device's own ssh, with a terminal from `--ssh-opt -t`: [`telepyJumpTarget`]), files = `telepy scp` or `telepy rsync`.
 * The forwarding options (-f, keep-alive) don't apply: the CLI handles those itself.
 */
function telepySegments(id: RecipeId, params: RecipeParams, target: ConnectTarget): Segment[] {
    const def = RECIPE_BY_ID[id];
    switch (id) {
        case "local":
            return telepyForward(target, "localhost", port(params, "remotePort", def), port(params, "localPort", def));
        case "lan":
            return telepyForward(target, host(params, "lanHost", def), port(params, "lanPort", def), port(params, "localPort", def));
        case "rustdesk":
            return telepyForward(target, host(params, "lanHost", def), port(params, "remotePort", def), port(params, "localPort", def));
        case "socks": {
            const lp = port(params, "localPort", def);
            return [...telepySsh(target), { tokens: [tok("-N", "flag")], explain: { key: "sheet.explain.noShell" } }, { tokens: [tok("-D", "flag"), tok(lp, "value")], explain: { key: "sheet.explain.dynamicForward", vars: { port: lp } } }];
        }
        case "remote": {
            const lp = port(params, "localPort", def);
            const dp = port(params, "devicePort", def);
            return [
                ...telepySsh(target),
                { tokens: [tok("-N", "flag")], explain: { key: "sheet.explain.noShell" } },
                { tokens: [tok("-R", "flag"), tok(`${dp}:localhost:${lp}`, "value")], explain: { key: "sheet.explain.remoteForward", vars: { devicePort: dp, localPort: lp } } },
            ];
        }
        case "jump": {
            const user = text(params, "lanUser", def);
            const h = host(params, "lanHost", def);
            const p = port(params, "lanPort", def);
            const lan = telepyJumpTarget(params, target);
            if (lan === null) {
                const inner = [tok("ssh", "cmd"), ...(p !== "22" ? [tok("-p", "flag"), tok(p, "value")] : []), tok(`${shq(user)}@${h}`, "target")];
                return [
                    ...telepySsh(target),
                    { tokens: [tok("--ssh-opt", "flag"), tok("-t", "value")], explain: { key: "sheet.explain.telepyTty" } },
                    { tokens: [tok("--", "arg"), ...inner], explain: { key: "sheet.explain.telepyHop", vars: { user, host: h } } },
                ];
            }
            return [
                TELEPY,
                { tokens: [tok("ssh", "sub")], explain: { key: "sheet.explain.telepySsh" } },
                { tokens: [tok(lan, "target")], explain: { key: "sheet.explain.telepyLanTarget", vars: { tunnel: target.tunnel, user, host: h } } },
            ];
        }
        case "vpn":
            return [TELEPY, { tokens: [tok("vpn", "sub")], explain: { key: "sheet.explain.telepyVpn" } }, telepyTarget(target), { tokens: [tok("--all", "flag")], explain: { key: "sheet.explain.vpnAll" } }];
        case "vpnNet": {
            const net = text(params, "network", def);
            return [TELEPY, { tokens: [tok("vpn", "sub")], explain: { key: "sheet.explain.telepyVpn" } }, telepyTarget(target), { tokens: [tok(shq(net), "value")], explain: { key: "sheet.explain.vpnNetwork", vars: { net } } }];
        }
        case "copy": {
            const upload = (params.direction ?? def.defaults.direction) !== "download";
            const localPath = text(params, "localPath", def);
            const remotePath = text(params, "remotePath", def);
            const local: Segment = { tokens: [tok(shq(localPath), "arg")], explain: { key: upload ? "sheet.explain.copyFromLocal" : "sheet.explain.copyToLocal", vars: { path: localPath } } };
            const remote: Segment = { tokens: [tok(`${cliTarget(target)}:${shq(remotePath)}`, "target")], explain: { key: upload ? "sheet.explain.copyToDevice" : "sheet.explain.copyFromDevice", vars: { path: remotePath } } };
            const [src, dst] = upload ? [local, remote] : [remote, local];
            if ((params.tool ?? def.defaults.tool) === "rsync") {
                return [TELEPY, { tokens: [tok("rsync", "sub"), tok("-az", "flag")], explain: { key: "sheet.explain.telepyRsync" } }, src, dst];
            }
            return [TELEPY, { tokens: [tok("scp", "sub"), tok("-r", "flag")], explain: { key: "sheet.explain.telepyScp" } }, src, dst];
        }
    }
}

export function buildSegments(id: RecipeId, params: RecipeParams, target: ConnectTarget, options: ForwardOptions): Segment[] {
    if (target.mode === "telepy") return telepySegments(id, params, target);
    const def = RECIPE_BY_ID[id];
    switch (id) {
        case "local": {
            const lp = port(params, "localPort", def);
            const rp = port(params, "remotePort", def);
            return [
                SSH,
                ...forwardOptionSegments(options),
                { tokens: [tok("-L", "flag"), tok(`${lp}:localhost:${rp}`, "value")], explain: { key: "sheet.explain.localForward", vars: { localPort: lp, host: "localhost", remotePort: rp } } },
                ...deviceTarget(target),
            ];
        }
        case "lan": {
            const lp = port(params, "localPort", def);
            const h = host(params, "lanHost", def);
            const rp = port(params, "lanPort", def);
            return [
                SSH,
                ...forwardOptionSegments(options),
                { tokens: [tok("-L", "flag"), tok(`${lp}:${h}:${rp}`, "value")], explain: { key: "sheet.explain.localForward", vars: { localPort: lp, host: h, remotePort: rp } } },
                ...deviceTarget(target),
            ];
        }
        case "rustdesk": {
            const lp = port(params, "localPort", def);
            const h = host(params, "lanHost", def);
            const rp = port(params, "remotePort", def);
            return [
                SSH,
                ...forwardOptionSegments(options),
                { tokens: [tok("-L", "flag"), tok(`${lp}:${h}:${rp}`, "value")], explain: { key: "sheet.explain.localForward", vars: { localPort: lp, host: h, remotePort: rp } } },
                ...deviceTarget(target),
            ];
        }
        case "socks": {
            const lp = port(params, "localPort", def);
            return [
                SSH,
                ...forwardOptionSegments(options),
                { tokens: [tok("-D", "flag"), tok(lp, "value")], explain: { key: "sheet.explain.dynamicForward", vars: { port: lp } } },
                ...deviceTarget(target),
            ];
        }
        case "remote": {
            const lp = port(params, "localPort", def);
            const dp = port(params, "devicePort", def);
            return [
                SSH,
                ...forwardOptionSegments(options),
                { tokens: [tok("-R", "flag"), tok(`${dp}:localhost:${lp}`, "value")], explain: { key: "sheet.explain.remoteForward", vars: { devicePort: dp, localPort: lp } } },
                ...deviceTarget(target),
            ];
        }
        case "jump": {
            const user = text(params, "lanUser", def);
            const h = host(params, "lanHost", def);
            const p = port(params, "lanPort", def);
            const hop: Segment = target.mode === "alias"
                ? { tokens: [tok("-J", "flag"), tok(target.alias, "value")], explain: { key: "sheet.explain.jumpDevice", vars: { alias: target.alias } } }
                : {
                    tokens: [tok("-J", "flag"), tok(`${jumpServerSpec(target)},${target.username}@localhost:${target.reversePort}`, "value")],
                    explain: { key: "sheet.explain.jumpChain", vars: { user: target.username } },
                };
            const out: Segment[] = [SSH, hop];
            if (p !== "22") out.push({ tokens: [tok("-p", "flag"), tok(p, "value")], explain: { key: "sheet.explain.lanPort", vars: { port: p } } });
            out.push({ tokens: [tok(`${shq(user)}@${h}`, "target")], explain: { key: "sheet.explain.lanTarget", vars: { user, host: h } } });
            return out;
        }
        case "vpn":
        case "vpnNet":
            // 三種跑法都是同一個 telepy 指令。/ The same telepy command in every way.
            return telepySegments(id, params, target);
        case "copy": {
            const upload = (params.direction ?? def.defaults.direction) !== "download";
            const rsync = (params.tool ?? def.defaults.tool) === "rsync";
            const localPath = text(params, "localPath", def);
            const remotePath = text(params, "remotePath", def);
            const remoteHost = target.mode === "alias" ? target.alias : `${target.username}@localhost`;
            const local: Segment = { tokens: [tok(shq(localPath), "arg")], explain: { key: upload ? "sheet.explain.copyFromLocal" : "sheet.explain.copyToLocal", vars: { path: localPath } } };
            const remote: Segment = { tokens: [tok(`${remoteHost}:${shq(remotePath)}`, "target")], explain: { key: upload ? "sheet.explain.copyToDevice" : "sheet.explain.copyFromDevice", vars: { path: remotePath } } };
            const [src, dst] = upload ? [local, remote] : [remote, local];
            if (rsync) {
                const out: Segment[] = [{ tokens: [tok("rsync", "cmd"), tok("-avz", "flag"), tok("--progress", "flag")], explain: { key: "sheet.explain.rsync" } }];
                if (target.mode === "direct") {
                    out.push({
                        tokens: [tok("-e", "flag"), tok(`"ssh -J ${jumpServerSpec(target)} -p ${target.reversePort}"`, "value")],
                        explain: { key: "sheet.explain.rsyncShell", vars: { port: target.reversePort } },
                    });
                }
                return [...out, src, dst];
            }
            const out: Segment[] = [{ tokens: [tok("scp", "cmd"), tok("-r", "flag")], explain: { key: "sheet.explain.scp" } }];
            if (target.mode === "direct") {
                out.push({ tokens: [tok("-J", "flag"), tok(jumpServerSpec(target), "value")], explain: { key: "sheet.explain.jumpServer" } });
                out.push({ tokens: [tok("-P", "flag"), tok(String(target.reversePort), "value")], explain: { key: "sheet.explain.scpPort", vars: { port: target.reversePort } } });
            }
            return [...out, src, dst];
        }
    }
}

/**
 * 每段長說明對應的「短標籤」：註解式指令（像 explainshell）在每段底下只放幾個字，長說明留給 hover。
 * Short label for each long explanation: the annotated command (explainshell-style) shows a few words under
 * every part and keeps the long sentence for hover.
 */
export const SHORT_LABEL: Partial<Record<TranslationKey, TranslationKey>> = {
    "sheet.explain.ssh": "sheet.part.ssh",
    "sheet.explain.noShell": "sheet.part.noShell",
    "sheet.explain.background": "sheet.part.background",
    "sheet.explain.keepAlive": "sheet.part.keepAlive",
    "sheet.explain.exitOnFailure": "sheet.part.exitOnFailure",
    "sheet.explain.localForward": "sheet.part.localForward",
    "sheet.explain.dynamicForward": "sheet.part.dynamicForward",
    "sheet.explain.remoteForward": "sheet.part.remoteForward",
    "sheet.explain.alias": "sheet.part.alias",
    "sheet.explain.jumpServer": "sheet.part.jumpServer",
    "sheet.explain.directTarget": "sheet.part.directTarget",
    "sheet.explain.jumpDevice": "sheet.part.jumpDevice",
    "sheet.explain.jumpChain": "sheet.part.jumpChain",
    "sheet.explain.lanPort": "sheet.part.lanPort",
    "sheet.explain.lanTarget": "sheet.part.lanTarget",
    "sheet.explain.scp": "sheet.part.scp",
    "sheet.explain.scpPort": "sheet.part.scpPort",
    "sheet.explain.rsync": "sheet.part.rsync",
    "sheet.explain.rsyncShell": "sheet.part.rsyncShell",
    "sheet.explain.copyFromLocal": "sheet.part.copyFromLocal",
    "sheet.explain.copyToLocal": "sheet.part.copyToLocal",
    "sheet.explain.copyToDevice": "sheet.part.copyToDevice",
    "sheet.explain.copyFromDevice": "sheet.part.copyFromDevice",
    "sheet.explain.copyToLanHost": "sheet.part.copyToLanHost",
    "sheet.explain.copyFromLanHost": "sheet.part.copyFromLanHost",
    "sheet.explain.remoteCommand": "sheet.part.remoteCommand",
    "sheet.explain.telepy": "sheet.part.telepy",
    "sheet.explain.telepyForward": "sheet.part.telepyForward",
    "sheet.explain.telepySsh": "sheet.part.telepySsh",
    "sheet.explain.telepyScp": "sheet.part.telepyScp",
    "sheet.explain.telepyRsync": "sheet.part.rsync",
    "sheet.explain.telepyTarget": "sheet.part.telepyTarget",
    "sheet.explain.telepyTo": "sheet.part.telepyTo",
    "sheet.explain.telepyLocal": "sheet.part.telepyLocal",
    "sheet.explain.telepyTty": "sheet.part.telepyTty",
    "sheet.explain.telepyHop": "sheet.part.telepyHop",
    "sheet.explain.telepyLanTarget": "sheet.part.telepyLanTarget",
    "sheet.explain.telepyVpn": "sheet.part.telepyVpn",
    "sheet.explain.vpnNetwork": "sheet.part.vpnNetwork",
    "sheet.explain.vpnAll": "sheet.part.vpnAll",
};

export function segmentsToString(segments: Segment[]): string {
    return segments.flatMap((s) => s.tokens.map((t) => t.text)).join(" ");
}

/** 開 shell / 執行單一指令（速查表的額外兩列）。/ Open a shell / run one command (extra quick-reference rows). */
export function shellSegments(target: ConnectTarget, command?: string): Segment[] {
    if (target.mode === "telepy") {
        const out = telepySsh(target);
        if (command) out.push({ tokens: [tok("--", "arg"), tok(command, "arg")], explain: { key: "sheet.explain.remoteCommand" } });
        return out;
    }
    const out: Segment[] = [SSH, ...deviceTarget(target)];
    if (command) out.push({ tokens: [tok(shq(command), "arg")], explain: { key: "sheet.explain.remoteCommand" } });
    return out;
}
