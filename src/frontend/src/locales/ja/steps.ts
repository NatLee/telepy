import type { steps as source } from "../en/steps.ts";

export const steps: Record<keyof typeof source, string> = {
    "steps.state.waiting": "待機中",
    "steps.state.active": "進行中",
    "steps.state.done": "完了",
    "steps.state.warn": "要確認",
    "steps.state.failed": "失敗",
    "steps.state.skipped": "スキップ",
    "steps.countdown": "{elapsed} 秒 / 最大 {secs} 秒",
    "steps.elapsed": "{secs} 秒経過",
};
