---
paths:
  - "src/backend-api/src/ssh/tunnel_keys.rs"
  - "src/backend-api/tests/tunnel_service_keys.rs"
  - "src/backend-api/src/db/tunnel_keys.rs"
  - "src/backend-api/src/api/reverse_keys.rs"
  - "src/backend-api/src/api/user_keys.rs"
---

# Per-tunnel service keys

A part of `gateway.md`, which loads with every file of its area and lists the other parts.

- **Per-tunnel service keys (`ssh/tunnel_keys.rs`, `db/tunnel_keys.rs`; test `tests/tunnel_service_keys.rs` on the SSH lab):** every tunnel gets its own ed25519 service key pair on first use (`tunnel_keys::ensure`; private key sealed with the vault, AAD `telepy-tunnel-key:<id>`, in `telepy_tunnel_service_key`; public line `<type> <base64> telepy-tunnel-<id>`). The device authorizes only that key: the wizard's create response, the single retrieve (`service_key`), the join registration's `SERVICE_KEY` and the docker scripts all carry it. `ssh::device::connect` logs in with the tunnel's key **only**, so a device without the tunnel key is refused with `device::KEY_REFUSED` + `KEY_REFUSED_HINT` (authorize again: one-line join or wizard step 3), and a port no tunnel owns or an unreadable sealed key is an error too. A login marks the account verified (`telepy_tunnel_key_account`). **The site-wide shared key of older versions is gone entirely** (no `SSH_IDENTITY` / `WEB_SERVICE_SSH_PUBKEY`, no key file, no `seed-service-key`, no `GET /api/reverse/service/keys`, no `legacy` flag on key rows, no `remove_service_key` on delete, no `KEEP_SHARED_SERVICE_KEY`): Telepy neither creates it nor recognises it on devices, so an old `… root@telepy-web` line is an ordinary unknown key in the device-keys panel. The Django-era table `authorized_keys_serviceauthorizedkeys` and the column `server_keep_shared_service_key` stay in the schema, unread. The key-list reconciliation installs the tunnel key into every login account. Deleting a tunnel always removes its own key from the device. A tunnel's service key can be neither a device key nor a personal key. A changed `SECRET_KEY` makes the sealed keys unreadable: the backend cannot log in to those devices and `doctor` fails (`tunnel keys`). Lab: an account listing `lab.service` means "trusts Telepy" — `lab.device*` hands the tunnel's key to the target machine (`Machine::trust_telepy`) and such logins are recorded under the service key's name; a device that trusts some other key = account `&[]` + a key written into its authorized_keys file.
