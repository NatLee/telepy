---
paths:
  - "src/backend-api/src/device_keys/mod.rs"
  - "src/backend-api/src/device_keys/platform.rs"
  - "src/backend-api/src/device_keys/remote.rs"
  - "src/frontend/src/components/keys/MyKeysOnDevice.tsx"
  - "src/frontend/src/lib/keyPlacement.test.ts"
  - "src/frontend/src/lib/keyPlacement.ts"
  - "src/backend-api/src/api/device_keys.rs"
  - "src/backend-api/src/db/device_keys.rs"
  - "src/backend-api/src/device_keys/ssh_check.rs"
  - "src/backend-api/src/device_keys/view.rs"
  - "src/backend-api/tests/device_keys.rs"
  - "src/frontend/src/components/keys/DeviceKeyRows.tsx"
  - "src/frontend/src/components/keys/DeviceKeysModal.tsx"
  - "src/frontend/src/components/keys/DeviceKeysStatus.tsx"
  - "src/frontend/src/components/keys/DeviceMatrix.tsx"
  - "src/frontend/src/components/keys/KeySource.tsx"
  - "src/frontend/src/components/keys/TargetChips.tsx"
  - "src/frontend/src/hooks/useDeviceKeys.ts"
---

# Per-account placement, Windows administrators

A part of `device-keys.md`, which loads with every file of its area and lists the other parts.

- **Per-account placement:** `telepy_device_key.accounts` (JSON array of `authorized_keys_reverseserverusernames` ids, NULL = every allowed account) narrows an entry: desired = list × (allowed ∩ chosen); `permissions::allowed_usernames` stays the ceiling — ids outside it are stored but unused until access widens, ids of deleted accounts are ignored. `POST …/device-keys` takes `accounts?`, `PATCH …/device-keys/{key_id} {accounts: ids | null}` (the key's owner, or owner / ADMIN; a non-empty list of this tunnel's account ids, else 400 `bad_accounts`); entries, `my_keys`, `view.accounts[].rows[].accounts` and the keys-page matrix (`GET /api/reverse/user/keys/devices`, now sorted by tunnel name, with `account_list` and per-key `accounts`) expose it, and a shrunk choice removes the key like a shrunk allow-list. Frontend: the panel's "your keys" rows get an account picker (`MyKeysOnDevice` → `AccountPicker`; pure `chosenCount` / `toggleChosen` in `lib/keyPlacement.ts`), the matrix shows unchosen accounts as struck-through chips.
- **Windows administrators (`device_keys/platform.rs`):** Win32-OpenSSH ignores an administrator's `~/.ssh/authorized_keys` and reads the shared `%ProgramData%\ssh\administrators_authorized_keys`, so the platform is probed once per device (`uname -s` fails → one PowerShell command prints `$env:ProgramData` + the members of SID `S-1-5-32-544`, locale-independent), cached 1 h in `DeviceKeys.platforms` ("sync now" re-probes, a failed probe retries after 5 min and counts as not Windows with `platform.error` in the panel); for members of the local Administrators group `remote::AuthorizedKeysFile` opens that file instead and rewrites it **in place** (open → write → truncate; a tmp + rename would hand the file the tmp's owner / inherited ACL and sshd refuses it with "Bad owner or permissions"), `view.accounts[]` carries `file` + `windows_admin`.
