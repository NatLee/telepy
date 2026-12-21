# Telepy: join this Windows machine as a device with one command (Windows PowerShell 5.1 or PowerShell 7).
#
#   powershell -NoProfile -ExecutionPolicy Bypass -Command "[Net.ServicePointManager]::SecurityProtocol=[Net.ServicePointManager]::SecurityProtocol -bor 3072; & ([scriptblock]::Create((irm -UseBasicParsing '${server_url}/api/join/install.ps1'))) -Token TOKEN"
#
# Paste it into PowerShell or cmd. Like sudo on Linux, the window decides the level:
#   - a window opened with "Run as administrator": the tunnel starts at boot (a scheduled task that runs as you);
#   - a normal window: the tunnel starts when you sign in (your Run key) and runs while you are signed in.
# An administrator's keys live in a file only an elevated PowerShell may change, so for an administrator's account the
# join asks Windows for permission (UAC) before it uses the token and goes on in an elevated window.
# The command starts a PowerShell of its own, so the script may end it with an exit code (never run this text with
# `. ` or Invoke-Expression in your own window: a failure would close it).
#
# What it does, in order (every step prints what it found):
#   1. looks at what this machine has: Windows' own OpenSSH client (ssh.exe, ssh-keygen.exe) and OpenSSH Server
#   2. when something is missing, says what, why and the exact commands, and asks before running them (-Yes: no
#      question; no terminal to ask: it stops and prints them). Installing needs an administrator: Windows asks (UAC)
#   3. reads this machine's SSH host keys and checks each with a strict handshake
#   4. checks that Telepy's gateway answers and pins its host keys - all before the token is used. Unless the command
#      asks for the SSH port only, it also fetches telepy-carrier (checksum checked) for the web port: automatic = the
#      SSH port first, else the web port, on every connection (ssh's ProxyCommand, ~\.ssh\telepy-<id>-ws.exe)
#   5. creates the tunnel key (~\.ssh\telepy_tunnel_ed25519) if there is none, and registers it with the token
#   6. adds Telepy's service key where Windows' sshd reads this account's keys: an administrator's go to
#      %ProgramData%\ssh\administrators_authorized_keys (Windows asks for permission when the window is not elevated)
#   7. writes the tunnel's launcher (~\.ssh\telepy-<id>.ps1, a loop around ssh.exe) and starts it (task or Run key)
#   8. waits until Telepy has logged in through the tunnel once
#
# Everything it installs is named after a random install id that Telepy records on the tunnel (telepy-<id>): Telepy
# finds and removes it when the tunnel is deleted. By hand: powershell -ExecutionPolicy Bypass -File ~\.ssh\telepy-<id>.ps1 -Uninstall
# (the key and its authorized_keys line stay, like on Linux).
#
# Options:
#   -Token TOKEN   join token from Telepy (required unless -Check; single use, expires after 30 minutes)
#   -Check         preflight only: what this machine has, its SSH server, the gateway; uses no token, installs nothing
#   -Yes           install what is missing (OpenSSH) without asking
#   -Name NAME     tunnel name (default: the name set in Telepy, else this machine's name)
#   -SshPort PORT  port of this machine's SSH server (default: sshd_config's Port, else 22)
#
# This file is ASCII on purpose: Windows PowerShell 5.1 reads a download without a charset as Latin-1.
param(
    [string]$Token = '',
    [switch]$Check,
    [switch]$Yes,
    [string]$Name = '',
    [int]$SshPort = 0,
    [switch]$Help,
    # Set when an administrator's normal window started this one elevated (the join goes on here), with the SID of
    # the account it was started from: a UAC prompt that asks for credentials may run it as another administrator.
    [switch]$Relaunched,
    [string]$ForSid = ''
)

$TelepyUrl = '${server_url}'
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Say([string]$Text) { Write-Host $Text }
function Step([string]$Text) { Write-Host ''; Write-Host "==> $Text" }
function Note([string]$Text) { Write-Host "    $Text" }
function Warn([string]$Text) { Write-Host "warning: $Text" -ForegroundColor Yellow }
# A stop with a reason: thrown, printed once by the outer handler (no `exit` deep inside).
function Die([string]$Text) { throw [System.InvalidOperationException]::new("TELEPY-STOP $Text") }

# --- running programs ------------------------------------------------------------------------------------------------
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

# --- HTTP: Telepy's device answers are KEY=value lines; ?soft=1 = always 200 with STATUS=<code> first ----------------
$script:Body = ''
function Http([string]$Method, [string]$Path, [string]$Json = '') {
    $sep = '?'
    if ($Path.Contains('?')) { $sep = '&' }
    $uri = $TelepyUrl + $Path + $sep + 'soft=1'
    $p = @{ Uri = $uri; Method = $Method; UseBasicParsing = $true; TimeoutSec = 60 }
    if ($Json) { $p.Body = [Text.Encoding]::UTF8.GetBytes($Json); $p.ContentType = 'application/json' }
    try { $r = Invoke-WebRequest @p } catch { Die "cannot reach Telepy at $TelepyUrl ($($_.Exception.Message)). Check this machine's internet access and proxy." }
    $text = [string]$r.Content
    if ($r.Content -is [byte[]]) { $text = [Text.Encoding]::UTF8.GetString($r.Content) }
    $script:Body = $text
    $status = Value 'STATUS'
    if (-not $status) { return 200 }
    return [int]$status
}
function Value([string]$Key) {
    foreach ($line in ($script:Body -split "`r?`n")) { if ($line.StartsWith("$Key=")) { return $line.Substring($Key.Length + 1) } }
    return ''
}
function Values([string]$Key) {
    @(($script:Body -split "`r?`n") | Where-Object { $_.StartsWith("$Key=") } | ForEach-Object { $_.Substring($Key.Length + 1) })
}

# --- asking -------------------------------------------------------------------------------------------------------------
# Is there a person at a terminal to ask? Not when stdin is redirected (automation, `ssh host powershell ...` without
# -t) or PowerShell runs with -NonInteractive. -Yes answers yes without asking. Enter = yes ([Y/n]), end of input = no.
$script:NoTerminal = $false
function Ask-Yes([string]$Question) {
    $script:NoTerminal = $false
    if ($Yes) { return $true }
    $nonInteractive = @([Environment]::GetCommandLineArgs() | Where-Object { $_ -match '^-noni' }).Count -gt 0
    if ([Console]::IsInputRedirected -or $nonInteractive) { $script:NoTerminal = $true; return $false }
    Write-Host "$Question [Y/n] " -NoNewline
    $answer = [Console]::ReadLine()
    if ($null -eq $answer) { return $false }
    return ($answer.Trim() -match '^(|y|yes)$')
}

# Is this window elevated (Run as administrator)? Is this account an administrator at all (a normal window of an
# administrator holds the Administrators group as deny-only, which whoami still lists)?
$script:Elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
function Test-AdminAccount {
    if ($script:Elevated) { return $true }
    $groups = (& "$env:WINDIR\System32\whoami.exe" /groups /fo csv /nh 2>$null) -join "`n"
    return $groups -match '"S-1-5-32-544"'
}
# An SSH login (or any session without a desktop) cannot show the UAC prompt.
function Test-CanPromptUac { return -not ($env:SSH_CONNECTION -or $env:SSH_CLIENT) -and [Environment]::UserInteractive }

