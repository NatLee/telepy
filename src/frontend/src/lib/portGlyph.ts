/**
 * 遠端瀏覽器面板裡每個 port 格子畫哪個小圖（`components/tunnels/PortArt.tsx` 畫）：照它的名稱 / 標題 / 協定認服務的種類，
 * 認不出來就是一般網頁（有網址）或網路孔（沒有）。純函式。
 * Which small drawing a port tile gets in the remote browser panel (drawn by `components/tunnels/PortArt.tsx`): the kind
 * of service told from its name / title / protocol, else a plain web page (it has a URL) or a network jack (it hasn't).
 * Pure.
 *
 * 還在猜的 port 沒有名稱（`portName` 不用常見服務表），所以只會拿到「網頁」：圖不替還沒確認的東西說話。
 * A port whose scheme is still a guess has no name (`portName` skips the table), so it only ever gets "page": the
 * drawing never claims what nobody has confirmed.
 */
import type { DevicePort } from "./devicePorts.ts";

export type PortGlyph =
    | "page" | "screen" | "server" | "box" | "code" | "chart" | "home" | "media" | "network" | "folder"
    | "terminal" | "database" | "printer" | "socket";

/** 由上往下第一個對到的算數（遠端桌面在網路之前：noVNC 的標題常有「VNC」也可能有主機名稱）。/ First match wins. */
const RULES: readonly [RegExp, PortGlyph][] = [
    [/novnc|kasm|guacamole|\bvnc\b|\brdp\b|rustdesk|remote ?desktop|xpra|\bneko\b/i, "screen"],
    [/proxmox|esxi|vmware|cockpit|webmin|truenas|unraid|openmediavault|synology|\bidrac\b|\bilo\b|ipmi/i, "server"],
    [/portainer|docker|kubernetes|\bk8s\b|rancher|podman|dockge/i, "box"],
    [/\bvite\b|webpack|next\.js|nuxt|jupyter|code-server|vs ?code|gitea|gitlab|forgejo|storybook/i, "code"],
    [/grafana|prometheus|kibana|netdata|uptime|influx|zabbix|glances/i, "chart"],
    [/home assistant|node-red|homebridge|openhab|zigbee|mqtt/i, "home"],
    [/jellyfin|\bplex\b|\bemby\b|navidrome|rtsp|frigate|camera/i, "media"],
    [/pi-hole|adguard|openwrt|\bluci\b|unifi|router|pfsense|opnsense|\bdns\b|wireguard/i, "network"],
    [/nextcloud|syncthing|file ?browser|seafile|\bsmb\b|\bnfs\b|\bafp\b|\bftp\b|webdav|qbittorrent|transmission/i, "folder"],
    [/\bssh\b|telnet|ttyd|terminal/i, "terminal"],
    [/sql|postgres|redis|mongo|mariadb|database|elastic|clickhouse/i, "database"],
    [/printer|\bipp\b|cups|octoprint/i, "printer"],
];

export function portGlyph(p: Pick<DevicePort, "url" | "title" | "proto">, name: string | null): PortGlyph {
    const text = [name, p.title, p.proto].filter(Boolean).join(" ");
    for (const [re, glyph] of RULES) if (re.test(text)) return glyph;
    return p.url ? "page" : "socket";
}
