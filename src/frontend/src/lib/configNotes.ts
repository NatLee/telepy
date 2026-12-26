/**
 * SSH 設定對話框裡，每一行旁邊那句說明是哪一句（純函式，有單元測試）。
 * 裝置區塊有兩種寫法：`HostName <通道名稱>` / `Port 22`（Telepy 靠名稱找通道），以及後端的 `tunnel_name::ssh_safe`
 * 不收的名稱用的 `HostName localhost` / `Port <通道的埠>`（Telepy 靠埠找通道）。兩種寫法的 HostName 與 Port 意思不同，
 * 說明要跟著換。說明本身不講為什麼是這種寫法：原因不只一種（ssh 不收的字元、ssh 會讀成位址的數字、名稱就叫 localhost）。
 *
 * Which note stands beside a line of the SSH config dialog (pure, unit-tested). A device block comes in two forms:
 * `HostName <tunnel name>` / `Port 22`, where Telepy finds the tunnel by its name, and, for a name the backend's
 * `tunnel_name::ssh_safe` refuses, `HostName localhost` / `Port <the tunnel's port>`, where Telepy finds it by the
 * port. HostName and Port mean different things in the two, so their notes differ. The notes give no reason for the
 * form, because there are several: characters ssh refuses, digits ssh reads as an address, a tunnel called localhost.
 */

import type { TranslationKey } from "../locales/en.ts";
import type { ConfigStanza } from "./sshConfig.ts";

/** 區塊是哪一種：① 連到 Telepy 的，② 連到裝置的。/ Which block: ① the one to Telepy, ② a device's. */
export type ConfigPart = "server" | "device";

const NOTES: Record<ConfigPart, Record<string, TranslationKey>> = {
    server: {
        host: "config.line.serverHost",
        hostname: "config.line.serverHostName",
        port: "config.line.serverPort",
        user: "config.line.serverUser",
        compression: "config.line.compression",
        stricthostkeychecking: "config.line.strictHostKeyChecking",
        userknownhostsfile: "config.line.userKnownHostsFile",
        hostkeyalias: "config.line.hostKeyAlias",
        proxycommand: "config.line.serverProxyCommand",
    },
    device: {
        host: "config.line.deviceHost",
        hostname: "config.line.deviceHostName",
        port: "config.line.devicePort",
        user: "config.line.deviceUser",
        compression: "config.line.compression",
        stricthostkeychecking: "config.line.strictHostKeyChecking",
        userknownhostsfile: "config.line.deviceKnownHostsFile",
        hostkeyalias: "config.line.deviceHostKeyAlias",
        proxycommand: "config.line.deviceProxyCommand",
    },
};

/** StrictHostKeyChecking 的值換說法：伺服器 / 裝置各一句。/ What a StrictHostKeyChecking value means, per block. */
const STRICT: Record<ConfigPart, Partial<Record<string, TranslationKey>>> = {
    server: { yes: "config.line.strictHostKeyCheckingYes" },
    device: { yes: "config.line.deviceStrictYes", "accept-new": "config.line.deviceStrictAcceptNew" },
};

const value = (s: ConfigStanza, key: string) => s.options.find((o) => o.key.toLowerCase() === key)?.value;

/**
 * 這個裝置區塊是不是靠埠找通道的寫法（後端 `scripts::render_client_config` 給 `ssh_safe` 不收的名稱寫
 * `HostName localhost`；沒有通道的名稱會讓名稱寫法出現 localhost，因為叫 localhost 的通道也是這種寫法）。
 * Whether a device block is in the by-port form (`scripts::render_client_config` writes `HostName localhost` for a
 * name `ssh_safe` refuses; no tunnel's name puts localhost into the name form, since a tunnel called localhost gets
 * this form too).
 */
export function reachedByPort(s: ConfigStanza): boolean {
    return value(s, "hostname")?.toLowerCase() === "localhost";
}

/** 一行 Port 講的那些裝置，Telepy 是靠什麼找到通道的。/ What Telepy finds the tunnel by, for the devices a Port line speaks for. */
type Reach = "name" | "port" | "both";

/**
 * 一行 `Port <val>` 講的是哪些裝置：這個區塊列出的裝置裡，後端寫的 Port 就是這個值的那幾台（其他台自己的區塊先寫了
 * 別的值，ssh 用先讀到的）。簡化版把過長的共用區塊拆開時，同一行會重複出現在沒有任何一台用得到的那一段，這時看所有
 * 寫這個值的裝置。再看它們是哪一種寫法：全是靠埠、全是靠名稱，或兩種都有（靠埠的通道剛好用 22）。
 *
 * Which devices a `Port <val>` line speaks for: of the devices the block lists, those whose Port the backend wrote
 * with this value (the others set their own in their own block, and ssh keeps the first value it reads). The compact
 * layout splits a long shared block and repeats its lines, so a line may sit in a part none of whose devices use it:
 * then every device written with that value counts. Then their form: all by port, all by name, or both (a tunnel
 * reached by its port that happens to use 22).
 */
function portReach(val: string, block: ConfigStanza, written: readonly ConfigStanza[]): Reach {
    const same = written.filter((d) => value(d, "port") === val);
    const names = new Set(block.alias.split(" "));
    const here = same.filter((d) => names.has(d.alias));
    const about = here.length > 0 ? here : same;
    const byPort = about.filter(reachedByPort).length;
    return byPort === 0 ? "name" : byPort === about.length ? "port" : "both";
}

export interface NoteContext {
    /** 簡化版裡幾台裝置共用的區塊。/ A block several devices share in the compact layout. */
    shared?: boolean;
    /** 這一行所在的區塊，畫面上的樣子。/ The block the line is in, as it is shown. */
    block?: ConfigStanza;
    /**
     * 每一台裝置的區塊，後端寫的樣子。簡化版會把一行搬到共用區塊，所以「這台是哪一種寫法」要問原本的區塊；沒給就只看
     * `block` 自己（一般版的區塊本來就完整）。
     * Every device's block as the backend wrote it. The compact layout moves lines into shared blocks, so a device's
     * form is asked of the original; without it `block` alone is read (a block of the plain layout is whole).
     */
    written?: readonly ConfigStanza[];
}

/** 一行設定旁邊的說明；沒有說明的關鍵字回 undefined。/ The note beside one line; undefined for a keyword without one. */
export function lineNote(part: ConfigPart, key: string, val: string, { shared = false, block, written }: NoteContext = {}): TranslationKey | undefined {
    const k = key.toLowerCase();
    // 共用區塊：Host 行是一串名字，HostName %h = 打進去的名字。/ Shared block: a list of names; %h = the typed name.
    if (shared && k === "host") return "tidy.line.sharedHost";
    if (shared && k === "hostname" && val.includes("%h")) return "tidy.line.hostnameH";
    // 釘住主機金鑰時（伺服器或裝置），StrictHostKeyChecking 的意思不一樣。/ With pinning, the line means something else.
    const strict = k === "stricthostkeychecking" ? STRICT[part][val.toLowerCase()] : undefined;
    if (strict) return strict;
    if (part === "device") {
        // 靠埠找通道的寫法：localhost 是 Telepy 那一端，Port 才是通道。/ By port: localhost is Telepy's end, Port is the tunnel.
        if (k === "hostname" && val.toLowerCase() === "localhost") return "config.line.deviceHostNameByPort";
        if (k === "port" && block) {
            const reach = portReach(val, block, written ?? [block]);
            if (reach === "port") return "config.line.devicePortByPort";
            if (reach === "both") return "config.line.devicePortEither";
        }
    }
    return NOTES[part][k];
}
