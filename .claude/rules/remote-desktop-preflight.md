---
paths:
  - "src/backend-api/src/api/desktop.rs"
  - "src/backend-api/src/desktop/rdp_probe.rs"
  - "src/backend-api/src/ws/desktop.rs"
  - "src/backend-api/tests/desktop_api.rs"
  - "src/frontend/src/lib/desktop.test.ts"
  - "src/frontend/src/lib/desktop.ts"
  - "src/backend-api/src/desktop/mod.rs"
  - "src/frontend/src/app/tunnels/desktop/page.tsx"
  - "src/frontend/src/components/desktop/DesktopViewer.tsx"
  - "src/frontend/src/hooks/useDesktopPage.ts"
---

# RDP pre-flight

A part of `remote-desktop.md`, which loads with every file of its area and lists the other parts. By then the start (`POST …/desktop/start`) has leased a pooled device connection and opened the `direct-tcpip` channel for guacd (`remote-desktop.md`).

- **RDP pre-flight (`desktop/rdp_probe.rs`, pure `parse` + unit tests; test `desktop_rdp_preflight_says_what_answered`):** guacd 1.6 answers `Server refused connection (wrong security type?)` (519) whenever no RDP server answers properly — nothing listening, a connection closed at once, another protocol (verified against a throwaway guacd 1.6.0) — so for RDP the start first sends an X.224 Connection Request + RDP_NEG_REQ (TLS | CredSSP | CredSSP-EX) over a second direct-tcpip channel of the same lease (5 s): closed without a byte = 502 `rdp_no_answer`, silent = `rdp_silent`, another service = `rdp_not_rdp` + `seen` (ssh | http | text | binary), each with `wsl: true` when the target is the device itself and its facts' kernel is WSL (`rdp_probe::is_wsl`, mirrored by `lib/desktop.isWslKernel`); an RDP Connection Confirm passes and the start answers `rdp {security: rdp|tls|nla|nla_ex|rdstls, failure}` (`desktop_open` says e.g. `(RDP, NLA)`). The page maps those codes (`startFailure` extra `seen` / `wsl` → `DesktopFailure.hint` = `desktop.err.wslHint`), turns a later guacd 519 after a passing pre-flight into `desktop.err.rdpHandshake` / `rdpRefusedSecurity` (`sessionFailure(code, msg, start.rdp)`), and shows `desktop.wsl.*` up front for RDP to a WSL device itself (WSL's 127.0.0.1 = WSL, with mirrored networking also Windows' own ports). The test desktop (`echo_service`) answers the pre-flight's Connection Request like an RDP server.
