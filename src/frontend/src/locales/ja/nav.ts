import type { nav as source } from "../en/nav.ts";

export const nav: Record<keyof typeof source, string> = {
    // ── ナビゲーション / Navigation & layout ───────────────────────
    "nav.tunnels": "トンネル",
    "nav.keys": "キー",
    "nav.peopleGroups": "グループ",
    "nav.sessions": "ライブセッション",
    "nav.recordings": "ターミナル録画",
    "nav.logs": "ログ",
    "nav.webhooks": "Webhooks",
    "nav.activity": "AI アクティビティ",
    "nav.settings": "サイト設定",
    "nav.admin": "管理",
    "nav.logout": "ログアウト",
    "nav.roleAdministrator": "管理者",
    "nav.roleUser": "ユーザー",
    "nav.dashboard": "ダッシュボード",
    "nav.toggleMenu": "ナビゲーションメニューを切り替え",
    "nav.navigationMenu": "ナビゲーションメニュー",
    "nav.collapseSidebar": "サイドバーを折りたたむ",
    "nav.expandSidebar": "サイドバーを展開",
    "nav.preferences": "環境設定",
    "nav.cheatsheet": "コマンド",
    "nav.network": "ネットワーク",
    "nav.desktop": "リモートデスクトップ",
    "nav.terminal": "ターミナル",
    "nav.sectionConnect": "接続",
    "nav.sectionRecords": "記録",
    "nav.sectionAccess": "アクセス",
    "nav.sectionIntegrations": "連携",
    "nav.mcp": "MCP",
    "nav.adminLogs": "監査ログ",
    "nav.adminActivity": "全体の AI アクティビティ",
    "nav.adminSessions": "全体のライブセッション",
    "nav.adminRecordings": "全体の録画",
    "nav.adminWebhooks": "サイト全体の Webhook",
    "nav.adminCommands": "サイト全体のコマンドルール",

    // ── 指令規則 / Command rules ──
    "nav.commands": "コマンドルール",

    "nav.api": "API",
    "nav.adminHealth": "サーバーの状態",
    "nav.adminApiActivity": "全体の API アクティビティ",

    "nav.adminNotifications": "サイト全体の通知",
    "nav.areaPeople": "ユーザーとアクセス",
    "nav.areaRules": "ルールと通知",
    "nav.areaActivity": "サイト全体の活動",
    "nav.areaApiActivity": "API アクティビティ",

    "nav.sshTidy": "SSH config エディター",
};
