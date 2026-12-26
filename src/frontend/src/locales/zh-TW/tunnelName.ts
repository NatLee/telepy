import type { tunnelName as source } from "../en/tunnelName.ts";

export const tunnelName: Record<keyof typeof source, string> = {
    // ── 通道名稱 / Tunnel names (lib/tunnelName.ts, components/tunnels/TunnelNameHelp.tsx) ──
    "tunnelName.rules": "會變成 SSH 的主機名稱：只能用英文字母、數字、'.'、'_'、'-'，字母或數字開頭、不能只有數字（最多 63 字）。大小寫不同也算同一個名稱。",
    "tunnelName.rulesJoin": "留空就用裝置的主機名稱。名稱會變成 SSH 的主機名稱：只能用英文字母、數字、'.'、'_'、'-'，字母或數字開頭、不能只有數字（最多 63 字）；大小寫不同也算同一個名稱。",
    "tunnelName.why": "為什麼？",
    "tunnelName.whyTitle": "為什麼有這些規則",
    "tunnelName.why1": "名稱就是 SSH 的主機名稱：{ssh}、{cli} 和產生的 SSH 設定都直接用它。",
    "tunnelName.why2": "在 SSH 設定裡，空白會把一個名稱拆成兩個；SSH 在命令列也會直接拒絕含空白或 shell 符號的主機名稱。{chars} 在 SSH 設定裡各有用途。",
    "tunnelName.why3": "Telepy 自己也用到 '@' 和 ':'：{at}、{colon}。",
    "tunnelName.whyDigits": "只有數字已經有別的意思：SSH 會把 {digits} 當成位址 {address}，{number} 指的是 42 號通道。所以名稱不能只有數字。",
    "tunnelName.why4": "SSH 連線時會把主機名稱轉成小寫，所以 {upper} 和 {lower} 會連到同一條通道，因此兩者只能存在一個。",
    "tunnelName.whySource": "這些都是照 OpenSSH 對主機名稱的規則。",
    "tunnelName.err.empty": "請取個名稱。",
    "tunnelName.err.tooLong": "最多 63 個字。",
    "tunnelName.err.firstChar": "請用英文字母或數字開頭。",
    "tunnelName.err.chars": "只能用英文字母、數字、'.'、'_'、'-'。不能用：{chars}",
    "tunnelName.err.digits": "請加一個英文字母：只有數字會被當成通道的號碼。",
    "tunnelName.space": "空白",
    "tunnelName.whitespace": "Tab 或換行",
    "tunnelName.use": "改成「{name}」",
    "tunnelName.taken": "已經有通道用了這個名稱（大小寫不同也算同一個）。",
    "tunnelName.old.chip": "名稱需修改",
    "tunnelName.old.title": "這個名稱不能當 SSH 主機名稱",
    "tunnelName.old.body": "這是規則之前就能用的名稱。連線照樣能用（產生的 SSH 設定改用通道的連接埠），但改名之後，SSH 指令裡也能直接寫這個名稱。",
};
