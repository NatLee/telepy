import type { auth as source } from "../en/auth.ts";

export const auth: Record<keyof typeof source, string> = {
    // ── ログイン / Login ───────────────────────────────────────────
    "auth.footer": "セルフホスト型リバース SSH ゲートウェイ",
    "auth.headline": "どこにあるデバイスにも、すぐ届く。",
    "auth.tagline": "Telepy は NAT やファイアウォールの内側にあるマシンへのリバース SSH トンネルを維持し、ターミナル・ファイル・Web アプリをブラウザから直接使えるようにします。",
    "auth.diagramDevice": "デバイス",
    "auth.diagramBrowser": "ブラウザ",
    "auth.diagramReverseSsh": "リバース SSH",
    "auth.featureTerminal": "Web ターミナル",
    "auth.featureTerminalBody": "ブラウザで完全な SSH セッション。インストール不要。",
    "auth.featureFiles": "ファイル管理",
    "auth.featureFilesBody": "SFTP で閲覧・アップロード・ダウンロード。",
    "auth.featureBrowser": "リモートブラウザ",
    "auth.featureBrowserBody": "デバイス側ネットワークの Web アプリを開けます。",
    "auth.featureSharing": "共有と権限",
    "auth.featureSharingBody": "トンネルごとに閲覧・編集・管理権限を付与できます。",
    "auth.showPassword": "パスワードを表示",
    "auth.hidePassword": "パスワードを隠す",
    "auth.or": "または",
};
