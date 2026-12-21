# telepy-remove-tunnel: run by Telepy over SSH when a tunnel is deleted (Windows).
# Same contract as remove_tunnel.sh: find what runs THIS tunnel (matched by its key — the -i file of a
# command — or, for older scripts, its reverse port; nothing else is touched), remove its files now and
# write the stopping part into a one-shot stop script that Telepy starts last. Every result is a line "TELEPY|<kind>|<what>|<detail>".
$ErrorActionPreference = 'SilentlyContinue'
$ProgressPreference = 'SilentlyContinue'
$TunnelId = ${t_id}
$TunnelPort = ${t_port}
$TunnelKey = ${t_key}
$GatewayPort = '${t_gw_port}'
$GatewayKeys = @(${t_gw_keys})
# survey = only list what runs this tunnel ('found' lines); nothing is removed, stopped or scheduled.
$Survey = ${t_survey}
# The install id (empty when none): a Windows join's carrier is ~\.ssh\telepy-<id>-ws.exe. In a relabel (a switch of the
# way in) it is the install being replaced.
$Install = '${t_install}'
# relabel = remove what runs this tunnel except the install that replaces it ($Keep, which just took the tunnel over):
# everything naming telepy-<Keep> is left alone, and the key stays.
$Relabel = ${t_relabel}
$Keep = '${t_keep}'

function Out-Telepy([string]$Kind, [string]$What, [string]$Detail) {
    Write-Output ('TELEPY|{0}|{1}|{2}' -f $Kind, $What, ($Detail -replace '[\r\n]+', ' '))
}
$Hosts = '(localhost|127\.0\.0\.1|\[::1\]|::1):[0-9]+'
# A -R forward of this tunnel's number on a command line (never a -L with the same number).
$ProcRe = '-[A-Za-z]*R ?[''"]?([^ :''"]*:)?' + $TunnelPort + ':' + $Hosts
# The same in a file: also an ssh_config RemoteForward or an older Telepy PowerShell script's $sshRemoteForward.
$FilePortRe = '(-[A-Za-z]*R ?[''"]?([^ :''"]*:)?|RemoteForward\s+([^ :]*:)?|sshRemoteForward = "([^":]*:)?)' + $TunnelPort + ':' + $Hosts
# Any -R forward at all (new scripts ask for 0, so the key tells).
$AnyRRe = '-[A-Za-z]*R ?[''"]?([^ :''"]*:)?[0-9]+:'
# A file runs a reverse tunnel at all: nothing else is ever this tunnel's (a script with -L and the same number, or
# one using the same key for scp, is the person's).
$FileRRe = '(^|\s)-[A-Za-z]*R(\s|[0-9:''"*\[$])|RemoteForward'
# ssh's options are case-sensitive (-r is scp's "recursive", not -R): every option pattern is matched with -cmatch.
$EnvRe = 'SSH_TUNNEL_PORT[=:][" ]*' + $TunnelPort + '([^0-9]|$)'
$ScriptRe = '[A-Za-z]:\\[^"*?<>|]*?\.(ps1|bat|cmd|vbs)'
# A named key: -i only as an option of its own (a file name like telepy-i2345678.known_hosts is not one).
# The wizard's script lists ssh's arguments ('-i', 'C:\O''Brien\id', or with %VARIABLES% expanded on the device:
# '-i', [Environment]::ExpandEnvironmentVariables('%USERPROFILE%\k')); elsewhere the path is quoted (it may hold
# spaces: C:\My Keys\telepy) or bare, where a ' inside it (C:\O'Brien\id) is part of it but one closing a quoted
# argument ('-i ~/.ssh/k') is not.
$KeyRe = '''-i'',\s*(?:\[Environment\]::ExpandEnvironmentVariables\()?''((?:[^'']|'''')+)''|(?:(?<![^\s''"])-i ?|IdentityFile[ =]|KEY_FILE=)(?:"([^"]+)"|''([^'']+)''|([^ ''"](?:[^ ''"]|''(?=[^\s''"]))*))'
function Get-KeyPath($Match) {
    # A PowerShell single-quoted string doubles its quotes (PowerShell takes the typographic U+2018-U+201B for ' too).
    if ($Match.Groups[1].Success) { return $Match.Groups[1].Value -replace '([''\u2018\u2019\u201A\u201B])\1', '$1' }
    foreach ($g in 2, 3, 4) { if ($Match.Groups[$g].Success) { return $Match.Groups[$g].Value } }
    return ''
}

