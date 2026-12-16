---
paths:
  - "src/backend-api/src/lan/os.rs"
  - "src/backend-api/src/lan/os_probe.rs"
  - "src/backend-api/tests/lan_api.rs"
  - "src/frontend/src/components/network/HostOs.tsx"
  - "src/frontend/src/lib/lanOs.test.ts"
  - "src/frontend/src/lib/lanOs.ts"
  - "src/backend-api/src/api/lan.rs"
  - "src/backend-api/src/db/lan.rs"
  - "src/frontend/src/components/network/HostPanel.tsx"
---

# Which OS a host runs

A part of `lan.md`, which loads with every file of its area and lists the other parts.

- **Which OS a host runs — only on request, one host (`lan/os.rs` pure: `posix_command` / `parse_posix` (one `sh -c` marked `TELEPY_OSFP`: a ping for the TTL — `-W` / macOS `-t` / plain —, `nmap -O -Pn --osscan-guess --max-os-tries 1 --host-timeout 40s` of that address only when `command -v nmap` and uid 0 or `sudo -n true`; only IPv4 digits / dots and port numbers go into the shell), `windows_command` (cmd.exe ping), the clues `ttl_evidence` (64 unix / 128 windows / 255 network, weight 1), `http_evidence` (last scan's `Server`: IIS versions, `(Ubuntu)`…), `vendor_evidence` (Raspberry Pi, Apple), `ssh_evidence` (distribution tag → release: `UBUNTU` / `DEBIAN` tables, `+debNN`, OpenSSH for Windows, Dropbear, RouterOS; no tag = a weight-0 note), SMB = `smb_negotiate` (SMB2 2.0.2–3.0.2, no 3.1.1 contexts) + `smb_session_setup` (SPNEGO NegTokenInit around an NTLM NEGOTIATE) → `parse_challenge` (finds `NTLMSSP\0` type 2 anywhere, reads Version + AV pairs) → `smb_evidence` (`windows_name(major, minor, build)`; build 0 = Samba, verified against a real Samba 4.13 — the ignored test `a_real_smb_server_answers_with_ntlm_info` with `SMB_TEST_ADDR`), `nmap_evidence` (OS details 5 / Running 4 / guesses 3), `verdict` (per-family sums, unix clues count for Linux / macOS / BSD; high = a clue ≥ 4 and no rival ≥ 3); every clue carries `data` so the web builds its own sentence; `lan/os_probe.rs` = the I/O over the pool (one exec, then the SSH greeting and SMB over `direct-tcpip`, never a login; one check per host at a time); test `identifying_one_hosts_os_on_request` in `tests/lan_api.rs` (stub `ping` / `nmap` / `sudo` in `<home>/bin`, fake greeting + SMB servers), `lan_os_names_the_system_from_its_clues` in `src/cli/tests/e2e.rs`):** `POST /api/reverse/server/{id}/lan/hosts/{host_id}/os {username?, smb_port?}` (the scan's rules: owner / ADMIN + `lan_scan_enabled` + step-up; private IPv4 only, 400 `lan_check_address`; 409 `lan_os_running`; 502 `lan_os_failed`; token scope `network:scan`) stores `telepy_lan_host.os_check` (JSON `OsCheck {family, name, confidence high|medium|low|none, evidence [{source, text, family, name, weight, data}], conflict, nmap ran|absent|unprivileged|windows, at, by}`; host JSON `os_check` with `at` as ISO), writes a `lan_os` event, answers the fresh host; MCP `lan_os`; CLI `telepy lan os <tunnel> <host> [--smb-port --account --json]` and `lan show`'s `os:` line. SMB is asked only on 445 when the last scan saw it open, or the given `smb_port`. Frontend: the Details tab's **Operating system** (`components/network/HostOs.tsx` `OsSection`: Identify / Check again, headline + confidence, clues heaviest first in the viewer's language (`lib/lanOs.evidenceSentence`), rival families, nmap's state; `OsInfoDialog` = you ─ device ─ this host on `PathFlow` + the six clues with what each asks and whether it counted (`clueStates`)); pure + tested `lib/lanOs.ts`; the host search matches the OS name. The e2e rig's `shell.sh` intercepts `*TELEPY_OSFP*`. Copy `network.os.*`.
