# 啟動腳本自己的 -Uninstall，在真的 Windows 上單獨跑（不需要 Telepy 伺服器）：真的工作排程、真的管理員金鑰檔、
# Windows PowerShell 5.1、真的主控台。由 .github/workflows/windows-lab.yml 的 launcher job 在 Windows Server 2025 與
# Windows 11（ARM64）各跑一次（pwsh 7，已提權）。
#   1. 管理員在主控台回答兩個問題；
#   2. 另一個管理員帳號（受 UAC 管的一般管理員；runner 自己的帳號不受管）以提權身分裝好，再用沒有提權的視窗跑 -Keys：
#      動不了的東西要說清楚，不能悄悄留下。
# 「告訴 Telepy」這裡不測（沒有 gateway：那一次登入等 15 秒後放棄）；那在整套實驗室的步驟裡。
#
# The launcher's own -Uninstall on real Windows, by itself (no Telepy server): a real scheduled task, the real
# administrators' keys file, Windows PowerShell 5.1, a real console. Run by the `launcher` job of
# .github/workflows/windows-lab.yml on Windows Server 2025 and on Windows 11 (ARM64), in pwsh 7, elevated.
#   1. an administrator at a console answers the two questions;
#   2. another administrator (an ordinary one, whom UAC filters; the runner's own account is exempt) installs elevated,
#      then runs -Keys in a window that is not elevated: what it cannot touch must be said, never left behind in silence.
# Telling Telepy is not tested here (there is no gateway: that one login gives up after 15 s); the full lab has it.
param([string]$Logs = (Join-Path $PSScriptRoot '..\..\launcher-logs'))
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
# 這支腳本會改寫真的 administrators_authorized_keys、建一個管理員帳號、清掉 .ssh 裡的 telepy_tunnel_ed25519：只在用完就丟
# 的 runner 上跑。/ This overwrites the real administrators_authorized_keys, makes an administrator account and removes
# telepy_tunnel_ed25519 from .ssh: for a throwaway runner only.
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'launcher.ps1 changes system files and accounts: it runs on a GitHub runner only' }
$Repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$Ps51 = "$env:WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe"
$Ssh = "$env:WINDIR\System32\OpenSSH\ssh.exe"
$Keygen = "$env:WINDIR\System32\OpenSSH\ssh-keygen.exe"
$AdminFile = "$env:ProgramData\ssh\administrators_authorized_keys"
$Id = 'k7m2q9xd'
$Task = "\Telepy\telepy-$Id"
$Port = 24981
$Plain = 'tpplain'
# 兩個帳號都讀寫得到的工作目錄。/ A work folder both accounts can read and write.
$Work = 'C:\telepy-launcher-lab'
New-Item -ItemType Directory -Force $Logs, $Work, (Split-Path $AdminFile) | Out-Null
& icacls.exe $Work /grant '*S-1-5-32-545:(OI)(CI)M' | Out-Null
$Logs = (Resolve-Path $Logs).Path
Copy-Item "$Repo\src\backend-api\templates\telepy_install_lib.ps1" "$Work\lib.ps1" -Force

$Results = [Collections.Generic.List[object]]::new()
function Step([string]$Name, [scriptblock]$Body) {
    Write-Host "::group::$Name"
    try {
        $note = (& $Body | Out-String).Trim()
        $Results.Add([pscustomobject]@{ Name = $Name; State = 'pass'; Note = $note })
        Write-Host "PASS  $Name`n$note"
    } catch {
        $msg = ($_ | Out-String).Trim()
        $Results.Add([pscustomobject]@{ Name = $Name; State = 'FAIL'; Note = $msg })
        Write-Host "::error title=$Name::$($msg -replace '\r?\n', ' | ')"
    } finally { Write-Host '::endgroup::' }
}
function Must([bool]$Cond, [string]$Why) { if (-not $Cond) { throw $Why } }
function WaitFor([string]$What, [int]$Secs, [scriptblock]$Probe) {
    $last = $null
    for ($i = 0; $i -lt $Secs; $i++) {
        try { $last = & $Probe; if ($last) { return $last } } catch { $last = $_ }
        Start-Sleep -Seconds 1
    }
    throw "timed out after ${Secs}s waiting for: $What (last: $($last | Out-String))"
}
function Has([string]$Text, [string]$Needle) { ($Text -replace '\s', '').Contains(($Needle -replace '\s', '')) }
function Said([string]$File) { "$(Get-Content -LiteralPath $File -Raw -ErrorAction SilentlyContinue)" }

