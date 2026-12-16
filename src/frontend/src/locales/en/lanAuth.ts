/** `lanAuth.*` — English: the source of truth for these keys. 英文，這些 key 的唯一來源。 */
export const lanAuth = {
    "lanAuth.label": "Log in with",
    "lanAuth.telepy": "Telepy's key",
    "lanAuth.prompt": "Ask for the password in the terminal",
    "lanAuth.savedOption": "Saved: {name}",
    "lanAuth.save": "Save a login for this machine",
    "lanAuth.hint.telepy": "Works once Telepy's key is in that machine's authorized_keys (the Service Keys button in the terminal shows it); otherwise the terminal asks for the password.",
    "lanAuth.hint.telepyNotAllowed": "Telepy's key won't log in as {login} for you: on this device it only works for the accounts allowed to you ({accounts}). Use one of them, or ask for the password.",
    "lanAuth.hint.prompt": "No key is offered; you type the machine's password in the terminal.",
    "lanAuth.hint.saved": "A password and / or private key from your vault: encrypted on the server, usable only by you and only for this machine.",
} as const;
