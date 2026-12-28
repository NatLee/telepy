/**
 * telepy 指令的「每一段是什麼」（純資料 + 純函式）：指令速查頁的 CLI 範例把一行指令拆成幾段——指令本身、目標、
 * 每個旗標（連同它的值）、`--` 後面要跑的指令——每段配一個幾個字的說明（`cli.part.*` / `sheet.part.*`）。
 * 整句的來龍去脈已經在範例的說明裡，這裡只回答「這幾個字是什麼」。資料只有這一張表（指令路徑 → 位置參數與旗標），
 * `cliParts.test.ts` 要求 `cliExamples.gen.ts` 的每一行、每一段都查得到：加了新範例或新旗標，就在這裡補一列。
 * What each part of a telepy command is (pure data + pure functions). The command sheet's CLI examples split a line
 * into parts — the command itself, the target, each flag with its value, the command after `--` — and give each a
 * label of a few words (`cli.part.*` / `sheet.part.*`). The example's note already tells the whole story; this only
 * answers "what are these words". One table holds it (command path → positionals and flags), and `cliParts.test.ts`
 * requires every line and every part of `cliExamples.gen.ts` to be found in it: a new example or flag means a row here.
 */
import type { TranslationKey } from "../locales/en.ts";

export interface PartLabel {
    key: TranslationKey;
    vars?: Record<string, string>;
}

/** 一段：原文裡的位置，與它的說明（沒有 = 這一段沒有要說的，照原樣顯示）。/ A part: where it is in the line, and its label (none = shown as it is). */
export interface LinePart {
    start: number;
    end: number;
    label?: PartLabel;
    /** `telepy <指令>` 那一段。/ The `telepy <command>` part. */
    command?: boolean;
    /** 測試用：為什麼沒有說明。/ For the test: why there is no label. */
    unknown?: string;
}

type Label = TranslationKey | ((value: string) => PartLabel);

interface FlagSpec {
    label: Label;
    /** 後面跟著值：一定有（`required`）或可有可無（`optional`，下一個詞不是旗標才算）。/ Takes a value: always, or only when the next word isn't a flag. */
    value?: "required" | "optional";
}

interface CommandSpec {
    /** 指令本身是什麼；每個指令都要有，單獨一行的 `telepy doctor` 也要拆得出「這是什麼」。/ What the command is; every command has one, so a bare `telepy doctor` is explained too. */
    is: TranslationKey;
    /** 位置參數，照順序；`repeat` = 最後一個可以重複。/ Positionals in order; `repeat` = the last one may repeat. */
    args?: Label[];
    repeat?: boolean;
    flags?: Record<string, FlagSpec>;
    /** `--` 後面全部。/ Everything after `--`. */
    rest?: Label;
}

// ---------------------------------------------------------------- shared labels

/** `<通道>` 或 `<通道>@<帳號>`。/ `<tunnel>` or `<tunnel>@<account>`. */
const target: Label = (v) => ({ key: v.includes("@") ? "sheet.part.telepyTarget" : "cli.part.tunnel" });
/** `telepy ssh` 的目標：斜線後面是裝置後面的一台機器。/ The target of `telepy ssh`: after a slash, a machine behind the device. */
const sshTarget: Label = (v) => ({ key: v.includes("/") ? "sheet.part.telepyLanTarget" : v.includes("@") ? "sheet.part.telepyTarget" : "cli.part.tunnel" });
const tunnel: Label = "cli.part.tunnel";
const host: Label = "cli.part.lanHost";
const browserId: Label = "cli.part.browserId";
const json: FlagSpec = { label: "cli.part.json" };
const onlyTunnel: FlagSpec = { label: "cli.part.onlyTunnel", value: "required" };
const via: FlagSpec = { label: "cli.part.via", value: "required" };