# 金鑰檔：別人的一行、Telepy 的一行、最後一行沒有換行；換行兩種都有。/ The keys file: someone's line, Telepy's line, a
# last line without an end; both kinds of line ending.
$Ours = 'ssh-ed25519 AAAAC3TELEPYLAB telepy-tunnel-7'
$Before = "ssh-rsa AAAAB3MINE me@laptop`r`n$Ours`nssh-ed25519 AAAAC3LAST last"
$After = "ssh-rsa AAAAB3MINE me@laptop`r`nssh-ed25519 AAAAC3LAST last"

# 沒有 gateway：一個接了連線就不說話的 port，啟動腳本的 ssh 就停在那裡（一個跑著的通道程序）。/ No gateway: a port
# that takes a connection and says nothing, so the launcher's ssh sits there (a running tunnel process).
$Silent = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, $Port)
$Silent.Start(50)

# 啟動腳本和開機工作排程由產品自己的函式寫出來，在 Windows PowerShell 5.1 裡（加入腳本就是在那裡跑），由要擁有它的那個
# 帳號執行（工作排程登記在執行者名下）。/ The launcher and its boot task are written by the product's own functions, in
# Windows PowerShell 5.1 (where the join script runs), by the account that is to own them (the task is registered to
# whoever runs this).
[IO.File]::WriteAllText("$Work\gen.ps1", @'
param([string]$Lib, [string]$Dir, [string]$Ssh, [string]$Keygen, [string]$Line, [string]$AuthFile, [string]$Id, [string]$Port, [string]$Tmp)
$ErrorActionPreference = 'Stop'
. $Lib
# The folder, the key and the known_hosts are this account's own, as after a join (Windows' ssh-keygen gives a private
# key to the account that made it and to nobody else).
New-Item -ItemType Directory -Force $Dir | Out-Null
$made = Run-Native $Keygen @('-q', '-t', 'ed25519', '-N', '', '-C', 'telepy-launcher-lab', '-f', (Join-Path $Dir 'telepy_tunnel_ed25519'))
if ($made.Code -ne 0) { throw "ssh-keygen: $($made.Err)" }
[IO.File]::WriteAllText((Join-Path $Dir 'telepy_known_hosts'), '')
$with = @{ ProxyCommand = ''; Key = (Join-Path $Dir 'telepy_tunnel_ed25519'); KnownHosts = (Join-Path $Dir 'telepy_known_hosts'); Alias = "telepy-127.0.0.1-$Port"; Dir = $Dir; Id = $Id; GwPort = $Port; LocalPort = '22'; GwUser = 'telepy'; GwHost = '127.0.0.1' }
$launcher = Write-TelepyLauncher @{ Id = $Id; Dir = $Dir; Kind = 'task'; TunnelName = 'lab box'; TelepyUrl = 'http://127.0.0.1:18981'; Ssh = $Ssh; SshArgs = (Get-TelepySshArgs $with); UsesCarrier = $false; CarrierUa = ''; By = 'the launcher lab'
    LeaveArgs = (Get-TelepyLeaveArgs $with); GwHost = '127.0.0.1'; Key = $with.Key; AuthFile = $AuthFile; AuthLine = $Line }
$r = Register-TelepyTask $Id 'lab box' $launcher $Tmp
if ($r.Code -ne 0) { throw "schtasks /Create: $($r.Err)" }
'@)

function TaskThere { & schtasks.exe /Query /TN $Task 2>$null | Out-Null; $LASTEXITCODE -eq 0 }
function OurProcesses { @(Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne $PID -and "$($_.CommandLine)" -match "telepy-$Id\.ps1|telepy-$Id@127\.0\.0\.1" }) }
function Acl { (Get-Acl -LiteralPath $AdminFile).Sddl }
# 帳號的家目錄（Windows 記的那一個，不是猜的）。/ An account's profile folder (the one Windows has on record, not a guess).
function HomeOf([string]$User) {
    if ($User -eq $env:USERNAME) { return $env:USERPROFILE }
    $sid = (Get-LocalUser $User).SID.Value
    $folder = (Get-CimInstance Win32_UserProfile | Where-Object SID -eq $sid).LocalPath
    Must ([bool]$folder) "no profile for $User"
    $folder
}
function Paths([string]$User) { $d = "$(HomeOf $User)\.ssh"; @{ Dir = $d; Launcher = "$d\telepy-$Id.ps1"; Key = "$d\telepy_tunnel_ed25519"; Pid = "$d\telepy-$Id.pid" } }
function Sweep([string]$User) {
    $p = Paths $User
    OurProcesses | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    & schtasks.exe /Delete /TN $Task /F 2>$null | Out-Null
    Remove-Item -LiteralPath $p.Launcher, $p.Key, "$($p.Key).pub", $p.Pid, "$($p.Dir)\telepy-$Id.log" -Force -ErrorAction SilentlyContinue
}

