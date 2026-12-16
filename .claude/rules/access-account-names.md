---
paths:
  - "src/backend-api/src/account_name.rs"
  - "src/frontend/src/lib/accountName*.ts"
  - "src/frontend/src/components/tunnels/AccountNameHelp.tsx"
  - "src/backend-api/tests/account_names.rs"
  - "src/backend-api/src/api/usernames.rs"
  - "src/frontend/src/components/tunnels/ManageUsersModal.tsx"
  - "src/frontend/src/hooks/useManageUsersModal.ts"
---

# Account names

A part of `access.md`, which loads with every file of its area and lists the other parts.

- **Account names (`account_name.rs`, mirrored by `lib/accountName.ts`; shared cases `src/backend-api/tests/data/account_names.json` read by both; tests `tests/account_names.rs`):** a target username is written into **other people's** `~/.ssh/config` (`User <name>`, generated for every sharee and for the owner) and into the autossh service script's systemd `User=` (run under sudo), and whoever adds or renames it (owner, ADMIN sharee) is not always who uses it. A line break in the name used to become extra config lines (`ProxyCommand`, `Match exec` = commands on the laptop) or end the script's heredoc early (commands as root on the device). Three gates, keep all three: (1) `POST` / `PATCH /api/reverse/server/usernames` refuse a name that breaks the rule (400 `{username: [message]}`; the join's own account keeps the stricter `ssh::process::valid_login`); (2) names already in the database are never rendered — `scripts::render_client_config` returns nothing, `api/scripts.rs::push_device_stanzas` drops the account before aliases are numbered (a warning in the log), the autossh-service script answers 400 `username_id`; (3) the laptop side accepts only what the generator could have produced (see the SSH config dialog note: `parseServerStanzas` / `sshcfg::server_stanzas`). The rule is OpenSSH's own `valid_ruser` (`ssh.c`, 9.6, CVE-2023-51385): no leading `-`, no `-` after a space, no control characters, none of `` ' ` " ; & < > | ( ) { } ``, no trailing `\`; plus `%` (a token in ssh config's `User`) and whitespace / invisible characters other than a plain space (bidi controls, zero-width, NBSP). It is a deny-list on purpose: Windows names (`John Doe`, `CORP\alice`, `alice@corp`, non-ASCII) must keep working; a name with a space is written quoted (`User "John Doe"`, `account_name::ssh_config_user`) because unquoted it makes OpenSSH refuse the whole file. Any new place that puts an account name into text someone else's shell or ssh will parse must go through `account_name::safe` first. UI: the rule shows only when a character is refused (`components/tunnels/AccountNameHelp.tsx`, accounts dialog + create wizard, with "Why?"); an older unusable name gets a "Can't be used" chip in the accounts dialog.