/** `-L 8080:localhost:80` → 你的 8080 → localhost:80。/ `-L 8080:localhost:80` → your 8080 → localhost:80. */
const localForward: Label = (v) => {
    const [localPort, h, remotePort] = v.split(":");
    return remotePort ? { key: "sheet.part.localForward", vars: { localPort, host: h, remotePort } } : { key: "cli.part.forwardSpec" };
};
const remoteForward: Label = (v) => {
    const [devicePort, , localPort] = v.split(":");
    return localPort ? { key: "sheet.part.remoteForward", vars: { devicePort, localPort } } : { key: "cli.part.forwardSpec" };
};
/** `-- ssh user@host` 是從裝置再 ssh 出去；其他就是要跑的指令。/ `-- ssh user@host` hops on from the device; anything else is the command to run. */
const remote: Label = (v) => ({ key: /^ssh\s/.test(v) ? "sheet.part.telepyHop" : "sheet.part.remoteCommand" });

/** `join` / `rejoin` 共用的旗標（`--name`、`--via` 只有 join 有，CLI 會擋）。/ The flags `join` and `rejoin` share
 * (`--name` and `--via` are join's only; the CLI refuses them on rejoin). */
const JOIN_FLAGS: Record<string, FlagSpec> = {
    "--print": { label: "cli.part.joinPrint" },
    "--name": { label: "cli.part.joinName", value: "required" },
    "--via": via,
    "--no-sudo": { label: "cli.part.noSudo" },
    "--windows": { label: "cli.part.joinWindows" },
    "--openwrt": { label: "cli.part.joinOpenwrt" },
    "--docker": { label: "cli.part.joinDocker" },
    "--compose": { label: "cli.part.joinCompose" },
    "--wait": { label: "cli.part.joinWaitFlag" },
    "--json": json,
};

/** OpenSSH 那幾個指令共用的旗標。/ The flags the OpenSSH-backed commands share. */
const SSH_FLAGS: Record<string, FlagSpec> = {
    "--via": via,
    "-N": { label: "sheet.part.noShell" },
    "-L": { label: localForward, value: "required" },
    "-R": { label: remoteForward, value: "required" },
    "-D": { label: (v) => ({ key: "sheet.part.dynamicForward", vars: { port: v } }), value: "required" },
    "--ssh-opt": { label: (v) => ({ key: v === "-t" ? "sheet.part.telepyTty" : "cli.part.sshOpt" }), value: "required" },
};

/** `share` 的對象：人寫使用者名稱，群組寫 `group:<名稱>`。/ Whom `share` is about: a person by username, a group as `group:<name>`. */
const who: Label = (v) => ({ key: v.startsWith("group:") ? "cli.part.shareGroup" : "cli.part.sharePerson" });
/** `share add` 和 `edit` 給什麼。/ What `share add` and `edit` give. */
const GIVES_FLAGS: Record<string, FlagSpec> = {
    "--account": { label: "cli.part.shareAccount", value: "required" },
    "--permission": { label: "cli.part.sharePermission", value: "required" },
    "--for": { label: "cli.part.shareFor", value: "required" },
};

const lanHostCommand = (is: TranslationKey): CommandSpec => ({ is, args: [tunnel, host] });

// ---------------------------------------------------------------- the table

