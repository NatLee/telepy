import type { steps as source } from "../en/steps.ts";

export const steps: Record<keyof typeof source, string> = {
    "steps.state.waiting": "等待中",
    "steps.state.active": "進行中",
    "steps.state.done": "完成",
    "steps.state.warn": "請確認",
    "steps.state.failed": "失敗",
    "steps.state.skipped": "略過",
    "steps.countdown": "{elapsed} 秒／最多 {secs} 秒",
    "steps.elapsed": "已經過 {secs} 秒",
};
