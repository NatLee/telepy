---
paths:
  - "docs/**"
  - "README*.md"
---

# User documents — three languages, images, screenshots, engineering notes

Covers: What is where under `docs/`, the three-language rule, images and screenshots.

- **`docs/`:** user docs in three languages: <name>.md (English) + <name>.zh-TW.md + <name>.ja.md, same headings in the same order — change all three together (README.md = the index, visual-guide.md, device-join, remote-desktop, remote-browser, proxy, cli, mcp, webhooks, sso, device-connections, latency-deep-dive, benchmarks; a long guide is several pages, `<name>-<part>.md`); images/<lang>/ = the app's info-dialog diagrams + GIFs those docs embed (same file names per language); engineering/ = notes kept in Traditional Chinese only (rust-migration-plan.md, rustdesk-spike.md, rustdesk-id-server.md, articles/) — not user docs, one language; screenshots/<lang>/ (the README images, one set per language; retake all three when a shown screen changes — how in screenshots/README.md)
