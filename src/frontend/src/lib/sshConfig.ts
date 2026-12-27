/**
 * ~/.ssh/config 的 Host 區塊與「一行指令寫進 config」（純函式，不碰 React）。
 * 指令把每個區塊包在 `# >>> telepy <別名> >>>` / `# <<< telepy <別名> <<<` 標記之間：再跑一次會先拿掉同名的舊區塊再加上新的，
 * 所以可以重複執行、伺服器位址變了也能更新；寫入前先備份成 config.bak。只拿掉頭尾標記都在的完整區塊——
 * 使用者把結尾標記刪掉時，那段原樣保留，不會把後面的設定一起吃掉。
 * Host stanzas for ~/.ssh/config and one-command installers (pure, no React). Each stanza is wrapped in
 * `# >>> telepy <alias> >>>` / `# <<< telepy <alias> <<<` markers: running the command again first drops the old
 * block with the same alias, so it is safe to repeat and picks up a changed server address; the old file is kept as
 * config.bak. Only complete blocks (both markers present) are removed — if the user deleted an end marker, that part
 * stays as it is instead of swallowing the rest of the file.
 */

import { tidyConfig } from "./sshConfigTidy.ts";

export interface ConfigOption {
    key: string;
    value: string;
}

export interface ConfigStanza {
    /** Host 別名。/ The Host alias. */
    alias: string;
    options: ConfigOption[];
}

/** posix = macOS / Linux 的 sh、bash、zsh；powershell = Windows。/ Which shell the command is for. */
export type ConfigShell = "posix" | "powershell";

/**
 * 後端的 config 文字 → Host 區塊（拿掉 `# ===` 標題註解與空行，多餘空白收成一格）。
 * The backend's config text → Host stanzas (banner comments and blank lines dropped, whitespace collapsed).
 */
export function parseStanzas(text: string): ConfigStanza[] {
    const out: ConfigStanza[] = [];
    for (const raw of text.split(/\r?\n/)) {
        const line = raw.trim();
        if (!line || line.startsWith("#")) continue;
        const m = /^(\S+)\s+(.+)$/.exec(line);
        if (!m) continue;
        const value = m[2].trim().replace(/\s+/g, " ");
        if (m[1].toLowerCase() === "host") out.push({ alias: value, options: [] });
        else out[out.length - 1]?.options.push({ key: m[1], value });
    }
    return out;
}

/**
 * 後端產生的 ssh config 會出現的關鍵字，就這些，而且每個區塊裡每個最多一次（後端 `scripts::CLIENT_CONFIG_KEYWORDS`，
 * `sshConfig.test.ts` 讀 Rust 檔比對；CLI 的 `sshcfg.rs` 是同一張表）。
 * Every keyword the backend's generated ssh config uses, each at most once per stanza (the backend's
 * `scripts::CLIENT_CONFIG_KEYWORDS`, compared by the test; the CLI's `sshcfg.rs` holds the same list).
 */
export const CLIENT_CONFIG_KEYWORDS = ["HostName", "Port", "Compression", "StrictHostKeyChecking", "UserKnownHostsFile", "HostKeyAlias", "User", "ProxyCommand"] as const;

const KNOWN_KEYWORDS: ReadonlySet<string> = new Set(CLIENT_CONFIG_KEYWORDS.map((k) => k.toLowerCase()));

/**
 * 這個區塊是不是後端會產生的樣子：別名只有英數與 `. _ -`（不是 `*` 這類樣式），每一行都是表上的關鍵字，而且沒有重複。
 * 不是的話整個不用——伺服器送來的文字最後會寫進 `~/.ssh/config`，多出一行 `Match exec`、`LocalCommand` 或第二個
 * `ProxyCommand`（ssh 用第一個讀到的值）就能在這台電腦上執行指令。後端已經不會產生這種區塊，這裡是第二道。
 * Whether a stanza looks like what the backend generates: an alias of letters, digits, `. _ -` (not a pattern such as
 * `*`), every line a listed keyword, none repeated. Anything else is dropped whole: the server's text ends up in
 * `~/.ssh/config`, where one extra `Match exec`, `LocalCommand` or a second `ProxyCommand` (ssh keeps the first value
 * it reads) runs commands on this computer. The backend no longer generates such a stanza; this is the second gate.
 */
export function trustedStanza(s: ConfigStanza): boolean {
    if (!/^[A-Za-z0-9._-]+$/.test(s.alias)) return false;
    const seen = new Set<string>();
    for (const o of s.options) {
        const key = o.key.toLowerCase();
        if (!KNOWN_KEYWORDS.has(key) || seen.has(key)) return false;
        seen.add(key);
    }
    return true;
}

/**
 * 伺服器送來的 config 文字 → 可以安裝的 Host 區塊：[`parseStanzas`]，每個區塊要過 [`trustedStanza`]，而且別名要是回應自己
 * 列出來的（`aliases` = `server.alias` 與 `hosts[].alias`）——文字裡多出來的區塊（例如替 `github.com` 加一個
 * `ProxyCommand`）不會被裝進去。安裝指令與畫面上顯示的內容都從這裡拿；`parseStanzas` 只留給這台電腦自己整理過的文字
 * （簡化寫法）。
 * The server's config text → the stanzas that may be installed: `parseStanzas`, each passing `trustedStanza` and named
 * by the response itself (`aliases` = `server.alias` and `hosts[].alias`), so an extra stanza in the text (say a
 * `ProxyCommand` for `github.com`) is never installed. Install commands and what the dialogs show come from here;
 * `parseStanzas` alone is for text this computer produced itself (the compact form).
 */
export function parseServerStanzas(text: string, aliases?: Iterable<string>): ConfigStanza[] {
    const listed = aliases ? new Set(aliases) : null;
    return parseStanzas(text).filter((s) => trustedStanza(s) && (!listed || listed.has(s.alias)));
}

/**
 * 伺服器回應的區塊分成「連到 Telepy 的那一個」與裝置的：伺服器區塊是別名等於回應的 `server.alias` 的那個，其餘是裝置區塊
 * （每個帳號一個）。不能用「有沒有 ProxyCommand」來分：自動走法的伺服器區塊自己也有一個（telepy-carrier），那樣分的話它會
 * 被當成裝置，安裝指令就不下載 telepy-carrier，卻寫進一個要執行它的區塊。
 * A response's stanzas as the one that reaches Telepy and the devices': the server stanza is the one named by the
 * response's `server.alias`, the rest are device stanzas (one per account). Not "has no ProxyCommand": with the
 * automatic way in the server stanza has one of its own (telepy-carrier), so that rule takes it for a device, and the
 * install command then writes a block that runs telepy-carrier without fetching it.
 */
export function splitServer(stanzas: ConfigStanza[], serverAlias: string | null | undefined): { server: ConfigStanza | null; devices: ConfigStanza[] } {
    const server = (serverAlias ? stanzas.find((s) => s.alias === serverAlias) : undefined) ?? null;
    return { server, devices: stanzas.filter((s) => s !== server) };
}

/** 一個區塊的 config 文字（結尾有換行）。/ One stanza as config text (newline-terminated). */
export function stanzaText(s: ConfigStanza): string {
    return [`Host ${s.alias}`, ...s.options.map((o) => `    ${o.key} ${o.value}`)].join("\n") + "\n";
}

const openMarker = (alias: string) => `# >>> telepy ${alias} >>>`;
const closeMarker = (alias: string) => `# <<< telepy ${alias} <<<`;
// 簡化寫法裡同一台 Telepy 的裝置共用的區塊（`lib/sshConfigTidy.ts`）叫 `telepy shared <伺服器別名>`：兩個字的名字，
// 舊版的指令只認一個字，所以碰不到它。/ The block a server's devices share in the compact form is named `telepy shared
// <server alias>`: two words, which older commands (one word) never touch.

/** 加上標記的區塊（指令寫進檔案的內容）。/ The marked blocks the command writes. */
export function markedBlocks(stanzas: ConfigStanza[]): string {
    return stanzas.map((s) => `${openMarker(s.alias)}\n${stanzaText(s)}${closeMarker(s.alias)}\n`).join("");
}

/**
 * 別名的正規式交替 `(a|b)`。別名只有 [A-Za-z0-9._-]（後端 sanitize_host_alias），只需跳脫點號；awk 的 ERE 和 .NET 通用。
 * Regex alternation of the aliases. Aliases are [A-Za-z0-9._-] (backend sanitize_host_alias), so only dots need
 * escaping; the result works in awk ERE and .NET alike.
 */
function aliasGroup(aliases: string[]): string {
    return `(${aliases.map((a) => a.replace(/\./g, "\\.")).join("|")})`;
}

/**
 * awk 的參數：照抄每一行，但標記之間的完整區塊丟掉；沒有結尾標記的話，緩衝的內容在檔尾原樣印回去。別名用 `-v` 傳成
 * 一串、在 BEGIN 拆成集合逐行查——一次放幾百台時，macOS 的 awk 處理一個超長的 `(a|b|…)` 正規式要好幾秒。
 * awk arguments: copy every line except complete marked blocks; an unterminated block is printed back unchanged.
 * The aliases go in once through `-v` and become a set in BEGIN — with hundreds of devices, macOS awk took seconds
 * on one huge `(a|b|…)` regex.
 */
