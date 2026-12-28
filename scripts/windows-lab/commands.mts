// Windows 實機測試（.github/workflows/windows-lab.yml）用：把網頁上給使用者貼的 Windows 指令原樣產生出來——直接呼叫前端
// 產生它們的函式，所以測到的就是網頁上的那一份，不是另抄一份。
// For the Windows lab (.github/workflows/windows-lab.yml): prints the Windows commands the web page gives people to paste,
// made by the very functions the frontend uses, so the lab runs what the page shows rather than a copy of it.
//
//   node commands.mts authorize <key>...         精靈「授權」步驟的 PowerShell / the wizard's authorize step
//   node commands.mts one-time <url> <install id> 精靈「連線」步驟的 PowerShell 一次性指令 / the wizard's one-time command
//   node commands.mts ssh-install <config.json>  SSH config 對話框的 PowerShell 安裝指令 / the SSH config dialog's install
//   node commands.mts ssh-remove <config.json>   同一個對話框的移除指令 / its remove command
//   node commands.mts ssh-others <config.json>   同一個對話框「只留現在這組名稱」的指令 / its "keep only the names of now" command
//   node commands.mts ssh-manual <config.json>   同一個對話框「手動貼上」的區塊（Windows）/ its hand-pasted blocks (Windows)
//
// <config.json> = `GET /tunnels/server/config/{id}?username_ids=…&transport=auto` 的回應 / that endpoint's answer.
import { readFileSync } from "node:fs";
import { authorizeKeysCommand, oneTimeCommand } from "../../src/frontend/src/lib/tunnelSetup.ts";
import { adaptForShell, carrierFor, deviceKeyAlias, installCommand, parseServerStanzas, removeCommand, removeOtherNamesCommand, stanzaText } from "../../src/frontend/src/lib/sshConfig.ts";

interface ConfigAnswer {
    config: string;
    known_hosts?: string | null;
    carrier_url?: string | null;
    server: { alias: string; legacy_alias?: string | null };
    hosts?: { alias: string }[];
}

// 跟 hooks/useConfigModal.ts 與 components/sshconfig/SshConfigInstall.tsx 一樣的組法（單台、一般版面）。
// Put together as hooks/useConfigModal.ts and components/sshconfig/SshConfigInstall.tsx do (one device, plain layout).
function stanzasOf(path: string) {
    const data = JSON.parse(readFileSync(path, "utf8")) as ConfigAnswer;
    const stanzas = parseServerStanzas(data.config, [data.server.alias, ...(data.hosts ?? []).map((h) => h.alias)]);
    const serverStanza = stanzas.find((s) => s.alias === data.server.alias) ?? null;
    const deviceStanzas = stanzas.filter((s) => s !== serverStanza);
    const legacyAlias = data.server.legacy_alias;
    const legacy = legacyAlias && serverStanza && legacyAlias !== serverStanza.alias ? { alias: legacyAlias, me: serverStanza.alias } : null;
    return { data, serverStanza, deviceStanzas, legacy };
}

const [what, ...args] = process.argv.slice(2);
let out: string;
switch (what) {
    case "authorize":
        out = authorizeKeysCommand(args, "windows");
        break;
    case "one-time":
        out = oneTimeCommand("powershell", args[0], args[1]);
        break;
    case "ssh-install": {
        const { data, serverStanza, deviceStanzas, legacy } = stanzasOf(args[0]);
        const all = [...(serverStanza ? [serverStanza] : []), ...deviceStanzas];
        out = installCommand("powershell", all, data.known_hosts ?? null, carrierFor(serverStanza, data.carrier_url), legacy, { compact: false, server: serverStanza?.alias ?? null });
        break;
    }
    case "ssh-remove": {
        const { serverStanza, deviceStanzas, legacy } = stanzasOf(args[0]);
        const server = serverStanza?.alias ?? null;
        out = removeCommand("powershell", deviceStanzas.map((s) => s.alias), server, server ? { alias: legacy?.alias ?? "", me: server } : null);
        break;
    }
    case "ssh-others": {
        const { serverStanza, deviceStanzas } = stanzasOf(args[0]);
        const keys = [...new Set(deviceStanzas.map(deviceKeyAlias).filter((k): k is string => !!k))];
        if (!serverStanza || !keys.length) throw new Error("these blocks do not say which device they are for");
        out = removeOtherNamesCommand("powershell", deviceStanzas.map((s) => s.alias), keys, serverStanza.alias);
        break;
    }
    case "ssh-manual": {
        // 對話框「手動貼上」那幾張卡片的內容（`SshConfigInstall` 用 `adaptForShell` + `stanzaText`）。/ What the dialog's
        // "Paste by hand" cards show.
        const { serverStanza, deviceStanzas } = stanzasOf(args[0]);
        out = adaptForShell([...(serverStanza ? [serverStanza] : []), ...deviceStanzas], "powershell").map(stanzaText).join("\n");
        break;
    }
    default:
        process.stderr.write("usage: commands.mts authorize <key>... | one-time <url> | ssh-install <config.json> | ssh-remove <config.json> | ssh-others <config.json> | ssh-manual <config.json>\n");
        process.exit(2);
}
process.stdout.write(out.endsWith("\n") ? out : out + "\n");
