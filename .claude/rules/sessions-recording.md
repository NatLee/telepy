---
paths:
  - "src/backend-api/src/api/recordings.rs"
  - "src/backend-api/src/db/recordings.rs"
  - "src/backend-api/tests/terminal_recording.rs"
  - "src/frontend/src/lib/asciicast*.ts"
  - "src/frontend/src/hooks/useRecordings.ts"
  - "src/frontend/src/components/tunnels/RecordingSetting.tsx"
  - "src/backend-api/src/recording/mod.rs"
  - "src/frontend/src/components/recordings/CastPlayer.tsx"
  - "src/frontend/src/components/recordings/RecordingsView.tsx"
  - "src/frontend/src/app/tunnels/recordings/page.tsx"
---

# Terminal recording

A part of `sessions.md`, which loads with every file of its area and lists the other parts.

- **Terminal recording (`recording/mod.rs`, `api/recordings.rs`, `db/recordings.rs`; test `tests/terminal_recording.rs` on the SSH lab):** a tunnel with `record_sessions` (owner / ADMIN `PUT /api/reverse/server/{id}/recording {enabled, reauth?}`; turning it off needs `reauth` when you have a factor) records every web terminal session (LAN-host terminals included): the terminal first prints `[Telepy] This session is recorded.`, then `Recorder` writes asciicast v2 — header + `[seconds, "o", output]` and `[seconds, "r", "COLSxROWS"]` — to `DATA_DIR/recordings/<tunnel>/<random>.cast` (flushed every second, capped at 64 MB → `truncated`); **keystrokes are never recorded**. Index rows in `telepy_terminal_recording`; `recording::resolve` only accepts `<digits>/<alnum>.cast`. `GET /api/recordings[?tunnel_id=]` = your own plus everything on tunnels you own / ADMIN (`?scope=mine`, the default — admins too; `scope=all` = everything, admins only; reading / deleting still follow the permission), `GET /api/recordings/{id}/cast` (`application/x-asciicast`, a live one returns what is recorded so far), `DELETE` for managers only (the recorded person can't; 409 while recording). `recording::run` closes recordings a restart left open (length from the last event) and purges hourly per the site setting `recording_retention_days` (default 30, 0 = keep); deleting a tunnel removes its files (`recording::forget_tunnel`). Gateway events `recording_setting` / `recording_deleted`. Frontend: `/tunnels/recordings[?tunnel=]` (nav "Recordings", mine) and `/tunnels/admin/recordings` (admin section, all, + a user filter), one `components/recordings/RecordingsView.tsx` with `scope` (`hooks/useRecordings.ts`), `components/recordings/CastPlayer.tsx` (xterm at the recorded size with the device's terminal look, scaled to fit, play / seek / 1–8×; `lib/asciicast.ts` parses and squeezes pauses over 2 s), `components/tunnels/RecordingSetting.tsx` on the tunnel page's Sessions tab, a "Recorded" card chip and a tunnel-menu item; copy under `recordings.*`.