function stripAwk(aliases: string[], exclude = false, server?: string | null): string {
    // exclude：`$telepy_skip` 裡的別名（別台 Telepy 的同名區塊）不拿掉。/ exclude: aliases in `$telepy_skip` stay.
    const skip = exclude ? ` -v x="$telepy_skip"` : "";
    const drop = exclude ? `;m=split(x,X," ");for(i=1;i<=m;i++)delete K[X[i]]` : "";
    // 這台的共用區塊（`telepy shared <server>`）：Host 行拿掉這些別名，沒有名字了整段拿掉；沒有結尾標記的原樣印回去。
    // This server's shared blocks: drop these aliases from the Host line, the whole block once no name is left; an
    // unterminated one is printed back as it was.
    const shared = server
        ? [
            ` -v M='${server}'`,
            `;SO="# >>> telepy shared " M " >>>";SC="# <<< telepy shared " M " <<<"`,
            `h{if($0==SC){if(!hl||k)printf "%s%s\\n",hb,$0;h=0;next} if($0~/^# >>> telepy /){printf "%s",hr;h=0} else {hr=hr $0 "\\n";if(tolower($1)=="host"){hl=1;o=$1;for(i=2;i<=NF;i++)if(!($i in K)){o=o " " $i;k=1};hb=hb o "\\n"}else hb=hb $0 "\\n";next}} `,
            ` !s&&$0==SO{h=1;k=0;hl=0;hb=$0 "\\n";hr=hb;next}`,
            `if(h)printf "%s",hr;`,
        ]
        : ["", "", "", "", ""];
    return `-v t='${aliases.join(" ")}'${skip}${shared[0]} 'BEGIN{n=split(t,A," ");for(i=1;i<=n;i++)K[A[i]]=1${drop}${shared[1]}} ${shared[2]}/^# >>> telepy [^ ]+ >>>$/&&($4 in K){if(s)printf "%s",b;s=1;c=$4;b=""} s{b=b $0 "\\n";if($0=="# <<< telepy " c " <<<"){s=0;b=""};next}${shared[3]} 1;END{if(s)printf "%s",b;${shared[4]}}'`;
}

/**
 * .NET 正規式：開頭標記到同名的結尾標記（含行尾）。中間不能跨過另一個開頭標記，否則沒有結尾的舊區塊會一路吃到後面別的區塊。
 * .NET regex: an open marker through its matching close marker, never across another open marker — otherwise an
 * unterminated old block would swallow everything up to a later block's end marker.
 */
function stripRegex(aliases: string[]): string {
    return `(?ms)^# >>> telepy ${aliasGroup(aliases)} >>>[^\\S\\n]*\\n(?:(?!^# >>> telepy ).)*?^# <<< telepy \\1 <<<[^\\S\\n]*(\\n|\\z)`;
}

// heredoc 結尾字：區塊裡不會有單獨一行 TELEPY（Host 行和縮排過的設定都不是）。/ Never a line of its own in a stanza.
const HEREDOC = "TELEPY";

/** 筆電上存 Telepy 主機金鑰的檔（伺服器區塊的 UserKnownHostsFile）。/ Where the laptop keeps Telepy's host key. */
export const KNOWN_HOSTS_PATH = "~/.ssh/telepy_known_hosts";

/**
 * 區塊寫進的檔（`~/.ssh/` 底下），`~/.ssh/config` 最上面用 `Include` 引它——這樣使用者自己的 `Host *` 預設值放在檔尾也不會
 * 蓋過 Telepy 的值（ssh 用第一個讀到的值）。CLI 的 `sshcfg::INCLUDED_FILE` / `INCLUDE_BLOCK` 是同一份字（測試逐字比對）。
 * Where the blocks go (under `~/.ssh/`); `~/.ssh/config` includes it at the very top, so the user's own `Host *`
 * defaults at the end can't override Telepy's values (ssh keeps the first value). The CLI's `sshcfg::INCLUDED_FILE` /
 * `INCLUDE_BLOCK` hold the same text (a test compares them).
 */
export const INCLUDED_FILE = "telepy.conf";
export const INCLUDED_PATH = "~/.ssh/telepy.conf";
/** 兩個字的標記：舊版只認一個字的指令碰不到它。/ A two-word marker: older one-word commands never touch it. */
export const INCLUDE_BLOCK = "# >>> telepy include telepy.conf >>>\nInclude telepy.conf\n# <<< telepy include telepy.conf <<<\n";

/**
 * `~/.ssh/config` 已經引 telepy.conf 了嗎：第一個 `Host` / `Match` 之前有 `Include telepy.conf`（或 `~/.ssh/telepy.conf`、
 * 任何 `…/.ssh/telepy.conf`；手寫的也算）。awk / PowerShell / CLI 的 `has_include` 照同一條規則。
 * Whether `~/.ssh/config` already includes telepy.conf: an `Include` naming it before the first `Host` / `Match`
 * (hand-written counts). The awk, PowerShell and the CLI's `has_include` follow the same rule.
 */
