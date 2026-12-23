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
    # The child shares this console (no window of its own either way).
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

# Run-Native for ssh.exe, with what ssh says going to a file in $Dir (ssh's -E) and not to its stderr. In an SSH login
# without a terminal (ssh <pc> "<command>"), whatever the account, Windows' ssh.exe writes its first line into a stderr
# pipe and then waits for ever to hear that the write is done (stack: do_log, fileio_write, wait_for_any_event), so every
# call lasted its whole time limit (the Windows lab). A file has no such wait. Err: what a ProxyCommand said on stderr,
# then ssh's own lines. The file's name is new each time: after a timeout a ProxyCommand may still hold the last one.
function Run-Ssh([string]$Ssh, [string[]]$List, [int]$TimeoutSec, [string]$Dir) {
    $log = Join-Path $Dir ('ssh-' + [guid]::NewGuid().ToString('N') + '.log')
    $r = Run-Native $Ssh (@('-E', $log) + $List) $TimeoutSec
    $said = ''
    try { $said = [IO.File]::ReadAllText($log) } catch { }
    Remove-Item -LiteralPath $log -Force -ErrorAction SilentlyContinue
    # The callers show the last line: ssh's own, or that the time ran out (with what a ProxyCommand had said, on one line).
    $parts = if ($r.Code -eq -999) { @($said, ($r.Err -replace '\s*\r?\n\s*', ' ')) } else { @($r.Err, $said) }
    $r.Err = (@($parts | ForEach-Object { ([string]$_).Trim() } | Where-Object { $_ }) -join "`n")
    return $r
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

# ssh.exe's arguments for the one login that tells Telepy the tunnel was removed on this machine (the launcher's
# -Uninstall): the same key, pinned gateway, login and carrier as Get-TelepySshArgs, with no forward and no log file,
# and the one word a tunnel's key may run on the gateway as the command.
function Get-TelepyLeaveArgs([hashtable]$v) {
    $login = $v.Login
    if (-not $login) { $login = "$($v.GwUser)-$($v.Id)" }
    $proxy = @()
    if ($v.ProxyCommand) { $proxy = @('-o', "ProxyCommand=$($v.ProxyCommand)") }
    Join-Args (@('-F', 'none') + $proxy + @('-i', $v.Key, '-o', 'IdentitiesOnly=yes', '-o', 'BatchMode=yes', '-o', 'ConnectTimeout=15',
        '-o', 'StrictHostKeyChecking=yes', '-o', "UserKnownHostsFile=$(Ssh-Path $v.KnownHosts)", '-o', "HostKeyAlias=$($v.Alias)",
        '-p', $v.GwPort, '-T', "$login@$($v.GwHost)", 'telepy-leave'))
}

# The launcher ~\.ssh\telepy-<id>.ps1: keeps the reverse tunnel up (ssh.exe, started again 10 s after it ends), owns the
# install through telepy-<id>.pid, and removes it with -Uninstall. $v: Id, Dir, Kind (task | runkey), TunnelName,
# TelepyUrl, Ssh, SshArgs, UsesCarrier, CarrierUa, By; and, for what -Uninstall does when a person runs it, LeaveArgs
# (Get-TelepyLeaveArgs), GwHost, Key, AuthFile and AuthLine (the keys file sshd reads for the account and Telepy's line
# in it). Any of those five may be missing: that part is then left out.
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
# Run by a person, -Uninstall also tells Telepy that the tunnel was removed here and asks about the two things that
# stay: the tunnel's key and Telepy's line in the authorized keys file (-Keys removes both without asking, -KeepKeys
# keeps both).
# telepy-service: $kind
param([switch]`$Uninstall, [switch]`$Keys, [switch]`$KeepKeys)
`$Self = `$PSCommandPath
`$Ssh = '$($v.Ssh -replace "'", "''")'
`$SshArgs = '$($v.SshArgs -replace "'", "''")'
`$PidFile = '$((Join-Path $v.Dir "telepy-$installId.pid") -replace "'", "''")'
`$Log = '$((Join-Path $v.Dir "telepy-$installId.log") -replace "'", "''")'
`$Task = '$taskName'
`$RunName = '$runName'
`$Carrier = '$($carrierExe -replace "'", "''")'
`$UsesCarrier = [bool]$(if ($v.UsesCarrier) { 1 } else { 0 })
`$LeaveArgs = '$(([string]$v.LeaveArgs) -replace "'", "''")'
`$GwHost = '$(([string]$v.GwHost) -replace "'", "''")'
`$Key = '$(([string]$v.Key) -replace "'", "''")'
`$AuthFile = '$(([string]$v.AuthFile) -replace "'", "''")'
`$AuthLine = '$(([string]$v.AuthLine) -replace "'", "''")'
`$TelepyUrl = '$(([string]$v.TelepyUrl) -replace "'", "''")'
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
    # Telepy's own scripts run this with -NonInteractive (a switch of the way in, a rejoin, a delete): it then only
    # removes, as it always did. Run by a person, it also tells Telepy and asks about the two keys that stay.
    # -Keys or -KeepKeys is a person's own word, whatever started this.
    `$byTelepy = [bool]([Environment]::GetCommandLineArgs() | Where-Object { `$_ -eq '-NonInteractive' }) -and -not `$Keys -and -not `$KeepKeys
    # In an SSH login the tunnel being stopped may be what carries that very login, and Windows ends a login's
    # programs with it: nothing after the stop is sure to run. So from there this also only removes, and says so
    # before anything is stopped.
    `$overSsh = (-not `$byTelepy) -and [bool]`$env:SSH_CONNECTION
    if (`$overSsh) {
        Write-Host "Run from an SSH login, which may itself come through this tunnel: the tunnel is only removed. Telepy is not told and the two keys stay; run this at the PC itself to be asked about them, or delete the tunnel in Telepy, which cleans this PC first."
        `$byTelepy = `$true
    }
    `$told = ''
    if (-not `$byTelepy -and `$LeaveArgs) {
        # The tunnel's ssh is stopped: one more login with the tunnel's key says that the tunnel was removed here.
        # Telepy only notes it on the tunnel and deletes nothing; no answer within 25 s changes nothing here.
        try {
            `$psi = New-Object System.Diagnostics.ProcessStartInfo `$Ssh, `$LeaveArgs
            `$psi.UseShellExecute = `$false
            `$psi.RedirectStandardInput = `$true
            `$psi.RedirectStandardOutput = `$true
            `$psi.RedirectStandardError = `$true
            `$lp = [System.Diagnostics.Process]::Start(`$psi)
            `$lp.StandardInput.Close()
            `$lo = `$lp.StandardOutput.ReadToEndAsync()
            `$le = `$lp.StandardError.ReadToEndAsync()
            if (`$lp.WaitForExit(25000)) {
                if (`$lo.Wait(2000) -and `$lo.Result -match '(?m)^TELEPY\|left\|([a-z]+)') { `$told = `$Matches[1] }
            } else { try { `$lp.Kill(); [void]`$lp.WaitForExit(5000) } catch { } }
        } catch { }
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
    `$leftUndone = `$false
    if (-not `$byTelepy) {
        `$utf8 = New-Object Text.UTF8Encoding `$false
        `$atConsole = `$false
        try { `$atConsole = [Environment]::UserInteractive -and -not [Console]::IsInputRedirected } catch { }
        # Is this one to be decided now (told to remove, or a person is there to ask)? Else it is kept without a look.
        `$decides = `$Keys -or (-not `$KeepKeys -and `$atConsole)
        function Agree([string]`$question) {
            if (`$Keys) { return `$true }
            if (`$KeepKeys -or -not `$atConsole) { return `$false }
            return ((Read-Host "`$question [y/N]") -match '^(y|yes)`$')
        }
        function Flat([string]`$text) { ((`$text -replace '\\', '/') -replace '/+', '/') }
        # Who else here uses the tunnel's key: another launcher of Telepy's in this folder, or a running ssh. One that
        # also dials this gateway is this very tunnel installed twice, which needs Telepy's login key too. When what
        # is running cannot be listed, nothing is known: both stay, and that is said as it is.
        function Others {
            `$found = @{ Key = ''; Line = ''; Unknown = `$false }
            if (-not `$Key) { return `$found }
            # The path and the gateway as whole words: another file or host that merely starts the same is not it.
            `$isKey = [regex]::Escape((Flat `$Key)) + '(?![A-Za-z0-9_.-])'
            `$isGateway = '@' + [regex]::Escape(`$GwHost) + '(?![A-Za-z0-9.-])'
            `$texts = New-Object System.Collections.ArrayList
            Get-ChildItem -LiteralPath (Split-Path -Parent `$Self) -Filter 'telepy-*.ps1' -ErrorAction SilentlyContinue | Where-Object { `$_.FullName -ne `$Self } | ForEach-Object {
                try { [void]`$texts.Add(@("the launcher `$(`$_.FullName)", [IO.File]::ReadAllText(`$_.FullName))) } catch { }
            }
            try {
                if (Get-Command Get-CimInstance -ErrorAction SilentlyContinue) {
                    Get-CimInstance Win32_Process -Filter "Name='ssh.exe'" -ErrorAction Stop | ForEach-Object { if (`$_.CommandLine) { [void]`$texts.Add(@("the running process `$(`$_.ProcessId)", [string]`$_.CommandLine)) } }
                } else {
                    Get-Process -ErrorAction Stop | ForEach-Object { if (`$_.CommandLine) { [void]`$texts.Add(@("the running process `$(`$_.Id)", [string]`$_.CommandLine)) } }
                }
            } catch { `$found.Unknown = `$true }
            foreach (`$t in `$texts) {
                `$text = Flat `$t[1]
                if (-not [regex]::IsMatch(`$text, `$isKey, 'IgnoreCase')) { continue }
                if (-not `$found.Key) { `$found.Key = "`$(`$t[0]) still uses it" }
                if (-not `$found.Line -and `$GwHost -and [regex]::IsMatch(`$text, `$isGateway, 'IgnoreCase')) { `$found.Line = "`$(`$t[0]) still uses it" }
            }
            return `$found
        }
        `$unlisted = 'what is running on this PC could not be listed, so whether a program still uses the key is not known'
        # A line's key is the first key type on it and the word after (options may come before, a comment after).
        function Key-Of([string]`$line) {
            `$w = @(`$line.Trim() -split '\s+')
            if (`$w.Count -lt 2 -or `$w[0].StartsWith('#')) { return '' }
            for (`$i = 0; `$i -lt `$w.Count - 1; `$i++) { if (`$w[`$i] -match '^(ssh-|ecdsa-|sk-)') { return "`$(`$w[`$i]) `$(`$w[`$i + 1])" } }
            return ''
        }
        # --- Telepy's login key in the keys file sshd reads for this account ---
        `$mine = ''
        if (`$AuthLine) { `$mine = Key-Of `$AuthLine }
        if (-not `$mine -or -not `$AuthFile) {
            Write-Host "Telepy's login key in the authorized keys file was kept: this install has no record of which line it is. Remove it yourself if you no longer need it."
        } elseif (Test-Path -LiteralPath `$AuthFile) {
            `$before = `$null
            try { `$before = [IO.File]::ReadAllText(`$AuthFile) } catch { }
            if (`$null -eq `$before) {
                if (`$Keys) { `$leftUndone = `$true }
                Write-Host "Telepy's login key may still be in `$AuthFile, which this window may not read (administrators' keys need PowerShell opened with 'Run as administrator'). The line to remove there: `$AuthLine"
            } else {
                # Each line with its own ending, so every other byte of the file stays as it was.
                `$lines = @(`$before -split '(?<=\n)')
                `$kept = @(`$lines | Where-Object { (Key-Of `$_) -ne `$mine })
                if (`$kept.Count -ne `$lines.Count) {
                    `$why = ''
                    `$settled = `$false
                    if (`$decides) {
                        `$o = Others
                        `$why = `$o.Line
                        if (-not `$why -and `$o.Unknown) { `$why = `$unlisted; if (`$Keys) { `$leftUndone = `$true } }
                        if (-not `$why -and (Agree "Telepy's login key is still in `${AuthFile}: with it this Telepy server can log in to this account. Remove it?")) {
                            # Asking took time: look again before the file is touched.
                            `$o = Others
                            `$why = `$o.Line
                            if (-not `$why -and `$o.Unknown) { `$why = `$unlisted; `$leftUndone = `$true }
                            if (-not `$why) {
                                `$settled = `$true
                                `$after = -join `$kept
                                `$now = `$null
                                try {
                                    # Written in place: the file keeps its permissions, which sshd checks.
                                    [IO.File]::WriteAllText(`$AuthFile, `$after, `$utf8)
                                } catch { }
                                try { `$now = [IO.File]::ReadAllText(`$AuthFile) } catch { }
                                if (`$now -ceq `$after) { Write-Host "Removed Telepy's login key from `$AuthFile." } else {
                                    `$leftUndone = `$true
                                    # Not written at all (a read-only file, an administrators' file from a plain window)?
                                    if (`$now -cne `$before) {
                                        try { [IO.File]::WriteAllText(`$AuthFile, `$before, `$utf8); `$now = [IO.File]::ReadAllText(`$AuthFile) } catch { }
                                    }
                                    if (`$now -ceq `$before) { Write-Host "Could not change `$AuthFile (administrators' keys need PowerShell opened with 'Run as administrator'). Remove this line yourself: `$AuthLine" } else {
                                        `$copy = Join-Path (Split-Path -Parent `$Self) 'telepy-$($installId).authorized.old'
                                        try { [IO.File]::WriteAllText(`$copy, `$before, `$utf8) } catch { }
                                        Write-Host "`$AuthFile could not be rewritten and is not what it was: its text from before is in `$copy. Put it back, then remove this line yourself: `$AuthLine"
                                    }
                                }
                            }
                        }
                    }
                    if (-not `$settled) {
                        if (`$why -eq `$unlisted) { Write-Host "Kept Telepy's login key in `${AuthFile}: `$why. To remove it, delete this line: `$AuthLine" }
                        elseif (`$why) { Write-Host "Kept Telepy's login key in `${AuthFile}: it is the same tunnel, and `$why." }
                        else { Write-Host "Kept Telepy's login key in `$AuthFile. To remove it later, delete this line: `$AuthLine" }
                    }
                }
            }
        }
        # --- the tunnel's own key ---
        if (`$Key -and (Test-Path -LiteralPath `$Key)) {
            # The join names the key it makes telepy_tunnel_<kind>; any other key was the person's before Telepy came.
            if ((Split-Path -Leaf `$Key) -notlike 'telepy_tunnel_*') { Write-Host "Kept the key `${Key}: Telepy did not make it." } else {
                `$why = ''
                `$deleted = `$false
                if (`$decides) {
                    `$o = Others
                    `$why = `$o.Key
                    if (-not `$why -and `$o.Unknown) { `$why = `$unlisted; if (`$Keys) { `$leftUndone = `$true } }
                    if (-not `$why -and (Agree "The tunnel's own key `$Key is still here. With it, joining again brings back the same tunnel; without it a join makes a new one. Delete it?")) {
                        `$o = Others
                        `$why = `$o.Key
                        if (-not `$why -and `$o.Unknown) { `$why = `$unlisted; `$leftUndone = `$true }
                        if (-not `$why) {
                            Remove-Item -LiteralPath `$Key -Force -ErrorAction SilentlyContinue
                            Remove-Item -LiteralPath "`$Key.pub" -Force -ErrorAction SilentlyContinue
                            if (Test-Path -LiteralPath `$Key) { `$leftUndone = `$true; Write-Host "Could not delete the key `$Key." } else { Write-Host "Deleted the key `$Key." }
                            `$deleted = `$true
                        }
                    }
                }
                if (-not `$deleted) {
                    if (`$why) { Write-Host "Kept the key `${Key}: `$why." }
                    else { Write-Host "Kept the key `${Key}: joining again with it brings back the same tunnel. Delete it and `$Key.pub when you no longer need them." }
                }
            }
        }
        `$where = ''
        if (`$TelepyUrl) { `$where = " (`$TelepyUrl)" }
        if (`$told -eq 'noted' -or `$told -eq 'known') { Write-Host "Telepy was told that the tunnel was removed here. It stays in its list, marked so, until you delete it there or it connects again`$where." }
        elseif (`$told -eq 'connected') { Write-Host "Telepy still sees this tunnel connected (is its service still running here, or another copy of it somewhere?), so it was not marked as removed there`$where." }
        elseif (`$told -eq 'other') { Write-Host "This was not the install Telepy has on record for the tunnel, so it was not marked as removed there`$where." }
        else { Write-Host "Telepy could not be told. If the tunnel is still listed there, it shows as offline: delete it there too if it is not coming back`$where." }
    }
    Remove-Item -LiteralPath `$MyInvocation.MyCommand.Path -Force -ErrorAction SilentlyContinue
    Write-Host 'Telepy tunnel $installId removed.'
    if (`$leftUndone) { exit 1 }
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
