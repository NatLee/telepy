import type { nav as source } from "../en/nav.ts";

export const nav: Record<keyof typeof source, string> = {
    // ── 導覽 / Navigation & layout ─────────────────────────────────
    "nav.tunnels": "通道",
    "nav.keys": "金鑰",
    "nav.peopleGroups": "群組",
    "nav.sessions": "即時連線",
    "nav.recordings": "終端機錄影",
    "nav.logs": "日誌",
    "nav.webhooks": "Webhooks",
    "nav.activity": "AI 活動",
    "nav.settings": "網站設定",
    "nav.admin": "管理",
    "nav.logout": "登出",
    "nav.roleAdministrator": "管理員",
    "nav.roleUser": "使用者",
    "nav.dashboard": "儀表板",
    "nav.toggleMenu": "切換導覽選單",
    "nav.navigationMenu": "導覽選單",
    "nav.collapseSidebar": "收合側邊欄",
    "nav.expandSidebar": "展開側邊欄",
    "nav.preferences": "偏好設定",
    "nav.cheatsheet": "指令",
    "nav.network": "網路拓撲",
    "nav.desktop": "遠端桌面",
    "nav.terminal": "終端機",
    "nav.sectionConnect": "連線",
    "nav.sectionRecords": "紀錄",
    "nav.sectionAccess": "存取",
    "nav.sectionIntegrations": "整合",
    "nav.mcp": "MCP",
    "nav.adminLogs": "稽核日誌",
    "nav.adminActivity": "全站 AI 活動",
    "nav.adminSessions": "全站即時連線",
    "nav.adminRecordings": "全站錄影",
    "nav.adminWebhooks": "全站 Webhook",
    "nav.adminCommands": "全站指令規則",

    // ── 指令規則 / Command rules ──
    "nav.commands": "指令規則",

    "nav.api": "API",
    "nav.adminHealth": "伺服器狀態",
    "nav.adminApiActivity": "全站 API 活動",

    "nav.adminNotifications": "全站通知",
    "nav.areaPeople": "使用者與權限",
    "nav.areaRules": "規則與通知",
    "nav.areaActivity": "全站活動",
    "nav.areaApiActivity": "API 活動",

    "nav.sshTidy": "SSH config 編輯器",
};