/** 指令路徑 → 它的位置參數與旗標。順序照 `telepy --help`。/ Command path → its positionals and flags, in `telepy --help` order. */
export const CLI_PARTS: Readonly<Record<string, CommandSpec>> = {
    login: {
        is: "cli.part.login",
        args: ["cli.part.serverUrl"],
        flags: {
            "--with-token": { label: "cli.part.withToken", value: "required" },
            "--no-browser": { label: "cli.part.noBrowser" },
            "--device": { label: "cli.part.device" },
            "--no-device": { label: "cli.part.noDevice" },
            "--scope": { label: "cli.part.scope", value: "required" },
        },
    },
    logout: { is: "cli.part.logout" },
    whoami: { is: "cli.part.whoami" },
    password: { is: "cli.part.password" },
    mfa: { is: "cli.part.mfa" },
    "mfa totp add": { is: "cli.part.mfaTotpAdd", flags: { "--save-codes": { label: "cli.part.saveCodes", value: "required" } } },
    "mfa totp remove": { is: "cli.part.mfaTotpRemove" },
    "mfa recovery-codes": { is: "cli.part.mfaCodes", flags: { "--save-codes": { label: "cli.part.saveCodes", value: "required" } } },
    "mfa passkey add": { is: "cli.part.mfaPasskeyAdd" },
    "admin users ls": { is: "cli.part.usersLs", flags: { "--pending": { label: "cli.part.pending" } } },
    "admin users create": {
        is: "cli.part.usersCreate",
        args: ["cli.part.accountName"],
        flags: {
            "--email": { label: "cli.part.email", value: "required" },
            "--role": { label: "cli.part.role", value: "required" },
            "--group": { label: "cli.part.peopleGroup", value: "required" },
            "--google": { label: "cli.part.google" },
            "--temporary-password": { label: "cli.part.temporaryPassword" },
        },
    },
    "admin users reset-password": { is: "cli.part.usersReset", args: ["cli.part.accountName"], flags: { "--temporary": { label: "cli.part.temporaryPassword" } } },
    "admin users approve": { is: "cli.part.usersApprove", args: ["cli.part.accountName"], flags: { "--role": { label: "cli.part.role", value: "required" } } },
    "admin users decline": { is: "cli.part.usersDecline", args: ["cli.part.accountName"], flags: { "--reason": { label: "cli.part.reason", value: "required" } } },
    "api tokens": { is: "cli.part.apiTokens" },
    "api activity": { is: "cli.part.apiActivity", flags: { "--since": { label: "cli.part.since", value: "required" }, "--follow": { label: "cli.part.follow" } } },
    "share ls": { is: "cli.part.shareLs", args: [tunnel], flags: { "--json": json } },
    "share add": { is: "cli.part.shareAdd", args: [tunnel, who], flags: GIVES_FLAGS },
    "share edit": { is: "cli.part.shareEdit", args: [tunnel, who], flags: GIVES_FLAGS },
    "share rm": { is: "cli.part.shareRm", args: [tunnel, who] },
    "share group ls": { is: "cli.part.shareGroupLs" },
    "share group add": { is: "cli.part.shareGroupAdd", args: ["cli.part.shareGroupName", "cli.part.sharePerson"], repeat: true },
    "share group edit": {
        is: "cli.part.shareGroupEdit",
        args: ["cli.part.shareGroupName"],
        flags: { "--add": { label: "cli.part.shareGroupIn", value: "required" }, "--remove": { label: "cli.part.shareGroupOut", value: "required" } },
    },
    "share group rm": { is: "cli.part.shareGroupRm", args: ["cli.part.shareGroupName"] },
    "share requests": { is: "cli.part.shareRequests" },
    "share approve": { is: "cli.part.shareApprove", args: ["cli.part.shareRequest"] },
    "share decline": { is: "cli.part.shareDecline", args: ["cli.part.shareRequest"] },
    ls: { is: "cli.part.ls", flags: { "--online": { label: "cli.part.online" }, "--json": json } },
    status: { is: "cli.part.status", args: [tunnel] },
    ssh: { is: "sheet.part.telepySsh", args: [sshTarget], flags: SSH_FLAGS, rest: remote },
    exec: {
        is: "cli.part.exec",
        args: [target],
        repeat: true,
        flags: {
            "--label": { label: "cli.part.byLabel", value: "required" },
            "--group": { label: "cli.part.byGroup", value: "required" },
            "--wait-approval": { label: "cli.part.waitApproval" },
            "--json": json,
        },
        rest: "sheet.part.remoteCommand",
    },
    run: { is: "cli.part.run", args: ["cli.part.snippet", target], flags: { "--var": { label: "cli.part.snippetVar", value: "required" } } },
    "snippets ls": { is: "cli.part.snippetsLs", flags: { "--tunnel": onlyTunnel } },
    "keys ls": { is: "cli.part.keysLs" },
    "keys add": { is: "cli.part.keysAdd", args: ["cli.part.keyFile"], flags: { "--device": { label: "cli.part.keyDevice", value: "required" } } },
    "keys check": { is: "cli.part.keysCheck", args: [target], flags: { "--yes": { label: "cli.part.keysFix" } } },
    cp: { is: "cli.part.cp", args: ["cli.part.from", "cli.part.to"] },
    scp: { is: "cli.part.scp", args: ["cli.part.from", "cli.part.to"], flags: { "-r": { label: "cli.part.recursive" } } },
    sftp: { is: "cli.part.sftp", args: [target] },
    rsync: { is: "cli.part.rsync", args: ["cli.part.from", "cli.part.to"], flags: { "-az": { label: "cli.part.rsyncAz" } } },
    forward: {
        is: "sheet.part.telepyForward",
        args: [target, "sheet.part.telepyTo"],
        flags: { "--local": { label: "sheet.part.telepyLocal", value: "required" }, "--open": { label: "cli.part.open" } },
    },
    vpn: {
        is: "sheet.part.telepyVpn",
        args: [target, "sheet.part.vpnNetwork"],
        repeat: true,
        flags: {
            "--all": { label: "sheet.part.vpnAll" },
            "--lan-only": { label: "cli.part.vpnLanOnly" },
            "--check": { label: "cli.part.vpnCheck" },
            "--probe": { label: "cli.part.vpnProbe", value: "required" },
            "--dns-domain": { label: "cli.part.vpnDnsDomain", value: "required" },
            "--dns-server": { label: "cli.part.vpnDnsServer", value: "required" },
            "--carrier": { label: "cli.part.vpnCarrier" },
            "--no-carrier": { label: "cli.part.vpnNoCarrier" },
            "--over": { label: "cli.part.vpnOver", value: "required" },
        },
    },
    "vpn-service": { is: "cli.part.vpnService", args: ["cli.part.vpnServiceAction"] },
    proxy: {
        is: "cli.part.proxy",
        args: [target],
        flags: { "--browser": { label: "cli.part.proxyBrowser", value: "optional" }, "--port": { label: "cli.part.proxyPort", value: "required" } },
    },
    "lan ls": { is: "cli.part.lanLs", args: [tunnel] },
    "lan map": { is: "cli.part.lanMap", args: [tunnel] },
    "lan scan": { is: "cli.part.lanScan", args: [tunnel] },
    "lan check": lanHostCommand("cli.part.lanCheck"),
    "lan schedule": { is: "cli.part.lanSchedule", args: [tunnel], flags: { "--every": { label: "cli.part.every", value: "required" } } },
    "lan watch": lanHostCommand("cli.part.lanWatch"),
    "lan wake": lanHostCommand("cli.part.lanWake"),
    "lan os": lanHostCommand("cli.part.lanOs"),
    "lan show": lanHostCommand("cli.part.lanShow"),
    "lan add": {
        is: "cli.part.lanAdd",
        args: [tunnel, host],
        flags: { "--label": { label: "cli.part.hostName", value: "required" }, "--user": { label: "cli.part.hostUser", value: "required" } },
    },
    "lan edit": {
        is: "cli.part.lanEdit",
        args: [tunnel, host],
        flags: { "--labels": { label: "cli.part.hostLabels", value: "required" }, "--note": { label: "cli.part.hostNote", value: "required" } },
    },
    "lan rm": lanHostCommand("cli.part.lanRm"),
    browse: { is: "cli.part.browse", args: [tunnel, "cli.part.pageUrl"] },
    "browse ls": { is: "cli.part.browseLs" },
    "browse ports": { is: "cli.part.browsePorts", args: [tunnel] },
    "browse go": { is: "cli.part.browseGo", args: [browserId, "cli.part.pageUrl"] },
    "browse text": { is: "cli.part.browseText", args: [browserId], flags: { "--selector": { label: "cli.part.selectorOnly", value: "required" } } },
    "browse shot": { is: "cli.part.browseShot", args: [browserId], flags: { "-o": { label: "cli.part.saveTo", value: "required" } } },
    "browse click": { is: "cli.part.browseClick", args: [browserId], flags: { "--text": { label: "cli.part.clickText", value: "required" } } },
    "browse type": {
        is: "cli.part.browseType",
        args: [browserId, "cli.part.field", "cli.part.typed"],
        flags: { "--enter": { label: "cli.part.enter" } },
    },
    "browse close": { is: "cli.part.browseClose", args: [browserId] },
    sessions: { is: "cli.part.sessions" },
    "sessions end": { is: "cli.part.sessionsEnd", args: ["cli.part.sessionId"] },
    join: { is: "cli.part.join", flags: { ...JOIN_FLAGS, "--yes": { label: "cli.part.joinYes" } } },
    "join status": { is: "cli.part.joinStatus", args: ["cli.part.joinId"], flags: { "--json": json } },
    "join wait": { is: "cli.part.joinWait", args: ["cli.part.joinId"] },
    "join cancel": { is: "cli.part.joinCancel", args: ["cli.part.joinId"] },
    rejoin: { is: "cli.part.rejoin", args: [tunnel], flags: { ...JOIN_FLAGS, "--now": { label: "cli.part.rejoinNow" }, "--here": { label: "cli.part.rejoinHere" }, "--yes": { label: "cli.part.joinYes" } } },
    rm: { is: "cli.part.rm", args: [tunnel], flags: { "--yes": { label: "cli.part.rmYes" }, "--keep-device": { label: "cli.part.rmKeepDevice" }, "--revoke-apps": { label: "cli.part.rmRevokeApps" }, "--json": json } },
    "recordings ls": { is: "cli.part.recordingsLs", flags: { "--tunnel": onlyTunnel } },
    "recordings play": { is: "cli.part.recordingsPlay", args: ["cli.part.recordingId"], flags: { "--speed": { label: "cli.part.speed", value: "required" } } },
    "config install": { is: "cli.part.configInstall", args: [tunnel], repeat: true, flags: { "--all": { label: "cli.part.allTunnels" }, "--via": via } },
    "config vpn-admin": { is: "cli.part.vpnAdmin", args: ["cli.part.vpnAdminValue"] },
    "config update": { is: "cli.part.configUpdate" },
    "config remove": { is: "cli.part.configRemove", args: [tunnel], repeat: true, flags: { "--all": { label: "cli.part.allTunnels" } } },
    "config tidy": { is: "cli.part.configTidy" },
    completions: { is: "cli.part.completions" },
    doctor: { is: "cli.part.doctor" },
    language: { is: "cli.part.language", args: ["cli.part.languageValue"] },
    update: { is: "cli.part.update", flags: { "--check": { label: "cli.part.updateCheck" }, "--to": { label: "cli.part.updateTo", value: "required" } } },
    uninstall: { is: "cli.part.uninstall", flags: { "--dry-run": { label: "cli.part.dryRun" } } },
    examples: { is: "cli.part.examples", args: ["cli.part.examplesWhat"] },
};

