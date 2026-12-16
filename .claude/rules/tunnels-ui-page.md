---
paths:
  - "src/frontend/src/lib/tunnelPage*.ts"
  - "src/frontend/src/lib/rowLink*.ts"
  - "src/frontend/src/hooks/useTunnelPage.ts"
  - "src/frontend/src/hooks/useTunnelDetails.ts"
  - "src/frontend/src/hooks/useTunnelModals.ts"
  - "src/frontend/src/hooks/useRowLink.ts"
  - "src/frontend/src/app/tunnels/?id?/**"
  - "src/frontend/src/components/tunnels/ConnectionTab.tsx"
  - "src/frontend/src/components/tunnels/DeviceFacts.tsx"
  - "src/frontend/src/components/tunnels/DevicePlatform.tsx"
  - "src/frontend/src/components/tunnels/page/AccessPanel.tsx"
  - "src/frontend/src/components/tunnels/page/IdentityPanel.tsx"
  - "src/frontend/src/components/tunnels/page/OverviewPanel.tsx"
  - "src/frontend/src/components/tunnels/page/SettingsPanel.tsx"
  - "src/frontend/src/components/tunnels/page/TunnelPageView.tsx"
  - "src/frontend/src/components/tunnels/TunnelActions.tsx"
  - "src/frontend/src/components/tunnels/TunnelCard.tsx"
  - "src/frontend/src/components/tunnels/TunnelTableRow.tsx"
  - "src/frontend/src/app/tunnels/page.tsx"
  - "src/frontend/src/lib/sectionOutline.ts"
  - "src/frontend/src/lib/sectionOutline.test.ts"
---

# Tunnel page and quick-access menu

A part of `tunnels-ui.md`, which loads with every file of its area and lists the other parts.

- **Tunnel page + quick-access menu (`/tunnels/<id>?tab=…`; `app/tunnels/[id]/page.tsx` → `components/tunnels/page/TunnelPageView.tsx` + `OverviewPanel` / `AccessPanel` / `SettingsPanel` / `IdentityPanel`; hooks `useTunnelPage` (the list's `GET /api/reverse/server/dashboard`, this tunnel picked, live status / latency / health / presence from the notifications like the list, other changes refetch; not visible = `missing`), `useTunnelDetails` (the basics / device-key form, reloads after a save), `useTunnelModals` + `useLeaveTunnel` (dialog state shared with the list); pure + tested `lib/tunnelPage.ts`: `TUNNEL_TABS`, `parseTunnelTab` (old dialog names `general` → settings, `connections` → history), `tunnelPageUrl`, `parseTunnelId`, `isTunnelPagePath` (the sidebar counts it under Tunnels), `attentionItems`):** replaced the old details dialog because the ⋯ menu had grown to 17 two-line items (~960 px). Tabs: overview (status, open buttons, needs attention → each item's tab, quick-access tiles: real links, except Connect, a button that opens its tab) / connect ("Connect to it" = the person → the device, see **Connecting to a device**) / connection ("Device to Telepy" = the device → Telepy: `ConnectionTab` + install scripts) / device (facts; hidden without `endpoint`) / identity (device key form + host key) / access (your permission + share end + request access, sharees, login accounts, device keys) / sessions (step-up, recording, detach, shell history) / history (uptime + connections, links to logs / live sessions / recordings / command-rule history) / settings (name, description, labels with their own Save; this tunnel's notification mute; leave / delete). Rail on the left only when the page is ≥ 56rem (`hooks/useWiderThan.ts`, shared with Server health; measure an element present in every render state). **A whole card / row opens the page** (`hooks/useRowLink.ts` over the pure, tested `lib/rowLink.ts`: a click on empty space / text opens it, a click on a control (`ROW_CONTROLS`: buttons, links, fields, menus, `[data-row-ignore]`), from a portal (popover content bubbles through React, not the DOM) or while selecting text is left alone, middle / Ctrl / ⌘ / Shift = new tab; the name stays a real `Link` for keyboard and the context menu, with a chevron after it; the card's button tray and the row's actions cell are `data-row-ignore`, the card's upper part tints on hover); detail chips open their tab (`onDetails(id, tab)` = `router.push(tunnelPageUrl(…))`); an address chip copies, a label chip filters the list. **Every block of a tab is a card** (`SectionPanels` around the tab panel — see UI building blocks) and the wide rail lists the current tab's cards **inside the current tab's box** (`NavTabs as="nav"` + `below={<SectionOutline/>}`: no visible heading, the line under the tab icon, the text aligned with the tab name, the tab's hint hidden meanwhile; scroll-spy via the pure, tested `lib/sectionOutline.activeSection`, a click scrolls there; nothing below two cards) — the user could not tell that the connection tab held two sections when they were plain headings. The way back is `PageHeader back` ("← All tunnels" above the title, never among the right-hand actions) and the header breadcrumb `Telepy › Tunnels › <name>` (`usePageCrumb`). **The ⋯ menu stays the quick way in** (the user asked for it explicitly): one line per item with the hint as a `title`, "Quick access" (connect from your computer → the connect tab, port forwarding, SSH config, toolbox, device keys, LAN hosts, share / request access), "Tunnel page" as one row of five icon tiles (`tunnelPage.short.*`), move to group, leave / delete — 427 px in every language; the notification mute moved to the page's Settings. Copy under `tunnelPage.*`.
