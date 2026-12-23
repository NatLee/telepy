//! Windows 裝置換連線方式（一鍵加入裝的、開機啟動的工作排程那一種）：裝新服務、復原它的腳本。純函式。
//! 新服務是新的安裝代號：讀舊的啟動腳本拿 ssh、金鑰與本機 sshd 的 port，carrier 沿用裝置上那一份（沒有就從
//! 這台 Telepy 下載、核對 sha256），主機金鑰寫進新代號自己的 known_hosts（不動共用的那個：舊服務在交接完成前還要
//! 靠它重連），啟動腳本與工作排程用共用的安裝程式（`templates/telepy_install_lib.ps1`，跟一鍵加入同一份）寫，再
//! `schtasks /Run` 啟動——工作排程啟動的程式不屬於這次 SSH 登入，登入結束它也繼續跑。
//!
//! Switching a Windows device's way in (a one-command join's install that starts at boot as a scheduled task): the
//! script installing the new service and the one undoing it. Pure. The new service gets a fresh install id: the old
//! launcher gives ssh, the key and the local sshd's port; the carrier on the device is reused (else downloaded from
//! this Telepy and checked against its sha256); the host keys go into a known_hosts of the new id's own (the shared
//! one is left alone: the old service may reconnect with it until the handover is done); the launcher and the task
//! are written by the shared installer (`templates/telepy_install_lib.ps1`, the one-command join's too) and started
//! with `schtasks /Run` — a program the Task Scheduler starts is not part of this SSH login and outlives it.

use serde::Serialize;

use super::plan::{self, Blocker};
use crate::tunnel_service::AccountResult;

/// 能換的那個安裝：誰的、被換掉的代號。/ The install that can be switched: whose, and the id being replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WinPlan {
    /// 跑安裝腳本、也是跑通道的帳號（啟動腳本在它的 `.ssh` 裡）。/ The account that runs the script and the tunnel.
    pub account: String,
    pub old_id: String,
}

/// 盤點裡的工作排程名稱。/ The task's name as the survey reports it.
pub fn task_name(id: &str) -> String {
    format!("\\Telepy\\telepy-{id}")
}

/// 盤點裡這幾種 `found` 項目，連同哪個帳號看到的。/ The survey's `found` items of these kinds, with the account that saw each.
fn found_items<'a>(accounts: &'a [AccountResult], kinds: &[&str]) -> Vec<(&'a AccountResult, &'a crate::tunnel_service::Item)> {
    accounts.iter().flat_map(|a| a.items.iter().map(move |i| (a, i))).filter(|(_, i)| i.kind == "found" && kinds.contains(&i.what.as_str())).collect()
}

/// 從盤點排出 Windows 的換連線方式：要有這條通道一鍵加入裝的、開機啟動的工作排程（`\Telepy\telepy-<代號>`），跑它的
/// 啟動腳本在那個帳號的 `.ssh` 裡，而且沒有別的東西也在跑這條通道（手動的工作、別的 Run 值或服務）。只在登入時啟動的
/// （Run 值）不能從這裡換：新的要在那個人自己的登入裡啟動，這次 SSH 登入做不到。
/// Plan a Windows switch from a survey: the tunnel's one-command install that starts at boot
/// (`\Telepy\telepy-<id>`), its launcher in that account's `.ssh`, and nothing else running the tunnel (a hand-made
/// task, another Run value or service). One that starts at sign-in (a Run value) can't be switched from here: the new
/// one would have to start in the person's own sign-in, which this SSH login is not.
pub fn plan_switch(accounts: &[AccountResult], current: &str) -> Result<WinPlan, Blocker> {
    let task = task_name(current);
    let launcher = format!("\\.ssh\\telepy-{current}.ps1").to_ascii_lowercase();
    let run_value = format!("Telepy tunnel {current}");
    let found = |kinds: &[&str]| found_items(accounts, kinds);
    // 這條通道的別的跑法（不是這個安裝的）：換了也會留著跟新的搶。/ Another way the tunnel runs (not this install):
    // it would stay and compete with the new one.
    let mine = format!("telepy-{current}");
    let ours = |d: &str| d.eq_ignore_ascii_case(&task) || d.ends_with(&run_value) || d.to_ascii_lowercase().split(|c: char| !c.is_ascii_alphanumeric() && c != '-').any(|w| w == mine || w == format!("{mine}-ws"));
    // 容器一律算別的（Docker 版的腳本也用 `telepy-<代號>` 取名，但它是另一個跑法）。/ A container always counts as
    // another way (the Docker scripts name theirs `telepy-<id>` too, but it runs the tunnel another way).
    let others = found(&["docker"]).into_iter().next().is_some()
        || found(&["task", "service", "run-key", "startup", "loop", "process"]).into_iter().any(|(_, i)| !ours(&i.detail));
    let owners: Vec<&str> = found(&["task"]).into_iter().filter(|(_, i)| i.detail.eq_ignore_ascii_case(&task)).map(|(a, _)| a.account.as_str()).collect();
    if owners.is_empty() {
        let sign_in = found(&["run-key"]).into_iter().any(|(_, i)| i.detail.ends_with(&run_value));
        // 別的東西在跑它，或根本沒找到這個安裝。/ Something else runs it, or this install was not found at all.
        return Err(match (others, sign_in) {
            (true, _) => Blocker::Windows,
            (false, true) => Blocker::WindowsSignIn,
            (false, false) => plan::not_seen(accounts, Blocker::Windows),
        });
    }
    if others {
        return Err(Blocker::Windows);
    }
    // 啟動腳本在誰的家目錄：那個帳號（管理員看得到別人的工作排程，所以每個管理員都會列出它）。
    // Whose home holds the launcher: that account (administrators see each other's tasks, so each lists it).
    let account = owners.iter().find(|a| {
        let home = format!("\\users\\{}\\", a.to_ascii_lowercase());
        found(&["script"]).into_iter().any(|(_, i)| {
            let d = i.detail.to_ascii_lowercase();
            d.ends_with(&launcher) && d.contains(&home)
        })
    });
    match (account, owners.as_slice()) {
        (Some(a), _) => Ok(WinPlan { account: (*a).to_string(), old_id: current.to_string() }),
        (None, [only]) => Ok(WinPlan { account: (*only).to_string(), old_id: current.to_string() }),
        _ => Err(plan::not_seen(accounts, Blocker::UnknownOwner)),
    }
}

