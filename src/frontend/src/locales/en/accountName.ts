/** `accountName.*` — English: the source of truth for these keys. 英文，這些 key 的唯一來源。 */
export const accountName = {
    "accountName.err.empty": "Type the account name.",
    "accountName.err.tooLong": "Use at most 128 characters.",
    "accountName.err.control": "An account name can't contain line breaks, tabs or invisible characters.",
    "accountName.err.chars": "An account name can't contain: {chars}",
    "accountName.err.dash": "An account name can't start with '-' or have '-' right after a space.",
    "accountName.err.backslash": "An account name can't end with a backslash.",
    "accountName.why": "Why?",
    "accountName.whyTitle": "This name is written into SSH configs",
    "accountName.why1": "Everyone who uses this tunnel gets the name in their {config} as {user}, and it also goes into the device's service file.",
    "accountName.why2": "A line break there would start a new line of settings, and characters such as {chars} mean something to ssh or to the shell.",
    "accountName.why3": "Windows names such as {win} or {domain}, and names in other scripts, are fine.",
    "accountName.whySource": "This is OpenSSH's own check for user names.",
    "accountName.old.chip": "Can't be used",
    "accountName.old.chipHint": "This name holds characters that can't go into an SSH config, so generated configs and scripts leave it out. Remove it and add the account again under its real name.",
} as const;
