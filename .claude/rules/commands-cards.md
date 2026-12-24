---
paths:
  - "src/frontend/src/lib/topicScenes*.ts"
  - "src/cli/src/examples/catalogue.rs"
  - "src/cli/src/examples/mod.rs"
  - "src/frontend/src/app/tunnels/cheatsheet/page.tsx"
  - "src/frontend/src/components/cheatsheet/CommandExplainer.tsx"
  - "src/frontend/src/components/cheatsheet/ExampleCard.tsx"
  - "src/frontend/src/components/cheatsheet/TopicPath.tsx"
  - "src/frontend/src/components/cheatsheet/TunnelScene.tsx"
  - "src/frontend/src/components/cheatsheet/WayMarks.tsx"
  - "src/frontend/src/lib/cliParts.test.ts"
  - "src/frontend/src/lib/cliParts.ts"
  - "src/frontend/src/lib/forwardRecipes.test.ts"
  - "src/frontend/src/lib/forwardRecipes.ts"
  - "src/frontend/src/lib/taskOutput.test.ts"
  - "src/frontend/src/lib/taskOutput.ts"
  - "src/cli/src/examples/render.rs"
  - "src/cli/src/examples/tests.rs"
  - "src/cli/tests/samples.rs"
  - "src/frontend/src/components/cheatsheet/CommandView.tsx"
  - "src/frontend/src/components/cheatsheet/sceneSpec.ts"
  - "src/frontend/src/lib/sheetCatalogue.ts"
  - "src/frontend/src/lib/sheetCatalogue.test.ts"
  - "src/frontend/src/lib/sheetTree.ts"
  - "src/frontend/src/lib/sheetTree.test.ts"
---

# A task's card, an example's card, the command as its own manual, sample runs

A part of `commands.md`, which loads with every file of its area and lists the other parts. The page is the Commands page, `app/tunnels/cheatsheet/page.tsx`.

- **A task's card** (in `page.tsx`): title + `WayMarks`, toggles in the header (copy: upload / download; forwarding: "Which way does it go?" = `components/flow/ForwardKinds.tsx` with the page's own numbers), the fill-in sentence, the command (`CommandExplainer`), `TaskRun` ("What a run looks like": `lib/taskOutput.ts` — `telepy forward` prints the address + `FORWARDING_LINE`, which the test ties to `src/cli/src/cmd/ssh.rs`; the line `telepy scp` / `rsync` leaves is worded from the blanks too, only its number of files and size are the CLI example's; `ssh -N` forms print nothing and get **no invented output**, only a note), the other tool's command, what to do next; folded below: `TunnelScene`, the ssh options. Built by the pure `lib/forwardRecipes.ts` (segments with an i18n explanation + `SHORT_LABEL`). **The telepy commands are the CLI's own examples, not a third copy:** `TELEPY_EXAMPLE` (+ `TELEPY_RSYNC_EXAMPLE`) maps every recipe to an example id in `src/cli/src/examples/catalogue.rs`, `forwardRecipes.test.ts` requires the telepy way with the default values to equal that example's line, and the catalogue folds those examples into their task. **The VPN is two tasks, everything first:** `vpn` = `--all` (example `vpnAll`, flag column shows `--all`) and `vpnNet` = one network (example `vpn`); the owner asked for everything as the default and then for two separate commands instead of a toggle (2026-12-10). `local` vs `lan`: two tasks whose titles say where the service is (the owner read the LAN task's `192.168.1.1` as a wrong default for "a service on the device").
- **An example's card (`components/cheatsheet/ExampleCard.tsx`):** the same grammar as a task: title + `WayMarks` + only the needs the default `telepy login` lacks (`ssh-key`, `tunnels:manage`), the command (`ExampleExplainer`; several lines = numbered steps on one rail), **what a run shows**, then the note, then a footer (`telepy examples <topic>`, Previous / Next inside the feature). Folded below: "Where these commands go" = the feature's sentence (`topicWhat`) + its route map (`TopicPath`, `lib/topicScenes.ts`: one straight path per topic on `FlowPath` / `FlowStop`; port forwarding = `ForwardKinds`) + intro. A new CLI topic needs a `TOPIC_SCENES` entry, `sheet.topic.<id>What` and a `TOPIC_ICON`. Examples are filled from `useCliContext` + `fillExample` (tunnel, account, a second tunnel, label, group, snippet).
- **The command is its own manual (`components/cheatsheet/CommandExplainer.tsx`):** one dark `CommandParts` for both kinds. Every explained part is a button in its own colour with a line under it; a legend of a few words per part sits under the command; hover / focus / tap lights a part and dims the rest, a click pins. Tasks (`CommandExplainer`) also have a full sentence per part (the legend row swaps to it; both share one grid cell so the height never changes) and are linked both ways with the sentence's blanks (`segmentFields` / `fieldSegments`). Examples (`ExampleExplainer`) take their few words from the pure + tested `lib/cliParts.ts`: `CLI_PARTS` = one table, command path → positionals, flags (`value: required | optional`) and what follows `--` (`-L` / `-R` / `-D` fill the port labels from their value; `linePieces` keeps text around the telepy invocation such as `ID=$(`); parts with the same label share a colour and one legend item; **every line is explained, a bare `telepy ls` / `telepy sessions` / `telepy doctor` too** (the owner, 2026-12-10, found those without a breakdown): every `CLI_PARTS` entry has `is` (the type requires it) and `explains()` is true whenever a part has a label. `cliParts.test.ts` requires every line of `cliExamples.gen.ts`, also as the page fills it, to be labelled in full: **a new example, flag or positional needs its row in `CLI_PARTS`** and the three `cli.part.*` strings (`sheet.part.*` are reused). `components/cli/ExplainedCommand.tsx` is the light variant for the All commands rows.
- **Every example shows a run** (the owner: "examples need sample output, some have none", 2026-12-10): `Example.output` (real runs, see **Sample output** in `cli-output.md`) or `Example.quiet` = one kind from `QUIET` in `examples/catalogue.rs` (`shell`, `silent`, `browser`, `asks`, `admin`, `service`, `replay`; the English sentence there, `cli.quiet.<id>` on the web, compared by `cliExamples.test.ts`) saying what happens instead — never both, never neither (tests on both sides; `telepy examples --output` prints the sentence too). 61 of 89 have real output; the rest are interactive, need a browser, a code, admin rights or the remote browser service. **The samples follow the CLI** (the owner, 2026-12-11: "we updated telepy but the examples weren't updated, the two must move together" — `sessions` lacked its new VIA column, `doctor` still said 2.24.0): `cargo test --test samples` in `src/cli` re-runs them on the lab and fails when one no longer matches; see **Sample output** in `cli-output.md`. **Never paste invented lines.**
