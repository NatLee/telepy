import type { accountName as source } from "../en/accountName.ts";

export const accountName: Record<keyof typeof source, string> = {
    "accountName.err.empty": "請輸入帳號名稱。",
    "accountName.err.tooLong": "最多 128 個字。",
    "accountName.err.control": "帳號名稱不能有換行、Tab 或看不見的字元。",
    "accountName.err.chars": "帳號名稱不能用：{chars}",
    "accountName.err.dash": "帳號名稱不能以「-」開頭，空白後面也不能接「-」。",
    "accountName.err.backslash": "帳號名稱不能以反斜線結尾。",
    "accountName.why": "為什麼？",
    "accountName.whyTitle": "這個名稱會被寫進 SSH 設定",
    "accountName.why1": "每個使用這條通道的人，{config} 裡都會有一行 {user}；裝置上的服務檔也會寫到它。",
    "accountName.why2": "換行在那裡會變成新的一行設定，{chars} 這類字元對 ssh 或 shell 另有意思。",
    "accountName.why3": "Windows 的 {win}、{domain}，以及中文、日文名稱都可以用。",
    "accountName.whySource": "這是 OpenSSH 自己對使用者名稱的檢查。",
    "accountName.old.chip": "不能使用",
    "accountName.old.chipHint": "這個名稱含有不能寫進 SSH 設定的字元，產生的設定與腳本不會包含它。請移除後，用裝置上真正的帳號名稱重新加入。",
};
