import type { geo as source } from "../en/geo.ts";

export const geo: Record<keyof typeof source, string> = {
    "geo.attribution": "IP 位置情報：{source}",
    "geo.internal": "内部アドレス",
    "geo.internalHint": "公開アドレスではないため場所は分かりません。Telepy 自身のネットワーク内からの接続か、サーバーの前にあるプロキシが訪問者の送信元を隠しています。これは管理者が確認できる事柄です。",
    "geo.internalCheck": "Telepy がアドレスをどう見ているか確認",
};