# 以另一個帳號、提權地跑一個指令檔（用它的密碼登記的工作排程，最高權限；替別人登記 S4U 會被拒絕）。指令檔的最後一行
# 寫出 $DoneFile。/ Runs a command file as another account, elevated (a scheduled task registered with its password, at
# the highest privileges; registering an S4U task for someone else is refused). The command file's last line writes
# $DoneFile.
function RunElevatedAs([string]$User, [string]$Password, [string]$CmdFile, [string]$DoneFile, [int]$Secs) {
    $name = 'telepy-lab-run'
    Remove-Item -LiteralPath $DoneFile -Force -ErrorAction SilentlyContinue
    $action = New-ScheduledTaskAction -Execute "$env:WINDIR\System32\cmd.exe" -Argument "/c `"$CmdFile`""
    Register-ScheduledTask -TaskName $name -Action $action -User "$env:COMPUTERNAME\$User" -Password $Password -RunLevel Highest -Force | Out-Null
    try {
        Start-ScheduledTask -TaskName $name
        WaitFor "$CmdFile to finish as $User" $Secs { if (Test-Path -LiteralPath $DoneFile) { 'done' } } | Out-Null
        Start-Sleep -Milliseconds 500
    } finally { Unregister-ScheduledTask -TaskName $name -Confirm:$false -ErrorAction SilentlyContinue }
}

# 一個裝好、正在跑的安裝，屬於 $User：金鑰、金鑰檔、啟動腳本、開機工作排程（已啟動，ssh 連著那個不說話的 port）。
# An install that is in place and running, owned by $User: the key, the keys file, the launcher, the boot task (started,
# its ssh on the silent port).
function Install([string]$User, [string]$Password = '') {
    $p = Paths $User
    Sweep $User
    [IO.File]::WriteAllText($AdminFile, $Before, (New-Object Text.UTF8Encoding $false))
    # 加入腳本給這個檔的權限：只有 Administrators 和 SYSTEM。/ The permissions the join gives this file: Administrators
    # and SYSTEM only.
    & icacls.exe $AdminFile /inheritance:r /grant '*S-1-5-32-544:F' /grant '*S-1-5-18:F' | Out-Null
    $gen = "`"$Ps51`" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File `"$Work\gen.ps1`" -Lib `"$Work\lib.ps1`" -Dir `"$($p.Dir)`" -Ssh `"$Ssh`" -Keygen `"$Keygen`" -Line `"$Ours`" -AuthFile `"$AdminFile`" -Id $Id -Port $Port -Tmp `"$Work`""
    [IO.File]::WriteAllText("$Work\install.cmd", "@echo off`r`n$gen > `"$Work\install.log`" 2>&1`r`n> `"$Work\install.code`" echo %errorlevel%`r`n", [Text.Encoding]::ASCII)
    if ($User -eq $env:USERNAME) { & cmd.exe /c "$Work\install.cmd" } else { RunElevatedAs $User $Password "$Work\install.cmd" "$Work\install.code" 120 }
    Must ((Said "$Work\install.code").Trim() -eq '0' -and (Test-Path -LiteralPath $p.Launcher) -and (Test-Path -LiteralPath $p.Key) -and (TaskThere)) "the key, the launcher or its task was not made (code '$((Said "$Work\install.code").Trim())'): $(Said "$Work\install.log")"
    & schtasks.exe /Run /TN $Task | Out-Null
    WaitFor "the launcher and its ssh to run as $User" 60 { $n = "$([IO.File]::ReadAllText($p.Pid))".Trim() -split '\s+'; if ($n.Count -ge 4 -and $n[2] -ne '0' -and (Get-Process -Id ([int]$n[2]) -ErrorAction SilentlyContinue)) { $n } } | Out-Null
    $p
}

