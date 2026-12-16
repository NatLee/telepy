import type { accountName as source } from "../en/accountName.ts";

export const accountName: Record<keyof typeof source, string> = {
    "accountName.err.empty": "アカウント名を入力してください。",
    "accountName.err.tooLong": "128 文字以内にしてください。",
    "accountName.err.control": "アカウント名に改行・タブ・見えない文字は使えません。",
    "accountName.err.chars": "アカウント名に使えない文字：{chars}",
    "accountName.err.dash": "アカウント名を「-」で始めたり、空白の直後に「-」を置いたりはできません。",
    "accountName.err.backslash": "アカウント名をバックスラッシュで終えることはできません。",
    "accountName.why": "なぜ？",
    "accountName.whyTitle": "この名前は SSH 設定に書き込まれます",
    "accountName.why1": "このトンネルを使う全員の {config} に {user} として入り、デバイスのサービスファイルにも書かれます。",
    "accountName.why2": "改行はそこで新しい設定行になり、{chars} のような文字は ssh やシェルで特別な意味を持ちます。",
    "accountName.why3": "Windows の {win} や {domain}、日本語などの名前は使えます。",
    "accountName.whySource": "OpenSSH 自身のユーザー名チェックと同じルールです。",
    "accountName.old.chip": "使用できません",
    "accountName.old.chipHint": "この名前には SSH 設定に書けない文字が含まれているため、生成される設定やスクリプトには入りません。削除して、デバイス上の正しいアカウント名で追加し直してください。",
};
