/** `impact.*` — English: the source of truth for these keys. 英文，這些 key 的唯一來源。 */
export const impact = {
    "impact.previewFailed": "Couldn't check what this change would do",

    "impact.nothing": "Nobody's access changes.",
    "impact.willGain": "Gain access: {count}",
    "impact.willLose": "Lose access: {count}",
    "impact.willChange": "Access changes: {count}",
    "impact.across": "Tunnels: {count}",
    "impact.sharesEnd": "Group shares that end: {count}",
    "impact.lose": "Lose access",
    "impact.gain": "Gain access",
    "impact.changed": "Access changes",
    "impact.from": "from {when}",
    "impact.until": "until {when}",
    "impact.more": "+{count}",
    "impact.othersKeep": "People whose access stays exactly as it is aren't listed. Open sessions of people who lose access end.",
} as const;