export function hasInclude(config: string): boolean {
    for (const raw of config.split("\n")) {
        const words = raw.trim().split(/[\s=]+/).filter(Boolean);
        const first = words[0];
        if (!first || first.startsWith("#")) continue;
        const k = first.toLowerCase();
        if (k === "host" || k === "match") return false;
        if (k === "include" && words.slice(1).some((w) => namesIncludedFile(w.replace(/"/g, "")))) return true;
    }
    return false;
}

function namesIncludedFile(path: string): boolean {
    const p = path.replace(/\\/g, "/");
    return p === INCLUDED_FILE || p.endsWith("/.ssh/telepy.conf");
}

/**
 * awk：沒引 telepy.conf 的話，在最上面印 [`INCLUDE_BLOCK`]（原本有內容就再空一行），其餘照抄。
 * awk: print [`INCLUDE_BLOCK`] at the top (plus a blank line before existing content) unless already included.
 */
// String.raw：awk 的正規式裡的 \ 原樣留著。/ String.raw keeps the backslashes of the awk regexes as written.
const INCLUDE_AWK = String.raw`-v B='${INCLUDE_BLOCK.replace(/\n/g, "\\n")}' '{L[++n]=$0} !d{t=$0;sub(/^[ \t]+/,"",t);m=split(t,W,/[ \t=]+/);k=tolower(W[1]);if(k=="#"||substr(k,1,1)=="#")next;if(k=="host"||k=="match")d=1;else if(k=="include")for(i=2;i<=m;i++){p=W[i];gsub(/"/,"",p);gsub(/\\/,"/",p);if(p=="telepy.conf"||p~/\/\.ssh\/telepy\.conf$/)f=1}} END{if(!f){printf "%s",B;if(n)print ""}for(i=1;i<=n;i++)print L[i]}'`;

/** 同一件事的 PowerShell 版（對 `$text`）。/ The same in PowerShell, on `$text`. */
const INCLUDE_POWERSHELL = [
    `$has = $false; foreach ($l in ($text -split "\`n")) { $w = @($l.Trim() -split '[\\s=]+' | Where-Object { $_ }); if (-not $w.Count -or $w[0].StartsWith('#')) { continue }; if ($w[0] -in @('host', 'match')) { break }; if ($w[0] -eq 'include' -and @($w | Select-Object -Skip 1 | Where-Object { $p = ($_ -replace '"', '') -replace '\\\\', '/'; $p -eq 'telepy.conf' -or $p.EndsWith('/.ssh/telepy.conf') }).Count) { $has = $true; break } }`,
    `if (-not $has) { $text = "${INCLUDE_BLOCK.replace(/\n/g, "`n")}" + $(if ($text) { "\`n" + $text } else { '' }) }`,
];
const KNOWN_HOSTS_HEREDOC = "TELEPY_HOST_KEYS";

/** 筆電放 telepy-carrier 的地方（後端 `scripts::LAPTOP_CARRIER_PATH`）。/ Where a laptop keeps telepy-carrier. */
export const LAPTOP_CARRIER = "~/.ssh/telepy-carrier";
/**
 * Windows 上 ProxyCommand 只寫程式名：Windows 的 ssh 不經 shell 執行它（`~` 不展開、`%d` 不是它收的 token），但會照 PATH
 * 找程式（Windows 實機測試證實）。檔案放在 Telepy 自己的 `%LOCALAPPDATA%\telepy`（CLI 也在那裡），安裝時加進使用者的
 * PATH——不放 `%LOCALAPPDATA%\Microsoft\WindowsApps`：那是 AppX 安裝程式放「應用程式執行別名」的地方，連 winget 都另用
 * 自己的 `WinGet\Links`（根據見 `.claude/rules/ssh-config-dialog.md`）。一行指令寫入時仍換成完整路徑（PATH 還沒生效也能用）。
 * On Windows the ProxyCommand names the program only: Windows' ssh runs it without a shell (no `~`, and `%d` is not one
 * of its tokens) but finds it through PATH (proven on the Windows lab). The file lives in Telepy's own
 * `%LOCALAPPDATA%\telepy` (the CLI's folder), added to the user PATH by the install — not in
 * `%LOCALAPPDATA%\Microsoft\WindowsApps`, the AppX installer's folder for app execution aliases (even winget keeps its
 * own `WinGet\Links`). The one command still writes the full path (it works before the new PATH reaches anything).
 */
export const LAPTOP_CARRIER_WINDOWS = "telepy-carrier";
/** `--stay`：筆電的 carrier 走了網頁 port 就不切回（v2.40 起都認得；新位置的舊版 carrier 也靠它）。/ `--stay`: a laptop's
 *  carrier stays on the web port once there (every carrier since v2.40 knows it; old ones in the new place rely on it). */
const WINDOWS_PROXY = `${LAPTOP_CARRIER_WINDOWS} --stay`;
/** 那個資料夾，給人看的寫法。/ That folder, as shown to people. */
export const LAPTOP_CARRIER_WINDOWS_DIR = "%LOCALAPPDATA%\\telepy";

/**
 * 筆電能下載的預編 telepy-carrier：`uname -s`/`uname -m` → target。跟後端的 `carriers::TARGETS` 是同一張表
 * （`sshConfig.test.ts` 比對）；Windows 只有 x86_64（ARM 版 Windows 用模擬跑它）。
 * The prebuilt telepy-carrier a laptop can fetch: `uname -s`/`uname -m` → target. The same table as the backend's
 * `carriers::TARGETS` (compared in `sshConfig.test.ts`); Windows only has x86_64 (ARM Windows runs it emulated).
 */
export const CARRIER_TARGETS: { name: string; os: "linux" | "darwin" | "windows"; machines: string[] }[] = [
    { name: "x86_64-unknown-linux-musl", os: "linux", machines: ["x86_64", "amd64"] },
    { name: "aarch64-unknown-linux-musl", os: "linux", machines: ["aarch64", "arm64"] },
    { name: "armv7-unknown-linux-musleabihf", os: "linux", machines: ["armv7l", "armv7", "armv8l"] },
    { name: "arm-unknown-linux-musleabihf", os: "linux", machines: ["armv6l", "armv6"] },
    { name: "x86_64-apple-darwin", os: "darwin", machines: ["x86_64"] },
    { name: "aarch64-apple-darwin", os: "darwin", machines: ["arm64", "aarch64"] },
    { name: "x86_64-pc-windows-msvc", os: "windows", machines: ["x86_64", "amd64"] },
];
const WINDOWS_TARGET = "x86_64-pc-windows-msvc";

/**
 * 筆電的 telepy-carrier：從哪裡下載（後端的 `carrier_url`，後面加 `/<target>`）。伺服器區塊的 ProxyCommand 用到它時
 * （`carrierFor`），安裝指令先下載、跑 `--version` 確認能用，才寫設定。
 * The laptop's telepy-carrier: where it comes from (the backend's `carrier_url`, plus `/<target>`). When the server
 * stanza's ProxyCommand runs it (`carrierFor`), the install command fetches it and checks `--version` before writing.
 */
export interface LaptopCarrier {
    url: string;
}

/** 伺服器區塊要不要 telepy-carrier（ProxyCommand 用到它，而且知道從哪下載）。/ Whether the server stanza needs the carrier. */
export function carrierFor(server: ConfigStanza | null, url: string | null | undefined): LaptopCarrier | null {
    const proxy = server?.options.find((o) => o.key.toLowerCase() === "proxycommand")?.value ?? "";
    return url && proxy.startsWith(`${LAPTOP_CARRIER} `) ? { url } : null;
}

/** sh：這台電腦的 target 放進 `$t`（沒有預編的 = 空）。/ sh: this computer's target into `$t` (none prebuilt = empty). */
function carrierCaseSh(): string {
    const os = { linux: "Linux", darwin: "Darwin" } as const;
    const arms = CARRIER_TARGETS.filter((t) => t.os !== "windows").map((t) => `${t.machines.map((m) => `${os[t.os as "linux" | "darwin"]}/${m}`).join("|")}) t=${t.name} ;;`);
    return `case "$(uname -s)/$(uname -m)" in ${arms.join(" ")} *) t= ;; esac`;
}

/** 下載載體的指令（sh / PowerShell）：下載成 `.new`、跑得動才換上。/ Fetch the carrier: to `.new`, swapped in once it runs. */
export function carrierCommand(shell: ConfigShell, carrier: LaptopCarrier): string[] {
    const note = "Telepy: couldn't get telepy-carrier for this computer, so ~/.ssh/config was left as it was. Use the telepy CLI instead: telepy config install";
    // 新的拿不到、但上次裝的還在：照常寫設定，用原本那一個。/ No new one but the last one is there: it is used.
    const kept = "Telepy: couldn't download a new telepy-carrier; the one already on this computer is used.";
    if (shell === "posix") {
        const p = LAPTOP_CARRIER;
        return [
            carrierCaseSh(),
            `mkdir -p ~/.ssh && [ -n "$t" ] && curl -fsSL '${carrier.url}/'"$t" -o ${p}.new && chmod 755 ${p}.new && ${p}.new --version >/dev/null && mv -f ${p}.new ${p} || { rm -f ${p}.new; if [ -x ${p} ]; then echo "${kept}" >&2; else echo "${note}" >&2; fi; }`,
        ];
    }
    // 暫存檔也要以 .exe 結尾：Windows 只把 PATHEXT 裡的副檔名當程式跑，`telepy-carrier.exe.new` 會被當成文件
    // 「開啟」而失敗（Windows 實機測試抓到的，Linux 上的 pwsh 看不出來）。
    // The temporary file must end in .exe too: Windows runs only PATHEXT extensions as programs and tries to "open"
    // `telepy-carrier.exe.new` as a document, which fails (caught by the Windows lab; pwsh on Linux cannot show it).
    // 放進 `%LOCALAPPDATA%\telepy` 並把它加進使用者的 PATH（已經有就不加；跟 CLI 的安裝同一個資料夾、同一個寫法），這次的
    // 視窗也馬上看得到。/ Into `%LOCALAPPDATA%\telepy`, which joins the user PATH (once; the CLI's folder and way), and this
    // window's PATH too.
    return [
        `$dir = "$env:LOCALAPPDATA\\telepy"; New-Item -ItemType Directory -Force $dir | Out-Null; $car = "$dir\\telepy-carrier.exe"; $tmp = "$dir\\telepy-carrier.new.exe"; Remove-Item -Force $tmp -ErrorAction SilentlyContinue`,
        `try { Invoke-WebRequest -UseBasicParsing '${carrier.url}/${WINDOWS_TARGET}' -OutFile $tmp; & $tmp --stay --version | Out-Null; if ($LASTEXITCODE) { throw 'no' }; Move-Item -Force $tmp $car } catch { Remove-Item -Force $tmp -ErrorAction SilentlyContinue; if (Test-Path $car) { Write-Warning "${kept}" } else { Write-Warning "${note}" } }`,
        `if (Test-Path $car) { try { $k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey("Environment"); $raw = [string]$k.GetValue("Path", "", "DoNotExpandEnvironmentNames"); $have = @($raw -split ";" | Where-Object { $_ } | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd("\\") }); if ($have -notcontains $dir.TrimEnd("\\")) { $k.SetValue("Path", ((@($raw.TrimEnd(";"), $dir) | Where-Object { $_ }) -join ";"), "ExpandString"); [Environment]::SetEnvironmentVariable("TelepyPathRefresh", "1", "User"); [Environment]::SetEnvironmentVariable("TelepyPathRefresh", $null, "User") } } catch { Write-Warning "Telepy: could not add $dir to your PATH ($_). The blocks this command writes name telepy-carrier's full path and work anyway; blocks pasted by hand need that folder on your PATH." }; if (($env:Path -split ";") -notcontains $dir) { $env:Path += ";$dir" } }`,
    ];
}

/**
 * 後端給的 ProxyCommand 是 POSIX 寫法（`~/.ssh/telepy-carrier …`）；Windows 的 OpenSSH 不經過 shell，用 `%d` 和 `.exe`。
 * The backend writes the POSIX ProxyCommand; Windows OpenSSH runs it without a shell: `%d` and `.exe`.
 */
export function adaptForShell(stanzas: ConfigStanza[], shell: ConfigShell): ConfigStanza[] {
    if (shell !== "powershell") return stanzas;
    return stanzas.map((s) => ({
        ...s,
        options: s.options.map((o) => (o.key.toLowerCase() === "proxycommand" && o.value.startsWith(`${LAPTOP_CARRIER} `) ? { ...o, value: WINDOWS_PROXY + o.value.slice(LAPTOP_CARRIER.length) } : o)),
    }));
}

/**
 * known_hosts 行裡的別名（第一欄，去重）。/ The aliases (first field, unique) of known_hosts lines.
 */
function knownHostAliases(lines: string): string[] {
    return [...new Set(lines.split("\n").map((l) => l.trim().split(/\s+/)[0]).filter(Boolean))];
}

/**
 * 同名偵測：要寫的裝置別名裡，有哪些已經是「別台 Telepy」的——同名的完整標記區塊，第一行 ProxyCommand（最後一個字）
 * 或 ProxyJump 跳到別的伺服器別名；跳舊版共用別名時看那個共用伺服器區塊的 `HostKeyAlias` 是不是這台（沒有那個區塊 =
 * 這台的）。印出這些別名（空白分隔），標記區塊之外手寫的同名 `Host` 另外在 stderr 提醒。兩遍：第一遍找共用伺服器區塊
 * 的 HostKeyAlias。CLI 的 `sshcfg::foreign_aliases` / `shadowed_aliases` 是同一條規則。
 * Same-name detection: which device aliases about to be written already belong to another Telepy server — a complete
 * marked block of that name whose first ProxyCommand (last word) or ProxyJump goes through a different server alias;
 * for the old shared alias the shared server block's `HostKeyAlias` decides (no such block = ours). Prints them
 * space-separated; hand-written `Host` lines of these names outside Telepy's blocks get a note on stderr. Two passes:
 * the first finds the shared block's HostKeyAlias. The CLI's `sshcfg::foreign_aliases` / `shadowed_aliases` match.
 */
function detectAwk(aliases: string[], me: string, legacy: string): string {
    return `-v t='${aliases.join(" ")}' -v M='${me}' -v L='${legacy}' 'BEGIN{n=split(t,A," ");for(i=1;i<=n;i++)K[A[i]]=1;LO="# >>> telepy " L " >>>";LC="# <<< telepy " L " <<<"} NR==FNR{if($0==LO){l=1;c="";next} if(l&&$0==LC){l=0;if(lh=="")lh=c;next} if(l&&c==""&&tolower($1)=="hostkeyalias")c=$2;next} /^# >>> telepy shared [^ ]+ >>>$/{sh=1;next} sh{if($0~/^# <<< telepy shared /)sh=0;next} /^# >>> telepy [^ ]+ >>>$/{a=$4;ins=1;b=(a in K)&&a!=M&&a!=L;j="";next} ins&&$0=="# <<< telepy " a " <<<"{ins=0;if(b&&j!=""&&j!=M&&!(j==L&&(lh==""||lh==M))&&!(a in S)){S[a]=1;o=o a " "};b=0;next} ins{if(b&&j==""&&tolower($1)=="proxycommand")j=$NF;if(b&&j==""&&tolower($1)=="proxyjump")j=$2;next} tolower($1)=="host"{for(i=2;i<=NF;i++)if($i in K)H[$i]=1} END{for(h in H)if(!(h in S))printf "Telepy: ~/.ssh/config also has its own Host %s outside the Telepy blocks; ssh reads the Telepy blocks first (telepy.conf is included at the top).\\n",h > "/dev/stderr";printf "%s",o}'`;
}

/**
 * 從要加的區塊裡拿掉 `$telepy_skip` 裡的別名：它們的區塊，以及共用區塊 Host 行上的名字（沒有名字了整段不加）。
 * Drops the aliases in `$telepy_skip` from what gets appended: their blocks, and their names on shared blocks' Host
 * lines (a shared block left with no name is not appended).
 */
const FILTER_AWK = `'BEGIN{n=split(x,A," ");for(i=1;i<=n;i++)X[A[i]]=1} /^# >>> telepy shared [^ ]+ >>>$/{h=1;k=0;hb=$0 "\\n";next} h{if($0~/^# <<< telepy shared /){h=0;if(k)printf "%s%s\\n",hb,$0;next} if(tolower($1)=="host"){o=$1;for(i=2;i<=NF;i++)if(!($i in X)){o=o " " $i;k=1};hb=hb o "\\n"}else hb=hb $0 "\\n";next} /^# >>> telepy [^ ]+ >>>$/{s=($4 in X)} !s{print} /^# <<< telepy [^ ]+ <<<$/{s=0}'`;

/** 同一套同名偵測的 PowerShell 版（對讀進來的 `$text`；結果在 `$skip` 與 `$keep`）。/ The same detection in PowerShell. */
function detectPowershell(aliases: string[], me: string, legacy: string, outside = true): string[] {
    const lines = [
        `$names = @(${aliases.map((a) => `'${a}'`).join(", ")}); $me = '${me}'; $L = '${legacy}'`,
        `$blocks = [regex]::Matches($text + "\`n" + $conf, '(?ms)^# >>> telepy (\\S+) >>>[^\\S\\n]*\\n((?:(?!^# >>> telepy ).)*?)^# <<< telepy \\1 <<<')`,
        `$lh = ''; foreach ($b in $blocks) { if ($b.Groups[1].Value -eq $L -and $b.Groups[2].Value -match '(?m)^\\s*HostKeyAlias\\s+(\\S+)') { $lh = $Matches[1]; break } }`,
        `$skip = @(); foreach ($b in $blocks) { $a = $b.Groups[1].Value; if ($names -notcontains $a -or $a -eq $me -or $a -eq $L -or $skip -contains $a) { continue }; if ($b.Groups[2].Value -match '(?m)^\\s*(?:ProxyCommand\\s.*\\s(\\S+)|ProxyJump\\s+(\\S+))\\s*$') { $j = if ($Matches[1]) { $Matches[1] } else { $Matches[2] }; if ($j -ne $me -and -not ($j -eq $L -and ($lh -eq '' -or $lh -eq $me))) { $skip += $a } } }`,
        `$keep = @($names | Where-Object { $skip -notcontains $_ })`,
    ];
    // 標記區塊之外手寫的同名 Host：安裝時提醒（移除時不提，那句話講的是安裝之後）。/ Hand-written Hosts of these names
    // outside the blocks: said when installing (not when removing; the sentence is about after an install).
    const notes = [
        `$outside = [regex]::Replace($text, '(?ms)^# >>> telepy (\\S+(?: \\S+)?) >>>.*?^# <<< telepy \\1 <<<', '')`,
        `foreach ($m in [regex]::Matches($outside, '(?m)^\\s*Host\\s+(.+?)\\s*$')) { foreach ($h in ($m.Groups[1].Value -split '\\s+')) { if ($keep -contains $h) { Write-Warning "Telepy: ~/.ssh/config also has its own Host $h outside the Telepy blocks; ssh reads the Telepy blocks first (telepy.conf is included at the top)." } } }`,
    ];
    return outside ? [...lines, ...notes] : lines;
}

/** `$keep` 裡的別名的完整標記區塊從 `v` 拿掉（PowerShell；`$keep` 來自 [`detectPowershell`]）。/ Drops the complete marked blocks of the aliases in `$keep` from `v`. */
function stripKeptPowershell(v: string): string {
    return `if ($keep.Count) { $g = '(' + (($keep | ForEach-Object { [regex]::Escape($_) }) -join '|') + ')'; ${v} = [regex]::Replace(${v}, "(?ms)^# >>> telepy $g >>>[^\\S\\n]*\\n(?:(?!^# >>> telepy ).)*?^# <<< telepy \\1 <<<[^\\S\\n]*(\\n|\\z)", '') }`;
}

/** 移除指令沒動別台 Telepy 的同名區塊時說的話（指令裡的英文）。/ What a remove command says when it left another server's blocks alone. */
const LEFT_NOTE = "left alone, another Telepy server uses these names here:";

/** 別台 Telepy 的同名裝置沒覆蓋時給的提示（指令裡的英文，網頁另有說明）。/ The note when same-name devices were kept. */
const KEPT_NOTE = "another Telepy server already uses these names here. Set a name prefix for this server in the Telepy SSH config dialog, then run the new command.";

/**
 * 舊版共用的伺服器區塊（`telepy-ssh-server`）怎麼清：第一個寫著 `HostKeyAlias <me>` 的完整標記區塊，而且檔案裡其他
 * 非註解行都沒有再用這個名字（ProxyCommand / ProxyJump / Host…）時才拿掉——一定是這台的，也沒有裝置區塊還指著它。
 * 兩遍 awk：第一遍找區塊、看有沒有人用，第二遍照行號略過。CLI 的 `prune_legacy`（Rust）是同一條規則。
 * How the old shared server block is cleaned up: the first complete marked block that says `HostKeyAlias <me>` goes
 * only when no other non-comment line in the file names it (ProxyCommand / ProxyJump / Host …) — provably this
 * server's, and no device block still jumps through it. Two awk passes: find the block and look for users, then skip
 * it by line number. The CLI's `prune_legacy` (Rust) follows the same rule.
 */
function pruneLegacyAwk(legacy: string, me: string): string {
    return `-v L='${legacy}' -v M='${me}' 'function u(t, n,i,W){if(t~/^[ \\t]*#/)return;n=split(t,W,/[ \\t,]+/);for(i=1;i<=n;i++)if(W[i]==L)used=1} BEGIN{O="# >>> telepy " L " >>>";C="# <<< telepy " L " <<<"} NR==FNR{if(!ce&&!st&&$0==O){st=1;bs=FNR;bn=0;mb=0;next} if(st){if($0==C){st=0;if(mb){cs=bs;ce=FNR}else{for(i=1;i<=bn;i++)u(B[i])};next} if($0~/^# >>> telepy /){st=0;for(i=1;i<=bn;i++)u(B[i])}else{B[++bn]=$0;if(tolower($1)=="hostkeyalias"&&$2==M)mb=1;next}} u($0);next} FNR==1{if(st)for(i=1;i<=bn;i++)u(B[i]);d=(ce&&!used)} !(d&&FNR>=cs&&FNR<=ce)'`;
}

/** 同一條規則的 PowerShell 版（在寫回檔案前對 `$text` 做）。/ The same rule in PowerShell, applied to `$text` before writing. */
function pruneLegacyPowershell(legacy: string, me: string): string[] {
    return [
        `$L = [regex]::Escape('${legacy}'); $M = [regex]::Escape('${me}')`,
        `$blk = [regex]::Matches($text, "(?ms)^# >>> telepy $L >>>[^\\S\\n]*\\n(?:(?!^# >>> telepy ).)*?^# <<< telepy $L <<<[^\\S\\n]*(\\n|\\z)") | Where-Object { $_.Value -match "(?m)^\\s*HostKeyAlias\\s+$M\\s*$" } | Select-Object -First 1`,
        `if ($blk) { $rest = $text.Remove($blk.Index, $blk.Length); if ($rest -notmatch "(?m)^(?!\\s*#)[^\\n]*(?<![^\\s,])$L(?![^\\s,])") { $text = $rest } }`,
    ];
}

/** 舊版的共用伺服器區塊名稱與這台的（`me`）；兩個一樣 = 舊版伺服器，不清。/ The old shared alias and this server's. */
export interface LegacyServer {
    alias: string;
    me: string;
}

/**
 * 建立 ~/.ssh（和 config，權限 600——群組可寫的 config 會讓 ssh 直接拒絕）、備份、拿掉舊區塊、加上新區塊。
 * `knownHosts`（後端給的 `<alias> <type> <base64>` 行）有內容時先合併進 ~/.ssh/telepy_known_hosts：只換掉同一個別名
 * 的舊行（別台 Telepy 的留著），伺服器區塊用它釘住 Telepy 的主機金鑰。`legacy` 有給時，最後依
 * [`pruneLegacyAwk`] 的規則清掉舊版共用的伺服器區塊。
 * Create ~/.ssh and the config (mode 600 — ssh refuses a group-writable config), back it up, drop old blocks,
 * append the new ones. With `knownHosts` (the backend's `<alias> <type> <base64>` lines) they are merged into
 * ~/.ssh/telepy_known_hosts first — only lines of the same alias are replaced, other Telepy servers' stay — and the
 * server stanza pins Telepy's host key with them. With `legacy`, the old shared server block is cleaned up last by
 * the rule in [`pruneLegacyAwk`].
 */
export function installCommand(shell: ConfigShell, stanzas: ConfigStanza[], knownHosts?: string | null, carrier?: LaptopCarrier | null, legacy?: LegacyServer | null, opts: InstallOptions = {}): string {
    const aliases = stanzas.map((s) => s.alias);
    const blocks = opts.blocks ?? (opts.compact ? compactBlocks(adaptForShell(stanzas, shell)) : markedBlocks(adaptForShell(stanzas, shell)));
    // 這台的共用區塊：要寫的別名從它的 Host 行拿掉（不管這次寫不寫簡化版）。/ This server's shared blocks lose these names.
    const server = opts.server ?? legacy?.me ?? null;
    const hostKeys = knownHosts?.trim() ? knownHosts.trim() + "\n" : "";
    const keyAliases = knownHostAliases(hostKeys);
    const prune = legacy && legacy.alias && legacy.alias !== legacy.me && aliases.includes(legacy.me) ? legacy : null;
    // 知道這台的伺服器別名時才偵測同名（別台 Telepy 的同名裝置不覆蓋）。/ Same-name detection needs this server's alias.
    const detect = legacy && aliases.includes(legacy.me) ? legacy : null;
    // 區塊寫進 ~/.ssh/telepy.conf；~/.ssh/config 裡同名的舊區塊拿掉（搬過去）、最上面補 Include。兩個檔都先備份。
    // 同名偵測看兩個檔。CLI 的 `sshcfg::install_split` 是同一套。
    // Blocks go to ~/.ssh/telepy.conf; old blocks of these names leave ~/.ssh/config (they move) and the Include is
    // added at its top. Both files are backed up first; same-name detection reads both. The CLI's
    // `sshcfg::install_split` does the same.
    if (shell === "posix") {
        const kh = KNOWN_HOSTS_PATH;
        const conf = INCLUDED_PATH;
        // 載體沒拿到就後面都不跑：known_hosts 與設定檔一個字都不動。/ No carrier, nothing after it runs: known_hosts and the config stay untouched.
        const guard = carrier ? `[ -x ${LAPTOP_CARRIER} ] && ` : "";
        return [
            ...(carrier ? carrierCommand(shell, carrier) : []),
            ...(hostKeys
                ? [
                    `${guard}mkdir -p ~/.ssh && touch ${kh} && chmod 600 ${kh}`,
                    `${guard}{ awk -v t='${keyAliases.join(" ")}' 'BEGIN{n=split(t,A," ");for(i=1;i<=n;i++)K[A[i]]=1} !($1 in K)' ${kh}; cat <<'${KNOWN_HOSTS_HEREDOC}'; } > ${kh}.new && cat ${kh}.new > ${kh} && rm -f ${kh}.new`,
                    hostKeys + KNOWN_HOSTS_HEREDOC,
                ]
                : []),
            `${guard}mkdir -p ~/.ssh && touch ~/.ssh/config ${conf} && chmod 600 ~/.ssh/config ${conf} \\`,
            `  && cp ~/.ssh/config ~/.ssh/config.bak && cp ${conf} ${conf}.bak \\`,
            ...(detect ? [`  && telepy_skip=$(cat ~/.ssh/config.bak ${conf}.bak > ${conf}.both && awk ${detectAwk(aliases, detect.me, detect.alias)} ${conf}.both ${conf}.both; rm -f ${conf}.both) \\`] : []),
            `  && awk ${stripAwk(aliases, !!detect, server)} ~/.ssh/config.bak | awk ${INCLUDE_AWK} > ~/.ssh/config \\`,
            `  && awk ${stripAwk(aliases, !!detect, server)} ${conf}.bak > ${conf} \\`,
            detect ? `  && awk -v x="$telepy_skip" ${FILTER_AWK} >> ${conf} <<'${HEREDOC}'` : `  && cat >> ${conf} <<'${HEREDOC}'`,
            blocks + HEREDOC,
            ...(detect ? [`[ -z "$telepy_skip" ] || echo "Telepy: did not overwrite $telepy_skip- ${KEPT_NOTE}" >&2`] : []),
            ...(prune ? [`awk ${pruneLegacyAwk(prune.alias, prune.me)} ~/.ssh/config ~/.ssh/config > ~/.ssh/config.new && cat ~/.ssh/config.new > ~/.ssh/config && rm -f ~/.ssh/config.new`] : []),
        ].join("\n") + "\n";
    }
    // [IO.File] 讀寫：ReadAllText 會吃掉 BOM、WriteAllText 寫出不帶 BOM 的 UTF-8（Windows OpenSSH 讀到 BOM 會報錯）。
    // [IO.File]: ReadAllText drops a BOM and WriteAllText writes UTF-8 without one (Windows OpenSSH chokes on a BOM).
    const keyList = keyAliases.map((a) => `'${a}'`).join(", ");
    const names = `@(${aliases.map((a) => `'${a}'`).join(", ")})`;
    const strip = (v: string) => (detect ? stripKeptPowershell(v) : `${v} = [regex]::Replace(${v}, '${stripRegex(aliases)}', '')`);
    const body = [
        ...(hostKeys
            ? [
                `$kh = "$HOME\\.ssh\\telepy_known_hosts"; $keep = ''; if (Test-Path $kh) { $keep = ([IO.File]::ReadAllLines($kh) | Where-Object { $_.Trim() -and (@(${keyList}) -notcontains ($_.Trim() -split '\\s+')[0]) }) -join "\`n"; if ($keep) { $keep += "\`n" } }`,
                "[IO.File]::WriteAllText($kh, $keep + @'",
                hostKeys + "'@ + \"`n\")",
            ]
            : []),
        `$text = ''; if (Test-Path $cfg) { Copy-Item $cfg "$cfg.bak" -Force; $text = [IO.File]::ReadAllText($cfg) }`,
        `$conf = ''; if (Test-Path $inc) { Copy-Item $inc "$inc.bak" -Force; $conf = [IO.File]::ReadAllText($inc) }`,
        ...(detect ? detectPowershell(aliases, detect.me, detect.alias) : []),
        strip("$text"),
        strip("$conf"),
        ...(server ? [...releaseSharedPowershell("$text", server, detect ? "$keep" : names), ...releaseSharedPowershell("$conf", server, detect ? "$keep" : names)] : []),
        "if ($conf -and -not $conf.EndsWith(\"`n\")) { $conf += \"`n\" }",
        "$new = @'",
        blocks + "'@ + \"`n\"",
        // Windows 的 ssh 不經 shell 執行 ProxyCommand（posix_spawn），`~` 不展開、`%d` 也不是它收的 token：換成這台電腦上的
        // 完整路徑，有空白就加引號（Windows 實機測試抓到 `unknown key %d`）。
        // Windows' ssh runs ProxyCommand without a shell (posix_spawn): no `~`, and `%d` is not one of its tokens. Put
        // this computer's full path there, quoted when it has a space (the Windows lab caught `unknown key %d`).
        // `%` 在 ProxyCommand 裡是 token 的開頭：路徑裡的 `%` 寫成 `%%`。/ `%` starts a ProxyCommand token: a path's `%` becomes `%%`.
        ...(carrier ? [`$cp = ($car -replace '\\\\', '/').Replace('%', '%%'); if ($cp -match '\\s') { $cp = '"' + $cp + '"' }; $new = [regex]::Replace($new, '(?m)^(\\s*ProxyCommand\\s+)${LAPTOP_CARRIER_WINDOWS} ', { param($m) $m.Groups[1].Value + $cp + ' ' })`] : []),
        ...(detect ? [`foreach ($a in $skip) { $e = [regex]::Escape($a); $new = [regex]::Replace($new, "(?ms)^# >>> telepy $e >>>\\r?\\n.*?^# <<< telepy $e <<<\\r?\\n?", '') }`] : []),
        ...(detect && server && opts.compact ? releaseSharedPowershell("$new", server, "$skip") : []),
        "$conf += $new",
        ...(prune ? pruneLegacyPowershell(prune.alias, prune.me) : []),
        ...INCLUDE_POWERSHELL,
        "[IO.File]::WriteAllText($cfg, $text)",
        "[IO.File]::WriteAllText($inc, $conf)",
        ...(detect ? [`if ($skip.Count) { Write-Warning "Telepy: did not overwrite $($skip -join ', ') - ${KEPT_NOTE}" }`] : []),
    ];
    // 載體沒拿到就整段不跑：設定檔一個字都不動。/ No carrier, no run: the config files stay untouched.
    return [
        `$cfg = "$HOME\\.ssh\\config"; $inc = "$HOME\\.ssh\\${INCLUDED_FILE}"; New-Item -ItemType Directory -Force "$HOME\\.ssh" | Out-Null`,
        ...(carrier ? [...carrierCommand(shell, carrier), "if (Test-Path $car) {", ...body, "}"] : body),
    ].join("\n") + "\n";
}

