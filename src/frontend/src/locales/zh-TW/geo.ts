import type { geo as source } from "../en/geo.ts";

export const geo: Record<keyof typeof source, string> = {
    "geo.attribution": "IP 地理資訊來源：{source}",
    "geo.internal": "內部位址",
    "geo.internalHint": "這不是公網位址，所以看不出地點：它來自 Telepy 自己的網路，或是伺服器前面的代理把訪客的來源藏起來了——那是管理員可以查的事。",
    "geo.internalCheck": "檢查 Telepy 怎麼看位址",
};
