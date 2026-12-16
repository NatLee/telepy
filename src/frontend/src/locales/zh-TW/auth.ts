import type { auth as source } from "../en/auth.ts";

export const auth: Record<keyof typeof source, string> = {
    // ── 登入 / Login ───────────────────────────────────────────────
    "auth.footer": "自架的反向 SSH 閘道",
    "auth.headline": "每台裝置，不論在哪都連得上。",
    "auth.tagline": "Telepy 為 NAT 與防火牆後方的機器維持反向 SSH 通道，終端機、檔案與內網網頁都能直接在瀏覽器裡使用。",
    "auth.diagramDevice": "裝置",
    "auth.diagramBrowser": "瀏覽器",
    "auth.diagramReverseSsh": "反向 SSH",
    "auth.featureTerminal": "網頁終端機",
    "auth.featureTerminalBody": "在瀏覽器裡開完整的 SSH 工作階段，免安裝。",
    "auth.featureFiles": "檔案管理",
    "auth.featureFilesBody": "透過 SFTP 瀏覽、上傳與下載。",
    "auth.featureBrowser": "遠端瀏覽器",
    "auth.featureBrowserBody": "開啟裝置所在內網的網頁服務。",
    "auth.featureSharing": "分享與權限",
    "auth.featureSharingBody": "依通道授予隊友檢視、編輯或管理權限。",
    "auth.showPassword": "顯示密碼",
    "auth.hidePassword": "隱藏密碼",
    "auth.or": "或",
};
