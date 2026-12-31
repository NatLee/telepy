---
paths:
  - "src/backend-api/src/device_install/**"
  - "src/backend-api/src/api/device_install.rs"
  - "src/backend-api/src/db/device_install.rs"
  - "src/backend-api/tests/device_install.rs"
  - "src/frontend/src/lib/deviceInstall*.ts"
  - "src/frontend/src/lib/wayIn*.ts"
  - "src/frontend/src/hooks/useDeviceInstall.ts"
  - "src/frontend/src/components/tunnels/DeviceInstall.tsx"
  - "src/frontend/src/components/tunnels/WayIn.tsx"
  - "src/frontend/src/components/tunnels/DetachTimeline.tsx"
---

# Device side — installs: switching the way in, install names

Covers: Switching the way in, install names, the settings layout, no log file on a device.

Device key lists: `device-keys.md`. Deleting a tunnel: `tunnel-delete.md`. Requests that take long: `websocket-long-requests.md`.

The larger parts of this area are in files of their own, each loaded with the files it is about; read one directly before working on its subject.

| Notes | Part |
|---|---|
| `device-install-switch.md` | Switching an installed device's way in |
| `device-install-names.md` | Install names on devices |
| `device-install-settings.md` | The settings layout: one settings file, one launcher, the shared installer |

- **No log file on a device (the loop in `templates/telepy_launcher.sh`, `ti_service_text` / `ti_loop_start` in `templates/telepy_install_lib.sh`, `try_once_script` in `plan/render.rs`, `service_log` in `mod.rs`, `try_once` in `templates/join_install.sh`):** nothing Telepy installs may write a file that grows on the device — an offline device retries every 10 s, one line each time, and that fills a router's flash; what happened to a tunnel is in Telepy's own Logs.
  - **Loop**: the launcher starts its client with the output to `/dev/null`, and so is the launcher itself started (`setsid` / `nohup`, the `@reboot` line). **launchd**: no `StandardErrorPath`. **systemd / procd** use the journal / `logread` (bounded by the system). The autossh service script sets no `AUTOSSH_LOGFILE`; the Docker scripts cap the container's json-file log at 1 MB.
  - **Why it did not connect** is found by running the same command once in the foreground with a time limit and **without its `-R`** (the launcher's `try`: the run can never be counted as the tunnel or stand in the port's line; the built-in client has no such form and is skipped), its output in a temporary file that is deleted after reading: the join's `try_once` (printed on the device), `try_once_script` through `service_log` (in the rename / switch report); launchd on the server side reports `launchctl print`'s state / runs / last exit code.
  - **Do not bring a log back through ssh's own descriptors or a pipe** (both were tried and dropped): a connected ssh prints a line per failed forward, so a descriptor it inherited keeps filling the file after it is deleted, unseen; and with `ssh | writer` the loop's next try waits for the pipe to close, which a carrier left behind by ssh can hold open — the tunnel stops reconnecting.
  - Older installs keep their log until a rejoin or a switch / reinstall; the removal script still finds and deletes those (`latelog`), and the join removes its own (`stop_earlier_layout`).
