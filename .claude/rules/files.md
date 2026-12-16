---
paths:
  - "src/backend-api/src/sftp/**"
  - "src/backend-api/src/api/sftp.rs"
  - "src/backend-api/src/ws/filemanager.rs"
  - "src/backend-api/src/uploads.rs"
  - "src/backend-api/src/db/upload_parts.rs"
  - "src/backend-api/src/ssh/sftp_watch.rs"
  - "src/backend-api/tests/sftp_*.rs"
  - "src/backend-api/tests/file_transfers.rs"
  - "src/backend-api/tests/files_exec_fallback.rs"
  - "src/frontend/src/lib/fileManager*.ts"
  - "src/frontend/src/lib/upload*.ts"
  - "src/frontend/src/lib/droppedFiles*.ts"
  - "src/frontend/src/lib/zipStream*.ts"
  - "src/frontend/src/hooks/useFileManager.ts"
  - "src/frontend/src/hooks/useFileOps.ts"
  - "src/frontend/src/components/files/**"
  - "src/frontend/src/components/tunnels/FileManagerPanel.tsx"
---

# File manager (SFTP)

Covers: File manager.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `files-transfers.md` | Downloads by one-time link, uploads in parts |

- **File manager (`sftp/ops.rs` (pure helpers + tree walks), `api/sftp.rs`, `ws/filemanager.rs`; tests `tests/sftp_ops.rs` on the SSH lab with a real `sftp-server` + unit tests; frontend `components/tunnels/FileManagerPanel.tsx`, `components/files/`, `hooks/useFileManager.ts` (socket + listing + `link` state from close codes) / `hooks/useFileOps.ts` (REST + upload queue), pure `lib/fileManager.ts` (tested), `lib/uploadXhr.ts`):** the socket still only lists (entries now also carry `bytes` / `mode` / `perm` / `mtime` / `link`; a symlink to a folder lists as a folder); every operation is REST on the pooled shared SFTP channel with the same gate as the other `/api/sftp/*` routes (VIEW + step-up + `allowed_usernames`): `POST mkdir` / `touch` (`{path}`, 409 `exists`, never truncates), `rename` (`{from, to}` or `{paths, destination}` = move; plain SFTP rename, so nothing is overwritten — 409 `exists`; `into_itself`), `delete` (`{paths}`, `?count=1` = dry run `{files, dirs, links, bytes, entries, truncated}` capped at 100k; then children-first removal that never follows links), `chmod` (`{paths, mode: "0755", recursive}`, links skipped, children first), `copy` (`{paths, destination}`: unix devices run `cp -R -p --` over an exec channel so data stays on the device; exit 127 / exec refused / Windows → streamed through the backend, ≤ 256 MB; answers `method: device | stream`), `zip` (`{paths}` → one zip, multi-select download; `download` of a folder too — both **stream** the zip while it is built (`sftp/zipstream.rs`: an async task walks the tree into a bounded channel, a `spawn_blocking` thread owns zip 9's `ZipWriter::new_stream`; no temp file, first bytes at once, so proxies' first-byte timeouts no longer cut big folders; links stored as links, never followed; unreadable entries skipped and listed in `TELEPY-SKIPPED.txt`; Deflate level 1, Stored for compressed formats; roots checked before streaming starts), `GET stat` (lstat + link target), `GET/PUT text` (≤ 1 MiB, NUL in the first 8 KiB = `binary`, non-UTF-8 = `not_utf8`; a save canonicalizes the path (a link's target is edited, the link stays), compares `mtime` + `size` from when it was opened (409 `modified` unless `force`), writes `.<name>.telepy-<rand>.tmp` next to it with the old mode (EXCLUDE) and replaces it with `posix-rename@openssh.com` on a short raw sftp channel of the same pooled connection (the high-level `SftpSession` has no extended requests), else backup → rename → remove; a folder the account can't write = 403 `dir_not_writable`). The root, a drive root and the home folder are `protected`. Errors are `{error, code}` → `files.err.<code>`. Gateway events `files_delete` (who, count, paths — never content) and `files_edit` (who, path, size). UI: click opens (folder / preview / download), checkbox + Ctrl/⌘ / Shift select → bulk bar (zip, move, copy, permissions, delete), drop files **or folders** from the desktop (or "Upload folder", `webkitdirectory`; `lib/droppedFiles.ts` `readDropped`, shared with the RustDesk files panel) to upload (3 at a time, a name clash asks first — same-name folders are merged into, files in them replaced; per-file and all cancel), drag rows onto a folder (or the Up button) to move, keys Enter / Backspace / F2 / Delete (⌘⌫) / Ctrl/⌘ A / ↑↓ / Esc (hint inline when the panel is wide, a popover when narrow, mouse devices only), `FileViewerDialog` = image preview (≤ 10 MiB, blob with the right MIME so SVG renders) or CodeMirror 6 (`components/files/CodeEditor.tsx`, lazy core + one language per file, colours from the design tokens, wrap in localStorage `telepy.fileEditorWrap`, ⌘S saves, conflict callout with Reload / Overwrite); the info button opens `FileFlowDialog` (browser ─ Telepy ─ shared SFTP channel ─ `account@device`, states from `fileSpotStates(link, busy)`, offline 4005 / step-up 4008 shown where they stop).
- **Two rules that keep the file routes from being a way around other controls (tests `tests/files_exec_fallback.rs`, the end of `uploads_go_in_parts…` in `tests/file_transfers.rs`):**
  - **The exec fallback's path is one argument.** A device without an sftp subsystem (Dropbear without sftp-server, the OpenWrt default) is listed with `ls` / `Get-ChildItem` over an exec channel (`ws/filemanager.rs` `Backend::Exec`). The file socket checks only the files feature, VIEW, step-up and the allowed account — not the terminal feature, no command rules, no recording — so the browser's `path` must never be shell syntax. `exec_list_command` (pure, unit-tested) builds `ls -la -- '<path>'` with `tunnel_service::sh_quote` (a leading `~` / `~/` becomes `"$HOME"`, since a quoted `~` does not expand) and `Get-ChildItem -LiteralPath '<path>'` with `ps_quote` (a leading `~` becomes `$HOME`); for PowerShell a path holding `" < > | ? *` or a control character is refused outright (no Windows name can hold them, and sshd wraps the command in `powershell -c "…"`). The lab test runs the listing on a `shell_without_sftp` machine, whose exec is a real `sh -c`: ten injection shapes create no marker file. Any new exec-based file operation must build its command the same way.
  - **Only the multipart upload lifts the body limit.** `api/sftp.rs::router` used to put `DefaultBodyLimit::disable()` on the whole router, so every JSON route (`copy`, `delete`, `rename`, `mkdir`, `zip`, `download-link`…) buffered an unbounded body **before** its access check: any signed-in account, with no access to any tunnel, could exhaust the backend's memory and take the gateway down with it. Now only `upload` (multipart, streamed to the device) is exempt; `upload_part` and `save_text` read the raw stream under their own caps; everything else has axum's default 2 MiB, and `AppJson` answers an oversized body with 413 (`The request body is too large.`) instead of a 400. A new route that needs a large body gets its own sub-router with its own limit, never the shared one.
