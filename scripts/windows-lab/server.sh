#!/bin/bash
# Windows 實機測試的 Telepy 伺服器：在 runner 的 WSL1 裡跑（WSL1 跟 Windows 共用網路，Windows 那邊用 127.0.0.1 連得到）。
# 用法：server.sh <telepy-server 執行檔> <log 目錄（Windows 那邊看得到的路徑）>
# The Windows lab's Telepy server, run inside the runner's WSL1 (which shares Windows' network, so Windows reaches it
# at 127.0.0.1). Usage: server.sh <telepy-server binary> <log dir (a path Windows can read)>
set -euo pipefail
BIN_IN=$1 LOGS=$2 WIN_CARRIER=${3:-}
D=/root/winlab
mkdir -p "$D/bin" "$D/hk" "$D/keys" "$D/data" "$LOGS"
exec >"$LOGS/server-setup.log" 2>&1
# 從 Windows 的磁碟複製進來：drvfs 上的檔案沒有執行權限，SQLite 也不該放在那上面。
# Copied in from the Windows drive: files on drvfs have no exec bit, and SQLite should not live there either.
cp "$BIN_IN" "$D/bin/telepy-server" && chmod +x "$D/bin/telepy-server"
[ -f "$D/keys/svc" ] || ssh-keygen -q -t ed25519 -N '' -C telepy-winlab-svc -f "$D/keys/svc"

export BIND_ADDR=127.0.0.1:18981 GATEWAY_ENABLED=true GATEWAY_BIND=127.0.0.1:24981 REVERSE_SERVER_SSH_PORT=24981
export GATEWAY_HOST_KEYS_DIR=$D/hk SSH_IDENTITY=$D/keys/svc WEB_SERVICE_SSH_PUBKEY=$D/keys/svc.pub
export DATA_DIR=$D/data LOG_ROOT=$LOGS/server SECRET_KEY=windows-lab SERVER_DOMAIN=127.0.0.1 PUBLIC_URL=http://127.0.0.1:18981
export CARRIER_DIR=$D/carriers DEVICE_PROBE=false REMOTE_BROWSER_GC=0 LOG_LEVEL=info,telepy_server::lan=debug

T=$D/bin/telepy-server
"$T" migrate
"$T" create-superuser --username winadmin --password 'Windows-lab-2026'
# 筆電的 ssh config（自動方式）會從伺服器下載 telepy-carrier.exe；拿不到時安裝指令只會警告，所以失敗不擋。
# The laptop's ssh config (automatic way in) downloads telepy-carrier.exe from the server; without it the install
# command only warns, so a failure here does not stop the lab.
"$T" fetch-carriers || echo "fetch-carriers failed (the ssh config will warn about the carrier)"
# 這次編出來的 Windows carrier 取代 release 的那份（手放的檔照原樣給，沒有 sha256 檔 = 現算）。/ This commit's Windows
# carrier replaces the release's (a file placed by hand is served as it is; no sha256 file = computed).
if [ -n "$WIN_CARRIER" ] && [ -f "$WIN_CARRIER" ]; then
    # release 的那份（含版本）留著：實驗用它把裝置上的舊 carrier 換新。/ The release's copy (with its version) is kept:
    # the lab uses it to update the device's older carrier.
    if [ -f "$D/carriers/x86_64-pc-windows-msvc/sha256" ]; then
        mkdir -p "$D/carriers-release" && cp "$D/carriers/x86_64-pc-windows-msvc/"* "$D/carriers-release/"
    fi
    mkdir -p "$D/carriers/x86_64-pc-windows-msvc"
    cp "$WIN_CARRIER" "$D/carriers/x86_64-pc-windows-msvc/telepy-carrier.exe"
    rm -f "$D/carriers/x86_64-pc-windows-msvc/sha256"
fi
exec "$T" serve > "$LOGS/server.log" 2>&1
