---
paths:
  - "src/frontend/src/lib/tunnelSetup*.ts"
  - "src/frontend/src/hooks/useCreateTunnelWizard.ts"
  - "src/frontend/src/components/tunnels/CreateWizardSteps/SetupDiagram.tsx"
  - "src/frontend/src/components/tunnels/CreateWizardSteps/StepAuthorize.tsx"
  - "src/frontend/src/components/tunnels/CreateWizardSteps/WhyPanel.tsx"
  - "src/frontend/src/components/tunnels/CreateWizardSteps/WizardStepper.tsx"
  - "src/frontend/src/app/tunnels/create/page.tsx"
  - "src/frontend/src/components/tunnels/CreateWizardSteps/StepDevice.tsx"
  - "src/frontend/src/components/tunnels/CreateWizardSteps/StepAccounts.tsx"
  - "src/frontend/src/components/tunnels/CreateWizardSteps/StepConnect.tsx"
  - "src/frontend/src/components/tunnels/CreateWizardSteps/StepVerify.tsx"
  - "src/frontend/src/components/tunnels/CreateWizardSteps/parts.tsx"
---

# Create wizard

A part of `ssh-config.md`, which loads with every file of its area and lists the other parts.

- **Create wizard (`/tunnels/create`, `hooks/useCreateTunnelWizard.ts`, `components/tunnels/CreateWizardSteps/`, pure helpers in `lib/tunnelSetup.ts`):** five steps — Device (paste the device public key; private keys are rejected client-side, `/api/reverse/create/key/duplicate/{token}` runs before the create for friendly field errors; the tunnel is created on submit and step 1 is read-only afterwards, so Back never creates a second one) → Login accounts (target usernames) → Authorize Telepy (one append-only, idempotent `authorized_keys` command for Linux/macOS or PowerShell built by `authorizeKeysCommand`; service key always included, user keys optional) → Connect (six script kinds, one-time `curl | bash` URL from `/tunnels/server/script/one-time/token`, live status from `/ws/tunnel_connection/{id}/`) → Verify (a real login per account through the tunnel via `GET /api/sftp/shell/{id}/{username}`; `classifyLoginError` maps "device auth" → key not in authorized_keys, "connect to"/timeout → tunnel down). `SetupDiagram` (shared with the one-command `JoinPanel`, same props) is a network scene: the device inside a private network behind a router/firewall wall — inbound blocked (✗), outbound allowed (gate) — with the tunnel the device dials out to Telepy. **Straight lines and right angles only** (no curves): you, Telepy, the gap in the wall and the device share one row (one straight line — the path that works); the row below is "other devices" (anyone on the internet) running straight into the wall at a "LAN isolation" ✗ — the private network's isolation is presented as a feature Telepy keeps (no port opened), and the story / captions / step-1 why say so; flat design-language styling (neutral tiles, hatched grey wall, status-coloured hairlines, `Chip` / small square tags, no uppercase eyebrows). Landscape from a 600px container (below 760px it drops descriptions and the secondary tags), portrait below; lines and the wall in SVG (SMIL animations, gated by `hooks/useReducedMotion` because the global reduced-motion CSS does not stop SMIL), nodes and labels in HTML. Step 1 auto-plays a three-part story (blocked → device dials out → you come in through the tunnel); other steps show live state. **It must not crowd the form:** a one-row `SceneStrip` (icon + name, the tunnel line with a short hatched firewall bar, dot + text status — no boxes or stacked markers) is the default on phones and after the first focus on any form field (choice in localStorage `telepy.createScene`; "Show diagram" re-expands and pins it). Step 4's `DialInMonitor` (`components/tunnels/DialIn.tsx`) is the waiting view: radar + elapsed timer + a timeline from `/api/log/ssh/events?tunnel_id=` (accepted → forward → online, ids above a baseline only) and a troubleshooting list after 45 s; `DialInRadar` is reused by `JoinPanel`. `WizardStepper` cards show each finished step's summary and an Edit affordance; `review` in the hook marks finished steps that a later change invalidated (accounts added or keys changed since "I've run it" → step 3, device went offline → step 4, unverified accounts → step 5) with an amber badge and a jump list. `WhyPanel` explains each step. All copy is under `wizard.*`.
