import type { vault as source } from "../en/vault.ts";

export const vault: Record<keyof typeof source, string> = {
    "vault.title": "已存的登入",
    "vault.description": "你存的遠端桌面與區網 SSH 登入。每一筆都在伺服器端加密、只有你能用、只對它的目標有效，密碼或私鑰不會再顯示。",
    "vault.empty": "還沒有存任何登入。連到桌面時勾選「幫這個桌面存下這組登入」。",
    "vault.openDesktop": "開啟遠端桌面",
    "vault.lastUsed": "最後使用：{date}",
    "vault.neverUsed": "還沒用過",
    "vault.kindKey": "私鑰",
    "vault.kindPassword": "密碼",
    "vault.delete": "刪除",
    "vault.deleted": "已刪除 {label}。",
    "vault.deleteFailed": "無法刪除已存的登入。",
    "vault.deleteTitle": "刪除已存的登入？",
    "vault.deleteMessage": "{label} 會從你的憑證庫移除，下次再自己輸入密碼即可。",
};
