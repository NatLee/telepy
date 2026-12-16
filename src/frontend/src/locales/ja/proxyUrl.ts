import type { proxyUrl as source } from "../en/proxyUrl.ts";

export const proxyUrl: Record<keyof typeof source, string> = {
    "proxyUrl.placeholder": "https://proxy.example.com:8444",
    "proxyUrl.clear": "Web アドレスだけを使う",
    "proxyUrl.problem": "https://proxy.example.com:8444 のようなアドレス（パスやユーザー名なし）を入力するか、空欄にしてください。",
    "proxyUrl.unavailable": "プロキシのアドレスを読み込めませんでした。",
    "proxyUrl.row.web": "Web",
    "proxyUrl.row.proxy": "プロキシ",
    "proxyUrl.who.web": "telepy proxy、アプリ",
    "proxyUrl.who.proxy": "プロキシ設定のあるプログラム",
    "proxyUrl.state.always": "常に利用可",
    "proxyUrl.state.listening": "待ち受け中",
    "proxyUrl.state.notListening": "ポート未開放",
    "proxyUrl.state.sameAsWeb": "Web と同じ",
    "proxyUrl.verdict.webOnly": "ほとんどの場合は設定不要です。telepy proxy が各自のコンピューター上で Web アドレスを通常のプロキシにします。プログラムを Telepy に直接つなぐ場合だけ設定してください。",
    "proxyUrl.verdict.ready": "プログラムのプロキシ設定にこのアドレスを入れ、ユーザー名にトンネル、パスワードにトークンを指定できます。Web アドレスの経路も引き続き使えます。",
    "proxyUrl.verdict.portClosed": "アドレスは保存されていますが、プロキシのポートが開いていないため、まだ何も待ち受けていません。.env に PROXY_PORT を設定して再起動してください。それまでデバイスプロキシは Web アドレスを使います。",
};
