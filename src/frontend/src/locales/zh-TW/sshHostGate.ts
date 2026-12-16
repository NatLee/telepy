import type { sshHostGate as source } from "../en/sshHostGate.ts";

export const sshHostGate: Record<keyof typeof source, string> = {
    "sshHostGate.title": "走錯門了，這扇是給 SSH 的",
    "sshHostGate.body": "{ssh} 是裝置與筆電用 SSH 敲的門。人要走另一扇：網頁在 {web}，在這裡登入會被拒絕。",
    "sshHostGate.go": "帶我去 {host}",
    "sshHostGate.why": "刻意分成兩扇門：網頁只能從它自己的網址（以及守著它的東西）進來，SSH 則保有一個直接到伺服器的名稱。",
    "sshHostGate.signSsh": "ssh",
    "sshHostGate.signWeb": "網頁",
};