/// 新服務的值（交給裝置上的腳本，當資料、不當程式碼）。/ The new service's values (handed to the device's script as
/// data, never as code).
#[derive(Debug, Clone, Serialize)]
pub struct SwitchValues {
    /// 被換掉的安裝代號。/ The install id being replaced.
    pub old: String,
    /// 新的安裝代號。/ The new install id.
    pub new: String,
    /// `ssh` | `websocket` | `auto`
    pub transport: String,
    pub ws_url: String,
    /// `auto` 時 carrier 先試的 SSH port（`host:port`）。/ The SSH port the carrier tries first for `auto`.
    pub tcp: String,
    pub gw_host: String,
    pub gw_port: u16,
    pub gw_user: String,
    pub alias: String,
    /// 新 known_hosts 的內容（別名開頭的行）。/ The new known_hosts' lines (keyed by the alias).
    pub known_hosts: String,
    /// 已編碼的 carrier User-Agent（`carriers::device_user_agent`），空 = 預設。/ The encoded carrier User-Agent, empty = default.
    pub carrier_ua: String,
    pub tunnel_name: String,
    /// 這台 Telepy 的網址（下載 carrier、寫進啟動腳本的說明）。/ This Telepy's address (the carrier download, the launcher's note).
    pub telepy_url: String,
}

/// 裝新服務的腳本：共用安裝程式 + 讀值 + 裝。輸出 `TELEPY|done|install|…`、`TELEPY|failed|…`、
/// `TELEPY|note|no_carrier|…`。/ The install script: the shared installer, the values, the install.
pub fn install_script(v: &SwitchValues) -> String {
    use base64::Engine;
    let data = base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(v).unwrap_or_default());
    format!("{}\n{}", crate::api::join::INSTALL_LIB_PS, INSTALL_BODY.replace("@DATA@", &data))
}

/// 拿掉新服務（交接前失敗時）：停掉它的工作排程與啟動腳本，刪它的檔案。舊的不動。/ Remove the new service (a failure
/// before the handover): its task and launcher stopped, its files deleted. The old one is untouched.
pub fn undo_script(new_id: &str) -> String {
    UNDO_BODY.replace("@ID@", new_id)
}

