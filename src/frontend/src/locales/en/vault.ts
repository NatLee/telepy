/** `vault.*` — English: the source of truth for these keys. 英文，這些 key 的唯一來源。 */
export const vault = {
    "vault.title": "Saved logins",
    "vault.description": "Remote desktop and LAN SSH logins you saved. Each is encrypted on the server, works only for you and only for its target, and its password or key is never shown again.",
    "vault.empty": "Nothing saved yet. Tick “Save this login” when you connect to a desktop.",
    "vault.openDesktop": "Open remote desktop",
    "vault.lastUsed": "Last used {date}",
    "vault.neverUsed": "Not used yet",
    "vault.kindKey": "private key",
    "vault.kindPassword": "password",
    "vault.delete": "Delete",
    "vault.deleted": "Deleted {label}.",
    "vault.deleteFailed": "Could not delete the saved login.",
    "vault.deleteTitle": "Delete the saved login?",
    "vault.deleteMessage": "{label} will be removed from your vault. You can type the password again next time.",
} as const;
