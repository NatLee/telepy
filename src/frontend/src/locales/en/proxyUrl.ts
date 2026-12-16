/** `proxyUrl.*` — English: the source of truth for these keys. 英文，這些 key 的唯一來源。 */
export const proxyUrl = {
    "proxyUrl.placeholder": "https://proxy.example.com:8444",
    "proxyUrl.clear": "Use the web address only",
    "proxyUrl.problem": "Enter an address like https://proxy.example.com:8444 (no path, no user name), or leave it blank.",
    "proxyUrl.unavailable": "Couldn't read the proxy addresses right now.",
    "proxyUrl.row.web": "Web",
    "proxyUrl.row.proxy": "Proxy",
    "proxyUrl.who.web": "telepy proxy, apps",
    "proxyUrl.who.proxy": "programs with a proxy setting",
    "proxyUrl.state.always": "Always on",
    "proxyUrl.state.listening": "Listening",
    "proxyUrl.state.notListening": "Port not open",
    "proxyUrl.state.sameAsWeb": "Same as the web",
    "proxyUrl.verdict.webOnly": "Most people need nothing here: telepy proxy turns the web address into an ordinary proxy on their own computer. Set an address only for programs that must connect to Telepy directly.",
    "proxyUrl.verdict.ready": "Programs can put this address in their proxy setting, with the tunnel as the user name and a token as the password. The web address keeps working too.",
    "proxyUrl.verdict.portClosed": "This address is saved, but the proxy port isn't open, so nothing listens there yet. Set PROXY_PORT in .env and restart. Until then the device proxy uses the web address.",
} as const;
