---
paths:
  - "src/backend-api/src/join/mod.rs"
  - "src/backend-api/templates/remove_tunnel.sh"
  - "src/frontend/src/lib/joinScript.test.ts"
  - "src/frontend/src/lib/joinScript.ts"
  - "src/backend-api/src/api/join.rs"
  - "src/backend-api/templates/join_install.sh"
  - "src/backend-api/tests/join_api.rs"
  - "src/backend-api/tests/join_script.rs"
  - "src/frontend/src/components/tunnels/JoinPanel.tsx"
---

# Before the token is used

A part of `device-join.md`, which loads with every file of its area and lists the other parts. The token is the single-use join ticket; the script is `templates/join_install.sh` (`device-join.md`).

- **Before the token is used** the public `GET /api/join/gateway` gives host / port / user / host keys and the script probes the gateway twice without a key (full KEX ends in `Permission denied`, no gateway event): with `ServerAliveInterval=30` and without — a timeout with and success without is openwrt/openwrt #12574 (fortify-headers `ppoll` time_t; big-endian ath79 like the GL-AR750S turns 30 s into 30 ns, which also empties `ssh-keyscan -T`) and switches to **compat mode** `ServerAliveInterval=0 -o TCPKeepAlive=yes` (`facts.compat = ["no_server_alive"]`, `--compat-no-server-alive` forces, `--no-compat` refuses; dbclient's `-K 30` is unaffected). `--check` = the whole preflight, no token. Registration sends `facts` (`join::parse_facts` allow-list: shell / os / arch / http / client / server / init / keepalive / key_format / authorized_keys / ssh_host / transport / carrier / compat) → ticket JSON, the `join` event line, `telepy_device_install.join_facts` (`GET …/device-install` → `join {facts, summary, at}`, shown in the tunnel page's How it connects tab with a compat callout). A lost registration answer is recovered through `GET /api/join/{token}/status` + `GET /api/join/{token}/config` (the same lines again; never a second POST). The served script ends with `# telepy-sha256: <hex>` (`join::with_checksum`) that it verifies when run from a file; the web also offers "Download, check, run" (`sh -n` first; wget variant for stock OpenWrt) and the `--check` commands (`lib/joinScript.ts`, tested). It writes an install record `~/.ssh/telepy-<id>.install` (what / where / as whom / `KNOWN_HOSTS_LINE=` for dbclient's `~/.ssh/known_hosts` — dbclient has no `UserKnownHostsFile`, matches by host name, and a trailing comment breaks the match; the uninstall and `remove_tunnel.sh` remove exactly those lines) and reports **five states** (files installed / starts at boot / process running / tunnel connected / login verified), "Done" only on verified. `remove_tunnel.sh` knows procd init scripts, the record and the dbclient lines.
