import type { tunnelName as source } from "../en/tunnelName.ts";

export const tunnelName: Record<keyof typeof source, string> = {
    // ── 隧道名稱 / Tunnel names (lib/tunnelName.ts, components/tunnels/TunnelNameHelp.tsx) ──
    "tunnelName.rules": "SSH のホスト名になります。英字・数字・'.'・'_'・'-' のみ、英字か数字で始め、数字だけにはしないでください（最大 63 文字）。大文字と小文字の違いは同じ名前とみなされます。",
    "tunnelName.rulesJoin": "空欄ならデバイスのホスト名を使います。名前は SSH のホスト名になります。英字・数字・'.'・'_'・'-' のみ、英字か数字で始め、数字だけにはしないでください（最大 63 文字）。大文字と小文字の違いは同じ名前とみなされます。",
    "tunnelName.why": "なぜ？",
    "tunnelName.whyTitle": "このルールの理由",
    "tunnelName.why1": "名前はそのまま SSH のホスト名になります。{ssh}、{cli}、生成される SSH 設定がそのまま使います。",
    "tunnelName.why2": "SSH 設定ではスペースが 1 つの名前を 2 つに分け、コマンドラインではスペースやシェル記号を含むホスト名を SSH が拒否します。{chars} はそこで別の意味を持ちます。",
    "tunnelName.why3": "Telepy 自体も '@' と ':' を使います：{at}、{colon}。",
    "tunnelName.whyDigits": "数字だけの書き方にはすでに別の意味があります。SSH は {digits} をアドレス {address} として扱い、{number} は 42 番のトンネルを指します。そのため名前を数字だけにはできません。",
    "tunnelName.why4": "SSH は接続時にホスト名を小文字にするため、{upper} と {lower} は同じトンネルにつながります。そのため片方しか作れません。",
    "tunnelName.whySource": "いずれも OpenSSH のホスト名のルールに合わせています。",
    "tunnelName.err.empty": "名前を入力してください。",
    "tunnelName.err.tooLong": "63 文字以内にしてください。",
    "tunnelName.err.firstChar": "英字か数字で始めてください。",
    "tunnelName.err.chars": "英字・数字・'.'・'_'・'-' のみ使えます。使えない文字：{chars}",
    "tunnelName.err.digits": "英字を 1 文字入れてください。数字だけだとトンネルの番号として読まれます。",
    "tunnelName.space": "スペース",
    "tunnelName.whitespace": "タブ・改行",
    "tunnelName.use": "「{name}」にする",
    "tunnelName.taken": "この名前はすでに別のトンネルで使われています（大文字と小文字の違いは同じとみなされます）。",
    "tunnelName.old.chip": "名前の変更が必要",
    "tunnelName.old.title": "この名前は SSH のホスト名にできません",
    "tunnelName.old.body": "ルール導入前に作られた名前です。生成される SSH 設定がトンネルのポートを使うので接続はできますが、名前を変えると SSH のコマンドでもこの名前を使えます。",
};
