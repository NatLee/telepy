import type { lanAuth as source } from "../en/lanAuth.ts";

export const lanAuth: Record<keyof typeof source, string> = {
    "lanAuth.label": "ログイン方法",
    "lanAuth.telepy": "Telepy のキー",
    "lanAuth.prompt": "ターミナルでパスワードを入力",
    "lanAuth.savedOption": "保存済み：{name}",
    "lanAuth.save": "このマシンのログインを保存",
    "lanAuth.hint.telepy": "そのマシンの authorized_keys に Telepy のキーがあればそのままログインできます（ターミナルの「サービスキー」で確認できます）。なければターミナルでパスワードを尋ねます。",
    "lanAuth.hint.telepyNotAllowed": "Telepy のキーでは {login} としてログインできません。このデバイスでは、あなたに許可されたアカウント（{accounts}）にしか使えません。そのいずれかを使うか、パスワード入力に切り替えてください。",
    "lanAuth.hint.prompt": "キーは提示せず、ターミナルでそのマシンのパスワードを入力します。",
    "lanAuth.hint.saved": "保管庫のパスワードや秘密鍵を使います。サーバー側で暗号化され、あなただけが、このマシンにだけ使えます。",
};
