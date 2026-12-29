import type { tunnelActions as source } from "../en/tunnelActions.ts";

export const tunnelActions: Record<keyof typeof source, string> = {
    // ── トンネル操作メニュー / Tunnel actions ──────────────────────
    "tunnelActions.aria": "トンネル操作",
    "tunnelActions.logs": "ログ",
    "tunnelActions.targetServerUsers": "ターゲットサーバーユーザー",
    "tunnelActions.viewTargetUsers": "ターゲットサーバーユーザーを表示",
    "tunnelActions.shareTunnel": "トンネルを共有",
    "tunnelActions.manageSharing": "共有を管理",
    "tunnelActions.leaveTunnel": "トンネルから退出",
    "tunnelActions.more": "その他",
    "tunnelActions.portForwarding": "ポート転送",
    "tunnelActions.portForwardingHint": "ポート転送・SOCKS プロキシ・ファイルコピーを図解付きで",
    "tunnelActions.sshConfig": "SSH 設定",
    "tunnelActions.sshConfigHint": "~/.ssh/config に追加する Host エントリ",
    "tunnelActions.network": "LAN ホスト",
    "tunnelActions.networkHint": "このデバイスの背後のマシン：スキャンと接続",
    "tunnelActions.desktopHint": "ブラウザーで画面を見て操作する（RDP / VNC）",
    "tunnelActions.installScript": "デバイス用インストールスクリプト",
    "tunnelActions.targetServerUsersHint": "デバイスにログインできる OS アカウント",
    "tunnelActions.shareHint": "他の Telepy ユーザーにアクセスを許可",
    "tunnelActions.logsHint": "ログイン、切断、拒否された接続、誰が何を変更したか",
    "tunnelActions.leaveHint": "共有されたこのトンネルを一覧から外す",
    "tunnelActions.deleteTunnel": "トンネルを削除",
    "tunnelActions.deleteHint": "全員のトンネルと鍵を削除",
    "tunnelActions.terminalHint": "デバイスの Web シェルを開く",
    "tunnelActions.filesHint": "ファイルの閲覧・アップロード・ダウンロード（SFTP）",
    "tunnelActions.browserHint": "デバイスのネットワークから Web を閲覧",
    "tunnelActions.offlineHint": "デバイスは現在オフラインです",
    "tunnelActions.deviceKeys": "デバイスのキー",
    "tunnelActions.deviceKeysHint": "自分の SSH キーをこのデバイスに入れる",

    "tunnelActions.moveToGroup": "グループへ移動",
    "tunnelActions.moveToGroupHint": "一覧用の自分のフォルダー",

    "tunnelActions.groupQuick": "すぐ開く",
    "tunnelActions.groupPage": "トンネルのページ",
};
