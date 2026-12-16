import type { lanLogin as source } from "../en/lanLogin.ts";

export const lanLogin: Record<keyof typeof source, string> = {
    "lanLogin.title": "{host} のログインを保存",
    "lanLogin.description": "パスワード、秘密鍵、またはその両方。Telepy がこのホップで SSH に渡します。ターミナルには表示されません。",
    "lanLogin.label": "名前",
    "lanLogin.login": "ログイン名",
    "lanLogin.password": "パスワード",
    "lanLogin.passwordHint": "askpass 経由で SSH に渡すため、ターミナルを通りません。",
    "lanLogin.key": "秘密鍵",
    "lanLogin.keyHint": "ファイル全体を貼り付けてください（OpenSSH または PEM 形式）。パスフレーズ付きの鍵は SSH が解除できないため拒否されます。",
    "lanLogin.needOne": "パスワード、秘密鍵、またはその両方を入力してください。",
    "lanLogin.save": "保存",
    "lanLogin.saved": "{label} を保存しました。",
    "lanLogin.note": "サーバー側で暗号化して保存され、あなただけが、このマシンにだけ使えます。設定 → 保存したログインで管理できます。",
};