/** 指令前面的 `NAME=…`，與 `export NAME=…` 那幾行。/ A `NAME=…` in front of a command, and the `export NAME=…` lines. */
const ENV_PARTS: Readonly<Record<string, TranslationKey>> = {
    TELEPY_URL: "cli.part.serverUrl",
    TELEPY_TOKEN: "cli.part.envToken",
    TELEPY_TOKEN_FILE: "cli.part.envTokenFile",
    TELEPY_LAN_PASSWORD: "cli.part.envLanPassword",
};

// ---------------------------------------------------------------- reading a line

interface Word {
    start: number;
    end: number;
    /** 去掉引號後的值。/ The value without its quotes. */
    value: string;
}

/** shell 式拆詞（單引號、雙引號、反斜線），到指令結束為止（`|`、`;`、`)`、`&&`）。/ Shell words up to the end of the command. */
function words(line: string, from: number): Word[] {
    const out: Word[] = [];
    let i = from;
    while (i < line.length) {
        while (i < line.length && (line[i] === " " || line[i] === "\t")) i++;
        if (i >= line.length) break;
        if ("|;)".includes(line[i]) || line.startsWith("&&", i)) break;
        const start = i;
        let value = "";
        let quote: string | null = null;
        for (; i < line.length; i++) {
            const c = line[i];
            if (quote) {
                if (c === quote) quote = null;
                else if (c === "\\" && quote === '"' && i + 1 < line.length) value += line[++i];
                else value += c;
            } else if (c === "'" || c === '"') quote = c;
            else if (c === "\\" && i + 1 < line.length) value += line[++i];
            else if (c === " " || c === "\t" || "|;)".includes(c) || line.startsWith("&&", i)) break;
            else value += c;
        }
        out.push({ start, end: i, value });
    }
    return out;
}

