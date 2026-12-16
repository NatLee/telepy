---
paths:
  - "src/frontend/src/lib/shownSelection*.ts"
  - "src/frontend/src/lib/draft*.ts"
  - "src/frontend/src/hooks/useShownSelection.ts"
  - "src/frontend/src/hooks/useDraft.ts"
  - "src/frontend/src/components/ui/selection-gone.tsx"
  - "src/frontend/src/components/**/*Dialog.tsx"
  - "src/frontend/src/components/**/*Editor.tsx"
  - "src/frontend/src/components/**/*Modal.tsx"
  - "src/frontend/src/components/**/*Form.tsx"
  - "src/frontend/src/components/**/*Setting.tsx"
  - "src/frontend/src/components/users/MembershipPick.tsx"
  - "src/frontend/src/components/network/HostPanel.tsx"
  - "src/frontend/src/components/settings/SettingRow.tsx"
  - "src/frontend/src/components/auth/EnrollmentGate.tsx"
  - "src/frontend/src/components/tunnels/ShareModalGroups.tsx"
  - "src/frontend/src/components/groups/PeopleMembers.tsx"
  - "src/frontend/src/hooks/useShareModal.ts"
  - "src/frontend/src/hooks/useTunnelDetails.ts"
  - "src/frontend/src/components/webhooks/OptOut.tsx"
  - "src/frontend/src/components/tunnels/AccessRequests.tsx"
  - "src/frontend/src/components/tunnels/LanAuthField.tsx"
  - "src/frontend/src/components/keys/KeyGroupActions.tsx"
  - "src/frontend/src/components/groups/PersonalGroupsManager.tsx"
  - "src/frontend/src/app/tunnels/keys/groups/page.tsx"
  - "src/frontend/src/components/users/RegistrationQueue.tsx"
  - "src/frontend/src/components/settings/OidcProviders.tsx"
  - "src/frontend/src/components/tunnels/page/TunnelPageView.tsx"
  - "src/frontend/src/components/users/UsersList.tsx"
---

# Forms — selections, drafts, one dialog for several targets

Covers: Selections of server objects, drafts, a dialog reused for several targets.

Two rules every form follows (paths are under `src/frontend/src/`). Both came out of real losses: a save refused because of an id nobody could see, and a saved-login dialog that carried a typed password to the next host.

- **A form never sends what it doesn't show (`lib/shownSelection.ts` pure + tested, `hooks/useShownSelection.ts`, `components/ui/selection-gone.tsx`):** a form that holds a selection of server objects (ids of roles, groups, tunnels, keys, accounts) while its options can change must not keep an id that is no longer offered: the usual `picked.map(find).filter(Boolean)` hides it, the person cannot remove what they cannot see, and the server refuses the save. `useShownSelection(picked, onChange, options | null)` drops such ids once the options are (re-)read and returns `gone [{id, name | null}]` (named from the snapshot in which the option was last seen; `null` options = not read yet, nothing is touched — pass `null` for an empty list that may only mean "still loading", and while the form's own request is in flight when that request changes the options, as in `ShareModalGroups`); `<SelectionGone gone>` says which ones went (`ui.selectionGone.named` / `.count`) and scrolls itself into view, since the person did not do the removing. Three rules go with it: (1) ids **stored earlier** that are not offered now are filtered silently when the form opens (`shownOnly`) — only something that vanishes while the person is looking gets a notice; (2) options read once are re-read when the dialog opens or after a refused save, so a stale list turns into a pruned selection (`MembershipChoices.refresh`, `useKeyGroupActions`' `onRefused`, `ApiTokenCreateDialog`'s re-read on a `tunnel_ids` error, `usePersonalGroupEditor` / `ShareModalGroups` reload on failure); (3) a "replace the set" endpoint judges only what the request **adds** — stored entries the caller can no longer manage stay as they are (`api::webhooks::optout_change`, `api::command_rules::set_off`). Used by `StartingAccess` (New user + Approve), `TunnelGroupEditor`, `KeyGroupEditor`, `OptOutDialog`, `OffDialog`, `RequestAccessDialog`, `ShareModalGroups`, `ApiTokenCreateDialog`. A group editor's failed save keeps the editor open (`err !== null`, where `""` = already said in a toast). Places that already list a gone item as a removable row (`WebhookDialog`, `RuleDialog`, `PeopleMembers`' `#id` rows, `OidcProviders`) are the other accepted shape; don't mix the two in one picker.
- **A draft is only what the person changed; a form belongs to its target (`lib/draft.ts` pure + tested, `hooks/useDraft.ts`):** never `useState(prop)` for something the server can change under a mounted component — the copy goes stale, and a save writes the stale fields back over someone else's change. `useDraft(saved)` (one value, boxed so `null` is a value) and `useDraftFields(saved)` (a form) keep only the difference from the saved value: untouched fields follow the latest saved value, a draft that has come to equal it is dropped during render (the `AdminGroupBits` pattern, no effect), and a save sends `value` = the latest saved values with the changes on top; `reset()` after a successful save. A switch that writes at once shows `written ?? prop`, where `written` exists only from its own PUT until the awaited page re-read (`StepUpSetting`, `RecordingSetting`, `TerminalDetachSetting` get the awaitable `page.reload`): a local value held any longer masks the next change by another manager. Users: `HostPanel` (edit form, login; the picked device account counts only while the tunnel still has it), `SettingRow` (the committed text is written back normalised so it can equal the saved value), `KeyDetailsModal` (group: late-loading groups no longer send `group_id: null`), `useTunnelDetails` (third argument `live` = the page's tunnel: a change of its permission / name / description / labels / key re-reads the details quietly, the edit gate follows the live permission at once; a read after a save or for another tunnel resets the form, a quiet one keeps typed fields and errors), `EnrollmentGate` (`required` only grows). The other half: a dialog reused for several targets must not carry state from one to the next, secrets above all — mount a keyed form only while open (`LanLoginDialog` → `LanLoginForm key={tunnel:host}`; `ShareModalGroups key` per open and tunnel) or reset in the open effect (`useShareModal`), and derive a tab that may not exist for this target instead of storing it (`ShareModal`: `readOnly` is known only once a tunnel is set, the modal is always mounted).
