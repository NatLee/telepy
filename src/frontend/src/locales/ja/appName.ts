import type { appName as source } from "../en/appName.ts";

export const appName: Record<keyof typeof source, string> = {
    "appName.title": "アプリ名",
    "appName.description": "インストール後のホーム画面・Dock・タスクバーでの名前で、通知のタイトルにもなります。複数の Telepy サーバーを使う人がいるなら、ドメインか独自の名前にすると区別しやすくなります。",
    "appName.mode.telepy": "Telepy",
    "appName.mode.domain": "ドメイン",
    "appName.mode.custom": "独自の名前",
    "appName.domainHint": "このサイトのアドレス {host} を使います。",
    "appName.customLabel": "名前",
    "appName.customPlaceholder": "例：ラボのサーバー",
    "appName.longHint": "ホーム画面では先頭の {n} 文字ほどしか表示されないことがあります。",
    "appName.problem.tooLong": "{max} 文字以内にしてください。",
    "appName.problem.control": "通常の文字を使ってください。",
    "appName.problem.empty": "名前を入力して保存するか、Telepy かドメインを選んでください。",
    "appName.previewHome": "ホーム画面",
    "appName.previewNotify": "通知",
    "appName.note": "この名前はサインインしていない人にも見えます。インストール済みのアプリは、ブラウザーが次に確認したときに新しい名前になります（Chrome は 1 日 1 回程度）。iPhone と iPad ではホーム画面に追加し直してください。",
};
