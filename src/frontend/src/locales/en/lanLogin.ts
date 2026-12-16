/** `lanLogin.*` — English: the source of truth for these keys. 英文，這些 key 的唯一來源。 */
export const lanLogin = {
    "lanLogin.title": "Save a login for {host}",
    "lanLogin.description": "A password, a private key, or both. Telepy hands them to SSH for this hop; they never appear in the terminal.",
    "lanLogin.label": "Name",
    "lanLogin.login": "Log in as",
    "lanLogin.password": "Password",
    "lanLogin.passwordHint": "Given to SSH through an askpass helper, so it never crosses the terminal.",
    "lanLogin.key": "Private key",
    "lanLogin.keyHint": "Paste the whole file (OpenSSH or PEM). Keys with a passphrase are refused; SSH could not unlock them.",
    "lanLogin.needOne": "Enter a password, a private key, or both.",
    "lanLogin.save": "Save",
    "lanLogin.saved": "Saved {label}.",
    "lanLogin.note": "Stored encrypted on the server, only for you and only for this machine. Manage it under Preferences → Saved logins.",
} as const;
