/** `steps.*` — English: the source of truth for these keys. 英文，這些 key 的唯一來源。 */
export const steps = {
    "steps.state.waiting": "Waiting",
    "steps.state.active": "In progress",
    "steps.state.done": "Done",
    "steps.state.warn": "Check",
    "steps.state.failed": "Failed",
    "steps.state.skipped": "Skipped",
    "steps.countdown": "{elapsed} s of up to {secs} s",
    "steps.elapsed": "{secs} s so far",
} as const;