/** 移除指令的最後一句：你自己的哪些主機還經過剛拿掉的名稱。/ A removal command's last line: which hosts of yours still go through a name just removed. */
const STILL_THROUGH_NOTE = "these hosts of yours go through a name that was just removed, and were left as they are (point them at a name that exists):";

/** `ssh` 後面要跟一個值的選項（`ssh(1)` 的 synopsis）。/ ssh's options that take a value (the synopsis of `ssh(1)`). */
const SSH_FLAGS_WITH_VALUE = "BbcDEeFIiJLlmOoPpQRSWw";

// 兩個檔讀完才知道（名稱還有沒有人定義要看全部）：每個 `Host` 段記下名字（N）與它「經過」的、在 g 裡的名稱（R）；最後
// 只報「已經沒有任何 Host 叫這個名稱」的（D = 還有人定義的）。`had=1` 時改印 g 裡現在有 Host 叫的名稱（移除之前跑：
// 只有真的存在過的名稱才談得上「剛拿掉」）。照 ssh 的讀法：
// - 關鍵字後面是空白或 `=`；`#` 開頭的字起算是註解（`Host office # via nas` 沒有定義 nas）；名字的引號拿掉。
// - 每段只認第一個 ProxyJump / ProxyCommand（ssh 只認先出現的那個）。
// - ProxyJump：每一跳，去掉 `ssh://`、帳號、port、`[]`；`none` 不是主機。
// - ProxyCommand：只有跑 `ssh` 的才看；目的地 = 第一個不是選項、也不是選項的值的字，另外加上 `-J` 的每一跳。其他的字
//   （`-l pi` 的帳號、載具的 `--prefer ssh`）不是主機，裝置剛好叫那個字也不算。
// Known only once both files are read (whether a name is still defined takes all of it): every `Host` section keeps
// its names (N) and the names in g it goes through (R); in the end only a name no `Host` carries any more is reported
// (D = the names still defined). With `had=1` it prints the names in g that a `Host` carries now (run before the
// removal: only a name that was really there can have been "just removed"). Read the way ssh reads:
// - a keyword is followed by blanks or `=`; a word starting with `#` begins a comment (`Host office # via nas` does
//   not define nas); quotes around a name are taken off.
// - a section's first ProxyJump / ProxyCommand counts (ssh honours whichever comes first).
// - ProxyJump: every hop, without `ssh://`, the account, the port, `[]`; `none` is no host.
// - ProxyCommand: only one that runs `ssh`; its destination = the first word that is neither an option nor an
//   option's value, plus every hop of `-J`. Other words (the account in `-l pi`, a carrier's `--prefer ssh`) are no
//   hosts, also when a device happens to be called that.
const STILL_THROUGH_AWK = String.raw`'function hop(x){gsub(/"/,"",x);sub(/^ssh:\/\//,"",x);sub(/\/.*$/,"",x);sub(/^.*@/,"",x);if(substr(x,1,1)=="["){sub(/^\[/,"",x);sub(/\].*$/,"",x)}else sub(/:[0-9]+$/,"",x);return x} function use(x){x=hop(x);if(x in G)R[c]=R[c] " " x} function hops(v,n,H,j){n=split(v,H,",");for(j=1;j<=n;j++)if(H[j]!=""&&tolower(H[j])!="none")use(H[j])} BEGIN{n=split(g,A," ");for(i=1;i<=n;i++)G[A[i]]=1} {t=$0;sub(/^[ \t]+/,"",t);sub(/[ \t\r]+$/,"",t);if(t==""||substr(t,1,1)=="#"||!match(t,/^[^ \t=]+/))next;k=tolower(substr(t,1,RLENGTH));t=substr(t,RLENGTH+1);sub(/^[ \t]*=?[ \t]*/,"",t);m=split(t,W,/[ \t]+/);for(i=1;i<=m;i++)if(substr(W[i],1,1)=="#"){m=i-1;break};if(k=="host"){c=++s;N[c]="";for(i=1;i<=m;i++){x=W[i];gsub(/"/,"",x);D[x]=1;N[c]=N[c] (i>1?" ":"") x};next} if(k=="match"){c=0;next} if(!c||P[c]||(k!="proxyjump"&&k!="proxycommand"))next;P[c]=1;if(k=="proxyjump"){for(i=1;i<=m;i++)hops(W[i]);next} p=W[1];gsub(/"/,"",p);sub(/^.*[\/\\]/,"",p);if(p!="ssh"&&p!="ssh.exe")next;for(i=2;i<=m;i++){a=W[i];if(substr(a,1,1)=="-"){if(length(a)==2&&index("${SSH_FLAGS_WITH_VALUE}",substr(a,2,1))){if(a=="-J"&&i<m)hops(W[i+1]);i++}else if(substr(a,1,2)=="-J")hops(substr(a,3));continue} use(a);break}} END{if(had){for(i=1;i<=n;i++)if(A[i] in D)o=o A[i] " ";printf "%s",o;exit} for(i=1;i<=s;i++){q=split(R[i],X," ");for(j=1;j<=q;j++)if(!(X[j] in D)&&!((i,X[j]) in Q)){Q[i,X[j]]=1;o=o (o==""?"":", ") N[i] " (through " X[j] ")"}};printf "%s",o}'`;

