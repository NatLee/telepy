import type { notify as source } from "../en/notify.ts";

export const notify: Record<keyof typeof source, string> = {
    // ── 桌面通知 / Desktop notifications ──
    "notify.offline": "{name} 離線了。",
    "notify.online": "{name} 已恢復上線。",
    "notify.degraded": "{name} 連著，但 SSH 伺服器沒有回應。",

    "notify.commandApproval": "{user} 想在 {name} 上執行 {command}。",

    "notify.commandApprovalHidden": "{user} 想在 {name} 上執行一個指令，打開 Telepy 查看。",
};