# Run PowerShell commands as an administrator: here when the window is elevated, else in an elevated PowerShell that
# Windows asks for (UAC). Returns $true when they ran without an error; $false when the prompt was declined.
function Invoke-AsAdmin([string]$Commands) {
    if ($script:Elevated) {
        try { & ([scriptblock]::Create($Commands)); return $true } catch { Die "that failed: $($_.Exception.Message)" }
    }
    $log = Join-Path $env:TEMP ("telepy-admin-{0}.log" -f [guid]::NewGuid().ToString('N'))
    $wrapped = "`$ErrorActionPreference = 'Stop'; `$ProgressPreference = 'SilentlyContinue'; try { $Commands; 'TELEPY-OK' | Out-File -Encoding ascii -LiteralPath '$($log -replace "'", "''")' } catch { ('TELEPY-FAIL ' + `$_.Exception.Message) | Out-File -Encoding ascii -LiteralPath '$($log -replace "'", "''")'; exit 1 }"
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($wrapped))
    try {
        $p = Start-Process -FilePath "$env:WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe" -Verb RunAs -Wait -PassThru -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-EncodedCommand', $encoded)
    } catch {
        return $false
    }
    $result = ''
    if (Test-Path -LiteralPath $log) { $result = ([string](Get-Content -LiteralPath $log -Raw)).Trim(); Remove-Item -LiteralPath $log -Force -ErrorAction SilentlyContinue }
    if ($result -eq 'TELEPY-OK') { return $true }
    if ($result -like 'TELEPY-FAIL *') { Die "that failed as administrator: $($result.Substring(12))" }
    Die "the elevated PowerShell ended without finishing (exit code $($p.ExitCode))."
}

# Something missing that Telepy can install: what, why, the exact commands; run only after a yes (or -Yes). No, or no
# terminal to ask: stop with the commands. -Check only reports. $true = the commands ran.
# -Optional: the join can go on without it, so no / no terminal / no permission only warns.
function Offer-Fix([string]$What, [string]$Why, [string]$Commands, [string]$Extra = '', [switch]$Optional) {
    Say ''
    Say "Missing: $What"
    Say "  Why: $Why"
    Say "  The commands (PowerShell as administrator): $Commands"
    if ($Extra) { Say "  $Extra" }
    if ($Check) { Note '(-Check installs nothing; the join command offers this and asks first)'; return $false }
    if ($Optional) {
        if ((-not $script:Elevated -and -not (Test-CanPromptUac)) -or -not (Ask-Yes 'Run it now?')) {
            Warn "not changed; to do it later, in PowerShell as administrator: $Commands"
            return $false
        }
        if (-not $script:Elevated) { Note 'Windows asks for permission (UAC) next.' }
        if (-not (Invoke-AsAdmin $Commands)) { Warn "not changed (the permission prompt was declined); later, as administrator: $Commands"; return $false }
        return $true
    }
    if (-not $script:Elevated -and -not (Test-CanPromptUac)) {
        Die "nothing was installed: this needs an administrator, and Windows cannot ask for permission in this session (an SSH login has no desktop). Run the commands above in PowerShell opened with 'Run as administrator', or run the join command there."
    }
    if (-not (Ask-Yes 'Run them now?')) {
        if ($script:NoTerminal) { Die 'nothing was installed: there is no terminal here to ask on. Run the commands above yourself and then the join command again, or add -Yes to the join command to let it install them.' }
        Die 'nothing was installed (you answered no). To do it yourself, run the commands above in PowerShell opened as administrator, then the join command again.'
    }
    if (-not $script:Elevated) { Note 'Windows asks for permission (UAC) next.' }
    Step "Running: $Commands"
    if (-not (Invoke-AsAdmin $Commands)) { Die 'nothing was installed: the permission prompt was declined. Run the commands above in PowerShell opened as administrator, then the join command again.' }
    return $true
}

# --- this machine's SSH server -------------------------------------------------------------------------------------------
# What answers on 127.0.0.1:$Port: State 'ssh' (Banner = its first line), 'refused' (nothing listens there) or 'other'
# (something that is no SSH server, or no answer in time). Only 'refused' ever leads to installing anything.
function Probe-Port([int]$Port) {
    $c = New-Object System.Net.Sockets.TcpClient
    try {
        $iar = $c.BeginConnect('127.0.0.1', $Port, $null, $null)
        # Windows tries a refused loopback port again for about 2 s before it says so.
        if (-not $iar.AsyncWaitHandle.WaitOne(6000)) { return @{ State = 'other'; Banner = '' } }
        try { $c.EndConnect($iar) } catch {
            $e = $_.Exception
            while ($e.InnerException) { $e = $e.InnerException }
            if ($e -is [System.Net.Sockets.SocketException] -and $e.SocketErrorCode -eq 'ConnectionRefused') { return @{ State = 'refused'; Banner = '' } }
            return @{ State = 'other'; Banner = '' }
        }
        $st = $c.GetStream()
        $st.ReadTimeout = 5000
        $buf = New-Object byte[] 256
        $n = $st.Read($buf, 0, $buf.Length)
        $line = [Text.Encoding]::ASCII.GetString($buf, 0, $n) -split "`r?`n" | Select-Object -First 1
        if ($line -like 'SSH-*') { return @{ State = 'ssh'; Banner = $line } }
        return @{ State = 'other'; Banner = '' }
    } catch { return @{ State = 'other'; Banner = '' } } finally { $c.Close() }
}
# Windows' OpenSSH Server: 'missing', 'running', 'stopped' or 'installed' (state unreadable: the Service Control Manager
# refuses a standard account over SSH; the service's registry entry is readable by every account).
function Get-SshdState {
    if (-not (Test-Path -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Services\sshd')) { return 'missing' }
    try {
        $svc = Get-Service -Name sshd -ErrorAction Stop
        if ($svc.Status -eq 'Running') { return 'running' }
        return 'stopped'
    } catch { return 'installed' }
}
# The algorithms that prove one host key: an RSA key signs with rsa-sha2-* (OpenSSH 8.8+ refuses plain ssh-rsa).
function Get-HostKeyAlgorithms([string]$Key) {
    $t = $Key.Split(' ')[0]
    if ($t -eq 'ssh-rsa') { return 'rsa-sha2-512,rsa-sha2-256,ssh-rsa' }
    return $t
}
# The same for a remote host (the gateway): $true when an SSH server answers within 10 s.
# telepy-carrier for the web port: the prebuilt Windows build from this Telepy, its sha256 checked against what Telepy
# publishes, then run once with --version. Returns the file in $tmp, or $null with $script:CarrierWhy saying why.
function Get-Carrier {
    $arch = [string]$env:PROCESSOR_ARCHITECTURE
    if ($env:PROCESSOR_ARCHITEW6432) { $arch = [string]$env:PROCESSOR_ARCHITEW6432 }
    # Windows on ARM runs x64 programs (Windows 11); --version below proves it either way.
    if ($arch -notin 'AMD64', 'ARM64') { $script:CarrierWhy = "Telepy builds no telepy-carrier for $arch Windows"; return $null }
    $t = 'x86_64-pc-windows-msvc'
    $st = Http 'GET' "/api/join/carrier/$t/sha256"
    if ($st -ne 200) { $script:CarrierWhy = "Telepy has no telepy-carrier for $t ($(Value 'ERROR'))"; return $null }
    $want = ([string](Value 'SHA256')).ToLowerInvariant(); $ver = Value 'VERSION'
    $exe = Join-Path $tmp 'telepy-carrier.exe'
    try { Invoke-WebRequest -UseBasicParsing -Uri "$TelepyUrl/api/join/carrier/$t" -OutFile $exe -TimeoutSec 120 } catch {
        $script:CarrierWhy = "cannot download telepy-carrier from Telepy ($($_.Exception.Message))"; return $null
    }
    $got = ''
    try { $got = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash.ToLowerInvariant() } catch { }
    if (-not $want -or $got -ne $want) { $script:CarrierWhy = 'the downloaded telepy-carrier does not match the checksum Telepy published'; return $null }
    $r = Run-Native $exe @('--version') 30
    if ($r.Code -ne 0) { $script:CarrierWhy = "the downloaded telepy-carrier does not run here ($(($r.Err + $r.Out).Trim()))"; return $null }
    $script:CarrierDesc = "telepy-carrier $ver ($t, checksum verified)"
    return $exe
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
# expands %-tokens there), quoted when the path has a space. Automatic = --tcp: the carrier tries the SSH port first.
function Proxy-Command([string]$Exe) {
    $p = ($Exe -replace '\\', '/') -replace '%', '%%'
    if ($p -match ' ') { $p = '"' + $p + '"' }
    $a = $p
    if ($script:Transport -ne 'websocket') { $a += " --tcp ${gwHost}:$gwPort" }
    return "$a $($wsUrl -replace '%', '%%')"
}
# A key file's text, and whether it must be written back as UTF-8 without a BOM (what sshd reads). Windows PowerShell's
# Out-File and `>` write UTF-16, `-Encoding utf8` a UTF-8 BOM. One rule, the server's too (decode_file): only clean
# encodings. No BOM and no NUL = UTF-8 as it is; UTF-8 with a BOM must be valid UTF-8; UTF-16 (a BOM, or none but NULs,
# which a UTF-8 key file never has; LE or BE by where they sit) must decode strictly. A file to tidy may hold no NUL,
# and a UTF-16 one must be ASCII throughout (UTF-8 appended to it never decodes so; even its line ends become U+0A0D).
# Anything else is mixed encodings: Die, never rewrite it.
function Read-KeyText([string]$File) {
    $b = [IO.File]::ReadAllBytes($File)
    $enc = $null; $skip = 0
    if ($b.Length -ge 3 -and $b[0] -eq 0xEF -and $b[1] -eq 0xBB -and $b[2] -eq 0xBF) { $enc = New-Object Text.UTF8Encoding($false, $true); $skip = 3 }
    elseif ($b.Length -ge 2 -and $b[0] -eq 0xFF -and $b[1] -eq 0xFE) { $enc = New-Object Text.UnicodeEncoding($false, $false, $true); $skip = 2 }
    elseif ($b.Length -ge 2 -and $b[0] -eq 0xFE -and $b[1] -eq 0xFF) { $enc = New-Object Text.UnicodeEncoding($true, $false, $true); $skip = 2 }
    elseif ($b -contains 0) {
        $odd = 0; $even = 0
        for ($i = 0; $i -lt $b.Length; $i++) { if ($b[$i] -eq 0) { if ($i % 2) { $odd++ } else { $even++ } } }
        $enc = New-Object Text.UnicodeEncoding(($odd -lt $even), $false, $true)
    }
    if (-not $enc) { return [pscustomobject]@{ Text = [Text.Encoding]::UTF8.GetString($b); Tidy = $false } }
    $mixed = "$File is in mixed encodings (UTF-8 added to a UTF-16 file, or the other way round). Save it as UTF-8, then run the join command again."
    if (($enc -is [Text.UnicodeEncoding]) -and (($b.Length - $skip) % 2)) { Die $mixed }
    try { $t = $enc.GetString($b, $skip, $b.Length - $skip) } catch { Die $mixed }
    if ($t.Contains([string][char]0) -or (($enc -is [Text.UnicodeEncoding]) -and $t -cmatch '[^\x00-\x7F]')) { Die $mixed }
    [pscustomobject]@{ Text = $t; Tidy = $true }
}
# Read-KeyText; the administrators file from a normal window may not be readable, which is then $null (only there:
# any other read failure stops the join before the token is used).
function Try-KeyText([string]$File, [bool]$MayBeLocked) {
    if ($MayBeLocked) { try { [IO.File]::OpenRead($File).Dispose() } catch { return $null } }
    Read-KeyText $File
}
# Add one line to a key file (or with no line, only tidy it): the whole file is read (Read-KeyText) and written back as
# UTF-8 without a BOM, which sshd reads: appending ASCII to a UTF-16 file would mix two encodings, and a BOM hides the
# first key. Writing an existing file keeps its ACL.
function Add-KeyLine([string]$File, [string]$Line) {
    $t = ''
    if (Test-Path -LiteralPath $File) { $t = (Read-KeyText $File).Text }
    if ($t.Length -gt 0 -and -not $t.EndsWith("`n")) { $t += "`n" }
    if ($Line) { $t += $Line + "`n" }
    [IO.File]::WriteAllText($File, $t, (New-Object Text.UTF8Encoding $false))
}
function Test-Remote([string]$HostName, [int]$Port) {
    $c = New-Object System.Net.Sockets.TcpClient
    try {
        $iar = $c.BeginConnect($HostName, $Port, $null, $null)
        if (-not $iar.AsyncWaitHandle.WaitOne(10000)) { return $false }
        $c.EndConnect($iar)
        $s = $c.GetStream()
        $s.ReadTimeout = 10000
        $buf = New-Object byte[] 64
        $n = $s.Read($buf, 0, $buf.Length)
        return ([Text.Encoding]::ASCII.GetString($buf, 0, $n) -like 'SSH-*')
    } catch { return $false } finally { $c.Close() }
}
# sshd_config's own settings outside Match blocks (Port, AuthorizedKeysFile), and whether administrators get their own
# file ("Match Group administrators" + AuthorizedKeysFile, Windows' default since OpenSSH 7.7).
function Read-SshdConfig {
    $cfg = @{ Readable = $false; Port = 0; AuthFile = ''; AdminFile = '' }
    $file = Join-Path $env:ProgramData 'ssh\sshd_config'
    try { $lines = [IO.File]::ReadAllLines($file) } catch { return $cfg }
    $cfg.Readable = $true
    $match = ''
    foreach ($raw in $lines) {
        $l = $raw.Trim()
        if ($l -eq '' -or $l.StartsWith('#')) { continue }
        $w = $l -split '\s+', 2
        $k = $w[0].ToLowerInvariant()
        $v = ''
        if ($w.Count -gt 1) { $v = $w[1].Trim() }
        if ($k -eq 'match') { $match = $v.ToLowerInvariant(); continue }
        if ($match -eq '') {
            if ($k -eq 'port' -and -not $cfg.Port) { $cfg.Port = [int]$v }
            if ($k -eq 'authorizedkeysfile' -and -not $cfg.AuthFile) { $cfg.AuthFile = $v }
        } elseif ($match -match '^group\s+administrators$' -and $k -eq 'authorizedkeysfile' -and -not $cfg.AdminFile) {
            $cfg.AdminFile = $v
        }
    }
    return $cfg
}

# Where sshd reads $User's keys, asked of sshd itself (`sshd -T` needs an administrator: it reads the host keys). '' when
# it cannot answer.
function Get-EffectiveAuthFile([string]$User) {
    $sshd = Join-Path $env:WINDIR 'System32\OpenSSH\sshd.exe'
    if (-not $script:Elevated -or -not (Test-Path -LiteralPath $sshd)) { return '' }
    $r = Run-Native $sshd @('-T', '-C', "user=$User,host=localhost,addr=127.0.0.1") 20
    if ($r.Code -ne 0) { return '' }
    foreach ($l in ($r.Out -split "`r?`n")) { if ($l -match '^authorizedkeysfile\s+(.+)$') { return $Matches[1].Trim() } }
    return ''
}
# An AuthorizedKeysFile value as a path: the first file, its tokens filled in, relative to the profile.
function Resolve-AuthFile([string]$Value, [string]$User) {
    $first = ($Value.Trim() -split '\s+')[0]
    $first = $first.Replace('__PROGRAMDATA__', $env:ProgramData).Replace('%u', $User).Replace('%h', $env:USERPROFILE).Replace('%%', '%') -replace '/', '\'
    if ($first -match '^[A-Za-z]:\\') { return $first }
    return (Join-Path $env:USERPROFILE $first)
}

# --- the join ------------------------------------------------------------------------------------------------------------
function Invoke-TelepyJoin {
    if ($Help) {
        Say 'Join this Windows machine to Telepy as a device.'
        Say ''
        Say '  -Token TOKEN   join token from Telepy (required unless -Check; single use)'
        Say '  -Check         preflight only (no token used, nothing installed)'
        Say '  -Yes           install what is missing (OpenSSH) without asking'
        Say '  -Name NAME     tunnel name (default: the name set in Telepy, else this machine''s name)'
        Say '  -SshPort PORT  port of this machine''s SSH server (default: sshd_config, else 22)'
        Say ''
        Say 'Run it in PowerShell opened with "Run as administrator" for a tunnel that starts at boot;'
        Say 'in a normal window it starts when you sign in.'
        return
    }
    if (-not $Token -and -not $Check) { Die 'missing -Token (copy the whole command from Telepy, or run with -Check first)' }
    if ($Token -and $Token -notmatch '^[A-Za-z0-9_-]+$') { Die 'the token looks wrong; copy the whole command from Telepy again' }
    # Asking about this command: the token in a POST body, never in a URL (no proxy or log keeps it).
    $tokenBody = '{"token":"' + $Token + '"}'
    if ($Name -and $Name -notmatch '^[A-Za-z0-9._-]+$') { Die "-Name may only use letters, digits, '.', '_' and '-'" }
    if ($SshPort -lt 0 -or $SshPort -gt 65535) { Die '-SshPort must be a port number' }
    try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 3072 } catch { }

    # The command first, before anything is changed or asked: still valid, and a way Windows devices can use.
    # How it connects: auto (the SSH port first, else the web port through telepy-carrier), ssh, or websocket only.
    $script:Transport = 'auto'
    if (-not $Check) {
        $st = Http 'POST' '/api/join/status' $tokenBody
        if ($st -ne 200) {
            $err = Value 'ERROR'
            if (-not $err) { $err = "Telepy answered $st for this command" }
            Die $err
        }
        if ((Value 'PHASE') -ne 'waiting') { Die 'This join command was already used. Create a new one in Telepy.' }
        $tr = Value 'TRANSPORT'
        if ($tr -in 'auto', 'ssh', 'websocket') { $script:Transport = $tr }
    }

    # ---------------------------------------------------------------------------------------------------------------
    Step 'What this machine has'
    $cv = Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
    $build = [Environment]::OSVersion.Version
    $product = [string]$cv.ProductName
    # Windows 11 kept "Windows 10" in ProductName; its builds start at 22000.
    if ($build.Build -ge 22000) { $product = $product -replace 'Windows 10', 'Windows 11' }
    $osName = "$product $($build.Major).$($build.Minor).$($build.Build)".Trim()
    $psDesc = "PowerShell $($PSVersionTable.PSVersion)"
    if ($PSVersionTable.PSEdition -ne 'Core') { $psDesc = "Windows $psDesc" }
    Note "system: $osName; shell: $psDesc"
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent().Name
    $me = ($identity -split '\\')[-1]
    $domain = ''
    if ($identity.Contains('\')) { $domain = ($identity -split '\\')[0] }
    if ($domain -and $env:COMPUTERNAME -and $domain -ne $env:COMPUTERNAME) {
        Die "$identity is a domain or work account: Telepy's one-command join sets up local accounts for now. Use the step-by-step setup in Telepy, or a local account."
    }
    if ($me -notmatch '^[A-Za-z0-9._-]+$') { Die "the account name '$me' has characters Telepy cannot log in with (letters, digits, '.', '_', '-'); use the step-by-step setup in Telepy" }
    if ($ForSid -and $ForSid -ne [Security.Principal.WindowsIdentity]::GetCurrent().User.Value) {
        Die "this elevated window runs as $identity, not as the account the join was started from. Nothing was changed: sign in as that account, or run the command in its own PowerShell opened with 'Run as administrator'."
    }
    $isAdmin = Test-AdminAccount
    $level = 'not elevated: the tunnel will start when you sign in'
    if ($script:Elevated) { $level = 'elevated (Run as administrator): the tunnel will start at boot' }
    $acct = 'a standard account'
    if ($isAdmin) { $acct = 'an administrator' }
    Note "account: $me ($acct); this window: $level"

    # An administrator's keys: one file for every administrator of this PC, which only an elevated PowerShell may change.
    # Like sudo: ask Windows for permission now - before the token is used, so a "no" changes nothing - and go on in
    # the elevated window (where the tunnel then starts at boot).
    $cfg = Read-SshdConfig
    if ($isAdmin -and -not $script:Elevated -and -not $Check -and ($cfg.AdminFile -or -not $cfg.Readable)) {
        $af = '__PROGRAMDATA__/ssh/administrators_authorized_keys'
        if ($cfg.AdminFile) { $af = $cfg.AdminFile }
        Say ''
        Say "This account is an administrator. Windows' sshd reads the keys of every administrator of this PC from one file,"
        Say "$(Resolve-AuthFile $af $me), which only an elevated PowerShell may change (like sudo on Linux)."
        if (-not (Test-CanPromptUac)) {
            Die "Windows cannot ask for permission in this session (an SSH login has no desktop). Run the join command in PowerShell opened with 'Run as administrator'. Nothing was changed, and the command is still unused."
        }
        Say 'Windows asks for permission (UAC) next; the join goes on in the elevated window, and the tunnel will start at boot.'
        $sidNow = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
        $again = "[Net.ServicePointManager]::SecurityProtocol=[Net.ServicePointManager]::SecurityProtocol -bor 3072; & ([scriptblock]::Create((irm -UseBasicParsing '$TelepyUrl/api/join/install.ps1'))) -Relaunched -ForSid $sidNow -Token $Token"
        if ($Name) { $again += " -Name $Name" }
        if ($SshPort) { $again += " -SshPort $SshPort" }
        if ($Yes) { $again += ' -Yes' }
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($again))
        try {
            $p = Start-Process -FilePath "$env:WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe" -Verb RunAs -Wait -PassThru -ArgumentList @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-EncodedCommand', $encoded)
        } catch {
            Die "the permission prompt was declined. Nothing was changed, and the command is still unused: run it again, or in PowerShell opened with 'Run as administrator'."
        }
        if ($p.ExitCode -eq 0) { Say ''; Say 'Done (in the elevated window).'; return }
        Die 'the join stopped in the elevated window; the reason is shown there.'
    }

    # Windows' own OpenSSH, by its full path: another ssh.exe on the PATH (Git's) has other rules for paths and keys.
    $sshDir = Join-Path $env:WINDIR 'System32\OpenSSH'
    $ssh = Join-Path $sshDir 'ssh.exe'
    $keygen = Join-Path $sshDir 'ssh-keygen.exe'
    if (-not (Test-Path -LiteralPath $ssh) -or -not (Test-Path -LiteralPath $keygen)) {
        Offer-Fix "Windows' OpenSSH client ($ssh)" 'the tunnel to Telepy is an ssh.exe connection, and its key is made by ssh-keygen.exe' "Add-WindowsCapability -Online -Name OpenSSH.Client~~~~0.0.1.0" | Out-Null
        if (-not (Test-Path -LiteralPath $ssh)) { Die "the OpenSSH client is still missing ($ssh)" }
    }
    $clientVer = ((Run-Native $ssh @('-V')).Err -split "`r?`n" | Select-Object -First 1) -replace ',.*', ''
    Note "ssh client: $clientVer at $ssh"

    # ---------------------------------------------------------------------------------------------------------------
    $port = $SshPort
    if (-not $port) { $port = $cfg.Port }
    if (-not $port) { $port = 22 }
    Step "Checking the SSH server on port $port"
    $probe = Probe-Port $port
    if ($probe.State -eq 'refused' -and -not $SshPort) {
        # Nothing listens on the port. Windows' own OpenSSH Server: install it, or only start it. A server that runs
        # (on another port), or anything else that answers there, is never "fixed".
        $state = Get-SshdState
        $why = 'Telepy logs in to this PC through its own SSH server (the tunnel brings Telepy''s logins to it from 127.0.0.1); it is one more service that listens for logins.'
        $fw = 'By default it listens on port 22 on every network interface, and Windows adds the firewall rule "OpenSSH SSH Server (sshd)" that lets your network reach it. Telepy needs no open port: you may turn the rule off afterwards (Disable-NetFirewallRule -Name OpenSSH-Server-In-TCP).'
        $fixed = $false
        if ($state -eq 'missing') {
            $fixed = Offer-Fix "Windows' OpenSSH Server (not installed)" $why 'if (-not (Get-Service -Name sshd -ErrorAction SilentlyContinue)) { Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0 | Out-Null }; Set-Service -Name sshd -StartupType Automatic; Start-Service -Name sshd' $fw
        } elseif ($state -ne 'running') {
            $fixed = Offer-Fix "a running SSH server: Windows' OpenSSH Server is installed, but nothing answers on port $port" $why 'Set-Service -Name sshd -StartupType Automatic; Start-Service -Name sshd' $fw
        } else {
            Note "Windows' OpenSSH Server runs, but not on port $port"
        }
        if ($fixed) {
            for ($i = 0; $i -lt 15 -and $probe.State -ne 'ssh'; $i++) { Start-Sleep -Seconds 2; $probe = Probe-Port $port }
            if ($probe.State -eq 'ssh') { Note "the SSH server answers on port $port now" }
            $cfg = Read-SshdConfig
        }
    }
    $banner = $probe.Banner
    if (-not $banner) {
        if ($probe.State -eq 'other') { Die "something answers on 127.0.0.1:$port, but it is not an SSH server. Pass -SshPort with the port of this PC's SSH server." }
        Die "no SSH server answers on 127.0.0.1:$port. Start Windows' OpenSSH Server (Start-Service sshd, as administrator), or pass -SshPort with the port yours listens on."
    }
    $serverDesc = ($banner -replace '^SSH-[0-9.]+-', '') -replace ' .*', ''
    # It answers now, but would it after a reboot? Windows' sshd started by hand stays Manual (or Disabled). Only for
    # Windows' own sshd on its own port: with -SshPort another server answers, and that service is not ours to change.
    $svcKey = Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Services\sshd' -ErrorAction SilentlyContinue
    if ($svcKey -and $banner -match 'OpenSSH_for_Windows' -and [int]$svcKey.Start -ne 2) {
        if ($SshPort) {
            Warn "Windows' OpenSSH Server (the sshd service) is not set to start with Windows. If it is the server on port $port, Telepy cannot log in after a restart: Set-Service -Name sshd -StartupType Automatic (as administrator)."
        } else {
            $fixed = Offer-Fix "Windows' OpenSSH Server at boot: it runs now, but is not set to start with Windows" 'after a restart nothing would answer Telepy''s logins, though the tunnel comes back' 'Set-Service -Name sshd -StartupType Automatic' '' -Optional
            if ($fixed) { Note 'OpenSSH Server starts with Windows now' }
        }
    }
    Note "ssh server: $serverDesc on 127.0.0.1:$port"

    # This machine's host keys: each accepted only after a strict handshake with exactly that key. The login is this
    # account with every way to authenticate off (the host key is checked before that): a made-up name made Windows'
    # sshd look the account up for longer than the probe waits (the Windows lab).
    $tmp = Join-Path $env:TEMP ('telepy-join-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    try {
        $cands = New-Object System.Collections.Generic.List[string]
        foreach ($t in 'ed25519', 'ecdsa', 'rsa') {
            $f = Join-Path $env:ProgramData "ssh\ssh_host_${t}_key.pub"
            try { $w = ([IO.File]::ReadAllText($f).Trim() -split '\s+'); if ($w.Count -ge 2 -and -not $cands.Contains("$($w[0]) $($w[1])")) { $cands.Add("$($w[0]) $($w[1])") } } catch { }
        }
        if ($cands.Count -eq 0) {
            $scan = Run-Native (Join-Path $sshDir 'ssh-keyscan.exe') @('-p', "$port", '127.0.0.1') 20
            foreach ($l in ($scan.Out -split "`r?`n")) { $w = $l.Trim() -split '\s+'; if ($w.Count -ge 3 -and -not $l.StartsWith('#') -and -not $cands.Contains("$($w[1]) $($w[2])")) { $cands.Add("$($w[1]) $($w[2])") } }
        }
        $hostKeys = New-Object System.Collections.Generic.List[string]
        $kh = Join-Path $tmp 'local_known_hosts'
        foreach ($k in $cands) {
            [IO.File]::WriteAllText($kh, "telepy-local $k`n", [Text.Encoding]::ASCII)
            $r = Run-Native $ssh @('-F', 'none', '-o', 'BatchMode=yes', '-o', 'StrictHostKeyChecking=yes', '-o', "UserKnownHostsFile=$(Ssh-Path $kh)", '-o', 'HostKeyAlias=telepy-local',
                '-o', "HostKeyAlgorithms=$(Get-HostKeyAlgorithms $k)", '-o', 'PubkeyAuthentication=no', '-o', 'PasswordAuthentication=no', '-o', 'KbdInteractiveAuthentication=no', '-o', 'GSSAPIAuthentication=no',
                '-o', 'ConnectTimeout=10', '-p', "$port", "$me@127.0.0.1", 'exit') 30
            if ($r.Err -match 'Permission denied|Too many authentication failures|No more authentication methods') {
                $hostKeys.Add($k); Note "host key $($k.Split(' ')[0]): verified by a strict handshake"
            } elseif ($r.Err -match 'Host key verification failed|REMOTE HOST IDENTIFICATION HAS CHANGED') {
                Note "host key $($k.Split(' ')[0]): the server on port $port has a DIFFERENT key (ignored)"
            } else {
                Note "host key $($k.Split(' ')[0]): could not be verified ($(($r.Err -split "`r?`n" | Where-Object { $_ } | Select-Object -Last 1)))"
            }
        }
        if ($hostKeys.Count -eq 0) { Die "none of this machine's SSH host keys could be verified against the server on port $port. Is another SSH server listening there? Pass -SshPort for the right one." }

        # -----------------------------------------------------------------------------------------------------------
        Step "Checking Telepy at $TelepyUrl"
        $st = Http 'GET' '/api/join/gateway'
        if ($st -ne 200) { Die "Telepy answered $st for its gateway details: $(Value 'ERROR')" }
        $gwHost = Value 'GATEWAY_HOST'; $gwPort = Value 'GATEWAY_PORT'; $gwUser = Value 'GATEWAY_USER'; $gwAlias = Value 'GATEWAY_ALIAS'
        $gwKeys = Values 'HOST_KEY'
        if (-not $gwHost -or -not $gwPort -or -not $gwUser) { Die 'Telepy did not say where its gateway is' }
        if (-not $gwAlias) { $gwAlias = "telepy-$gwHost-$gwPort" }
        $wsUrl = Value 'WS_URL'
        # The site's User-Agent for the web port, %XX-encoded (safe unquoted); anything else is ignored.
        $carrierUa = [string](Value 'CARRIER_UA')
        if ($carrierUa -match '[^A-Za-z0-9%._~/:+,=-]') { Warn 'ignoring an unexpected User-Agent from Telepy'; $carrierUa = '' }
        if ($carrierUa) { $env:TELEPY_USER_AGENT = $carrierUa }
        $portOpen = $false
        if ($script:Transport -ne 'websocket') { $portOpen = Test-Remote $gwHost ([int]$gwPort) }
        $carrier = $null
        $script:CarrierWhy = ''; $script:CarrierDesc = ''
        if ($script:Transport -ne 'ssh') {
            if ($wsUrl -notmatch '^wss?://[^\s"'']+$') { $script:CarrierWhy = 'Telepy sent no web-port address' }
            else {
                # A failure here is a reason, never the end of an automatic join (the SSH port may still do).
                try { $carrier = Get-Carrier } catch { $carrier = $null; $script:CarrierWhy = ([string]$_.Exception.Message) -replace '^TELEPY-STOP ', '' }
            }
        }
        if ($script:Transport -eq 'websocket') {
            if (-not $carrier) { Die "this command asks for the web port only, and $($script:CarrierWhy). Create a new command in Telepy (automatic, or the SSH port)." }
            Note "transport: the web port ($wsUrl); carrier: $($script:CarrierDesc)"
        } elseif ($carrier) {
            Note "transport: automatic, the SSH port ${gwHost}:$gwPort first, else the web port ($wsUrl); carrier: $($script:CarrierDesc)"
            if (-not $portOpen) { Note "the SSH port ${gwHost}:$gwPort does not answer from here: the tunnel goes through the web port" }
        } else {
            if ($script:Transport -eq 'auto') { Note "transport: the SSH port only ($($script:CarrierWhy))" }
            if (-not $portOpen) {
                Die "Telepy's gateway at ${gwHost}:$gwPort does not answer from here, and the web port cannot be used ($($script:CarrierWhy)). Outbound TCP to that port must be allowed."
            }
            Note "gateway: ${gwHost}:$gwPort answers"
        }
        $viaProxy = @()
        if ($carrier) { $viaProxy = @('-o', "ProxyCommand=$(Proxy-Command $carrier)") }

        $userSsh = Join-Path $env:USERPROFILE '.ssh'
        New-Item -ItemType Directory -Force -Path $userSsh | Out-Null
        $knownHosts = Join-Path $userSsh 'telepy_known_hosts'
        if ($gwKeys.Count -gt 0) {
            # Checked against a temporary file; the real one is written after the registration.
            $probeKh = Join-Path $tmp 'gateway_known_hosts'
            [IO.File]::WriteAllText($probeKh, ((@($gwKeys | ForEach-Object { "$gwAlias $_" }) -join "`n") + "`n"), [Text.Encoding]::ASCII)
            $r = Run-Native $ssh (@('-F', 'none') + $viaProxy + @('-o', 'BatchMode=yes', '-o', 'StrictHostKeyChecking=yes', '-o', "UserKnownHostsFile=$(Ssh-Path $probeKh)", '-o', "HostKeyAlias=$gwAlias",
                '-o', 'PubkeyAuthentication=no', '-o', 'PasswordAuthentication=no', '-o', 'KbdInteractiveAuthentication=no', '-o', 'GSSAPIAuthentication=no', '-o', 'ConnectTimeout=15',
                '-p', $gwPort, "$gwUser@$gwHost", 'exit')) 40
            if ($r.Err -match 'Host key verification failed|REMOTE HOST IDENTIFICATION HAS CHANGED') { Die "the server at ${gwHost}:$gwPort is not Telepy's gateway (its host key differs from the one Telepy published)" }
            # Refused only after the key exchange (no way to log in was offered) = the gateway is reachable and real.
            if ($r.Err -notmatch 'Permission denied|No more authentication methods') {
                Die "an SSH handshake with Telepy's gateway at ${gwHost}:$gwPort did not complete: $(($r.Err -split "`r?`n" | Where-Object { $_ } | Select-Object -Last 1)). $(if ($carrier) { "Neither the SSH port nor the web port ($wsUrl) got through" } else { 'Outbound TCP to that port must be allowed' })."
            }
            Note "gateway host key: verified by a handshake (pinned once registered)"
        } else {
            Die "Telepy published no host key for its gateway, so this PC could not tell the gateway from anything else answering at ${gwHost}:$gwPort. Ask the Telepy admin to check the gateway (its host keys)."
        }

        # Where this sshd reads this account's keys: asked of sshd itself when this window is elevated (sshd -T, with
        # every Match applied), else read from sshd_config (an administrator's own file only under its default Match).
        $eff = Get-EffectiveAuthFile $me
        $authKeys = Join-Path $userSsh 'authorized_keys'
        if ($eff) {
            $authKeys = Resolve-AuthFile $eff $me
        } elseif ($isAdmin -and ($cfg.AdminFile -or -not $cfg.Readable)) {
            $af = $cfg.AdminFile
            if (-not $af) { $af = '__PROGRAMDATA__/ssh/administrators_authorized_keys' }
            $authKeys = Resolve-AuthFile $af $me
        } elseif ($cfg.AuthFile) {
            $authKeys = Resolve-AuthFile $cfg.AuthFile $me
        }
        # A keys file outside the profile is the system's (administrators_authorized_keys): only administrators and
        # SYSTEM may hold it, or sshd ignores it.
        $systemKeys = -not $authKeys.StartsWith($env:USERPROFILE + '\', [StringComparison]::OrdinalIgnoreCase)
        if ($systemKeys) { Note "authorized keys: $authKeys (shared by every administrator of this PC; sshd reads $me's keys there)" } else { Note "authorized keys: $authKeys" }
        # Saved by PowerShell as UTF-16 or with a BOM: rewritten as UTF-8 when Telepy's key goes in (mixed encodings stop here,
        # before the token is used).
        $kt = $null
        if (Test-Path -LiteralPath $authKeys) { $kt = Try-KeyText $authKeys ($systemKeys -and -not $script:Elevated) }
        if ($kt -and $kt.Tidy) {
            Note "$authKeys is saved as UTF-16 or with a byte-order mark, which sshd may not read: it is written back as UTF-8"
        }
        if ($systemKeys -and $script:Elevated -and (Test-Path -LiteralPath $authKeys)) {
            # sshd ignores this file while anyone but Administrators and SYSTEM may change it. Telepy does not fix that
            # itself: tightening it would bring back whatever keys are in it, unread so far. Stop before the token is
            # used, and say what to check.
            $acl = Get-Acl -LiteralPath $authKeys
            $owner = $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value
            if (@('S-1-5-32-544', 'S-1-5-18', [Security.Principal.WindowsIdentity]::GetCurrent().User.Value) -notcontains $owner) {
                Die "$authKeys belongs to $($acl.Owner), so Windows' sshd ignores it. Check the keys in it, make Administrators its owner (icacls `"$authKeys`" /setowner *S-1-5-32-544) and run the join command again. Nothing was changed."
            }
            $loose = @($acl.Access | Where-Object {
                $_.AccessControlType -eq 'Allow' -and ($_.FileSystemRights -band ([Security.AccessControl.FileSystemRights]'Write, Delete, ChangePermissions, TakeOwnership')) -and
                @('S-1-5-32-544', 'S-1-5-18') -notcontains $(try { $_.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value } catch { '' })
            } | ForEach-Object { [string]$_.IdentityReference } | Select-Object -Unique)
            if ($loose.Count -gt 0) {
                Die "$authKeys may be changed by $($loose -join ', '), so Windows' sshd ignores it. Check the keys in it, then restrict it (icacls `"$authKeys`" /inheritance:r /grant *S-1-5-32-544:F /grant *S-1-5-18:F, and remove any other grant) and run the join command again. Nothing was changed."
            }
        }
        if ($systemKeys -and -not $script:Elevated -and -not $Check) {
            Die "Windows' sshd reads this account's keys from $authKeys, which only an elevated PowerShell may change. Run the join command in PowerShell opened with 'Run as administrator'. Nothing was changed, and the command is still unused."
        }

        # The tunnel key: one per account, like on Linux (the same key again = the same tunnel).
        $key = Join-Path $userSsh 'telepy_tunnel_ed25519'
        $pubFile = "$key.pub"
        # An install of this key that starts at boot (a task) can only be replaced from an elevated window.
        foreach ($l in @(Get-ChildItem -LiteralPath $userSsh -Filter 'telepy-*.ps1' -ErrorAction SilentlyContinue)) {
            $text = [IO.File]::ReadAllText($l.FullName)
            if ($text -match '(?m)^# telepy-service: task' -and $text.Contains($key) -and -not $script:Elevated -and -not $Check) {
                Die "this machine already runs a Telepy tunnel with this key as a task that starts at boot ($($l.Name)), and only an elevated window can replace it. Nothing was changed: run the same command in PowerShell opened with 'Run as administrator'."
            }
        }
        if ($Check) {
            Step 'Report (-Check: no token used, nothing installed)'
            Say "  this machine: $osName, $me ($acct)"
            Say "  SSH server: $serverDesc on port $port; host keys verified: $($hostKeys.Count)"
            Say "  gateway: ${gwHost}:$gwPort reachable"
            Say "  keys file: $authKeys"
            if ($script:Elevated) { Say '  service: a scheduled task that starts at boot' }
            elseif ($systemKeys -or $isAdmin) { Say '  service: the join asks Windows for permission (UAC) and installs a scheduled task that starts at boot' }
            else { Say '  service: your Run key (starts when you sign in)' }
            return
        }

        # -----------------------------------------------------------------------------------------------------------
        Step 'Tunnel key'
        $keyNew = $false
        if (Test-Path -LiteralPath $key) {
            Note "using $key"
        } else {
            $r = Run-Native $keygen @('-q', '-t', 'ed25519', '-N', '', '-C', "telepy-tunnel@$env:COMPUTERNAME", '-f', $key)
            if ($r.Code -ne 0 -or -not (Test-Path -LiteralPath $pubFile)) { Die "ssh-keygen failed: $($r.Err.Trim())" }
            $keyNew = $true
            Note "created $key"
        }
        # The key as ssh.exe will load it (unattended: no passphrase, and a file only this account may read).
        $r = Run-Native $keygen @('-y', '-P', '', '-f', $key)
        $pub = ($r.Out.Trim() -split '\s+')
        if ($r.Code -ne 0 -or $pub.Count -lt 2) {
            Die "$key cannot be used without a person: $(($r.Err + $r.Out).Trim()). It must have no passphrase and be readable by $me only (and SYSTEM / Administrators)."
        }
        $pubLine = "$($pub[0]) $($pub[1])"
        # ssh offers the key in the .pub next to it: a missing or stale one is written again from the key itself.
        $old = ''
        try { $old = [IO.File]::ReadAllText($pubFile).Trim() } catch { }
        if (($old -split '\s+')[1] -cne $pub[1]) {
            [IO.File]::WriteAllText($pubFile, "$pubLine telepy-tunnel@$env:COMPUTERNAME`n", [Text.Encoding]::ASCII)
            if ($old) { Note "$pubFile did not match the key: written again" }
        }

        # -----------------------------------------------------------------------------------------------------------
        Step 'Registering with Telepy'
        $serviceDesc = 'Run key (starts at sign-in)'
        if ($script:Elevated) { $serviceDesc = 'task scheduler (starts at boot)' }
        # JSON by ConvertTo-Json (escaping included). Never '...' + (x), '...' in an array: the comma binds tighter than +.
        $facts = [ordered]@{
            shell = $psDesc; os = $osName; arch = [string]$env:PROCESSOR_ARCHITECTURE; http = 'Invoke-WebRequest'
            client = $clientVer; server = $serverDesc; init = $serviceDesc; keepalive = 'ssh'; key_format = 'openssh'
            authorized_keys = $authKeys; ssh_host = '127.0.0.1'; transport = 'ssh'; carrier = 'none'
        }
        if ($carrier) { $facts.transport = $script:Transport; $facts.carrier = 'binary x86_64-pc-windows-msvc' }
        $reg = [ordered]@{
            public_key = $pubLine; host_keys = [string[]]$hostKeys.ToArray(); username = $me; ssh_port = $port
            hostname = [string]$env:COMPUTERNAME; os = $osName; facts = $facts
        }
        if ($Name) { $reg.name = $Name }
        $reg.token = $Token
        # This script writes the LOGIN_TAG it is answered into the new service's login.
        $reg.login_tags = $true
        $body = $reg | ConvertTo-Json -Compress -Depth 5
        try {
            $st = Http 'POST' '/api/join/register' $body
        } catch {
            # The answer was lost on the way (the registration may have happened): ask for it again, never register twice.
            $st = Http 'POST' '/api/join/config' $tokenBody
            if ($st -eq 200) { $st = 201 }
        }
        if ($st -ne 201) {
            if ($keyNew -and (Value 'REGISTERED') -eq '0') { Remove-Item -LiteralPath $key, $pubFile -Force -ErrorAction SilentlyContinue }
            $err = Value 'ERROR'
            if (-not $err) { $err = "Telepy answered $st" }
            Die $err
        }
        $tunnelId = Value 'TUNNEL_ID'; $installId = Value 'INSTALL_ID'; $tunnelName = Value 'TUNNEL_NAME'; $serviceKey = Value 'SERVICE_KEY'
        $gwHost = Value 'GATEWAY_HOST'; $gwPort = Value 'GATEWAY_PORT'; $gwUser = Value 'GATEWAY_USER'; $gwAlias = Value 'GATEWAY_ALIAS'; $webUrl = Value 'WEB_URL'
        if ($installId -notmatch '^[A-Za-z0-9]+$') { Die 'Telepy sent no install id' }
        # An existing tunnel: the new service logs in with this join's tag, which is how Telepy tells it from the old one.
        $loginTag = Value 'LOGIN_TAG'
        if ($loginTag -and $loginTag -cnotmatch '^[a-z0-9]+$') { Die 'unexpected answer from Telepy (login tag)' }
        $gwLogin = "$gwUser-$installId"
        if ($loginTag) { $gwLogin = "$gwLogin.$loginTag" }
        if ($serviceKey -notmatch '^(ssh-|ecdsa-)') { Die 'Telepy sent no service key' }
        if (-not $gwAlias) { $gwAlias = "telepy-$gwHost-$gwPort" }
        Note "registered as '$tunnelName' (tunnel $tunnelId, install $installId)"
        $same = Value 'SAME_MACHINE_AS'
        if ($same) { Note "this machine also runs your tunnel '$same'" }

        # -----------------------------------------------------------------------------------------------------------
        Step "Authorizing Telepy's service key"
        $skWords = $serviceKey -split '\s+'
        $present = $false
        if (Test-Path -LiteralPath $authKeys) {
            $keyFile = Try-KeyText $authKeys ($systemKeys -and -not $script:Elevated)
            $present = $keyFile -and [bool](@($keyFile.Text -split "`r?`n") | Where-Object { ($_.Trim() -split '\s+') -contains $skWords[1] })
        }
        if ($present) {
            if ($keyFile.Tidy) { Add-KeyLine $authKeys '' }
            Note "already in $authKeys"
        } elseif ($systemKeys) {
            # Only administrators and SYSTEM may hold this file (sshd ignores it otherwise): a new one gets that ACL.
            $new = -not (Test-Path -LiteralPath $authKeys)
            Add-KeyLine $authKeys $serviceKey
            if ($new) {
                $r = Run-Native "$env:WINDIR\System32\icacls.exe" @($authKeys, '/inheritance:r', '/grant', '*S-1-5-32-544:F', '/grant', '*S-1-5-18:F')
                if ($r.Code -ne 0) { Warn "icacls could not restrict $authKeys ($(($r.Err + $r.Out).Trim())); sshd ignores the file until only Administrators and SYSTEM may change it" }
            }
            Note "added to $authKeys"
        } else {
            if (-not (Test-Path -LiteralPath $authKeys)) { New-Item -ItemType Directory -Force -Path (Split-Path -Parent $authKeys) | Out-Null }
            Add-KeyLine $authKeys $serviceKey
            Note "added to $authKeys"
        }

        # -----------------------------------------------------------------------------------------------------------
        Step 'Installing the tunnel'
        if ($gwKeys.Count -gt 0) {
            # Pin the gateway: this alias's lines replaced, every other line kept.
            $keep = @()
            if (Test-Path -LiteralPath $knownHosts) { $keep = @([IO.File]::ReadAllLines($knownHosts) | Where-Object { $_ -and -not $_.StartsWith("$gwAlias ") }) }
            $lines = $keep + @($gwKeys | ForEach-Object { "$gwAlias $_" })
            [IO.File]::WriteAllText($knownHosts, (($lines -join "`n") + "`n"), [Text.Encoding]::ASCII)
            Note "gateway host keys: pinned in $knownHosts"
        }
        $launcher = Join-Path $userSsh "telepy-$installId.ps1"
        # The carrier next to the launcher, named after the install id (the delete removes it with the rest).
        $carrierExe = Join-Path $userSsh "telepy-$installId-ws.exe"
        $viaProxy = @()
        if ($carrier) {
            Install-Carrier $carrier $carrierExe
            # An -Uninstall before this rejoin may have left Windows a sign-in clean-up of this very file: no longer.
            Remove-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\RunOnce' -Name "Telepy cleanup $installId" -ErrorAction SilentlyContinue
            $viaProxy = @('-o', "ProxyCommand=$(Proxy-Command $carrierExe)")
            Note "carrier: $carrierExe"
        } elseif (Test-Path -LiteralPath $carrierExe) {
            # The SSH port only now: an earlier join's carrier goes (renamed if it still runs; the launcher deletes it).
            $old = [IO.Path]::GetFileNameWithoutExtension($carrierExe) + '.old-' + [guid]::NewGuid().ToString('N').Substring(0, 8) + '.exe'
            Rename-Item -LiteralPath $carrierExe -NewName $old -ErrorAction SilentlyContinue
            Remove-Item -LiteralPath (Join-Path $userSsh $old) -Force -ErrorAction SilentlyContinue
        }
        $kind = 'runkey'
        if ($script:Elevated) { $kind = 'task' }
        $sshArgs = Join-Args (@('-F', 'none') + $viaProxy + @('-i', $key, '-o', 'IdentitiesOnly=yes', '-o', 'BatchMode=yes', '-o', 'ExitOnForwardFailure=yes', '-o', 'ServerAliveInterval=30',
            '-o', 'ServerAliveCountMax=3', '-o', 'StrictHostKeyChecking=yes', '-o', "UserKnownHostsFile=$(Ssh-Path $knownHosts)", '-o', "HostKeyAlias=$gwAlias",
            '-E', (Join-Path $userSsh "telepy-$installId.log"), '-p', $gwPort, '-NR', "0:127.0.0.1:$port", "$gwLogin@$gwHost"))
        $taskName = "\Telepy\telepy-$installId"
        $runName = "Telepy tunnel $installId"
        $launch = "-NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$launcher`""
        $text = @"
# Telepy tunnel $installId ('$tunnelName' on $TelepyUrl), written by Telepy's one-command join.
# Keeps the reverse tunnel up: ssh.exe to Telepy's gateway, started again 10 s after it ends.
# Remove it: delete the tunnel in Telepy, or run
#   powershell -NoProfile -ExecutionPolicy Bypass -File "$launcher" -Uninstall
# (the key and its line in the authorized keys file stay, like on Linux).
# telepy-service: $kind
param([switch]`$Uninstall)
`$Self = `$PSCommandPath
`$Ssh = '$($ssh -replace "'", "''")'
`$SshArgs = '$($sshArgs -replace "'", "''")'
`$PidFile = '$((Join-Path $userSsh "telepy-$installId.pid") -replace "'", "''")'
`$Log = '$((Join-Path $userSsh "telepy-$installId.log") -replace "'", "''")'
`$Task = '$taskName'
`$RunName = '$runName'
`$Carrier = '$($carrierExe -replace "'", "''")'
`$UsesCarrier = [bool]$(if ($carrier) { 1 } else { 0 })
$(if ($carrier -and $carrierUa) { "`$env:TELEPY_USER_AGENT = '$carrierUa'" })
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
        Note "launcher: $launcher"
        $ps = Join-Path $env:WINDIR 'System32\WindowsPowerShell\v1.0\powershell.exe'
        $runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
        if ($kind -eq 'task') {
            # A task that starts at boot and runs as this account without storing its password (S4U).
            $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
            $esc = [Security.SecurityElement]::Escape($launch)
            $xml = @"
<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Telepy reverse tunnel $installId ($([Security.SecurityElement]::Escape($tunnelName)))</Description></RegistrationInfo>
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
            $xmlFile = Join-Path $tmp 'task.xml'
            [IO.File]::WriteAllText($xmlFile, $xml, [Text.Encoding]::Unicode)
            $r = Run-Native "$env:WINDIR\System32\schtasks.exe" @('/Create', '/TN', $taskName, '/XML', $xmlFile, '/F')
            if ($r.Code -ne 0) { Die "the scheduled task could not be created: $(($r.Err + $r.Out).Trim())" }
            Note "starts at boot: scheduled task $taskName (runs as $me, password not stored)"
            # The same tunnel set up earlier from a normal window: the task replaces it.
            Remove-ItemProperty -LiteralPath $runKey -Name $runName -ErrorAction SilentlyContinue
            Run-Native "$env:WINDIR\System32\schtasks.exe" @('/End', '/TN', $taskName) | Out-Null
            $r = Run-Native "$env:WINDIR\System32\schtasks.exe" @('/Run', '/TN', $taskName)
            if ($r.Code -ne 0) { Die "the scheduled task could not be started: $(($r.Err + $r.Out).Trim())" }
        } else {
            # Only when the key does not exist: New-Item -Force on an existing key empties it (every other startup item).
            if (-not (Test-Path -LiteralPath $runKey)) { New-Item -Path $runKey | Out-Null }
            Set-ItemProperty -LiteralPath $runKey -Name $runName -Value "`"$ps`" $launch"
            Note "starts when you sign in: $runKey\$runName (open PowerShell as administrator and run the command again to start it at boot instead)"
            Start-Process -FilePath $ps -ArgumentList $launch -WindowStyle Hidden
            if ($env:SSH_CONNECTION) { Warn 'started from an SSH login: Windows ends it when that login ends; it starts again when you sign in on this PC' }
        }

        # -----------------------------------------------------------------------------------------------------------
        Step 'Waiting for Telepy to log in through the tunnel'
        $deadline = (Get-Date).AddSeconds(120)
        $phase = ''; $detail = ''
        while ((Get-Date) -lt $deadline) {
            Start-Sleep -Seconds 3
            try { $st = Http 'POST' '/api/join/status' $tokenBody } catch { continue }
            if ($st -ne 200) { continue }
            $phase = Value 'PHASE'; $detail = Value 'DETAIL'
            if ($phase -eq 'verified' -or $phase -eq 'failed') { break }
        }
        Say ''
        if ($phase -eq 'verified') {
            Say "Done: '$tunnelName' is connected and Telepy can log in as $me."
            if ($webUrl) { Say "  $webUrl" }
            return
        }
        if ($phase -eq 'failed') { Die $detail }
        if ($phase -eq 'connected') { Die "the tunnel is up, but Telepy has not finished checking the login ($detail). Check the device in Telepy: $webUrl" }
        Die "the tunnel did not come up within 120 seconds. Outbound TCP to ${gwHost}:$gwPort must be allowed; the last error of ssh is in $(Join-Path $userSsh "telepy-$installId.log"). The launcher keeps retrying, and Telepy will show the device once it connects."
    } finally {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
}

$failed = $false
try {
    Invoke-TelepyJoin
} catch {
    $failed = $true
    $msg = $_.Exception.Message
    if ($msg -like 'TELEPY-STOP *') { $msg = $msg.Substring(12) } else { $msg = ($_ | Out-String).Trim() }
    Write-Host ''
    Write-Host "error: $msg" -ForegroundColor Red
}
# The elevated window an administrator's join went on in closes at the end: keep it until the result is read.
if ($Relaunched) { Write-Host ''; Read-Host 'Press Enter to close this window' | Out-Null }
if ($failed) { exit 1 }
