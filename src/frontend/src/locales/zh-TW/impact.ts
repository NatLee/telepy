import type { impact as source } from "../en/impact.ts";

export const impact: Record<keyof typeof source, string> = {
    "impact.previewFailed": "無法確認這個改變會造成什麼影響",

    "impact.nothing": "這個改變不會讓任何人多或少一條通道。",
    "impact.summary": "{gain} 人會拿到、{lose} 人會失去存取，牽涉 {tunnels} 條通道。",
    "impact.sharesEnd": "{count} 筆群組分享會結束。",
    "impact.lose": "失去存取",
    "impact.gain": "拿到存取",
    "impact.more": "+{count}",
    "impact.othersKeep": "用別的方式保有通道的人（自己的分享或別的群組）不會列出來。失去存取的人開著的連線會結束。",
};
