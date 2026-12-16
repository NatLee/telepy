---
paths:
  - "src/frontend/src/hooks/useTunnelConnect.ts"
  - "src/frontend/src/lib/connectData.ts"
  - "src/frontend/src/components/connect/**"
  - "src/frontend/src/components/tunnels/page/ConnectPanel.tsx"
  - "src/frontend/src/components/tunnels/page/QuickTiles.tsx"
  - "src/frontend/src/app/tunnels/page.tsx"
  - "src/frontend/src/components/tunnels/page/TunnelPageView.tsx"
---

# Connecting to a device

A part of `tunnels-ui.md`, which loads with every file of its area and lists the other parts.

- **Connecting to a device (two directions, two tabs; `components/tunnels/page/ConnectPanel.tsx`, `hooks/useTunnelConnect.ts`, `lib/connectData.ts`, `components/connect/ConnectWaysDialog.tsx`; copy `reach.*` — `connect.*` is the Terminal page's):** the owner noticed (2026-12-06) that nothing but the list's SSH config button told a person how to reach a device, that the CLI did the same and was explained nowhere, and that the tab title "How it reaches Telepy" (zh 「怎麼連 Telepy」) read as "how do I connect to Telepy". So the two legs are named by direction everywhere: tab `connect` = **Connect to it / 連到裝置** (you, from your computer, to the device) and tab `connection` = **Device to Telepy / 裝置連到 Telepy** (its section title names the device; a line under it links to the other tab; the ⋯ menu tile's short label is "Way in / 裝置連線 / 接続経路"). Never label either one with a bare "connect / 連線方式". The connect tab: the way (telepy CLI / ~/.ssh/config / standalone — the command sheet's `ConnectMode` and its remembered `telepy.cheatsheetMode`; one option per row on phones), the account when there are several, **the one command** (`shellSegments`), a one-line "ready / N of M left", then the command sheet's own `ReadinessPath` + `SetupGuide` inline (same `useSetupChecklist`, same ticks — not a second checklist), then other ways (command sheet with `?way=`, the full SSH config dialog, the CLI page, the browser open tiles). `lib/connectData.ts` holds what the sheet and the tab both fetch (`fetchTunnelConfig` — the tunnel's default account first, `fetchCliSignIns`, the saved mode, `sanitizeAlias`). The list header's button is **Connect to devices** → `ConnectWaysDialog` (route map + one row per way: telepy CLI → the CLI page, ssh + ~/.ssh/config → `BulkConfigModal`, browser; the example device is the first online one shown; "only one device" links to its connect tab). `QuickTiles` is the tile grid shared by the overview and this tab. Docs: **Connecting from your computer** in `docs/visual-guide*.md` (`images/<lang>/connect-ways.png`).
