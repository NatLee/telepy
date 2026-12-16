---
paths:
  - "src/cli/src/vpn/**"
  - "src/cli/src/vpn_engine/**"
  - "src/carrier/src/agent.rs"
  - "src/carrier/src/flow.rs"
---

# `telepy vpn`: what happens to the traffic

Covers: `telepy vpn`: a connection's life, how many at once, ssh's own lines, ssh started again when it stays full, DNS through the device, TCP through the device's carrier (the agent's protocol and limits).

The rest of the command (routes, `--all`, admin rights, Windows, stopping, `--over proxy`) is in `cli-vpn.md`.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `cli-vpn-traffic-life.md` | A connection's life, how many at once, what ssh says |
| `cli-vpn-traffic-dns.md` | A DNS server that can't be asked through the device |
| `cli-vpn-traffic-carrier.md` | TCP through the device's carrier |