/** 兩個檔接起來給 awk 讀：少一個也行，中間補一個換行（前一個檔最後一行沒有換行時，兩行不會黏在一起）。/ Both files for awk: either may be missing, and a newline between them keeps an unterminated last line from joining the next. */
const BOTH_FILES_SH = `{ [ ! -f ~/.ssh/config ] || cat ~/.ssh/config; echo; [ ! -f ${INCLUDED_PATH} ] || cat ${INCLUDED_PATH}; }`;

/**
 * 名稱拿掉之後：你自己寫的（或從網路頁貼的區網主機）區塊若還用 `ProxyJump` / `ProxyCommand` 經過它，就連不到了，而指令
 * 不動手寫的區塊——所以至少說出是哪些。分兩步：
 * - [`hadSh`]（移除之前）：`names` 裡現在真的有 `Host` 叫的那幾個，記在 `$telepy_had`。同一個指令跑第二次、或名稱從來
 *   沒裝過時，沒有東西「剛被拿掉」，就不該說。
 * - [`stillThroughSh`]（寫完之後）：`removed`（一個 sh 字串的內容，空白分隔）裡已經沒有任何 `Host` 叫的名稱，誰還經過
 *   它。拿掉後還有別的 Host 叫這個名稱的不算（別台 Telepy 留下來的同名區塊、這台另一台裝置接手的）。
 *
 * 移除那一行的結束狀態記在 `$telepy_rc`，最後還回去：多說一句不能把失敗變成成功。
 * After names were removed: a block of your own (or a LAN host's, pasted from the Network page) that still goes
 * through one with `ProxyJump` / `ProxyCommand` no longer connects, and the command never edits hand-written blocks,
 * so it at least says which. In two steps:
 * - [`hadSh`] (before the removal): the ones of `names` that a `Host` really carries now, kept in `$telepy_had`. On
 *   a second run of the same command, or for a name that was never installed, nothing was "just removed" and nothing
 *   is to be said.
 * - [`stillThroughSh`] (after the writes): of `removed` (the inside of an sh string, separated by spaces), the names
 *   no `Host` carries any more, and who still goes through them. A name some other `Host` still carries afterwards
 *   does not count (another Telepy server's block of that name that was left, another device of this server that
 *   took it over).
 *
 * The removal line's exit status is kept in `$telepy_rc` and given back at the end: one more sentence must not turn a
 * failure into a success.
 */
