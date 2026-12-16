import type { latency as source } from "../en/latency.ts";

export const latency: Record<keyof typeof source, string> = {
    "latency.you": "你",
    "latency.telepy": "Telepy",
    "latency.device": "裝置",
    "latency.youToTelepy": "你 → Telepy",
    "latency.telepyToDevice": "Telepy → 裝置",
    "latency.endToEnd": "端對端",
    "latency.roundTripPerHop": "每一段的往返時間",
    "latency.excellent": "極佳",
    "latency.good": "良好",
    "latency.fair": "普通",
    "latency.poor": "不佳",
    "latency.measuring": "量測中…",
    "latency.offline": "離線",
    "latency.tooltip": "延遲 {ms}ms · {tier}",
};
