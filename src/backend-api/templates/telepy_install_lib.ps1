# --- Telepy's Windows installer: the one place a Windows install's launcher and start are written ---------------------
# Inserted whole into the one-command join (join_install.ps1) and into the script that switches an installed device's
# way in (device_install::windows_switch_script), so both write the same launcher, the same task and the same carrier
# file. ASCII only (Windows PowerShell 5.1 reads a download without a charset as Latin-1), and no doubled dollar sign.

# Native programs get one argument string, quoted by the rules Windows programs parse with (CommandLineToArgvW). Never
# PowerShell's own argument passing: 5.1 drops empty arguments (ssh-keygen -N "") and mangles embedded quotes, and 7.3+
# passes them differently again.
function Quote-Arg([string]$Value) {
    if ($Value -ne '' -and $Value -notmatch '[\s"]') { return $Value }
    $out = '"'
    $slashes = 0
    foreach ($c in $Value.ToCharArray()) {
        if ($c -eq '\') { $slashes++; continue }
        if ($c -eq '"') { $out += ('\' * ($slashes * 2 + 1)) + '"' } else { $out += ('\' * $slashes) + $c }
        $slashes = 0
    }
    return $out + ('\' * ($slashes * 2)) + '"'
}
function Join-Args([string[]]$List) { ($List | ForEach-Object { Quote-Arg $_ }) -join ' ' }
# A path as the value of an ssh -o option: ssh splits option values at spaces unless they are quoted, and reads / like \.
function Ssh-Path([string]$Path) { '"' + ($Path -replace '\\', '/') + '"' }
# Run and capture: @{ Code; Out; Err }. stdin is empty, so nothing ever waits for a typed answer.
function Run-Native([string]$Exe, [string[]]$List, [int]$TimeoutSec = 60) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    $psi.Arguments = Join-Args $List
    $psi.UseShellExecute = $false
    # The child shares this console (no window of its own either way). With none at all, Windows' ssh.exe sat until
    # the timeout when run by a standard account over SSH (the Windows lab).
    $psi.CreateNoWindow = $false
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    $p.StandardInput.Close()
    $outTask = $p.StandardOutput.ReadToEndAsync()
    $errTask = $p.StandardError.ReadToEndAsync()
    if (-not $p.WaitForExit($TimeoutSec * 1000)) {
        try { $p.Kill() } catch { }
        $p.WaitForExit(5000) | Out-Null
        $said = ''
        if ($errTask.Wait(2000)) { $said = $errTask.Result.Trim() }
        return @{ Code = -999; Out = ''; Err = "timed out after ${TimeoutSec}s $said" }
    }
    $p.WaitForExit()
    return @{ Code = $p.ExitCode; Out = $outTask.Result; Err = $errTask.Result }
}

# Put the carrier at $Dest. Windows renames a running program (a rejoin's tunnel still using the old one) but will not
# delete or overwrite it: the new one is staged next to it first, the old one renamed in the same folder (a rename,
# never a copy to another drive), the new one put in place - the old one back if that fails - and old copies deleted
# once nothing runs them.
function Install-Carrier([string]$From, [string]$Dest) {
    $dir = Split-Path -Parent $Dest
    $stem = [IO.Path]::GetFileNameWithoutExtension($Dest)
    $new = Join-Path $dir "$stem.new.exe"
    Copy-Item -LiteralPath $From -Destination $new -Force -ErrorAction Stop
    $old = $null
    if (Test-Path -LiteralPath $Dest) {
        $old = Join-Path $dir ("$stem.old-" + [guid]::NewGuid().ToString('N').Substring(0, 8) + '.exe')
        Rename-Item -LiteralPath $Dest -NewName (Split-Path -Leaf $old) -ErrorAction Stop
    }
    try { Rename-Item -LiteralPath $new -NewName (Split-Path -Leaf $Dest) -ErrorAction Stop } catch {
        if ($old) { Rename-Item -LiteralPath $old -NewName (Split-Path -Leaf $Dest) -ErrorAction SilentlyContinue }
        throw
    }
    Get-ChildItem -LiteralPath $dir -Filter "$stem.old-*.exe" -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
}

# ssh's ProxyCommand for the carrier at $Exe. Windows' ssh runs it without a shell: forward slashes, % doubled (ssh
# expands %-tokens there), quoted when the path has a space. $Tcp = 'host:port' for the automatic way (the carrier tries
# the SSH port first), empty for the web port only.
function Get-ProxyCommand([string]$Exe, [string]$WsUrl, [string]$Tcp) {
    $p = ($Exe -replace '\\', '/') -replace '%', '%%'
    if ($p -match ' ') { $p = '"' + $p + '"' }
    $a = $p
    if ($Tcp) { $a += " --tcp $Tcp" }
    return "$a $($WsUrl -replace '%', '%%')"
}

# ssh.exe's arguments for an install: the key, the pinned gateway, the forward to this machine's sshd, the login that
# carries the install id (Login when the caller has one: the join adds its LOGIN_TAG), and the carrier as the
# ProxyCommand when there is one.
function Get-TelepySshArgs([hashtable]$v) {
    $login = $v.Login
    if (-not $login) { $login = "$($v.GwUser)-$($v.Id)" }
    $proxy = @()
    if ($v.ProxyCommand) { $proxy = @('-o', "ProxyCommand=$($v.ProxyCommand)") }
    Join-Args (@('-F', 'none') + $proxy + @('-i', $v.Key, '-o', 'IdentitiesOnly=yes', '-o', 'BatchMode=yes', '-o', 'ExitOnForwardFailure=yes', '-o', 'ServerAliveInterval=30',
        '-o', 'ServerAliveCountMax=3', '-o', 'StrictHostKeyChecking=yes', '-o', "UserKnownHostsFile=$(Ssh-Path $v.KnownHosts)", '-o', "HostKeyAlias=$($v.Alias)",
        '-E', (Join-Path $v.Dir "telepy-$($v.Id).log"), '-p', $v.GwPort, '-NR', "0:127.0.0.1:$($v.LocalPort)", "$login@$($v.GwHost)"))
}

# The launcher ~\.ssh\telepy-<id>.ps1: keeps the reverse tunnel up (ssh.exe, started again 10 s after it ends), owns the
# install through telepy-<id>.pid, and removes it with -Uninstall. $v: Id, Dir, Kind (task | runkey), TunnelName,
# TelepyUrl, Ssh, SshArgs, UsesCarrier, CarrierUa, By.
function Write-TelepyLauncher([hashtable]$v) {
    $installId = $v.Id
    $launcher = Join-Path $v.Dir "telepy-$installId.ps1"
    $carrierExe = Join-Path $v.Dir "telepy-$installId-ws.exe"
    $taskName = "\Telepy\telepy-$installId"
    $runName = "Telepy tunnel $installId"
    $kind = $v.Kind
    $text = @"
# Telepy tunnel $installId ('$($v.TunnelName)' on $($v.TelepyUrl)), written by $($v.By).
# Keeps the reverse tunnel up: ssh.exe to Telepy's gateway, started again 10 s after it ends.
# Remove it: delete the tunnel in Telepy, or run
#   powershell -NoProfile -ExecutionPolicy Bypass -File "$launcher" -Uninstall
# (the key and its line in the authorized keys file stay, like on Linux).
# telepy-service: $kind
param([switch]`$Uninstall)
`$Self = `$PSCommandPath
`$Ssh = '$($v.Ssh -replace "'", "''")'
`$SshArgs = '$($v.SshArgs -replace "'", "''")'
`$PidFile = '$((Join-Path $v.Dir "telepy-$installId.pid") -replace "'", "''")'
`$Log = '$((Join-Path $v.Dir "telepy-$installId.log") -replace "'", "''")'
`$Task = '$taskName'
`$RunName = '$runName'
`$Carrier = '$($carrierExe -replace "'", "''")'
`$UsesCarrier = [bool]$(if ($v.UsesCarrier) { 1 } else { 0 })
$(if ($v.UsesCarrier -and $v.CarrierUa) { "`$env:TELEPY_USER_AGENT = '$($v.CarrierUa)'" })
# Old carriers an update or a rejoin renamed while they ran: deleted once free. If the carrier itself is missing (a swap
# cut short), the newest old copy is put back first instead.
function Tidy-Carrier {
    # Being deleted (the launcher's own file is gone), or no carrier in use: never put one back.
    `$restore = `$UsesCarrier -and (Test-Path -LiteralPath `$Self)
    `$olds = @(Get-ChildItem -LiteralPath (Split-Path -Parent `$Carrier) -Filter "`$([IO.Path]::GetFileNameWithoutExtension(`$Carrier)).old-*.exe" -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending)
    if (`$restore -and `$olds.Count -gt 0 -and -not (Test-Path -LiteralPath `$Carrier)) {
        Rename-Item -LiteralPath `$olds[0].FullName -NewName (Split-Path -Leaf `$Carrier) -ErrorAction SilentlyContinue
        `$olds = @(`$olds | Select-Object -Skip 1)
    }
    `$olds | Remove-Item -Force -ErrorAction SilentlyContinue
}
function Read-Pids { try { @(([IO.File]::ReadAllText(`$PidFile)).Trim() -split '\s+') } catch { @() } }
function Stop-Recorded([string]`$Id, [string]`$Ticks) {
    try { `$p = Get-Process -Id ([int]`$Id) -ErrorAction Stop; if (`$p.StartTime.Ticks -eq [long]`$Ticks) { Stop-Process -Id `$p.Id -Force -ErrorAction Stop } } catch { }
}
if (`$Uninstall) {
    `$old = Read-Pids
    Remove-Item -LiteralPath `$PidFile -Force -ErrorAction SilentlyContinue
    if (`$old.Count -ge 4) { Stop-Recorded `$old[2] `$old[3] }
    if (`$old.Count -ge 2) { Stop-Recorded `$old[0] `$old[1] }
    Remove-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name `$RunName -ErrorAction SilentlyContinue
    & schtasks.exe /Query /TN `$Task 2>`$null | Out-Null
    if (`$LASTEXITCODE -eq 0) {
        & schtasks.exe /Delete /TN `$Task /F 2>`$null | Out-Null
        if (`$LASTEXITCODE -ne 0) { Write-Host "the task `$Task starts at boot and only an administrator can remove it: schtasks /Delete /TN `$Task /F (as administrator)" }
    }
    Remove-Item -LiteralPath `$Log -Force -ErrorAction SilentlyContinue
    # A known_hosts of the install's own (a switch writes one; the join uses the shared telepy_known_hosts).
    Remove-Item -LiteralPath (Join-Path (Split-Path -Parent `$Carrier) 'telepy-$installId.known_hosts') -Force -ErrorAction SilentlyContinue
    # The carrier and any old copies of it: deleted once the ssh using them has ended (up to 5 s).
    `$stem = [IO.Path]::GetFileNameWithoutExtension(`$Carrier)
    `$copies = { @(Get-ChildItem -LiteralPath (Split-Path -Parent `$Carrier) -ErrorAction SilentlyContinue | Where-Object { `$_.Name -eq "`$stem.exe" -or `$_.Name -like "`$stem.old-*.exe" -or `$_.Name -eq "`$stem.new.exe" }) }
    for (`$i = 0; `$i -lt 10; `$i++) {
        `$left = & `$copies
        if (-not `$left) { break }
        `$left | Remove-Item -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 500
    }
    `$left = & `$copies
    if (`$left) {
        # Still in use: Windows deletes them at the next sign-in (RunOnce runs once and removes its own value).
        # One wildcard for the carrier and its copies (a RunOnce command may be 260 characters at most).
        `$del = 'cmd.exe /c del /f /q "' + (Join-Path (Split-Path -Parent `$Carrier) "`$stem*.exe") + '"'
        `$ro = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\RunOnce'
        if (-not (Test-Path -LiteralPath `$ro)) { New-Item -Path `$ro -Force | Out-Null }
        Set-ItemProperty -LiteralPath `$ro -Name "Telepy cleanup $installId" -Value `$del -ErrorAction SilentlyContinue
        Write-Host "still in use; Windows deletes it at the next sign-in: `$Carrier"
    }
    Remove-Item -LiteralPath `$MyInvocation.MyCommand.Path -Force -ErrorAction SilentlyContinue
    Write-Host 'Telepy tunnel $installId removed.'
    return
}
# One launcher at a time: the one named in the pid file. A newer one (a rejoin) takes it over; this one then stops its
# ssh and ends. An ssh left from a launcher that was killed is stopped here.
`$me = Get-Process -Id `$PID
`$old = Read-Pids
if (`$old.Count -ge 4) { Stop-Recorded `$old[2] `$old[3] }
if (`$old.Count -ge 2 -and `$old[0] -ne "`$PID") { Stop-Recorded `$old[0] `$old[1] }
[IO.File]::WriteAllText(`$PidFile, "`$PID `$(`$me.StartTime.Ticks) 0 0", [Text.Encoding]::ASCII)
while (`$true) {
    Remove-Item -LiteralPath `$Log -Force -ErrorAction SilentlyContinue
    Tidy-Carrier
    `$psi = New-Object System.Diagnostics.ProcessStartInfo `$Ssh, `$SshArgs
    `$psi.UseShellExecute = `$false
    `$psi.CreateNoWindow = `$false
    try { `$p = [System.Diagnostics.Process]::Start(`$psi) } catch { `$p = `$null }
    if (`$p) {
        [IO.File]::WriteAllText(`$PidFile, "`$PID `$(`$me.StartTime.Ticks) `$(`$p.Id) `$(`$p.StartTime.Ticks)", [Text.Encoding]::ASCII)
        while (-not `$p.HasExited) {
            Start-Sleep -Seconds 5
            Tidy-Carrier
            `$now = Read-Pids
            if (`$now.Count -lt 1 -or `$now[0] -ne "`$PID") { try { `$p.Kill() } catch { }; return }
        }
    }
    Start-Sleep -Seconds 10
    `$now = Read-Pids
    if (`$now.Count -lt 1 -or `$now[0] -ne "`$PID") { return }
}
"@
    [IO.File]::WriteAllText($launcher, $text, [Text.Encoding]::ASCII)
    return $launcher
}

# The command line that starts the launcher (the task's action, or the Run value).
function Get-TelepyLaunch([string]$Launcher) {
    "-NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$Launcher`""
}

# A task that starts at boot and runs as this account without storing its password (S4U): \Telepy\telepy-<id>.
# @{ Code; Err } of schtasks /Create.
function Register-TelepyTask([string]$Id, [string]$TunnelName, [string]$Launcher, [string]$TmpDir) {
    $ps = Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
    $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    $esc = [Security.SecurityElement]::Escape((Get-TelepyLaunch $Launcher))
    $xml = @"
<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Telepy reverse tunnel $Id ($([Security.SecurityElement]::Escape($TunnelName)))</Description></RegistrationInfo>
  <Triggers><BootTrigger><Enabled>true</Enabled><Delay>PT30S</Delay></BootTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>$sid</UserId><LogonType>S4U</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
    <RestartOnFailure><Interval>PT1M</Interval><Count>255</Count></RestartOnFailure>
  </Settings>
  <Actions Context="Author"><Exec><Command>$ps</Command><Arguments>$esc</Arguments></Exec></Actions>
</Task>
"@
    $xmlFile = Join-Path $TmpDir "telepy-$Id-task.xml"
    [IO.File]::WriteAllText($xmlFile, $xml, [Text.Encoding]::Unicode)
    $r = Run-Native "$env:WINDIR\System32\schtasks.exe" @('/Create', '/TN', "\Telepy\telepy-$Id", '/XML', $xmlFile, '/F')
    Remove-Item -LiteralPath $xmlFile -Force -ErrorAction SilentlyContinue
    return @{ Code = $r.Code; Err = ($r.Err + $r.Out).Trim() }
}
