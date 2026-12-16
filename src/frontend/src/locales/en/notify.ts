/** `notify.*` — English: the source of truth for these keys. 英文，這些 key 的唯一來源。 */
export const notify = {
    // ── 桌面通知 / Desktop notifications ──
    "notify.offline": "{name} is offline.",
    "notify.online": "{name} is back online.",
    "notify.degraded": "{name} is connected, but its SSH server isn't answering.",

    "notify.commandApproval": "{user} wants to run {command} on {name}.",

    "notify.commandApprovalHidden": "{user} wants to run a command on {name}. Open Telepy to see it.",
} as const;