const INSTALL_BODY: &str = r#"
$ErrorActionPreference = 'Stop'
function Out-Telepy([string]$Kind, [string]$What, [string]$Detail) { Write-Output ('TELEPY|{0}|{1}|{2}' -f $Kind, $What, ($Detail -replace '[\r\n]+', ' ')) }
# One command line into its arguments, by CommandLineToArgvW's rules: 2n backslashes and a quote = n and a toggle,
# 2n+1 = n and a literal quote; other backslashes are literal.
function Split-WinArgs([string]$Line) {
    $out = New-Object System.Collections.Generic.List[string]
    $cur = New-Object System.Text.StringBuilder
    $inq = $false; $has = $false; $i = 0
    while ($i -lt $Line.Length) {
        $c = $Line[$i]
        if ($c -eq [char]'\') {
            $n = 0
            while ($i -lt $Line.Length -and $Line[$i] -eq [char]'\') { $n++; $i++ }
            if ($i -lt $Line.Length -and $Line[$i] -eq [char]'"') {
                [void]$cur.Append([char]'\', [int][math]::Floor($n / 2))
                if ($n % 2 -eq 1) { [void]$cur.Append([char]'"'); $i++ }
            } else { [void]$cur.Append([char]'\', $n) }
            $has = $true; continue
        }
        if ($c -eq [char]'"') { $inq = -not $inq; $has = $true; $i++; continue }
        if (-not $inq -and ($c -eq [char]' ' -or $c -eq [char]"`t")) {
            if ($has) { $out.Add($cur.ToString()); [void]$cur.Clear(); $has = $false }
            $i++; continue
        }
        [void]$cur.Append($c); $has = $true; $i++
    }
    if ($has) { $out.Add($cur.ToString()) }
    return $out.ToArray()
}
try {
    $v = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('@DATA@')) | ConvertFrom-Json
    $dir = Join-Path $env:USERPROFILE '.ssh'
    $old = Join-Path $dir "telepy-$($v.old).ps1"
    if (-not (Test-Path -LiteralPath $old -PathType Leaf)) { Out-Telepy 'failed' 'launcher' "the launcher $old is not there"; return }
    $text = [IO.File]::ReadAllText($old)
    # Only an install that starts at boot: a task runs it apart from this SSH login. A sign-in (Run value) install
    # would have to be started in the person's own session, which this login is not.
    if ($text -notmatch '(?m)^# telepy-service: task\s*$') { Out-Telepy 'failed' 'service' 'this install starts at sign-in (a Run value), not at boot: switch it by running the one command again on the PC'; return }
    $m = [regex]::Match($text, '(?m)^\$Ssh = ''((?:[^'']|'''')*)''')
    $a = [regex]::Match($text, '(?m)^\$SshArgs = ''((?:[^'']|'''')*)''')
    if (-not $m.Success -or -not $a.Success) { Out-Telepy 'failed' 'launcher' "cannot read ssh's command from $old"; return }
    $ssh = $m.Groups[1].Value -replace "''", "'"
    $oldArgs = $a.Groups[1].Value -replace "''", "'"
    # What the launcher being replaced knew of the keys file and Telepy's line in it (the join wrote them): carried
    # over, so the new launcher's -Uninstall can still offer to take that line out. One from before has neither.
    $authFile = ''
    $authLine = ''
    $af = [regex]::Match($text, '(?m)^\$AuthFile = ''((?:[^'']|'''')*)''')
    $al = [regex]::Match($text, '(?m)^\$AuthLine = ''((?:[^'']|'''')*)''')
    if ($af.Success) { $authFile = $af.Groups[1].Value -replace "''", "'" }
    if ($al.Success) { $authLine = $al.Groups[1].Value -replace "''", "'" }
    # The arguments split the way ssh.exe reads them (CommandLineToArgvW; the join wrote them with Quote-Arg).
    $words = @(Split-WinArgs $oldArgs)
    $key = ''; $port = ''
    for ($i = 0; $i -lt $words.Count - 1; $i++) {
        if ($words[$i] -ceq '-i') { $key = $words[$i + 1] }
        if ($words[$i] -ceq '-NR' -and $words[$i + 1] -match '^0:127\.0\.0\.1:([0-9]+)$') { $port = $Matches[1] }
    }
    if (-not $key -or -not $port) { Out-Telepy 'failed' 'launcher' "cannot read the key or the forward from $old"; return }

    # The carrier for the web port: the device's own (the old install's), else this Telepy's, checked.
    $carrierExe = Join-Path $dir "telepy-$($v.new)-ws.exe"
    $proxy = ''
    $uses = $false
    if ($v.transport -ne 'ssh') {
        $src = Join-Path $dir "telepy-$($v.old)-ws.exe"
        $why = ''
        if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
            $src = Join-Path $dir "telepy-$($v.new)-ws.download.exe"
            try {
                $t = 'x86_64-pc-windows-msvc'
                $sums = [string](Invoke-WebRequest -UseBasicParsing -Uri "$($v.telepy_url)/api/join/carrier/$t/sha256" -TimeoutSec 30).Content
                $want = ([regex]::Match($sums, '(?m)^SHA256=([0-9a-fA-F]{64})')).Groups[1].Value.ToLowerInvariant()
                Invoke-WebRequest -UseBasicParsing -Uri "$($v.telepy_url)/api/join/carrier/$t" -OutFile $src -TimeoutSec 120
                $got = (Get-FileHash -Algorithm SHA256 -LiteralPath $src).Hash.ToLowerInvariant()
                if (-not $want -or $got -ne $want) { throw 'the downloaded telepy-carrier does not match the checksum Telepy published' }
                $r = Run-Native $src @('--version') 30
                if ($r.Code -ne 0) { throw "the downloaded telepy-carrier does not run here ($(($r.Err + $r.Out).Trim()))" }
            } catch { $why = [string]$_.Exception.Message; Remove-Item -LiteralPath $src -Force -ErrorAction SilentlyContinue; $src = $null }
        }
        if ($src) {
            Install-Carrier $src $carrierExe
            if ($src -like '*-ws.download.exe') { Remove-Item -LiteralPath $src -Force -ErrorAction SilentlyContinue }
            $uses = $true
            $proxy = Get-ProxyCommand $carrierExe $v.ws_url $(if ($v.transport -eq 'auto') { $v.tcp } else { '' })
        } elseif ($v.transport -eq 'websocket') {
            Out-Telepy 'failed' 'carrier' "no telepy-carrier for the web port ($why)"; return
        } else {
            Out-Telepy 'note' 'no_carrier' "no telepy-carrier for the web port ($why): the SSH port only"
        }
    }

    # The gateway's host keys in a known_hosts of the new install's own.
    $kh = Join-Path $dir "telepy-$($v.new).known_hosts"
    [IO.File]::WriteAllText($kh, [string]$v.known_hosts, [Text.Encoding]::ASCII)
    $sshWith = @{ ProxyCommand = $proxy; Key = $key; KnownHosts = $kh; Alias = $v.alias; Dir = $dir; Id = $v.new
        GwPort = [string]$v.gw_port; LocalPort = $port; GwUser = $v.gw_user; GwHost = $v.gw_host }
    $sshArgs = Get-TelepySshArgs $sshWith
    $launcher = Write-TelepyLauncher @{ Id = $v.new; Dir = $dir; Kind = 'task'; TunnelName = $v.tunnel_name; TelepyUrl = $v.telepy_url; Ssh = $ssh; SshArgs = $sshArgs
        UsesCarrier = $uses; CarrierUa = $v.carrier_ua; By = 'Telepy (a switch of the way in)'
        LeaveArgs = (Get-TelepyLeaveArgs $sshWith); GwHost = $v.gw_host; Key = $key; AuthFile = $authFile; AuthLine = $authLine }
    $r = Register-TelepyTask $v.new $v.tunnel_name $launcher ([IO.Path]::GetTempPath())
    if ($r.Code -ne 0) { Out-Telepy 'failed' 'task' "the scheduled task could not be created: $($r.Err)"; return }
    $r = Run-Native "$env:WINDIR\System32\schtasks.exe" @('/Run', '/TN', "\Telepy\telepy-$($v.new)")
    if ($r.Code -ne 0) { Out-Telepy 'failed' 'task' "the scheduled task could not be started: $(($r.Err + $r.Out).Trim())"; return }
    Out-Telepy 'done' 'install' "\Telepy\telepy-$($v.new) ($launcher)"
} catch {
    Out-Telepy 'failed' 'install' ([string]$_.Exception.Message)
}
"#;

const UNDO_BODY: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
$id = '@ID@'
$dir = Join-Path $env:USERPROFILE '.ssh'
$task = "\Telepy\telepy-$id"
& schtasks.exe /End /TN $task 2>$null | Out-Null
$launcher = Join-Path $dir "telepy-$id.ps1"
# The launcher's own -Uninstall: the pid file's launcher and ssh, the task, the log, the carrier and its copies.
if (Test-Path -LiteralPath $launcher) { & powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $launcher -Uninstall | Out-Null }
& schtasks.exe /Delete /TN $task /F 2>$null | Out-Null
foreach ($n in @("telepy-$id.ps1", "telepy-$id.pid", "telepy-$id.log", "telepy-$id.known_hosts", "telepy-$id-ws.download.exe")) { Remove-Item -LiteralPath (Join-Path $dir $n) -Force }
Write-Output "TELEPY|done|undo|$task"
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn values() -> SwitchValues {
        SwitchValues {
            old: "k7m2q9xd".into(),
            new: "a3b4c5d6".into(),
            transport: "auto".into(),
            ws_url: "wss://telepy.test/ws/gateway/".into(),
            tcp: "telepy.test:24242".into(),
            gw_host: "telepy.test".into(),
            gw_port: 24242,
            gw_user: "telepy".into(),
            alias: "telepy-telepy.test-24242".into(),
            known_hosts: "telepy-telepy.test-24242 ssh-ed25519 AAAAgateway\n".into(),
            carrier_ua: String::new(),
            tunnel_name: "O'Brien's PC".into(),
            telepy_url: "https://telepy.test".into(),
        }
    }

    fn account(name: &str, items: &[(&str, &str, &str)]) -> AccountResult {
        AccountResult {
            account: name.into(),
            platform: Some(crate::tunnel_service::Platform::Windows),
            os: Some("Windows".into()),
            items: items.iter().map(|(k, w, d)| crate::tunnel_service::Item { kind: (*k).into(), what: (*w).into(), detail: (*d).into() }).collect(),
            error: None,
            interrupted: false,
        }
    }

    #[test]
    fn only_a_boot_task_of_this_install_with_nothing_else_is_switched() {
        let task = ("found", "task", r"\Telepy\telepy-k7m2q9xd");
        let launcher = ("found", "script", r"C:\Users\runneradmin\.ssh\telepy-k7m2q9xd.ps1");
        let run_value = ("found", "run-key", r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Run\Telepy tunnel k7m2q9xd");
        let cut = |a: &str| AccountResult { platform: None, os: None, error: Some("the connection dropped".into()), interrupted: true, ..account(a, &[]) };
        let ok = |a: &str| Ok(WinPlan { account: a.into(), old_id: "k7m2q9xd".into() });
        for (name, accounts, want) in [
            ("a boot task", vec![account("runneradmin", &[task, launcher])], ok("runneradmin")),
            ("two administrators list it: the launcher's home decides", vec![account("tpadm2", &[task, launcher]), account("runneradmin", &[task, launcher])], ok("runneradmin")),
            ("a sign-in install", vec![account("tpdev", &[run_value, ("found", "script", r"C:\Users\tpdev\.ssh\telepy-k7m2q9xd.ps1")])], Err(Blocker::WindowsSignIn)),
            ("a hand-made task next to it", vec![account("runneradmin", &[task, launcher, ("found", "task", r"\My tunnel")])], Err(Blocker::Windows)),
            ("its own loop and ssh", vec![account("runneradmin", &[task, launcher, ("found", "loop", r#"812 powershell.exe -File "C:\Users\runneradmin\.ssh\telepy-k7m2q9xd.ps1""#), ("found", "process", "813 ssh.exe -E C:\\Users\\runneradmin\\.ssh\\telepy-k7m2q9xd.log telepy-k7m2q9xd@h")])], ok("runneradmin")),
            ("a container next to it", vec![account("runneradmin", &[task, launcher, ("found", "docker", "telepy-tunnel")])], Err(Blocker::Windows)),
            ("a container named after the install", vec![account("runneradmin", &[task, launcher, ("found", "docker", "telepy-k7m2q9xd")])], Err(Blocker::Windows)),
            ("another ssh next to it", vec![account("runneradmin", &[task, launcher, ("found", "process", "900 ssh.exe -NR 0:localhost:22 telepy@h")])], Err(Blocker::Windows)),
            ("another install id's task", vec![account("runneradmin", &[("found", "task", r"\Telepy\telepy-a3b4c5d6")])], Err(Blocker::Windows)),
            ("the wizard's loop only", vec![account("tpdev", &[("found", "loop", "77 powershell.exe .\\telepy-tunnel-7.ps1")])], Err(Blocker::Windows)),
            ("two owners, no launcher seen", vec![account("a", &[task]), account("b", &[task])], Err(Blocker::UnknownOwner)),
            // 有帳號看到一半斷了：「沒找到」不能當成「沒有」；看到的別的東西照樣算數。
            // An account whose look broke off: not found is not absent; something else that was seen still counts.
            ("nothing found, an account broke off", vec![account("tpdev", &[]), cut("runneradmin")], Err(Blocker::LookFailed)),
            ("two owners, an account broke off", vec![account("a", &[task]), account("b", &[task]), cut("runneradmin")], Err(Blocker::LookFailed)),
            ("another ssh runs it, an account broke off", vec![account("tpdev", &[("found", "process", "900 ssh.exe -NR 0:localhost:22 telepy@h")]), cut("runneradmin")], Err(Blocker::Windows)),
            ("the boot task was seen, another account broke off", vec![account("runneradmin", &[task, launcher]), cut("tpdev")], ok("runneradmin")),
        ] {
            assert_eq!(plan_switch(&accounts, "k7m2q9xd"), want, "{name}");
        }
    }

    /// 啟動器的 `-Uninstall` 在真的 pwsh 裡跑（`PWSH=<pwsh 的路徑>` 才跑；工作排程在 Linux / macOS 上沒有，`schtasks.exe` 與 ssh
    /// 用替身）。人自己跑的時候：服務停掉之後跟 Telepy 說一聲，再處理留下來的兩樣東西（`-Keys` 都拿掉、`-KeepKeys` 都留、沒有
    /// 主控台也沒旗標就都留）；Telepy 自己的腳本用 `-NonInteractive` 跑它，那時只移除，跟以前一模一樣。別的啟動器還在用同一把
    /// 金鑰就留著金鑰，連的又是同一個 gateway 就連登入金鑰那一行也留；不是 Telepy 產生的金鑰不碰；檔案其他位元組不變。
    /// The launcher's `-Uninstall` in a real pwsh (only with `PWSH=<path to pwsh>`; there is no Task Scheduler on Linux
    /// or macOS, so `schtasks.exe` and ssh are stand-ins). Run by a person: once the service is stopped it tells Telepy,
    /// then deals with the two things that stay (`-Keys` takes both, `-KeepKeys` keeps both, no console and no switch
    /// keeps both). Telepy's own scripts run it with `-NonInteractive`, and then it only removes, exactly as before.
    /// While another launcher uses the same key the key stays, and when that one dials the same gateway Telepy's line
    /// stays too; a key Telepy did not make is not touched; every other byte of the file is left as it was.
    #[test]
    fn a_person_running_uninstall_tells_telepy_and_is_asked_about_the_keys() {
        use std::os::unix::fs::PermissionsExt;
        let Ok(pwsh) = std::env::var("PWSH") else { return };
        const BEFORE: &str = "ssh-rsa AAAAB3MINE me@laptop\r\nssh-ed25519 AAAAC3TELEPY telepy-tunnel-7\r\nno-pty ssh-ed25519 AAAAC3TELEPY renamed\r\nssh-ed25519 AAAAC3SECOND replaces ssh-ed25519 AAAAC3TELEPY\r\nssh-ed25519 AAAAC3LAST last";
        const AFTER: &str = "ssh-rsa AAAAB3MINE me@laptop\r\nssh-ed25519 AAAAC3SECOND replaces ssh-ed25519 AAAAC3TELEPY\r\nssh-ed25519 AAAAC3LAST last";
        const GEN: &str = r#"param([string]$Lib, [string]$Dir, [string]$Ssh, [string]$Line, [string]$KeyName)
. $Lib
$with = @{ ProxyCommand = ''; Key = (Join-Path $Dir $KeyName); KnownHosts = (Join-Path $Dir 'telepy_known_hosts'); Alias = 'telepy-gw.example-2222'; Dir = $Dir; Id = 'k7m2q9xd'; GwPort = '2222'; LocalPort = '22'; GwUser = 'telepy'; GwHost = 'gw.example' }
[void](Write-TelepyLauncher @{ Id = 'k7m2q9xd'; Dir = $Dir; Kind = 'runkey'; TunnelName = "O'Brien's box"; TelepyUrl = 'https://telepy.example'; Ssh = $Ssh; SshArgs = (Get-TelepySshArgs $with); UsesCarrier = $false; CarrierUa = ''; By = 'a test'
    LeaveArgs = (Get-TelepyLeaveArgs $with); GwHost = 'gw.example'; Key = $with.Key; AuthFile = (Join-Path $Dir 'authorized_keys'); AuthLine = $Line })
"#;
        #[derive(Clone, Copy)]
        struct Case {
            name: &'static str,
            /// pwsh 自己的旗標（`-NonInteractive` = Telepy 的腳本）。/ pwsh's own switches (`-NonInteractive`: Telepy's scripts).
            host: &'static [&'static str],
            args: &'static [&'static str],
            key: &'static str,
            line: &'static str,
            /// 另一個啟動器的內容（`{key}` = 金鑰路徑）。/ Another launcher's text.
            other: &'static str,
            answer: &'static str,
            told: bool,
            line_goes: bool,
            key_goes: bool,
            says: &'static [&'static str],
        }
        const OURS: &str = "ssh-ed25519 AAAAC3TELEPY telepy-tunnel-7";
        let base = Case { name: "", host: &[], args: &["-Keys"], key: "telepy_tunnel_ed25519", line: OURS, other: "", answer: "TELEPY|left|noted", told: true, line_goes: true, key_goes: true, says: &[] };
        let kept = Case { line_goes: false, key_goes: false, ..base };
        let cases = [
            Case { name: "told to remove", says: &["Removed Telepy's login key from", "Deleted the key", "Telepy was told that the tunnel was removed here", "(https://telepy.example)"], ..base },
            Case { name: "run by Telepy's own script", host: &["-NonInteractive"], args: &[], told: false, says: &[], ..kept },
            // 管理工具也常用 -NonInteractive 跑腳本：明講了 -Keys 就是人的意思。/ Management tools start scripts with
            // -NonInteractive too: a -Keys that was said is a person's word.
            Case { name: "-NonInteractive with -Keys said", host: &["-NonInteractive"], says: &["Removed Telepy's login key from", "Deleted the key", "Telepy was told"], ..base },
            Case { name: "a person, no switch, no console", args: &[], says: &["Kept Telepy's login key in", "delete this line: ssh-ed25519 AAAAC3TELEPY telepy-tunnel-7", "Kept the key", "Telepy was told"], ..kept },
            Case { name: "told to keep", args: &["-KeepKeys"], says: &["Kept Telepy's login key in", "Kept the key", "Telepy was told"], ..kept },
            Case { name: "the same tunnel has another launcher", other: "$SshArgs = '-i \"{key}\" -p 2222 telepy-xa6r6xpj@gw.example'\n", says: &["it is the same tunnel, and the launcher ", "telepy-xa6r6xpj.ps1 still uses it"], ..kept },
            Case { name: "another server's launcher shares the key", other: "$SshArgs = '-i {key} -p 22 telepy-xa6r6xpj@other.example'\n", key_goes: false, says: &["Removed Telepy's login key from", "telepy-xa6r6xpj.ps1 still uses it"], ..base },
            Case { name: "the person's own key", key: "id_ed25519", key_goes: false, says: &["Removed Telepy's login key from", "Telepy did not make it"], ..base },
            Case { name: "a launcher with no record of the line", line: "", line_goes: false, says: &["has no record of which line it is", "Deleted the key"], ..base },
            Case { name: "Telepy still sees it connected", answer: "TELEPY|left|connected", says: &["Telepy still sees this tunnel connected"], ..base },
            Case { name: "no answer from Telepy", answer: "", says: &["Telepy could not be told"], ..base },
            // 只是開頭一樣的另一個檔、另一台主機，都不是它。/ Another file or host that merely starts the same is not it.
            Case { name: "a launcher with a key and a host that only start the same", other: "$SshArgs = '-i {key}_2 -p 22 telepy-xa6r6xpj@gw.example.net'\n", says: &["Removed Telepy's login key from", "Deleted the key"], ..base },
        ];
        for c in &cases {
            let dir = tempfile::tempdir().unwrap();
            let d = dir.path().canonicalize().unwrap();
            let ssh_dir = d.join("ssh");
            let bin = d.join("bin");
            std::fs::create_dir_all(&ssh_dir).unwrap();
            std::fs::create_dir_all(&bin).unwrap();
            for (name, body) in [("fake-ssh", format!("#!/bin/sh\nprintf '%s\\n' \"$*\" > '{}/ssh-args'\n[ ! -f '{}' ] || : > '{}/had-key'\nprintf '%s\\n' '{}'\n", d.display(), ssh_dir.join(c.key).display(), d.display(), c.answer)), ("schtasks.exe", "#!/bin/sh\nexit 1\n".to_string())] {
                std::fs::write(bin.join(name), body).unwrap();
                std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let key = ssh_dir.join(c.key);
            std::fs::write(&key, "private\n").unwrap();
            std::fs::write(ssh_dir.join(format!("{}.pub", c.key)), "public\n").unwrap();
            let auth = ssh_dir.join("authorized_keys");
            std::fs::write(&auth, BEFORE).unwrap();
            if !c.other.is_empty() {
                std::fs::write(ssh_dir.join("telepy-xa6r6xpj.ps1"), c.other.replace("{key}", &key.display().to_string())).unwrap();
            }
            std::fs::write(d.join("lib.ps1"), crate::api::join::INSTALL_LIB_PS).unwrap();
            std::fs::write(d.join("gen.ps1"), GEN).unwrap();
            let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
            let run = |host: &[&str], file: &std::path::Path, args: &[&str]| {
                std::process::Command::new(&pwsh).arg("-NoProfile").args(host).arg("-File").arg(file).args(args).env("HOME", &d).env("PATH", &path).stdin(std::process::Stdio::null()).output().unwrap()
            };
            let made = run(&[], &d.join("gen.ps1"), &["-Lib", d.join("lib.ps1").to_str().unwrap(), "-Dir", ssh_dir.to_str().unwrap(), "-Ssh", bin.join("fake-ssh").to_str().unwrap(), "-Line", c.line, "-KeyName", c.key]);
            let launcher = ssh_dir.join("telepy-k7m2q9xd.ps1");
            assert!(made.status.success() && launcher.is_file(), "{}: {}", c.name, String::from_utf8_lossy(&made.stderr));
            let text = std::fs::read_to_string(&launcher).unwrap();
            assert!(text.is_ascii() && text.contains("param([switch]$Uninstall, [switch]$Keys, [switch]$KeepKeys)"), "{}", c.name);
            let o = run(c.host, &launcher, &[&["-Uninstall"], c.args].concat());
            let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            let what = format!("{}: {out}", c.name);
            assert!(o.status.success() && !launcher.exists() && out.contains("Telepy tunnel k7m2q9xd removed."), "{what}");
            // 跟 Telepy 說的那一次：同一把金鑰、不開轉發、只說那個字，而且在金鑰還在的時候。Telepy 自己跑的不說。
            // The word to Telepy: the same key, no forward, only that word, said while the key was still there. Not
            // said when Telepy runs it.
            let said = std::fs::read_to_string(d.join("ssh-args")).unwrap_or_default();
            assert_eq!(!said.is_empty(), c.told, "{what}");
            if c.told {
                assert!(said.contains("-o BatchMode=yes") && said.contains(" -T telepy-k7m2q9xd@gw.example telepy-leave") && !said.contains("-NR") && !said.contains("-E "), "{said}: {what}");
                assert!(d.join("had-key").exists(), "Telepy is told before the key goes: {what}");
            } else {
                assert_eq!(out.trim(), "Telepy tunnel k7m2q9xd removed.", "run by Telepy it says what it always said");
            }
            assert_eq!(std::fs::read_to_string(&auth).unwrap(), if c.line_goes { AFTER } else { BEFORE }, "{what}");
            assert_eq!(key.exists(), !c.key_goes, "{what}");
            assert_eq!(ssh_dir.join(format!("{}.pub", c.key)).exists(), !c.key_goes, "{what}");
            for say in c.says {
                assert!(out.contains(say), "missing {say:?}: {what}");
            }
            // 從 SSH 登入裡跑（那條登入可能就是走這條通道）：只移除，先說清楚，其他都不做。/ Run from an SSH login
            // (which may come through this very tunnel): it only removes, says so first, and does nothing else.
            if c.name == "told to remove" {
                std::fs::write(&launcher, &text).unwrap();
                let _ = std::fs::remove_file(d.join("ssh-args"));
                std::fs::write(&key, "private\n").unwrap();
                std::fs::write(&auth, BEFORE).unwrap();
                // （測試用的 pwsh 只把 HOME 與 PATH 帶進去，所以那個環境變數在腳本裡設。）/ (The test's pwsh passes on
                // only HOME and PATH, so the variable is set inside a script.)
                let from_ssh = d.join("from-ssh.ps1");
                std::fs::write(&from_ssh, format!("$env:SSH_CONNECTION = '127.0.0.1 50000 127.0.0.1 22'\n& '{}' -Uninstall\n", launcher.display())).unwrap();
                let o = run(&[], &from_ssh, &[]);
                let out = String::from_utf8_lossy(&o.stdout).into_owned();
                assert!(o.status.success() && out.starts_with("Run from an SSH login") && out.trim_end().ends_with("Telepy tunnel k7m2q9xd removed.") && !launcher.exists(), "{out}");
                assert!(!d.join("ssh-args").exists() && key.exists() && std::fs::read_to_string(&auth).unwrap() == BEFORE, "nothing told, nothing taken: {out}");
                // 列不出這台在跑什麼（一般帳號問不到 WMI）：不知道還有沒有程式在用，所以兩樣都留、照實說，而且
                // 說了 -Keys 卻沒做到，結束碼是 1。/ What runs here cannot be listed (a plain account refused by
                // WMI): whether a program still uses the key is not known, so both stay, it says exactly that, and a
                // -Keys that was not carried out ends with 1.
                std::fs::write(&launcher, &text).unwrap();
                let unlisted = d.join("unlisted.ps1");
                std::fs::write(&unlisted, format!("function Get-CimInstance {{ throw 'Access denied' }}\n& '{}' -Uninstall -Keys\nexit $LASTEXITCODE\n", launcher.display())).unwrap();
                let o = run(&[], &unlisted, &[]);
                let out = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
                assert_eq!(o.status.code(), Some(1), "{out}");
                assert!(!launcher.exists() && out.contains("could not be listed, so whether a program still uses the key is not known") && out.contains("delete this line: ssh-ed25519 AAAAC3TELEPY telepy-tunnel-7"), "{out}");
                assert!(key.exists() && std::fs::read_to_string(&auth).unwrap() == BEFORE && d.join("ssh-args").exists(), "both kept, Telepy told: {out}");
            }
        }
    }

    /// 值是資料：base64 的 JSON，名稱裡的 ' 或 $ 不會變成程式碼；腳本是 ASCII，沒有 `$$`。
    /// The values are data (base64 JSON): a ' or $ in a name never becomes code; the script is ASCII without `$$`.
    #[test]
    fn the_values_travel_as_data_and_the_script_stays_ascii() {
        let s = install_script(&values());
        assert!(s.is_ascii() && !s.contains("$$"), "ASCII, no doubled dollar sign");
        assert!(!s.contains("O'Brien") && !s.contains("@DATA@"), "the name only inside the data");
        assert!(s.contains("function Write-TelepyLauncher") && s.contains("function Register-TelepyTask"), "the shared installer is in it");
        let u = undo_script("a3b4c5d6");
        assert!(u.contains("$id = 'a3b4c5d6'") && u.is_ascii());
    }

    /// 真的 pwsh 讀得懂兩個腳本（`PWSH=<pwsh>` 才跑）。/ A real pwsh parses both scripts (only with `PWSH=<pwsh>`).
    #[test]
    fn a_real_pwsh_parses_the_switch_scripts() {
        let Ok(pwsh) = std::env::var("PWSH") else { return };
        let dir = std::env::temp_dir().join(format!("telepy-win-switch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, text) in [("install.ps1", install_script(&values())), ("undo.ps1", undo_script("a3b4c5d6"))] {
            let f = dir.join(name);
            std::fs::write(&f, text).unwrap();
            let check = format!("$e = $null; [void][Management.Automation.Language.Parser]::ParseFile('{}', [ref]$null, [ref]$e); if ($e) {{ $e | ForEach-Object {{ $_.ToString() }}; exit 1 }}", f.display());
            let out = std::process::Command::new(&pwsh).args(["-NoProfile", "-Command", &check]).env("HOME", &dir).output().unwrap();
            assert!(out.status.success(), "{name}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        }
        // Quote-Arg（共用安裝程式）寫的，Split-WinArgs 讀回來一字不差。/ What Quote-Arg wrote, Split-WinArgs reads back exactly.
        let body = INSTALL_BODY.split("try {").next().unwrap_or_default();
        let probe = format!("{}\n{body}\n$in = @('-i', 'C:\\Lab Keys\\O''Brien\\id', '\\\\srv\\share\\k', 'a\"b', 'end\\', '', '-NR', '0:127.0.0.1:22')\n$back = @(Split-WinArgs (Join-Args $in))\nif (($back -join '|') -ceq ($in -join '|') -and $back.Count -eq $in.Count) {{ 'same' }} else {{ $back -join '|' }}\n", crate::api::join::INSTALL_LIB_PS);
        let f = dir.join("roundtrip.ps1");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&f, probe).unwrap();
        let out = std::process::Command::new(&pwsh).args(["-NoProfile", "-File"]).arg(&f).env("HOME", &dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "same", "{}", String::from_utf8_lossy(&out.stderr));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