function hadSh(names: string[]): string {
    return `telepy_had=$(${BOTH_FILES_SH} | awk -v g='${names.join(" ")}' -v had=1 ${STILL_THROUGH_AWK})`;
}

function stillThroughSh(removed: string): string {
    return [
        `telepy_left=$(${BOTH_FILES_SH} | awk -v g="${removed}" ${STILL_THROUGH_AWK})`,
        `[ -z "$telepy_left" ] || echo "Telepy: ${STILL_THROUGH_NOTE} $telepy_left" >&2`,
        `(exit $telepy_rc)`,
    ].join("\n");
}

/**
 * PowerShell 版的同一套讀法：`$scan` 讀兩個檔，回 `had`（給它的名稱裡現在有 Host 叫的）與 `left`（給它的名稱裡已經
 * 沒有 Host 叫的，誰還經過）。名稱分大小寫（ssh 的 Host 也分）。
 * The same reading for PowerShell: `$scan` reads both files and returns `had` (of the names given, those a Host
 * carries now) and `left` (of the names given, those no Host carries any more, and who still goes through them).
 * Names by exact case (as ssh's Host is).
 */
function scanPowershell(): string[] {
    return [
        "$scan = { param($g)",
        `$all = ''; foreach ($p in "$HOME\\.ssh\\config", "$HOME\\.ssh\\${INCLUDED_FILE}") { if (Test-Path $p) { $all += [IO.File]::ReadAllText($p) + "\`n" } }`,
        "$hop = { param($x) $x = $x -replace '\"', '' -replace '^ssh://', '' -replace '/.*$', '' -replace '^.*@', ''; if ($x.StartsWith('[')) { $x -replace '^\\[', '' -replace '\\].*$', '' } else { $x -replace ':\\d+$', '' } }",
        "$def = @(); $secs = @(); $cur = $null",
        'foreach ($l in ($all -split "`r?`n")) {',
        "$l = $l.Trim(); if (-not $l -or $l.StartsWith('#') -or $l -notmatch '^([^\\s=]+)\\s*=?\\s*(.*)$') { continue }",
        "$k = $Matches[1].ToLower(); $a = @(); foreach ($x in @($Matches[2] -split '\\s+' | Where-Object { $_ })) { if ($x.StartsWith('#')) { break }; $a += $x }",
        "if ($k -eq 'host') { $n = @($a | ForEach-Object { $_ -replace '\"', '' }); $cur = @{ n = ($n -join ' '); t = @(); p = $false }; $secs += $cur; $def += $n; continue }",
        "if ($k -eq 'match') { $cur = $null; continue }",
        "if (-not $cur -or $cur.p -or ($k -ne 'proxyjump' -and $k -ne 'proxycommand')) { continue }",
        "$cur.p = $true; $u = @()",
        "if ($k -eq 'proxyjump') { $u = @($a | ForEach-Object { $_ -split ',' } | Where-Object { $_ -and $_ -ne 'none' }) }",
        "elseif ($a.Count -and (($a[0] -replace '\"', '' -replace '^.*[/\\\\]', '') -cmatch '^ssh(\\.exe)?$')) {",
        `for ($i = 1; $i -lt $a.Count; $i++) { $x = $a[$i]; if ($x.StartsWith('-')) { if ($x.Length -eq 2 -and '${SSH_FLAGS_WITH_VALUE}'.Contains($x.Substring(1))) { if ($x -ceq '-J' -and $i + 1 -lt $a.Count) { $u += @($a[$i + 1] -split ',' | Where-Object { $_ -and $_ -ne 'none' }) }; $i++ } elseif ($x.StartsWith('-J')) { $u += @($x.Substring(2) -split ',' | Where-Object { $_ -and $_ -ne 'none' }) }; continue }; $u += $x; break } }`,
        "foreach ($x in $u) { $h = & $hop $x; if (($g -ccontains $h) -and ($cur.t -cnotcontains $h)) { $cur.t += $h } } }",
        '$left = @(); foreach ($s in $secs) { foreach ($h in $s.t) { if ($def -cnotcontains $h) { $left += "$($s.n) (through $h)" } } }',
        "@{ had = @($g | Where-Object { $def -ccontains $_ }); left = $left } }",
    ];
}