const resolve = (label: Label, value: string): PartLabel => (typeof label === "function" ? label(value) : { key: label });

/** `telepy` 在這一行的哪裡開始（行首，或空白、`(` 後面）；沒有 = -1。/ Where `telepy` starts in the line (at the start, or after a space or `(`); -1 = not there. */
function telepyAt(line: string): number {
    let from = 0;
    for (;;) {
        const i = line.indexOf("telepy ", from);
        if (i < 0) return line === "telepy" || line.endsWith(" telepy") ? line.length - "telepy".length : -1;
        if (i === 0 || " (\t".includes(line[i - 1])) return i;
        from = i + 1;
    }
}

/**
 * 一行指令拆成幾段。段與段之間（與前後）沒被涵蓋的字照原樣顯示；`parts` 依位置排好、互不重疊。
 * One line split into parts. Text between the parts (and around them) is shown as it is; `parts` are in order and never overlap.
 */
export function lineParts(line: string): LinePart[] {
    const at = telepyAt(line);
    if (at < 0) return otherLine(line);
    const parts: LinePart[] = [];
    // 前面的 `NAME=… `（環境變數）或 `ID=$(`（把輸出存起來）。/ A leading `NAME=… ` (environment) or `ID=$(` (keeping the output).
    const before = line.slice(0, at);
    const env = before.match(/^([A-Z][A-Z0-9_]*)=\S*\s+$/);
    if (env && ENV_PARTS[env[1]]) parts.push({ start: 0, end: before.trimEnd().length, label: { key: ENV_PARTS[env[1]] } });
    else if (/^[A-Za-z_][A-Za-z0-9_]*=\$\($/.test(before)) parts.push({ start: 0, end: at, label: { key: "cli.part.keepOutput", vars: { name: before.slice(0, before.indexOf("=")) } } });
    else if (before.trim() !== "") parts.push({ start: 0, end: before.trimEnd().length, unknown: `text before telepy: ${before}` });

    const all = words(line, at);
    const w = all.slice(1);
    // 指令路徑：表裡找得到的最長那個。/ The command path: the longest one in the table.
    let depth = 0;
    for (let n = Math.min(3, w.length); n >= 1; n--) {
        if (Object.hasOwn(CLI_PARTS, w.slice(0, n).map((x) => x.value).join(" "))) {
            depth = n;
            break;
        }
    }
    if (depth === 0) {
        parts.push({ start: at, end: all[all.length - 1].end, unknown: `unknown command: ${w.map((x) => x.value).join(" ")}` });
        return parts;
    }
    const path = w.slice(0, depth).map((x) => x.value).join(" ");
    const spec = CLI_PARTS[path];
    parts.push({ start: at, end: w[depth - 1].end, command: true, label: { key: spec.is } });
    let arg = 0;
    for (let i = depth; i < w.length; i++) {
        const word = w[i];
        if (word.value === "--" && line.slice(word.start, word.end) === "--") {
            const last = w[w.length - 1];
            const text = line.slice(w[i + 1]?.start ?? word.end, last.end);
            parts.push({ start: word.start, end: last.end, ...(spec.rest ? { label: resolve(spec.rest, text) } : { unknown: `${path}: nothing says what follows --` }) });
            break;
        }
        if (/^-./.test(word.value) && line[word.start] === "-") {
            const eq = word.value.startsWith("--") ? word.value.indexOf("=") : -1;
            const name = eq > 0 ? word.value.slice(0, eq) : word.value;
            const flag = spec.flags?.[name];
            if (!flag) {
                parts.push({ start: word.start, end: word.end, unknown: `${path}: unknown flag ${name}` });
                continue;
            }
            let value = eq > 0 ? word.value.slice(eq + 1) : "";
            let end = word.end;
            const next = w[i + 1];
            if (eq < 0 && flag.value && next && (flag.value === "required" || !(next.value.startsWith("-") && line[next.start] === "-"))) {
                value = next.value;
                end = next.end;
                i++;
            }
            parts.push({ start: word.start, end, label: resolve(flag.label, value) });
            continue;
        }
        const label = spec.args?.[arg] ?? (spec.repeat ? spec.args?.[spec.args.length - 1] : undefined);
        arg++;
        parts.push({ start: word.start, end: word.end, ...(label ? { label: resolve(label, word.value) } : { unknown: `${path}: unexpected argument ${word.value}` }) });
    }
    return parts;
}

/** 不是 telepy 的那幾行：`export NAME=…`、`curl -x <代理> <網址>`。/ The lines that aren't telepy: `export NAME=…`, `curl -x <proxy> <url>`. */
function otherLine(line: string): LinePart[] {
    const exp = line.match(/^export ([A-Z][A-Z0-9_]*)=/);
    if (exp) return [{ start: 0, end: line.length, ...(ENV_PARTS[exp[1]] ? { label: { key: ENV_PARTS[exp[1]] } } : { unknown: `unknown variable ${exp[1]}` }) }];
    const curl = line.match(/^curl (-x \S+) /);
    if (curl) return [{ start: 5, end: 5 + curl[1].length, label: { key: "cli.part.curlProxy" } }];
    return [{ start: 0, end: line.length, unknown: `no telepy command in: ${line}` }];
}

/** 畫面上的一片：文字、它的說明（沒有 = 照原樣顯示），以及前面要不要空一格。/ A piece on screen: its text, its label (none = shown as it is) and whether a space comes before it. */
export interface LinePiece {
    text: string;
    label?: PartLabel;
    command?: boolean;
    space: boolean;
}

/** 整行切成連續的幾片（段落之間的字也算一片），照 `space` 接回去就是原文。/ The whole line as consecutive pieces (text between parts is a piece too); joined by `space` they give the line back. */
export function linePieces(line: string): LinePiece[] {
    const out: LinePiece[] = [];
    let at = 0;
    const gap = (to: number) => {
        const between = line.slice(at, to);
        const text = between.trim();
        if (text) out.push({ text, space: out.length > 0 && /^\s/.test(between) });
        return /\s$/.test(between);
    };
    for (const p of lineParts(line)) {
        const space = gap(p.start);
        out.push({ text: line.slice(p.start, p.end), ...(p.label ? { label: p.label } : {}), ...(p.command ? { command: true } : {}), space: out.length > 0 && space });
        at = p.end;
    }
    gap(line.length);
    return out;
}

/**
 * 這一行要不要逐段標示：有任何一段有說明就標。只有 `telepy ls` 的那一行也要標——以前覺得「標題已經說了」，
 * 但人看的是指令，不知道 `ls` 是什麼的人正需要那一個圖例。
 * Whether a line gets its parts marked: whenever any part has a label. A bare `telepy ls` is marked too — the title
 * says what the example is for, but someone who doesn't know what `ls` means reads the command, and needs its legend.
 */
export function explains(parts: readonly LinePart[]): boolean {
    return parts.some((p) => p.label !== undefined);
}
