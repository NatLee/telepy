import type { latency as source } from "../en/latency.ts";

export const latency: Record<keyof typeof source, string> = {
    "latency.you": "あなた",
    "latency.telepy": "Telepy",
    "latency.device": "デバイス",
    "latency.youToTelepy": "あなた → Telepy",
    "latency.telepyToDevice": "Telepy → デバイス",
    "latency.endToEnd": "エンドツーエンド",
    "latency.roundTripPerHop": "各区間の往復時間",
    "latency.excellent": "非常に良い",
    "latency.good": "良好",
    "latency.fair": "普通",
    "latency.poor": "悪い",
    "latency.measuring": "計測中…",
    "latency.offline": "オフライン",
    "latency.tooltip": "遅延 {ms}ms · {tier}",
};