$keptFile = $null; $keptAcl = $null
if (Test-Path -LiteralPath $AdminFile) { $keptFile = [IO.File]::ReadAllBytes($AdminFile); $keptAcl = Get-Acl -LiteralPath $AdminFile }
try {
    Step 'What this Windows is' {
        $os = Get-CimInstance Win32_OperatingSystem
        "$($os.Caption) $($os.Version) ($($os.OSArchitecture))"
        "Windows PowerShell: $(& $Ps51 -NoProfile -Command '$PSVersionTable.PSVersion.ToString()')"
        "ssh: $((& $Ssh -V 2>&1) -join ' ')"
        "UAC (EnableLUA): $((Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System' -ErrorAction SilentlyContinue).EnableLUA); a person's session (UserInteractive): $([Environment]::UserInteractive)"
        "this process is elevated: $(([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator))"
    }

    Step 'Uninstall: an administrator at a console answers yes to both questions (ConPTY, Windows PowerShell 5.1)' {
        $p = Install $env:USERNAME
        $acl = Acl
        $log = "$Logs\console.log"
        $said = (& python "$PSScriptRoot\console.py" $log 'Remove it? [y/N]::y' 'Delete it? [y/N]::y' '--' $Ps51 -NoProfile -ExecutionPolicy Bypass -File $p.Launcher -Uninstall 2>&1 | Out-String)
        $m = [regex]::Match($said, 'exit=(-?\d+) asked=(\d+)')
        Must $m.Success "console.py: $said"
        $text = [IO.File]::ReadAllText($log)
        Must ($m.Groups[2].Value -eq '2') "asked $($m.Groups[2].Value) of 2 questions:`n$text"
        Must ($m.Groups[1].Value -eq '0') "exit $($m.Groups[1].Value):`n$text"
        Must ((Has $text "Removed Telepy's login key from") -and (Has $text 'Deleted the key')) "not what was answered:`n$text"
        Must (Has $text 'Telepy could not be told') "no word about Telepy (there is no gateway here):`n$text"
        Must ([IO.File]::ReadAllText($AdminFile) -ceq $After) "the keys file is not what it was without Telepy's line:`n$([IO.File]::ReadAllText($AdminFile))"
        $b = [IO.File]::ReadAllBytes($AdminFile)
        Must (-not ($b.Length -ge 3 -and $b[0] -eq 0xEF -and $b[1] -eq 0xBB)) 'the keys file got a byte-order mark'
        Must ((Acl) -eq $acl) "the file's permissions changed:`n$acl`n$(Acl)"
        Must (-not (Test-Path -LiteralPath $p.Key) -and -not (Test-Path -LiteralPath "$($p.Key).pub")) 'the key is still there'
        Must (-not (TaskThere)) 'the task is still there'
        Must (-not (Test-Path -LiteralPath $p.Launcher)) 'the launcher is still there'
        WaitFor 'the launcher and its ssh to end' 30 { if (-not (OurProcesses)) { 'gone' } } | Out-Null
        ($text -split "`n" | Where-Object { $_.Trim() }) -join "`n"
    }

    Step 'Uninstall: installed elevated, then run without an administrator''s rights, -Keys: what it cannot touch is said, and nothing is half done' {
        Sweep $env:USERNAME
        # runner 自己的帳號不受 UAC 管（不提權的工作排程拿到的還是完整的 token）：另外建一個一般的管理員。
        # The runner's own account is exempt from UAC (a task without highest privileges still gets its whole token):
        # an ordinary administrator is made for this.
        $word = 'Tp-' + [Guid]::NewGuid().ToString('N').Substring(0, 16) + '!a1'
        $pw = ConvertTo-SecureString $word -AsPlainText -Force
        if (-not (Get-LocalUser $Plain -ErrorAction SilentlyContinue)) { New-LocalUser $Plain -Password $pw -PasswordNeverExpires -AccountNeverExpires | Out-Null } else { Set-LocalUser $Plain -Password $pw }
        Add-LocalGroupMember -Group Administrators -Member $Plain -ErrorAction SilentlyContinue
        Start-Process cmd.exe -ArgumentList '/c exit' -Credential ([pscredential]::new($Plain, $pw)) -LoadUserProfile -WindowStyle Hidden -Wait
        Must (Test-Path -LiteralPath (HomeOf $Plain)) "no profile folder for $Plain"

        $p = Install $Plain $word
        # 啟動腳本和 ssh 要真的在跑，而且是那個帳號的。/ The launcher and its ssh must really be running, as that
        # account.
        $owners = @(OurProcesses | ForEach-Object { (Invoke-CimMethod -InputObject $_ -MethodName GetOwner).User } | Sort-Object -Unique) -join ', '
        Must ($owners -eq $Plain) "the launcher and its ssh run as '$owners', not $Plain"
        $acl = Acl
        [IO.File]::WriteAllText("$Work\plain.cmd", "@echo off`r`nwhoami /groups > `"$Work\plain-groups.txt`" 2>&1`r`n`"$Ps51`" -NoProfile -ExecutionPolicy Bypass -File `"$($p.Launcher)`" -Uninstall -Keys > `"$Work\plain.log`" 2>&1`r`n> `"$Work\plain.code`" echo %errorlevel%`r`n", [Text.Encoding]::ASCII)
        # 沒有管理員權限的視窗：先看這個帳號自己登入拿到的是不是 UAC 降權過的 token；這台 runner 誰都不降權的話，就把帳號
        # 移出 Administrators——對檔案、工作排程、程序來說，那跟沒提權的視窗能做的事一樣。/ A window without an
        # administrator's rights: first whether the account's own logon gets a token UAC has filtered; where the runner
        # filters nobody, the account is taken out of Administrators, which for files, tasks and processes can do
        # exactly what a window that is not elevated can.
        $cred = [pscredential]::new($Plain, $pw)
        $window = { param([string]$Cmd) Start-Process cmd.exe -ArgumentList "/c `"$Cmd`"" -Credential $cred -LoadUserProfile -WorkingDirectory $Work -WindowStyle Hidden -Wait }
        $plainNow = { param([string]$Groups) -not (@($Groups -split "`n" | Where-Object { $_ -match 'S-1-5-32-544' }) -match 'Enabled group') -and $Groups -match 'Medium Mandatory Level' }
        [IO.File]::WriteAllText("$Work\who.cmd", "@echo off`r`nwhoami /groups > `"$Work\who.txt`" 2>&1`r`n", [Text.Encoding]::ASCII)
        Remove-Item "$Work\who.txt" -Force -ErrorAction SilentlyContinue
        & $window "$Work\who.cmd"
        $how = 'the account''s own logon is filtered by UAC'
        if (-not (& $plainNow (Said "$Work\who.txt"))) {
            Remove-LocalGroupMember -Group Administrators -Member $Plain
            $how = 'this runner filters nobody, so the account was taken out of Administrators after the install'
        }
        Remove-Item "$Work\plain-groups.txt", "$Work\plain.log", "$Work\plain.code" -Force -ErrorAction SilentlyContinue
        & $window "$Work\plain.cmd"
        $groups = Said "$Work\plain-groups.txt"
        $text = Said "$Work\plain.log"
        $code = (Said "$Work\plain.code").Trim()
        Copy-Item "$Work\plain.log", "$Work\plain-groups.txt", "$Work\install.log" $Logs -ErrorAction SilentlyContinue
        Must ($code -match '^-?\d+$') "the window did not run to its end (code: '$code'):`n$text"
        $adminsLine = @($groups -split "`n" | Where-Object { $_ -match 'S-1-5-32-544' }) -join ' '
        Must (& $plainNow $groups) "that window had an administrator's rights after all ($how):`n$groups"
        # 它寫不了管理員的金鑰檔：檔案一個位元組都沒變，權限也沒變。/ It cannot write the administrators' keys file:
        # not a byte of it changed, nor its permissions.
        Must ([IO.File]::ReadAllText($AdminFile) -ceq $Before) "the keys file changed:`n$([IO.File]::ReadAllText($AdminFile))"
        Must ((Acl) -eq $acl) "the file's permissions changed:`n$acl`n$(Acl)"
        # Telepy 那一行還在：要講出來、把那一行給人，而且 -Keys 沒做到就不是 0。/ Telepy's line is still there: it
        # must be said, with the line itself, and a -Keys that was not carried out is not exit 0.
        Must ($text.Contains($Ours)) "the line that stays is not given to the person:`n$text"
        Must ($code -eq '1') "exit $code, not 1, although -Keys could not take Telepy's line out:`n$text"
        # 開機工作排程刪不掉的話，要說怎麼刪。/ A boot task it cannot remove: it must say how to.
        $taskLeft = TaskThere
        Must (-not $taskLeft -or ($text -match 'only an administrator can remove it')) "the task is still there and nothing was said about it:`n$text"
        Must (-not (Test-Path -LiteralPath $p.Launcher)) "the launcher is still there:`n$text"
        # 通道的金鑰是它自己的檔案：刪得掉。/ The tunnel's key is its own file: it goes.
        Must (-not (Test-Path -LiteralPath $p.Key) -and -not (Test-Path -LiteralPath "$($p.Key).pub") -and $text -match 'Deleted the key') "its own key was not deleted:`n$text"
        # 跑著的啟動腳本和它的 ssh 要停：被這個視窗停掉，或啟動腳本看到自己的 pid 檔沒了自己收工（這裡分不出是哪一個）。
        # The running launcher and its ssh must end: stopped by this window, or by the launcher itself once its pid
        # file is gone (which of the two is not told apart here).
        WaitFor 'the launcher and its ssh to end' 45 { if (-not (OurProcesses)) { 'gone' } } | Out-Null
        "exit $code; task still there: $taskLeft"
        "how: $how; Administrators in its token: $(if ($adminsLine) { $adminsLine.Trim() -replace '\s+', ' ' } else { 'not there' })"
        ($text -split "`n" | Where-Object { $_.Trim() }) -join "`n"
    }
} finally {
    # 金鑰檔先還原（內容與權限），其餘各做各的：一個失敗不擋下一個。/ The keys file goes back first (its bytes and its
    # permissions); the rest each on its own, so one failure does not stop the next.
    try {
        if ($null -ne $keptFile) { [IO.File]::WriteAllBytes($AdminFile, $keptFile); Set-Acl -LiteralPath $AdminFile -AclObject $keptAcl } else { Remove-Item -LiteralPath $AdminFile -Force -ErrorAction SilentlyContinue }
    } catch { Write-Host "::warning::the administrators' keys file was not put back: $_" }
    foreach ($u in $env:USERNAME, $Plain) { try { if ($u -eq $env:USERNAME -or (Get-LocalUser $u -ErrorAction SilentlyContinue)) { Sweep $u } } catch { Write-Host "::warning::sweep of ${u}: $_" } }
    Remove-LocalUser $Plain -ErrorAction SilentlyContinue
    try { $Silent.Stop() } catch { }
}

$md = [Text.StringBuilder]::new()
[void]$md.AppendLine('## The launcher''s uninstall').AppendLine().AppendLine('| | Step |').AppendLine('|---|---|')
foreach ($r in $Results) { [void]$md.AppendLine("| $(@{ pass = '✅'; FAIL = '❌' }[$r.State]) | $($r.Name) |") }
foreach ($r in $Results) { [void]$md.AppendLine().AppendLine("**$($r.State): $($r.Name)**").AppendLine('```').AppendLine($r.Note).AppendLine('```') }
$md.ToString() | Set-Content "$Logs\summary.md"
if ($env:GITHUB_STEP_SUMMARY) { $md.ToString() | Add-Content $env:GITHUB_STEP_SUMMARY }
$failed = @($Results | Where-Object State -ne 'pass').Count
Write-Host "$($Results.Count - $failed) of $($Results.Count) steps passed"
exit ([int]($failed -gt 0))
