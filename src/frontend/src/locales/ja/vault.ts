import type { vault as source } from "../en/vault.ts";

export const vault: Record<keyof typeof source, string> = {
    "vault.title": "保存したログイン",
    "vault.description": "保存したリモートデスクトップと LAN の SSH ログインです。それぞれサーバー側で暗号化され、あなただけが、その対象にだけ使えます。パスワードや鍵は二度と表示されません。",
    "vault.empty": "まだ何も保存していません。デスクトップに接続するときに「ログインを保存」にチェックを入れてください。",
    "vault.openDesktop": "リモートデスクトップを開く",
    "vault.lastUsed": "最終使用：{date}",
    "vault.neverUsed": "未使用",
    "vault.kindKey": "秘密鍵",
    "vault.kindPassword": "パスワード",
    "vault.delete": "削除",
    "vault.deleted": "{label} を削除しました。",
    "vault.deleteFailed": "保存したログインを削除できませんでした。",
    "vault.deleteTitle": "保存したログインを削除しますか？",
    "vault.deleteMessage": "{label} を保管庫から削除します。次回はパスワードを入力してください。",
};
