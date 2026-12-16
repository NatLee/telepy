/** `sshHostGate.*` — English: the source of truth for these keys. 英文，這些 key 的唯一來源。 */
export const sshHostGate = {
    "sshHostGate.title": "Wrong door — this one is for SSH",
    "sshHostGate.body": "{ssh} is where devices and laptops knock with SSH. People use the other door: the web lives at {web}, and signing in here is refused.",
    "sshHostGate.go": "Take me to {host}",
    "sshHostGate.why": "Two doors on purpose: the web is reachable only through its own address and whatever guards it, while SSH keeps a name that goes straight to the server.",
    "sshHostGate.signSsh": "ssh",
    "sshHostGate.signWeb": "web",
} as const;