/** 移除之前：`names`（一個陣列運算式）裡現在有 Host 叫的，記在 `$had`。/ Before the removal: of `names` (an array expression), those a Host carries now, kept in `$had`. */
function hadPowershell(names: string): string[] {
    return [...scanPowershell(), `$had = @((& $scan @(${names})).had)`];
}

/** 寫完之後：`removed`（一個陣列運算式）裡誰還被經過。/ After the writes: who still goes through one of `removed` (an array expression). */
function stillThroughPowershell(removed: string): string[] {
    return [
        `$left = @((& $scan @(${removed})).left)`,
        `if ($left.Count) { Write-Warning "Telepy: ${STILL_THROUGH_NOTE} $($left -join ', ')" }`,
    ];
}

/**
 * 只拿掉這些別名的區塊（伺服器區塊留著，其他裝置還要用），~/.ssh/config 與 telepy.conf 兩個檔都看（舊版寫在 config 裡）；
 * `server` 有給時，這台共用區塊的 Host 行也拿掉這些名字。`mine`（這台的伺服器別名與舊版共用別名）有給時，**別台 Telepy
 * 的同名區塊不動**（跟安裝指令同一套偵測，[`detectAwk`]）並說是哪些：要拿掉的名稱常常正是兩台伺服器撞名的那個（所以
 * 才去設前綴），不分辨的話會把別台還在用的區塊刪掉。
 * Remove just these aliases' blocks (the server block stays), from both ~/.ssh/config (older installs wrote there) and
 * telepy.conf; with `server`, their names also leave this server's shared blocks. With `mine` (this server's alias
 * and the old shared one), **a block of that name that is another Telepy server's is left alone** (the install
 * command's own detection, [`detectAwk`]) and named: the names to remove are often exactly the ones two servers
 * share (which is why a prefix was set), and without telling them apart the other server's working block would go.
 */
export function removeCommand(shell: ConfigShell, aliases: string[], server?: string | null, mine?: LegacyServer | null): string {
    if (shell === "posix") {
        const strip = (f: string) => `{ [ ! -f ${f} ] || { cp ${f} ${f}.bak && awk ${stripAwk(aliases, !!mine, server)} ${f}.bak > ${f}; }; }`;
        const both = `${INCLUDED_PATH}.both`;
        // 兩個檔接起來偵測（少一個也行）；手寫同名 Host 的那句話是講安裝之後的，這裡不印。/ Both files joined for the
        // detection (either may be missing); the note about hand-written Hosts is about after an install, so not here.
        const detect = mine ? `telepy_skip=$({ cat ~/.ssh/config ${INCLUDED_PATH} > ${both}; awk ${detectAwk(aliases, mine.me, mine.alias)} ${both} ${both}; rm -f ${both}; } 2>/dev/null)\n` : "";
        const said = mine ? `[ -z "$telepy_skip" ] || echo "Telepy: ${LEFT_NOTE} $telepy_skip" >&2\n` : "";
        return `${hadSh(aliases)}\n${detect}${strip("~/.ssh/config")} && ${strip(INCLUDED_PATH)}\ntelepy_rc=$?\n${said}${stillThroughSh("$telepy_had")}\n`;
    }
    const names = `@(${aliases.map((a) => `'${a}'`).join(", ")})`;
    if (mine) {
        const one = (v: string, path: string) => [
            `if (Test-Path ${path}) { Copy-Item ${path} "${path}.bak" -Force`,
            stripKeptPowershell(v),
            ...(server ? releaseSharedPowershell(v, server, "$keep") : []),
            `[IO.File]::WriteAllText(${path}, ${v}) }`,
        ];
        return [
            ...hadPowershell(names),
            `$cfg = "$HOME\\.ssh\\config"; $inc = "$HOME\\.ssh\\${INCLUDED_FILE}"`,
            `$text = ''; if (Test-Path $cfg) { $text = [IO.File]::ReadAllText($cfg) }`,
            `$conf = ''; if (Test-Path $inc) { $conf = [IO.File]::ReadAllText($inc) }`,
            ...detectPowershell(aliases, mine.me, mine.alias, false),
            ...one("$text", "$cfg"),
            ...one("$conf", "$inc"),
            `if ($skip.Count) { Write-Warning "Telepy: ${LEFT_NOTE} $($skip -join ', ')" }`,
            ...stillThroughPowershell("$had"),
        ].join("\n") + "\n";
    }
    const one = (path: string) => [
        `$f = ${path}; if (Test-Path $f) { Copy-Item $f "$f.bak" -Force`,
        `$text = [regex]::Replace([IO.File]::ReadAllText($f), '${stripRegex(aliases)}', '')`,
        ...(server ? releaseSharedPowershell("$text", server, names) : []),
        "[IO.File]::WriteAllText($f, $text) }",
    ];
    return [...hadPowershell(names), ...one(`"$HOME\\.ssh\\config"`), ...one(`"$HOME\\.ssh\\${INCLUDED_FILE}"`), ...stillThroughPowershell("$had")].join("\n") + "\n";
}

/** 裝置區塊認得出是哪條通道的那一行的值（`HostKeyAlias <伺服器別名>-device-<通道 id>`）。/ The value of the line that tells a device block's tunnel. */
export function deviceKeyAlias(stanza: ConfigStanza): string | null {
    return stanza.options.find((o) => o.key.toLowerCase() === "hostkeyalias")?.value ?? null;
}

/**
 * 「這些裝置只留現在這組名稱」：這台伺服器替這些通道寫的完整標記區塊（照 `HostKeyAlias <伺服器>-device-<id>` 認，改名、
 * 換前綴、換帳號都不變），名稱不在 `keep` 裡的就拿掉，共用區塊的 Host 行也拿掉那些名稱；拿掉了哪些會說，一個都沒有也說。
 * 為什麼照身分而不是照名稱：舊名稱是什麼，網頁只能猜（撞名時後端加的 `-2`、當時勾了哪些帳號、通道改過名），猜錯就會
 * 漏掉真的舊名稱，甚至把伺服器區塊列進去。照身分就不可能碰到伺服器區塊（它沒有 `-device-`）或別台 Telepy 的區塊
 * （伺服器別名不同）。沒有這一行的很舊的區塊認不出來，留著。
 * "These devices keep only the names of now": this server's complete marked blocks for these tunnels (told by
 * `HostKeyAlias <server>-device-<id>`, which survives a rename, a prefix and another account) whose name is not in
 * `keep` are removed, and their names leave the shared blocks' Host lines; what was removed is said, and so is
 * "none". Why by identity and not by name: what the old names were the web can only guess (the `-2` the backend puts
 * on a clash, which accounts were ticked then, a renamed tunnel), and a wrong guess misses the real old name or even
 * lists the server block. By identity the server block (no `-device-`) and another Telepy server's blocks (another
 * server alias) cannot be touched. A very old block without that line is not recognised and stays.
 */
