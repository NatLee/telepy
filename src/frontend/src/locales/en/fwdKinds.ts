/** `fwdKinds.*` — English: the source of truth for these keys. 英文，這些 key 的唯一來源。 */
export const fwdKinds = {
    "fwdKinds.title": "Which way does it go?",
    "fwdKinds.local": "Reach a port behind the device",
    "fwdKinds.localWhat": "You open localhost:{local} here; the device connects on to {host}:{port}.",
    "fwdKinds.remote": "Lend the device a port of yours",
    "fwdKinds.remoteWhat": "Something on the device opens localhost:{remote}; it arrives at localhost:{local} on your computer.",
    "fwdKinds.socks": "Everything through the device",
    "fwdKinds.socksWhat": "Your browser uses localhost:{local} as its SOCKS proxy; the device opens every address.",
    "fwdKinds.you": "Your computer",
    "fwdKinds.browser": "Your browser",
    "fwdKinds.device": "Device",
    "fwdKinds.anywhere": "Any address",
    "fwdKinds.starts": "starts here",
} as const;