# Expand ~ and %USERPROFILE%-style prefixes.
function Expand-KeyPath([string]$Path) {
    $p = $Path -replace '^~', $HOME -replace '^\$env:USERPROFILE', $HOME -replace '^%USERPROFILE%', $HOME
    return [Environment]::ExpandEnvironmentVariables($p)
}
# Is this private key the tunnel's: the .pub next to it first, else ssh-keygen.
function Test-KeyFile([string]$Path) {
    $f = Expand-KeyPath $Path
    if (-not $f -or -not (Test-Path -LiteralPath $f -PathType Leaf)) { return $false }
    $pub = $f + '.pub'
    if (Test-Path -LiteralPath $pub) {
        $words = ([string](Get-Content -LiteralPath $pub -Raw)).Trim() -split '\s+'
        if ($words.Count -ge 2 -and $words[1] -eq $TunnelKey) { return $true }
    }
    $keygen = Get-Command ssh-keygen -ErrorAction SilentlyContinue
    if (-not $keygen) { return $false }
    $out = [string](& $keygen.Source -y -f $f 2>$null)
    $words = $out.Trim() -split '\s+'
    return ($words.Count -ge 2 -and $words[1] -eq $TunnelKey)
}
# --- which server a text dials ----------------------------------------------------------------------
# The same key may serve two Telepy servers (a Windows join uses one key per account): a text that dials another
# server is never this tunnel's. The host keys it pins decide first, both ways: one of this gateway's pinned = this
# server's (also after its SSH port changed; two servers never share a host key), every pinned key read and none of
# them this gateway's = another server's. Without a verdict there (nothing pinned, a file that is not there, a path
# left unexpanded, a certificate authority), the ports decide: some named, none of them this gateway's = another
# server's. (remove_tunnel.sh lets the port decide first; there the pins can only add.)
$DialPortRes = @(
    '--(?:server|tcp)[''"]?[ =][''"]?[^ ''"]+:([0-9]+)',
    '(?:^|[\s''"=,(@])-p[''"]?,? ?[''"]?([0-9]+)',
    '(?:\bPort[= ][''"]?|SSH_REMOTE_PORT[=:] ?[''"]?)([0-9]+)',
    '\$reverseServerSSHPort = "([0-9]+)"'
)
function Get-DialPorts([string]$Text) {
    foreach ($re in $DialPortRes) { foreach ($m in [regex]::Matches($Text, $re)) { $m.Groups[1].Value } }
}
# The known_hosts files a text names: the wizard script's $knownHosts, ssh's UserKnownHostsFile in each way it is
# written (="…", ='…', the join's \"…\" inside a quoted argument, the whole option quoted, bare), the built-in client's
# --known-hosts. A form that only catches a stray quote or backslash gives nothing.
function Get-KnownHostsFiles([string]$Text) {
    $vals = @()
    $kh = [regex]::Match($Text, '\$knownHosts = "([^"]+)"')
    if ($kh.Success) { $vals += $kh.Groups[1].Value }
    foreach ($re in @(
            'UserKnownHostsFile=\\?(?<q>["''])(?<v>(?:(?!\\?\k<q>).)+)\\?\k<q>',
            '"UserKnownHostsFile=(?<v>[^"]+)"',
            '(?<!")UserKnownHostsFile=(?<v>[^''"`\s$\\][^''"`\s]*)',
            '--known-hosts[''"]?[ =][''"]?(?<v>[^ ''"]+)')) {
        foreach ($m in [regex]::Matches($Text, $re)) { $vals += $m.Groups['v'].Value }
    }
    $vals | ForEach-Object { $_.Trim().Trim('"').TrimEnd('\') } | Where-Object { $_ } | Select-Object -Unique
}
# The keys pinned for $Alias (none = every line) in a known_hosts text; "CA" for a certificate authority (no verdict).
function Get-PinnedKeys([string]$Known, [string]$Alias) {
    foreach ($line in ($Known -split "`r?`n")) {
        $w = @($line.Trim() -split '\s+' | Where-Object { $_ })
        if ($w.Count -lt 2 -or $w[0].StartsWith('#') -or $w[0] -eq '@revoked') { continue }
        if ($w[0] -eq '@cert-authority') { 'CA'; continue }
        $i = -1
        for ($j = 0; $j -lt $w.Count; $j++) { if ($w[$j] -match '^(ssh-(rsa|dss|ed25519)|ecdsa-sha2-nistp(256|384|521)|sk-(ssh-ed25519|ecdsa-sha2-nistp256)@openssh\.com)$') { $i = $j; break } }
        if ($i -lt 0 -or $i + 1 -ge $w.Count -or $w[$i + 1] -notmatch '^AAAA[A-Za-z0-9+/=]+$') { continue }
        if ($Alias -and $i -gt 0 -and -not (@($w[0] -split ',') -contains $Alias)) { continue }
        $w[$i + 1]
    }
}
# What the pinned host keys say: 'ours', 'other', or '' (no verdict). 'ours' needs a HostKeyAlias: without one, a
# shared known_hosts file holds this gateway's lines next to another server's, so a match proves nothing. $Mine = this
# account's own text: only then do ~ and %USERPROFILE% mean this account's home (another account's process or file is
# read by full paths only).
function Get-PinVerdict([string]$Text, [bool]$Mine) {
    if ($GatewayKeys.Count -eq 0) { return '' }
    $files = @(Get-KnownHostsFiles $Text)
    if ($files.Count -eq 0) { return '' }
    $alias = [regex]::Match($Text, 'HostKeyAlias[= ]\\?["'']?([^\s"''\\]+)')
    $keys = @()
    foreach ($f in $files) {
        if (-not $Mine -and $f -notmatch '^[A-Za-z]:[\\/]') { return '' }
        $path = Expand-KeyPath $f
        if (-not $path -or $path -match '[$%~]' -or -not (Test-Path -LiteralPath $path -PathType Leaf)) { return '' }
        $keys += @(Get-PinnedKeys ([string](Get-Content -LiteralPath $path -Raw)) $(if ($alias.Success) { $alias.Groups[1].Value } else { '' }))
    }
    if ($keys.Count -eq 0 -or $keys -contains 'CA') { return '' }
    foreach ($k in $keys) { if ($GatewayKeys -contains $k) { if ($alias.Success) { return 'ours' } else { return '' } } }
    return 'other'
}
function Test-OtherServer([string]$Text, [bool]$Mine) {
    $pin = Get-PinVerdict $Text $Mine
    if ($pin) { return ($pin -eq 'other') }
    if (-not $GatewayPort) { return $false }
    $ports = @(Get-DialPorts $Text)
    return ($ports.Count -gt 0 -and -not ($ports -contains $GatewayPort))
}
# What dials another server is kept, and so is the key it uses. Collected here and printed before the keys step:
# output written inside a function that answers a condition becomes part of its answer. A hashtable, not a
# variable set through $script:, because Telepy runs this script as a scriptblock, where $script: is another scope.
$OtherSaid = New-Object System.Collections.Generic.List[string]
$KeyElsewhere = @{ Yes = $false }
# Does this text (of $Label: a file's path, "<pid> <command line>", "docker <name>") dial another server? Then it is
# noted, and when it uses this tunnel's key, the key stays (a text matched by the old reverse number alone may use
# another key).
function Test-Foreign([string]$Text, [bool]$Mine, [string]$Label) {
    if (-not (Test-OtherServer $Text $Mine)) { return $false }
    $port = @(Get-DialPorts $Text | Select-Object -First 1)
    $line = $Label -replace '[\r\n]+', ' '
    if ($line.Length -gt 400) { $line = $line.Substring(0, 400) }
    if ($port.Count) { $line += " (port $($port[0]))" }
    if (-not $OtherSaid.Contains($line)) { $OtherSaid.Add($line) }
    $usesKey = $(if ($Mine) { Test-UsesKey $Text } else { Test-UsesKeyFullPath $Text })
    if ($usesKey) { $KeyElsewhere.Yes = $true }
    return $true
}
# Does this text refer to the tunnel's key?
function Test-UsesKey([string]$Text) {
    foreach ($m in [regex]::Matches([string]$Text, $KeyRe)) { if (Test-KeyFile (Get-KeyPath $m)) { return $true } }
    return $false
}
# The same for another account's process: only a full path counts (~ or a relative path is that account's, not ours).
function Test-UsesKeyFullPath([string]$Text) {
    foreach ($m in [regex]::Matches([string]$Text, $KeyRe)) {
        $k = Get-KeyPath $m
        if ($k -match '^[A-Za-z]:[\\/]' -and (Test-KeyFile $k)) { return $true }
    }
    return $false
}
# No key named: ssh offers this account's default keys.
function Test-DefaultKeys {
    foreach ($n in 'id_rsa', 'id_ecdsa', 'id_ecdsa_sk', 'id_ed25519', 'id_ed25519_sk', 'id_xmss', 'id_dsa') {
        if (Test-KeyFile (Join-Path $HOME ".ssh\$n")) { return $true }
    }
    return $false
}
# Is this ssh (a command line, or the wizard's script) going to this Telepy's gateway: the telepy@ login, the
# gateway's port as ssh's own -p, and the gateway's pinned host key in the known_hosts file it names. An older,
# unpinned Telepy script says StrictHostKeyChecking=no instead. Without the gateway's port nothing matches.
function Test-Gateway([string]$Text) {
    if (-not $GatewayPort) { return $false }
    if ($Text -notmatch '(^|[\s"''])telepy@') { return $false }
    $port = ($Text -cmatch ('(^|\s)-p ?[''"]?' + $GatewayPort + '([''"\s]|$)')) -or ($Text -cmatch ('\$reverseServerSSHPort = "' + $GatewayPort + '"'))
    # This gateway's host key pinned under its alias: this server's, also after its SSH port changed.
    if (-not $port -and (Get-PinVerdict $Text $true) -eq 'ours') { return $true }
    if (-not $port) { return $false }
    # The wizard's script names the file in $knownHosts (its UserKnownHostsFile option then says `"$knownHosts`");
    # a running ssh has the expanded path on its command line.
    $kh = [regex]::Match($Text, '\$knownHosts = "([^"]+)"')
    # On a command line the path may hold spaces (C:\Users\John Smith): the whole argument or the value is quoted then.
    foreach ($re in @('UserKnownHostsFile=\\"([^"\\]+)\\"', '"UserKnownHostsFile=([^"]+)"', 'UserKnownHostsFile=\\?["'']([^"'']+)\\?["'']', 'UserKnownHostsFile=([^''"`\s$][^''"`\s]*)')) {
        if (-not $kh.Success) { $kh = [regex]::Match($Text, $re) }
    }
    if (-not $kh.Success -or $GatewayKeys.Count -eq 0) { return ($Text -match 'StrictHostKeyChecking=no') -or ($GatewayKeys.Count -eq 0) }
    $file = Expand-KeyPath $kh.Groups[1].Value
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { return $false }
    $known = [string](Get-Content -LiteralPath $file -Raw)
    foreach ($k in $GatewayKeys) { if ($k -and $known.Contains($k)) { return $true } }
    return $false
}
# Does this text use the tunnel's key: a named key that is it; or, with no key named, this account's default key —
# only for this account's own processes and files, and only for an ssh to this Telepy's gateway (the web wizard's
# PowerShell script names no key: found by the Windows lab).
function Test-UsesKeyOrDefault([string]$Text, [bool]$Mine) {
    if ([regex]::IsMatch([string]$Text, $KeyRe)) { return Test-UsesKey $Text }
    if (-not $Mine -or -not (Test-Gateway $Text)) { return $false }
    return Test-DefaultKeys
}
# The web wizard's PowerShell tunnel script (powershell_template.ps1): -R 0, its key not named.
$TemplateRe = '\$sshRemoteForward = "\*:0:'
# A file of this tunnel: it runs a reverse tunnel, and that forward carries its number (older scripts) or it uses its
# key; the wizard's own script by the account's default key.
function Test-Port([string]$Path) {
    if (-not $Path -or -not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $false }
    $text = [string](Get-Content -LiteralPath $Path -Raw)
    if ((Test-Kept $Path) -or (Test-Kept $text)) { return $false }
    if ($text -match $EnvRe) { return -not (Test-Foreign $text $true $Path) }
    if ($text -cnotmatch $FileRRe) { return $false }
    $ours = ($text -cmatch $FilePortRe) -or (Test-UsesKey $text) -or (($text -cmatch $TemplateRe) -and (Test-UsesKeyOrDefault $text $true))
    if ($ours -and (Test-Foreign $text $true $Path)) { return $false }
    return $ours
}
# A command line of this tunnel: -R with its number, any -R plus its key, or pointing at its script (never -L only).
function Test-Command([string]$Text) {
    if (-not $Text -or (Test-Kept $Text)) { return $false }
    if (($Text -cmatch $ProcRe) -or (($Text -cmatch $AnyRRe) -and (Test-UsesKey $Text))) { return -not (Test-Foreign $Text $true $Text) }
    foreach ($m in [regex]::Matches($Text, $ScriptRe)) { if (Test-Port $m.Value) { return $true } }
    return $false
}
function Quote([string]$Value) { "'" + ($Value -replace "'", "''") + "'" }
# In a relabel: does this text (a command line, a script path, a task's action) belong to the new install?
function Test-Kept([string]$Text) {
    $Keep -match '^[a-z0-9]+$' -and $Text -match ('telepy-' + $Keep + '(?![a-z0-9])')
}

$Me = [Environment]::UserName
$IsAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
Out-Telepy 'platform' 'Windows' ('{0} root={1}' -f $Me, [int]$IsAdmin)

$Stop = New-Object System.Collections.Generic.List[string]
$Late = New-Object System.Collections.Generic.List[string]
$Pids = New-Object System.Collections.Generic.List[string]
$Scripts = New-Object System.Collections.Generic.List[string]
function Add-Stop([string]$Line, [string]$What, [string]$Detail) { if ($Survey) { return }; $Stop.Add($Line); Out-Telepy 'scheduled' $What $Detail }
function Remove-TelepyFile([string]$Path, [string]$What) {
    if ($Survey -or -not (Test-Path -LiteralPath $Path)) { return }
    Remove-Item -LiteralPath $Path -Force
    if (Test-Path -LiteralPath $Path) { Out-Telepy 'needs_root' $What ('Remove-Item -Force {0}  (as Administrator)' -f (Quote $Path)) }
    else { Out-Telepy 'removed' $What $Path }
}
function Add-Script([string]$Text) {
    foreach ($m in [regex]::Matches([string]$Text, $ScriptRe)) {
        if ((Test-Port $m.Value) -and -not $Scripts.Contains($m.Value)) { $Scripts.Add($m.Value) }
    }
}

# --- processes: ssh.exe running this tunnel, and the PowerShell loop of the Telepy script around it ----
Out-Telepy 'step' 'processes' ''
# Read with NtQueryInformationProcess (command line, parent) and the process token (whose it is): it needs only
# PROCESS_QUERY_LIMITED_INFORMATION, so it works for a plain account, whom WMI refuses over SSH (the Windows lab),
# and for administrators alike. CIM only when that cannot be compiled; then no process counts as this account's.
$ProcSource = @'
using System;
using System.Runtime.InteropServices;
using System.Security.Principal;
public static class TelepyProcInfo {
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("ntdll.dll")] static extern int NtQueryInformationProcess(IntPtr h, int cls, IntPtr buf, int len, out int ret);
    [DllImport("advapi32.dll")] static extern bool OpenProcessToken(IntPtr p, uint access, out IntPtr token);
    [DllImport("advapi32.dll")] static extern bool GetTokenInformation(IntPtr token, int cls, IntPtr buf, int len, out int ret);
    static IntPtr Query(int pid, int cls, int size, out int len) {
        len = 0;
        IntPtr h = OpenProcess(0x1000, false, pid);
        if (h == IntPtr.Zero) return IntPtr.Zero;
        try {
            if (size == 0) { NtQueryInformationProcess(h, cls, IntPtr.Zero, 0, out size); if (size <= 0) return IntPtr.Zero; }
            IntPtr buf = Marshal.AllocHGlobal(size);
            if (NtQueryInformationProcess(h, cls, buf, size, out len) != 0) { Marshal.FreeHGlobal(buf); return IntPtr.Zero; }
            return buf;
        } finally { CloseHandle(h); }
    }
    public static string CommandLine(int pid) {
        int len; IntPtr buf = Query(pid, 60, 0, out len);
        if (buf == IntPtr.Zero) return null;
        try { int n = Marshal.ReadInt16(buf) & 0xFFFF; IntPtr text = Marshal.ReadIntPtr(buf, IntPtr.Size); return text == IntPtr.Zero ? null : Marshal.PtrToStringUni(text, n / 2); }
        finally { Marshal.FreeHGlobal(buf); }
    }
    public static int Parent(int pid) {
        int len; IntPtr buf = Query(pid, 0, IntPtr.Size * 6, out len);
        if (buf == IntPtr.Zero) return 0;
        try { return (int)(long)Marshal.ReadIntPtr(buf, IntPtr.Size * 5); }
        finally { Marshal.FreeHGlobal(buf); }
    }
    public static bool IsMine(int pid) {
        IntPtr h = OpenProcess(0x1000, false, pid);
        if (h == IntPtr.Zero) return false;
        try {
            IntPtr token;
            if (!OpenProcessToken(h, 8, out token)) return false;
            try {
                int len; GetTokenInformation(token, 1, IntPtr.Zero, 0, out len);
                if (len <= 0) return false;
                IntPtr buf = Marshal.AllocHGlobal(len);
                try {
                    if (!GetTokenInformation(token, 1, buf, len, out len)) return false;
                    return new SecurityIdentifier(Marshal.ReadIntPtr(buf)).Equals(WindowsIdentity.GetCurrent().User);
                } finally { Marshal.FreeHGlobal(buf); }
            } finally { CloseHandle(token); }
        } finally { CloseHandle(h); }
    }
}
'@
$ProcNotes = New-Object System.Collections.Generic.List[string]
function Get-TelepyProcesses {
    try {
        Add-Type -TypeDefinition $ProcSource -ErrorAction Stop
        return @(Get-Process | ForEach-Object {
            $t = 0; try { $t = $_.StartTime.Ticks } catch { $t = 0 }
            [pscustomobject]@{ ProcessId = [int]$_.Id; ParentProcessId = [TelepyProcInfo]::Parent($_.Id); Name = $_.ProcessName + '.exe'; CommandLine = [string][TelepyProcInfo]::CommandLine($_.Id); Mine = [TelepyProcInfo]::IsMine($_.Id); Start = $t }
        })
    } catch { $ProcNotes.Add('could not compile the process reader: ' + $_) }
    try {
        return @(Get-CimInstance Win32_Process -ErrorAction Stop | ForEach-Object {
            $t = 0; try { $t = (Get-Process -Id $_.ProcessId -ErrorAction Stop).StartTime.Ticks } catch { $t = 0 }
            [pscustomobject]@{ ProcessId = [int]$_.ProcessId; ParentProcessId = [int]$_.ParentProcessId; Name = [string]$_.Name; CommandLine = [string]$_.CommandLine; Mine = $false; Start = $t }
        })
    } catch { $ProcNotes.Add('WMI: ' + $_) }
    return @()
}
$NearDirs = @($HOME, (Join-Path $HOME 'Desktop'), (Join-Path $HOME 'Downloads'), (Join-Path $HOME 'Documents'))
$Procs = @(Get-TelepyProcesses)
if ($ProcNotes.Count) { Out-Telepy 'note' 'processes' ('as {0}: {1}' -f $Me, ($ProcNotes -join '; ')) }
$ById = @{}
foreach ($p in $Procs) { $ById[[int]$p.ProcessId] = $p }
foreach ($p in $Procs) {
    $cl = [string]$p.CommandLine
    if (-not $cl -or $cl -notmatch 'ssh' -or $cl -match 'telepy-remove-tunnel|telepy-stop-' -or (Test-Kept $cl)) { continue }
    # This account's own process; another account's only by the tunnel's key named on its command line (an
    # administrator sees everyone's).
    if ($p.Mine) { $hit = ($cl -cmatch $ProcRe) -or (($cl -cmatch $AnyRRe) -and (Test-UsesKeyOrDefault $cl $true)) }
    else { $hit = ($cl -cmatch $AnyRRe) -and (Test-UsesKeyFullPath $cl) }
    if (-not $hit) { continue }
    if (Test-Foreign $cl ([bool]$p.Mine) ('{0} {1}' -f $p.ProcessId, $cl)) { continue }
    Out-Telepy 'found' 'process' ('{0} {1}' -f $p.ProcessId, $cl)
    # Stopped only if it is still the same process then (a PID can be reused): its start time must be readable.
    if (-not $p.Start) { if (-not $Survey) { Out-Telepy 'needs_root' 'process' ('Stop-Process -Id {0} -Force  (its start time could not be read, so Telepy did not stop it)' -f $p.ProcessId) }; continue }
    $Pids.Add(('{0}:{1}' -f $p.ProcessId, $p.Start))
    $parent = $ById[[int]$p.ParentProcessId]
    if (-not $parent -or $parent.Name -notmatch '^(powershell|pwsh)\.exe$') { continue }
    # The template loop restarts ssh after 5 s: stop it first — but only a PowerShell that runs a script of this
    # tunnel, never a window someone typed the ssh into.
    $loop = @([regex]::Matches([string]$parent.CommandLine, $ScriptRe) | ForEach-Object { $_.Value } | Where-Object { Test-Port $_ })
    # The wizard's one-time command runs '.\telepy-tunnel-<install id>.ps1' ('-<tunnel id>' or none before) from the
    # folder it was pasted in: the home folder for a new window or an SSH login, else one of the folders the clean-up
    # looks in below.
    if ($parent.Mine -and [string]$parent.CommandLine -match 'telepy-tunnel(-[0-9a-z]+)?\.ps1') {
        $name = $Matches[0]
        foreach ($dir in $NearDirs) { $f = Join-Path $dir $name; if (Test-Port $f) { $loop += $f } }
    }
    if ($loop.Count -eq 0) {
        Out-Telepy 'kept' 'process' ('{0} (the PowerShell around it runs no script of this tunnel)' -f $parent.ProcessId)
        continue
    }
    Out-Telepy 'found' 'loop' ('{0} {1}' -f $parent.ProcessId, [string]$parent.CommandLine)
    if (-not $parent.Start) { if (-not $Survey) { Out-Telepy 'needs_root' 'loop' ('Stop-Process -Id {0} -Force  (its start time could not be read)' -f $parent.ProcessId) } }
    else { $Pids.Insert(0, ('{0}:{1}' -f $parent.ProcessId, $parent.Start)) }
    foreach ($f in $loop) { if (-not $Scripts.Contains($f)) { $Scripts.Add($f) } }
}

# --- scheduled tasks -------------------------------------------------------------------------------
Out-Telepy 'step' 'scheduled tasks' ''
foreach ($t in @(Get-ScheduledTask)) {
    $text = (@($t.Actions) | ForEach-Object { '{0} {1}' -f $_.Execute, $_.Arguments }) -join ' '
    if (-not (Test-Command $text)) { continue }
    Out-Telepy 'found' 'task' ($t.TaskPath + $t.TaskName)
    Add-Script $text
    if ($Survey) { continue }
    Unregister-ScheduledTask -TaskName $t.TaskName -TaskPath $t.TaskPath -Confirm:$false
    if (Get-ScheduledTask -TaskName $t.TaskName -TaskPath $t.TaskPath) {
        Out-Telepy 'needs_root' 'task' ('Unregister-ScheduledTask -TaskName {0} -Confirm:$false  (as Administrator)' -f (Quote $t.TaskName))
    } else {
        Out-Telepy 'removed' 'task' ($t.TaskPath + $t.TaskName)
    }
}

# --- services (sc.exe / NSSM wrappers) --------------------------------------------------------------
Out-Telepy 'step' 'services' ''
foreach ($s in @(Get-CimInstance Win32_Service)) {
    $params = [string](Get-ItemProperty -LiteralPath ('HKLM:\SYSTEM\CurrentControlSet\Services\{0}\Parameters' -f $s.Name)).AppParameters
    $text = [string]$s.PathName + ' ' + $params
    if (-not (Test-Command $text)) { continue }
    Out-Telepy 'found' 'service' $s.Name
    Add-Script $text
    if ($Survey) { continue }
    if ($IsAdmin) {
        Add-Stop ('Stop-Service -Name {0} -Force; sc.exe delete {0} | Out-Null' -f (Quote $s.Name)) 'stop' ('service ' + $s.Name)
    } else {
        Out-Telepy 'needs_root' 'service' ('sc.exe stop {0} & sc.exe delete {0}  (as Administrator)' -f $s.Name)
    }
}

# --- Run keys --------------------------------------------------------------------------------------
Out-Telepy 'step' 'run keys' ''
foreach ($rk in @('HKCU:\Software\Microsoft\Windows\CurrentVersion\Run', 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Run')) {
    $props = Get-ItemProperty -LiteralPath $rk
    if (-not $props) { continue }
    foreach ($prop in @($props.PSObject.Properties)) {
        if ($prop.Name -like 'PS*') { continue }
        if (-not (Test-Command ([string]$prop.Value))) { continue }
        Out-Telepy 'found' 'run-key' ($rk + '\' + $prop.Name)
        Add-Script $prop.Value
        if ($Survey) { continue }
        Remove-ItemProperty -LiteralPath $rk -Name $prop.Name
        if ($null -ne (Get-ItemProperty -LiteralPath $rk -Name $prop.Name)) {
            Out-Telepy 'needs_root' 'run-key' ('Remove-ItemProperty -LiteralPath {0} -Name {1}  (as Administrator)' -f (Quote $rk), (Quote $prop.Name))
        } else {
            Out-Telepy 'removed' 'run-key' ($rk + '\' + $prop.Name)
        }
    }
}

# --- Startup folders ---------------------------------------------------------------------------------
Out-Telepy 'step' 'startup folders' ''
$Shell = New-Object -ComObject WScript.Shell
foreach ($dir in @([Environment]::GetFolderPath('Startup'), [Environment]::GetFolderPath('CommonStartup'))) {
    if (-not $dir) { continue }
    foreach ($f in @(Get-ChildItem -LiteralPath $dir -File)) {
        $hit = $false
        if ($f.Extension -eq '.lnk' -and $Shell) {
            $lnk = $Shell.CreateShortcut($f.FullName)
            $text = '{0} {1}' -f $lnk.TargetPath, $lnk.Arguments
            $hit = Test-Command $text
            if ($hit) { Add-Script $text }
        } elseif ($f.Extension -match '^\.(ps1|bat|cmd|vbs)$') {
            $hit = Test-Port $f.FullName
        }
        if (-not $hit) { continue }
        Out-Telepy 'found' 'startup' $f.FullName
        Remove-TelepyFile $f.FullName 'startup'
    }
}

# --- Docker (docker run / docker compose templates) -------------------------------------------------
Out-Telepy 'step' 'docker' ''
if (Get-Command docker -ErrorAction SilentlyContinue) {
    $ids = @(docker ps -aq 2>$null)
    if ($LASTEXITCODE -ne 0) {
        Out-Telepy 'note' 'docker' ('could not list containers as {0}; a telepy-tunnel container, if any, is left running' -f $Me)
    }
    foreach ($c in $ids) {
        $envs = @(docker inspect -f '{{range .Config.Env}}{{println .}}{{end}}' $c 2>$null)
        # Mounts as JSON: Windows PowerShell drops the inner quotes of '{{if eq .Destination "/id_rsa"}}'.
        # ForEach-Object unrolls the array Windows PowerShell's ConvertFrom-Json hands on as one object.
        $mounts = @([string](docker inspect -f '{{json .Mounts}}' $c 2>$null) | ConvertFrom-Json | ForEach-Object { $_ })
        $dkKey = [string](@($mounts | Where-Object { $_.Destination -eq '/id_rsa' } | ForEach-Object { $_.Source }) | Select-Object -First 1)
        $dkKh = [string](@($mounts | Where-Object { $_.Destination -eq '/known_hosts' } | ForEach-Object { $_.Source }) | Select-Object -First 1)
        if (-not ($envs | Where-Object { $_ -match ('^SSH_TUNNEL_PORT=' + $TunnelPort + '$') })) {
            # New containers: the key mounted at /id_rsa is the tunnel's.
            if (-not $dkKey -or -not (Test-KeyFile $dkKey.Trim())) { continue }
        }
        $cname = ([string](docker inspect -f '{{.Name}}' $c 2>$null)).TrimStart('/')
        # The server it dials: its environment names the port, the known_hosts it mounts pins the host keys.
        $dkText = (@($envs) -join "`n") + $(if ($dkKh) { "`nUserKnownHostsFile='$dkKh'" } else { '' }) + $(if ($dkKey) { "`nKEY_FILE='$dkKey'" } else { '' })
        if (Test-Foreign $dkText $true ('docker ' + $cname)) { continue }
        Out-Telepy 'found' 'docker' $cname
        Add-Stop ('docker rm -f {0} | Out-Null' -f $c) 'stop' ('docker ' + $cname)
        # Labels as JSON too (the same quoting).
        $labels = [string](docker inspect -f '{{json .Config.Labels}}' $c 2>$null) | ConvertFrom-Json
        # A compose project of this install's own (-p telepy-<id>) leaves its network behind; a folder's may be shared.
        $project = ([string]$labels.'com.docker.compose.project').Trim()
        if ($project -cmatch '^telepy-[a-z0-9]{8}$' -and -not $Survey) {
            $Late.Add(('docker network rm {0}_default 2>$null | Out-Null' -f $project))
            Out-Telepy 'scheduled' 'log' ('network {0}_default' -f $project)
        }
        # The host keys file a one-time compose install wrote next to its file (named after the install).
        if ($dkKh -and ([IO.Path]::GetFileName($dkKh) -cmatch '^telepy-[a-z0-9]{8}\.known_hosts$') -and (Test-Path -LiteralPath $dkKh -PathType Leaf)) {
            if ($Survey) { Out-Telepy 'found' 'file' $dkKh } else { Remove-TelepyFile $dkKh 'file' }
        }
        $compose = [string]$labels.'com.docker.compose.project.config_files'
        foreach ($cf in ($compose -split ',')) { if (Test-Port $cf.Trim()) { if ($Survey) { Out-Telepy 'found' 'file' $cf.Trim() } else { Remove-TelepyFile $cf.Trim() 'file' } } }
        if ($Survey) { continue }
        $Late.Add('docker image rm jnovack/autossh:latest 2>$null | Out-Null')
        Out-Telepy 'scheduled' 'log' 'image jnovack/autossh (only if no other container uses it)'
    }
}

# --- scripts: the ones the loop / tasks ran, and downloaded copies near the user ----------------------
Out-Telepy 'step' 'scripts' ''
foreach ($dir in $NearDirs) {
    if (-not (Test-Path -LiteralPath $dir -PathType Container)) { continue }
    foreach ($f in @(Get-ChildItem -Path (Join-Path $dir '*') -File -Include *.ps1, *.bat, *.cmd, *.sh, *.yml)) {
        if ((Test-Port $f.FullName) -and -not $Scripts.Contains($f.FullName)) { $Scripts.Add($f.FullName) }
    }
}
foreach ($s in $Scripts) {
    Out-Telepy 'found' 'script' $s
    Remove-TelepyFile $s 'file'
}

# --- this tunnel's key -------------------------------------------------------------------------------
foreach ($o in $OtherSaid) { Out-Telepy 'kept' 'other-server' $o }
Out-Telepy 'step' 'keys' ''
foreach ($k in @(Get-ChildItem -LiteralPath (Join-Path $HOME '.ssh') -File -Filter 'telepy_tunnel_*')) {
    if ($k.Extension -eq '.pub') { continue }
    $pub = $k.FullName + '.pub'
    if (-not (Test-Path -LiteralPath $pub)) { continue }
    $words = ([string](Get-Content -LiteralPath $pub -Raw)).Trim() -split '\s+'
    if ($words.Count -ge 2 -and $words[1] -eq $TunnelKey) {
        # The install that replaces this one uses it.
        if ($Relabel) { Out-Telepy 'kept' 'key' ($k.FullName + ' (the new install uses it)'); continue }
        # A tunnel to another server uses it too: it stays (that tunnel would stop without it).
        if ($KeyElsewhere.Yes) {
            Out-Telepy 'note' 'key-shared' $k.FullName
            if (-not $Survey) { Out-Telepy 'kept' 'key' ($k.FullName + ' (a tunnel to another server uses it too)') }
            continue
        }
        if ($Survey) { Out-Telepy 'found' 'key' $k.FullName; continue }
        Remove-TelepyFile $k.FullName 'key'
        Remove-TelepyFile $pub 'key'
    } else {
        Out-Telepy 'kept' 'key' ($k.FullName + " (another tunnel's key)")
    }
}

# --- the join's carrier: removed by the stop script, once the ssh using it has been stopped ------------------
Out-Telepy 'step' 'carrier' ''
if ($Install -match '^[a-z0-9]+$') {
    # The carrier and old copies a rejoin left (telepy-<id>-ws.old-*.exe). Windows renames a running program but will
    # not delete it, and a plain account's stop script may end with the connection before its last line: renamed now
    # (same folder), deleted by the stop script once the ssh using it has stopped; a later delete takes what is left.
    $dir = Join-Path $HOME '.ssh'
    $car = Join-Path $dir "telepy-$Install-ws.exe"
    $copies = @(Get-ChildItem -LiteralPath $dir -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -like "telepy-$Install-ws.old-*.exe" -or $_.Name -eq "telepy-$Install-ws.new.exe" } | ForEach-Object { $_.FullName })
    if (Test-Path -LiteralPath $car) {
        if ($Survey) { Out-Telepy 'found' 'carrier' $car }
        else {
            $aside = Join-Path $dir ("telepy-$Install-ws.old-" + [guid]::NewGuid().ToString('N').Substring(0, 8) + '.exe')
            Rename-Item -LiteralPath $car -NewName (Split-Path -Leaf $aside) -ErrorAction SilentlyContinue
            if (Test-Path -LiteralPath $car) { $aside = $car }
            $copies += $aside
            # Its launcher may still run until the stop script ends it, and puts a missing carrier back from its
            # newest copy: the stop script removes the original name too.
            if ($aside -ne $car) { $copies += $car }
            Out-Telepy 'scheduled' 'carrier' $car
        }
    }
    foreach ($c in $copies) {
        if ($Survey) { Out-Telepy 'found' 'carrier' $c } else { $Late.Add(('Remove-Item -LiteralPath {0} -Force' -f (Quote $c))) }
    }
    # Its pid file, its ssh log and the host keys file of its own (a switch writes one): after its processes stopped.
    foreach ($n in @("telepy-$Install.pid", "telepy-$Install.log", "telepy-$Install.known_hosts")) {
        $f = Join-Path $dir $n
        if (-not (Test-Path -LiteralPath $f -PathType Leaf)) { continue }
        if ($Survey) { Out-Telepy 'found' 'file' $f } else { $Late.Add(('Remove-Item -LiteralPath {0} -Force' -f (Quote $f))); Out-Telepy 'scheduled' 'file' $f }
    }
    if (-not $Survey -and $copies.Count -gt 0) {
        # In case the stop script ends before its last line: Windows deletes them at the next sign-in (RunOnce runs a
        # command once and removes its own value; a deleted file is no error to del).
        # One wildcard for the carrier and its copies (a RunOnce command may be 260 characters at most).
        $del = 'cmd.exe /c del /f /q "' + (Join-Path $dir "telepy-$Install-ws*.exe") + '"'
        $ro = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\RunOnce'
        if (-not (Test-Path -LiteralPath $ro)) { New-Item -Path $ro -Force | Out-Null }
        Set-ItemProperty -LiteralPath $ro -Name "Telepy cleanup $Install" -Value $del
        # The stop script got to its end: the copies are gone, so the value goes too.
        $list = ($copies | ForEach-Object { Quote $_ }) -join ', '
        $Late.Add(('if (-not (@({0}) | Where-Object {{ Test-Path -LiteralPath $_ }})) {{ Remove-ItemProperty -LiteralPath {1} -Name {2} }}' -f $list, (Quote $ro), (Quote "Telepy cleanup $Install")))
    }
}

# --- the stop script: processes last, parents (the loop) first --------------------------------------
Out-Telepy 'step' 'stop script' ''
if (-not $Survey -and $Pids.Count -gt 0) {
    # Each PID with its start time, checked again right before: a PID freed in the meantime may be someone else's.
    $list = ($Pids | ForEach-Object { "'" + $_ + "'" }) -join ','
    Add-Stop ('foreach ($x in @({0})) {{ $i, $t = $x -split '':''; $q = Get-Process -Id ([int]$i) -ErrorAction SilentlyContinue; if ($q -and $q.StartTime.Ticks -eq [int64]$t) {{ Stop-Process -Id $q.Id -Force }} }}' -f $list) 'stop' ('processes ' + (($Pids | ForEach-Object { ($_ -split ':')[0] }) -join ' '))
}
if ($Stop.Count + $Late.Count -gt 0) {
    $path = Join-Path ([IO.Path]::GetTempPath()) ('telepy-stop-{0}-{1}.ps1' -f $TunnelId, [guid]::NewGuid().ToString('N').Substring(0, 8))
    # It deletes itself first (PowerShell has read the whole file by then): run inside the SSH session, it is ended
    # together with the ssh it stops.
    $body = @('# telepy-remove-tunnel stop script (deletes itself)', '$ErrorActionPreference = ''SilentlyContinue''', 'Remove-Item -LiteralPath $PSCommandPath -Force', 'Start-Sleep -Seconds 2') + $Stop + @('Start-Sleep -Seconds 1') + $Late
    Set-Content -LiteralPath $path -Value $body -Encoding UTF8
    if (Test-Path -LiteralPath $path) { Out-Telepy 'stopscript' 'ps1' $path } else { Out-Telepy 'failed' 'stopscript' $path }
}
Out-Telepy 'done' 'Windows' $Me
