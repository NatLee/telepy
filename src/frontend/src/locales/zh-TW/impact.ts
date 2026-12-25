import type { impact as source } from "../en/impact.ts";

export const impact: Record<keyof typeof source, string> = {
    "impact.previewFailed": "無法確認這個改變會造成什麼影響",

    "impact.nothing": "這個改變不會動到任何人的存取。",
    "impact.willGain": "拿到存取：{count} 人",
    "impact.willLose": "失去存取：{count} 人",
    "impact.willChange": "權限會改變：{count} 人",
    "impact.across": "牽涉 {count} 條通道",
    "impact.sharesEnd": "{count} 筆群組分享會結束",
    "impact.lose": "失去存取",
    "impact.gain": "拿到存取",
    "impact.changed": "權限會改變",
    "impact.from": "從 {when} 起",
    "impact.until": "到 {when} 為止",
    "impact.more": "+{count}",
    "impact.othersKeep": "存取完全沒變的人不會列出來。失去存取的人開著的連線會結束。",
};
