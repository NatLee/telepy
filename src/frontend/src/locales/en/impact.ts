/** `impact.*` — English: the source of truth for these keys. 英文，這些 key 的唯一來源。 */
export const impact = {
    "impact.previewFailed": "Couldn't check what this change would do",

    "impact.nothing": "Nobody gains or loses a tunnel through this change.",
    "impact.summary": "{gain} gain and {lose} lose access, across {tunnels} tunnel(s).",
    "impact.sharesEnd": "{count} group share(s) end.",
    "impact.lose": "Lose access",
    "impact.gain": "Gain access",
    "impact.more": "+{count}",
    "impact.othersKeep": "People who keep a tunnel another way — their own share or another group — aren't listed. Open sessions of people who lose access end.",
} as const;