export function removeOtherNamesCommand(shell: ConfigShell, keep: string[], deviceKeys: string[], server: string): string {
    const removed = "removed these devices' blocks under other names:";
    const none = "these devices have no block under another name here; nothing was changed.";
    if (shell === "posix") {
        const both = `${INCLUDED_PATH}.both`;
        // dk = 這些裝置的 HostKeyAlias，kn = 現在要留的名稱。/ dk = these devices' HostKeyAlias values, kn = the names kept now.
        const sets = `-v dk='${deviceKeys.join(" ")}' -v kn='${keep.join(" ")}'`;
        const begin = `n=split(dk,A," ");for(i=1;i<=n;i++)D[A[i]]=1;n=split(kn,B," ");for(i=1;i<=n;i++)N[B[i]]=1`;
        // 兩個檔接起來找，印出 `<共用行要放掉的名稱>|<拿掉的名稱>`：照身分該拿掉的區塊叫什麼（回報用）；其中這台伺服器
        // 已經沒有別的區塊（留下來的）叫這個名稱的，才從共用區塊的 Host 行放掉——裝置改了名、舊名稱被這台的另一台裝置
        // 接手時，那台還要靠共用行上的名稱拿到共用的設定。
        // Both files joined, printing `<names the shared lines let go of>|<names removed>`: what the blocks to remove
        // by identity are called (for the report); of those, only a name no other block of this server (one that
        // stays) carries leaves the shared Host lines. When a device was renamed and another device of this server
        // took its old name, that one still gets the shared settings through its name on the shared line.
        const find = `${sets} -v M='${server}' 'BEGIN{${begin}} /^# >>> telepy [^ ]+ >>>$/{a=$4;ins=1;hk="";next} ins&&$0=="# <<< telepy " a " <<<"{ins=0;if((hk in D)&&!(a in N)){if(!(a in S)){S[a]=1;L[++m]=a}}else if(index(hk,M "-device-")==1)T[a]=1;next} ins&&hk==""&&tolower($1)=="hostkeyalias"{hk=$2} END{for(i=1;i<=m;i++){if(!(L[i] in T))r=r L[i] " ";o=o L[i] " "};printf "%s|%s",r,o}'`;
        // 每個檔：區塊**一個一個照身分**決定去留（同名但別人的區塊留著），這台共用區塊的 Host 行放掉 `rl`；沒有結尾
        // 標記的區塊原樣印回去。/ Per file: each block is decided **by its own identity** (a block of the same name that
        // is someone else's stays), this server's shared Host lines let go of `rl`; an unterminated block is printed
        // back as it was.
        const strip = `${sets} -v rl="\${telepy_old%%|*}" -v M='${server}' 'BEGIN{${begin};n=split(rl,C," ");for(i=1;i<=n;i++)R[C[i]]=1;SO="# >>> telepy shared " M " >>>";SC="# <<< telepy shared " M " <<<"} h{if($0==SC){if(!hl||k)printf "%s%s\\n",hb,$0;h=0;next} if($0~/^# >>> telepy /){printf "%s",hr;h=0} else {hr=hr $0 "\\n";if(tolower($1)=="host"){hl=1;o=$1;for(i=2;i<=NF;i++)if(!($i in R)){o=o " " $i;k=1};hb=hb o "\\n"}else hb=hb $0 "\\n";next}} /^# >>> telepy [^ ]+ >>>$/{if(s)printf "%s",b;s=1;c=$4;b=$0 "\\n";hk="";next} s{b=b $0 "\\n";if($0=="# <<< telepy " c " <<<"){s=0;if(!((hk in D)&&!(c in N)))printf "%s",b;b="";next} if(hk==""&&tolower($1)=="hostkeyalias")hk=$2;next} !s&&$0==SO{h=1;k=0;hl=0;hb=$0 "\\n";hr=hb;next} 1;END{if(s)printf "%s",b;if(h)printf "%s",hr}'`;
        const one = (f: string) => `{ [ ! -f ${f} ] || { cp ${f} ${f}.bak && awk ${strip} ${f}.bak > ${f}; }; }`;
        return [
            `telepy_old=$({ cat ~/.ssh/config ${INCLUDED_PATH} > ${both}; awk ${find} ${both}; rm -f ${both}; } 2>/dev/null)`,
            `if [ -n "\${telepy_old#*|}" ]; then ${one("~/.ssh/config")} && ${one(INCLUDED_PATH)} && echo "Telepy: ${removed} \${telepy_old#*|}" >&2; else echo "Telepy: ${none}" >&2; fi`,
            "telepy_rc=$?",
            stillThroughSh("${telepy_old#*|}"),
        ].join("\n") + "\n";
    }
    const list = (items: string[]) => `@(${items.map((a) => `'${a}'`).join(", ")})`;
    const one = (v: string, path: string) => [
        `if (Test-Path ${path}) { Copy-Item ${path} "${path}.bak" -Force`,
        `${v} = [regex]::Replace(${v}, $block + '[^\\S\\n]*(\\n|\\z)', $byIdentity)`,
        ...releaseSharedPowershell(v, server, "$release"),
        `[IO.File]::WriteAllText(${path}, ${v}) }`,
    ];
    return [
        `$cfg = "$HOME\\.ssh\\config"; $inc = "$HOME\\.ssh\\${INCLUDED_FILE}"`,
        `$text = ''; if (Test-Path $cfg) { $text = [IO.File]::ReadAllText($cfg) }`,
        `$conf = ''; if (Test-Path $inc) { $conf = [IO.File]::ReadAllText($inc) }`,
        `$keys = ${list(deviceKeys)}; $now = ${list(keep)}; $mine = '${server}-device-'`,
        `$block = '(?ms)^# >>> telepy (\\S+) >>>[^\\S\\n]*\\n((?:(?!^# >>> telepy ).)*?)^# <<< telepy \\1 <<<'`,
        // 一個區塊是不是「這些裝置、名稱不是現在這組」：名稱分大小寫（ssh 的 Host 也分）。/ Whether a block is "one of
        // these devices under a name that is not one of now": names by exact case (as ssh's Host is).
        `$isOld = { param($name, $body) ($now -cnotcontains $name) -and ($body -match '(?m)^\\s*HostKeyAlias\\s+(\\S+)\\s*$') -and ($keys -ccontains $Matches[1]) }`,
        // `$old` = 拿掉的名稱；`$stays` = 這台伺服器留下來的區塊的名稱；共用行只放掉沒人接手的（`$release`）。
        // `$old` = the names removed; `$stays` = the names of this server's blocks that stay; the shared lines let go
        // only of names nobody took over (`$release`).
        `$old = @(); $stays = @(); foreach ($b in [regex]::Matches($text + "\`n" + $conf, $block)) { $a = $b.Groups[1].Value; if (& $isOld $a $b.Groups[2].Value) { if ($old -cnotcontains $a) { $old += $a } } elseif (($b.Groups[2].Value -match '(?m)^\\s*HostKeyAlias\\s+(\\S+)\\s*$') -and $Matches[1].StartsWith($mine, [StringComparison]::Ordinal)) { $stays += $a } }`,
        `$release = @($old | Where-Object { $stays -cnotcontains $_ })`,
        // 每個區塊照自己的身分決定去留（同名但別人的區塊留著）。/ Each block is decided by its own identity (a block
        // of the same name that is someone else's stays).
        `$byIdentity = { param($m) if (& $isOld $m.Groups[1].Value $m.Groups[2].Value) { '' } else { $m.Value } }`,
        `if ($old.Count) {`,
        ...one("$text", "$cfg"),
        ...one("$conf", "$inc"),
        `Write-Warning "Telepy: ${removed} $($old -join ', ')" } else { Write-Warning "Telepy: ${none}" }`,
        ...scanPowershell(),
        ...stillThroughPowershell("$old"),
    ].join("\n") + "\n";
}

/**
 * PowerShell 版：`variable` 裡這台的共用區塊，Host 行拿掉 `names`（一個陣列運算式），沒有名字了整段拿掉。名稱分大小寫
 * （ssh 的 Host 也分，awk 版本來就分）：`work-pi` 與 `Work-pi` 是兩個名稱，拿掉一個不能把另一個帶走。
 * The PowerShell form: in `variable`, this server's shared blocks lose `names` (an array expression) from their Host
 * line, and go entirely once no name is left.
 */
function releaseSharedPowershell(variable: string, server: string, names: string): string[] {
    return [
        `$drop = ${names}; $S = [regex]::Escape('${server}')`,
        `${variable} = [regex]::Replace(${variable}, "(?ms)^# >>> telepy shared $S >>>[^\\S\\n]*\\n(?:(?!^# >>> telepy ).)*?^# <<< telepy shared $S <<<[^\\S\\n]*(\\n|\\z)", { param($m) $hl = $false; $k = $false; $out = foreach ($l in ($m.Value -split "\`n")) { if ($l -match '^\\s*Host\\s+(.*?)\\s*$') { $hl = $true; $names = @($Matches[1] -split '\\s+' | Where-Object { $drop -cnotcontains $_ }); if ($names.Count) { $k = $true; 'Host ' + ($names -join ' ') } } else { $l } }; if ($hl -and -not $k) { '' } else { $out -join "\`n" } })`,
    ];
}

/** 安裝指令的選項。/ Install command options. */
export interface InstallOptions {
    /** 寫簡化版：同一台伺服器的裝置共用的行放進一個共用區塊（`lib/sshConfigTidy.ts`）。/ Write the compact form. */
    compact?: boolean;
    /** 這台的伺服器別名（共用區塊的名字）；沒給就用 `legacy.me`。/ This server's alias (names its shared blocks). */
    server?: string | null;
    /** 已經算好的區塊文字（照 `shell` 調整過；畫面已經算過簡化版時不用再算一次）。/ Blocks already rendered for `shell`. */
    blocks?: string;
}

/**
 * 簡化版的區塊：每台裝置還是自己的標記區塊（重跑、移除照舊），共用的行搬進 `telepy shared <伺服器>`；驗證不過就用原本的。
 * The compact blocks: every device keeps its own marked block (re-running and removing work as before) and the
 * shared lines move into `telepy shared <server>`; if the check fails, the plain blocks are used.
 */
export function compactBlocks(stanzas: ConfigStanza[]): string {
    return compactMarked(markedBlocks(stanzas));
}

/** 同上，但從 [`markedBlocks`] 的文字開始。/ The same, starting from [`markedBlocks`] text. */
export function compactMarked(plain: string): string {
    const r = tidyConfig(plain);
    return r.failed.length ? plain : r.text;
}

/** 手動貼上時開檔的指令。/ The command that opens the file for pasting by hand. */
export function openEditorCommand(shell: ConfigShell): string {
    return shell === "posix"
        ? `mkdir -p ~/.ssh && nano ${INCLUDED_PATH}`
        : `New-Item -ItemType Directory -Force "$HOME\\.ssh" | Out-Null; notepad "$HOME\\.ssh\\${INCLUDED_FILE}"`;
}

/** 依瀏覽器猜作業系統（只當預設值）。/ Guess the shell from the browser (a default only). */
export function guessShell(): ConfigShell {
    if (typeof navigator === "undefined") return "posix";
    return /Windows/i.test(navigator.userAgent) ? "powershell" : "posix";
}
