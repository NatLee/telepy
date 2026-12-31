# Windows 實機測試：在 GitHub 的 Windows runner 上，把網頁給 Windows 使用者的指令照真的跑一遍。
# 由 .github/workflows/windows-lab.yml 執行（pwsh 7，已提權）；伺服器已經在 WSL1 裡跑（scripts/windows-lab/server.sh）。
#
# 角色：同一台 Windows 同時是
#   - 裝置：一般帳號 tpdev（不是管理員），Windows 內建的 OpenSSH Server，預設 shell = cmd.exe（Windows 的預設）；
#   - 筆電：runneradmin，用 Windows 內建的 ssh.exe 和這次編出來的 telepy.exe。
# 裝置那邊的指令一律經 sshd 以 tpdev 身分跑（實驗室自己的金鑰，放在 sshd 額外讀的 lab_authorized_keys），
# 所以它們跑在 tpdev 的設定檔、tpdev 的權限下，跟使用者自己貼進視窗一樣。
#
# Windows lab: runs the commands the web page gives Windows users, for real, on a GitHub Windows runner.
# Run by .github/workflows/windows-lab.yml (pwsh 7, elevated); the server already runs in WSL1 (server.sh).
#
# One Windows machine plays both parts:
#   - the device: a plain account tpdev (not an administrator), Windows' own OpenSSH Server, default shell = cmd.exe
#     (Windows' default);
#   - the laptop: runneradmin, with Windows' own ssh.exe and the telepy.exe built from this commit.
# Device-side commands always run as tpdev through sshd (the lab's own key, in the lab_authorized_keys file sshd also
# reads), so they run in tpdev's profile with tpdev's rights, as if pasted into tpdev's own window.
param(
    [Parameter(Mandatory)] [string]$Telepy,      # telepy.exe（旁邊有 wintun.dll）/ telepy.exe (wintun.dll beside it)
    [Parameter(Mandatory)] [string]$Logs,        # 留給 artifact 的目錄 / directory kept as an artifact
    [switch]$SkipVpn
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$Repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$Api = 'http://127.0.0.1:18981'
$Lab = 'C:\telepy-lab'
$Ssh = "$env:WINDIR\System32\OpenSSH\ssh.exe"
$Keygen = "$env:WINDIR\System32\OpenSSH\ssh-keygen.exe"
New-Item -ItemType Directory -Force $Lab, $Logs | Out-Null

# ── 結果 / Results ────────────────────────────────────────────────────────────────────────────────────────────────
$Results = [Collections.Generic.List[object]]::new()
$script:Stop = $null
# 一步：失敗就記下來；-Critical 的失敗讓後面的步驟都跳過（它們都要靠它）。
# One step: a failure is recorded; a -Critical failure skips every later step (they all depend on it).
function Step([string]$Name, [scriptblock]$Body, [switch]$Critical) {
    if ($script:Stop) { $Results.Add([pscustomobject]@{ Name = $Name; State = 'skip'; Note = "after: $($script:Stop)"; Secs = 0 }); return }
    Write-Host "::group::$Name"
    $t = [Diagnostics.Stopwatch]::StartNew()
    try {
        $note = (& $Body | Out-String).Trim()
        $Results.Add([pscustomobject]@{ Name = $Name; State = 'pass'; Note = $note; Secs = [int]$t.Elapsed.TotalSeconds })
        Write-Host "PASS  $Name`n$note"
    } catch {
        $msg = ($_ | Out-String).Trim()
        $Results.Add([pscustomobject]@{ Name = $Name; State = 'FAIL'; Note = $msg; Secs = [int]$t.Elapsed.TotalSeconds })
        Write-Host "::error title=$Name::$($msg -replace '\r?\n', ' | ')"
        if ($Critical) { $script:Stop = $Name }
    } finally { Write-Host '::endgroup::' }
}
function Must([bool]$Cond, [string]$Why) { if (-not $Cond) { throw $Why } }
# 等到條件成立（每秒試一次）；逾時就丟出最後一次看到的東西。/ Wait until true (once a second); on timeout throw what was last seen.
function WaitFor([string]$What, [int]$Secs, [scriptblock]$Probe) {
    $last = $null
    for ($i = 0; $i -lt $Secs; $i++) {
        try { $last = & $Probe; if ($last) { return $last } } catch { $last = $_ }
        Start-Sleep -Seconds 1
    }
    throw "timed out after ${Secs}s waiting for: $What (last: $($last | Out-String))"
}

# 終端機的控制序列拿掉。/ Terminal control sequences removed.
function Clean([string]$Text) { $Text -replace '\x1b\][^\x07]*\x07', '' -replace '\x1b\[[0-9;?]*[A-Za-z]', '' }
# 終端機會把長行折開：比對時拿掉所有空白。/ A terminal wraps long lines: compare with every space removed.
function Has([string]$Text, [string]$Needle) { ($Text -replace '\s', '').Contains(($Needle -replace '\s', '')) }

# ── API ───────────────────────────────────────────────────────────────────────────────────────────────────────────
function Login { $script:Jwt = (Invoke-RestMethod -Method Post "$Api/api/auth/token" -ContentType 'application/json' -Body '{"username":"winadmin","password":"Windows-lab-2026"}').access_token }
function Api([string]$Method, [string]$Path, $Body = $null) {
    for ($try = 0; ; $try++) {
        $p = @{ Method = $Method; Uri = "$Api$Path"; Headers = @{ Authorization = "Bearer $script:Jwt" }; ContentType = 'application/json' }
        if ($null -ne $Body) { $p.Body = ($Body | ConvertTo-Json -Depth 8 -Compress) }
        try { return Invoke-RestMethod @p } catch {
            if ($try -eq 0 -and $_.Exception.Response.StatusCode -eq 401) { Login; continue }
            throw "$Method $Path → $($_.Exception.Message) $($_.ErrorDetails.Message)"
        }
    }
}
# 網頁上給使用者貼的指令，用前端自己的函式產生。/ The commands the page shows, made by the frontend's own functions.
function PageCommand([string[]]$ArgList) {
    $out = & node --no-warnings "$Repo\scripts\windows-lab\commands.mts" @ArgList
    Must ($LASTEXITCODE -eq 0) "commands.mts $($ArgList[0]) failed"
    ($out -join "`n")
}

# ── 以 tpdev 身分跑 / Running as tpdev ──────────────────────────────────────────────────────────────────────────────
$DevArgs = @('-i', "$Lab\driver", '-o', 'BatchMode=yes', '-o', 'StrictHostKeyChecking=no', '-o', "UserKnownHostsFile=$Lab\driver_known_hosts", '-o', 'LogLevel=ERROR', 'tpdev@127.0.0.1')
# Windows PowerShell 5.1 的程式碼（-EncodedCommand，不用管引號）。/ Windows PowerShell 5.1 code (encoded: no quoting).
# telepy vpn 在 Windows 裝置上找 carrier 的指令：跟 `telepy_carrier::agent::remote_command_windows` 一字不差（carrier 的
# 單元測試比對這一行；編碼過的 PowerShell 啟動 cmd 的那一行 `windows_finder_line`）。/ The command telepy vpn finds the
# carrier with on a Windows device: exactly `telepy_carrier::agent::remote_command_windows` (a carrier unit test compares
# this line; encoded PowerShell starting the cmd line `windows_finder_line`).
$AgentFinder = 'powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand JABwACAAPQAgAFMAdABhAHIAdAAtAFAAcgBvAGMAZQBzAHMAIAAtAEYAaQBsAGUAUABhAHQAaAAgACQAZQBuAHYAOgBDAG8AbQBTAHAAZQBjACAALQBBAHIAZwB1AG0AZQBuAHQATABpAHMAdAAgACcALwBkACAALwBzACAALwBjACAAIgAoAGYAbwByACAAJQBmACAAaQBuACAAKAAiACUAVQBTAEUAUgBQAFIATwBGAEkATABFACUAXAAuAHMAcwBoAFwAdABlAGwAZQBwAHkALQAqAC0AdwBzAC4AZQB4AGUAIgApACAAZABvACAAQAAoACIAJQB+AGYAIgAgAC0ALQBoAGUAbABwACAAMgA+AG4AdQBsACAAfAAgAGYAaQBuAGQAcwB0AHIAIAAvAGMAOgB2AHAAbgAtAGEAZwBlAG4AdAAgAD4AbgB1AGwAIAAmACYAIAAoACIAJQB+AGYAIgAgAHYAcABuAC0AYQBnAGUAbgB0ACAAJgAgAGUAeABpAHQAKQApACkAIAAmACAAZQBjAGgAbwAgAFQARQBMAEUAUABZAC0AQQBHAEUATgBUAC0ATgBPAE4ARQAmACAAZQB4AGkAdAAgADMAIgAnACAALQBOAG8ATgBlAHcAVwBpAG4AZABvAHcAIAAtAFcAYQBpAHQAIAAtAFAAYQBzAHMAVABoAHIAdQA7ACAAZQB4AGkAdAAgACQAcAAuAEUAeABpAHQAQwBvAGQAZQA='
# 以 tpdev 跑找 carrier 的指令，stdin 是空的（agent 讀到結尾就結束）。/ The finder as tpdev, with empty stdin (the agent
# ends at its end).
function AgentAsDev { ('' | & $Ssh @DevArgs $AgentFinder 2>&1 | Out-String) }
function AsDev([string]$Code, [switch]$AllowFail) {
    $enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($Code))
    $out = & $Ssh @DevArgs "powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand $enc" 2>&1
    $text = ($out | Out-String).Trim()
    if ($LASTEXITCODE -and -not $AllowFail) { throw "as tpdev (exit $LASTEXITCODE): $text" }
    $text
}
# 一個參數照 Windows（MSVCRT）的規則加引號。/ Quotes one argument by Windows' (MSVCRT) rules.
function QuoteArg([string]$s) {
    if ($s -and $s -notmatch '[\s"]') { return $s }
    $b = [Text.StringBuilder]::new('"'); $bs = 0
    foreach ($c in $s.ToCharArray()) {
        if ($c -eq [char]'\') { $bs++; continue }
        if ($c -eq [char]'"') { [void]$b.Append([char]'\', 2 * $bs + 1).Append('"'); $bs = 0; continue }
        [void]$b.Append([char]'\', $bs).Append($c); $bs = 0
    }
    [void]$b.Append([char]'\', 2 * $bs).Append('"'); $b.ToString()
}
# 一段文字原樣交給 tpdev 的預設 shell（cmd.exe），跟貼進 cmd 視窗一樣；在背景跑，輸出進 log。
# Hands a line to tpdev's default shell (cmd.exe) as typed into a cmd window; runs in the background, output to a log.
function StartAsDev([string]$Line, [string]$Log) {
    $argLine = ((@('-n') + $DevArgs + @($Line)) | ForEach-Object { QuoteArg $_ }) -join ' '
    Start-Process $Ssh -ArgumentList $argLine -NoNewWindow -PassThru -RedirectStandardOutput $Log -RedirectStandardError "$Log.err"
}

# ══ 準備 / Setup ═══════════════════════════════════════════════════════════════════════════════════════════════════
$DevPassword = 'Tp-' + [Guid]::NewGuid().ToString('N').Substring(0, 16) + '!a1'

Step 'Windows and OpenSSH versions' {
    $os = Get-CimInstance Win32_OperatingSystem
    "$($os.Caption) $($os.Version) ($($os.OSArchitecture))"
    "ssh: $((& $Ssh -V 2>&1) -join ' ')"
    "Windows PowerShell: $(& powershell -NoProfile -Command '$PSVersionTable.PSVersion.ToString()')"
    "pwsh: $($PSVersionTable.PSVersion)"
    "ssh on PATH: $((Get-Command ssh -All | ForEach-Object Source) -join ', ')"
}

Step 'OpenSSH Server running, tpdev created' -Critical {
    if (-not (Get-Service sshd -ErrorAction SilentlyContinue)) {
        Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0 | Out-Null
    }
    # 實驗室的鑰匙：sshd 除了每個人的 .ssh\authorized_keys，也讀這個檔（只有管理員和 SYSTEM 能動）。
    # The lab's key: besides each person's .ssh\authorized_keys, sshd also reads this file (admins and SYSTEM only).
    if (-not (Test-Path "$Lab\driver")) { & $Keygen -q -t ed25519 -N '' -C telepy-lab-driver -f "$Lab\driver" | Out-Null }
    # C:\ 下的檔案繼承「Users 可讀」，Windows 的 ssh.exe 不肯用這種私鑰：只留自己和 SYSTEM。
    # Files under C:\ inherit "Users may read", and Windows' ssh.exe refuses such a private key: keep me and SYSTEM only.
    & icacls.exe "$Lab\driver" /inheritance:r /grant:r "$($env:USERNAME):F" /grant:r 'SYSTEM:F' | Out-Null
    $labKeys = "$env:ProgramData\ssh\lab_authorized_keys"
    if (-not (Test-Path "$env:ProgramData\ssh\sshd_config")) { Start-Service sshd; Stop-Service sshd }   # 第一次啟動才產生設定檔 / first start writes the config
    [IO.File]::WriteAllText($labKeys, (Get-Content "$Lab\driver.pub" -Raw))
    # 一般帳號的金鑰檔是以那個帳號的身分讀的：要讓 Users 能讀（不能寫，StrictModes 才肯）。
    # A plain account's key files are read as that account: Users may read it (not write, or StrictModes refuses it).
    & icacls.exe $labKeys /inheritance:r /grant 'Administrators:F' /grant 'SYSTEM:F' /grant 'Users:R' | Out-Null
    $cfg = "$env:ProgramData\ssh\sshd_config"
    $text = [IO.File]::ReadAllText($cfg)
    $text = [regex]::Replace($text, '(?m)^#?AuthorizedKeysFile\s.*$', 'AuthorizedKeysFile .ssh/authorized_keys __PROGRAMDATA__/ssh/lab_authorized_keys')
    $text = [regex]::Replace($text, '(?m)^#?LogLevel\s.*$', 'LogLevel DEBUG')   # 登入被拒時事件紀錄看得到原因 / a refused login says why in the event log
    # runner 映像自己加了 AllowGroups（只放行它的群組）；Windows 的預設沒有這些，拿掉才是使用者那台的樣子。
    # The runner image adds AllowGroups (its own groups only); Windows' default has none of these, so drop them.
    $text = [regex]::Replace($text, '(?m)^(\s*)((Allow|Deny)(Groups|Users)\s)', '$1# telepy lab: $2')
    [IO.File]::WriteAllText($cfg, $text)
    [IO.File]::WriteAllText("$Logs\sshd_config", $text)
    if (-not (Get-LocalUser tpdev -ErrorAction SilentlyContinue)) {
        New-LocalUser tpdev -Password (ConvertTo-SecureString $DevPassword -AsPlainText -Force) -PasswordNeverExpires -AccountNeverExpires | Out-Null
        Add-LocalGroupMember -Group Users -Member tpdev -ErrorAction SilentlyContinue
    }
    # 先以 tpdev 登入一次，讓 Windows 建出它的設定檔（C:\Users\tpdev）。/ Log tpdev on once so Windows creates its profile.
    $cred = [pscredential]::new('tpdev', (ConvertTo-SecureString $DevPassword -AsPlainText -Force))
    Start-Process cmd.exe -ArgumentList '/c exit' -Credential $cred -LoadUserProfile -WindowStyle Hidden -Wait
    Set-Service sshd -StartupType Automatic
    Restart-Service sshd
    $who = AsDev -AllowFail 'whoami; $env:USERPROFILE; (Get-ItemProperty HKLM:\SOFTWARE\OpenSSH -ErrorAction SilentlyContinue).DefaultShell'
    if ($who -notmatch '\\tpdev') {
        $diag = @(
            "ssh said: $who"
            "ssh -v: $((& $Ssh -v @DevArgs exit 2>&1 | Select-Object -Last 12) -join ' | ')"
            "profile: $(Test-Path C:\Users\tpdev)"
            "sshd -T: $((& "$env:WINDIR\System32\OpenSSH\sshd.exe" -T 2>&1 | Select-String 'authorizedkeys|pubkey|strictmodes') -join '; ')"
            "acl: $((& icacls.exe $labKeys) -join '; ')"
            "events: $((Get-WinEvent -LogName 'OpenSSH/Operational' -MaxEvents 40 -ErrorAction SilentlyContinue | ForEach-Object { $_.Message }) -join ' || ')"
        )
        throw ($diag -join "`n")
    }
    "as tpdev: $who"
    "default shell: cmd.exe unless set above"
}

# 裝置上的 PowerShell 讀 Telepy 送的輸入：資料在它開始讀之後才到，也要讀得到。用產品送出去的那一份（stdin_base64.ps1）。
# 主控台的串流（[Console]::In）在這裡每次都卡死；以前只有超過 64 KB 的輸入碰運氣，三次實驗有一次失敗。
# PowerShell on the device reads what Telepy sends, also when the input comes after the read has begun. The very file the
# product sends (stdin_base64.ps1). The console's stream ([Console]::In) hangs here every time; in use it was a matter of
# luck for input over 64 KB, and one lab run in three failed on it.
Step 'PowerShell on the device reads input that comes late (stdin_base64.ps1, as tpdev)' {
    # 開好串流、第一次讀之前插一行記號：看到它才開始算「晚到」（登入、PowerShell 冷啟動、編譯 C# 都在它前面），也看得出讀的
    # 是原生的 handle（FileStream），不是退路的主控台串流。/ A mark after the stream is open and before the first read:
    # "late" is counted from there (the login, PowerShell's cold start and compiling the C# all come before it), and it
    # tells that the native handle is read (a FileStream), not the console's stream it falls back to.
    $lines = @(Get-Content "$Repo\src\backend-api\templates\stdin_base64.ps1" | Where-Object { $_ -notlike '#*' })
    $at = @(0..($lines.Count - 1) | Where-Object { $lines[$_].StartsWith('$n = ') })
    Must ($at.Count -eq 1) "where the first read is: $($at -join ', ')"
    $code = @("'up'") + $lines[0..($at[0] - 1)] + @("'open ' + `$in.GetType().Name; [Console]::Out.Flush()") + $lines[$at[0]..($lines.Count - 1)] + @('"got $($bytes.Length)"')
    $enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code -join "`n"))
    $line = ((@($DevArgs) + @("powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand $enc")) | ForEach-Object { QuoteArg $_ }) -join ' '
    $b64 = [Convert]::ToBase64String([byte[]]::new(95142))
    $text = "$($b64.Length)`n$b64`n"
    foreach ($c in @(@('nothing before the read begins', 0), @('64 KB, then the rest', 65536), @('all at once', $text.Length))) {
        $psi = [Diagnostics.ProcessStartInfo]::new($Ssh, $line)
        $psi.UseShellExecute = $false; $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
        $p = [Diagnostics.Process]::Start($psi)
        $e = $p.StandardError.ReadToEndAsync()
        $p.StandardInput.Write($text.Substring(0, $c[1])); $p.StandardInput.Flush()
        $said = @()
        while ($said.Count -lt 2) {
            $next = $p.StandardOutput.ReadLineAsync()
            if (-not $next.Wait(60000) -or $null -eq $next.Result) { $p.Kill($true); throw "$($c[0]): the stream was never opened: $($said -join ' | ') $($e.Result)" }
            $said += $next.Result
        }
        Must ($said[1] -eq 'open FileStream') "$($c[0]): not read through the handle: $($said -join ' | ')"
        $o = $p.StandardOutput.ReadToEndAsync()
        if ($c[1] -lt $text.Length) { Start-Sleep -Seconds 3; $p.StandardInput.Write($text.Substring($c[1])) }
        $p.StandardInput.Close()
        if (-not $p.WaitForExit(30000)) { $p.Kill($true); throw "$($c[0]): the read never ended" }
        Must ($o.Result -match 'got 95142') "$($c[0]): $($o.Result) $($e.Result)"
        "$($c[0]): read whole"
    }
}

Step 'Telepy server answers (WSL1)' -Critical {
    $s = WaitFor 'the server' 90 { Invoke-RestMethod "$Api/api/auth/setup-status" }
    Login
    "setup-status: $($s | ConvertTo-Json -Compress)"
}

# ══ 筆電的金鑰、API token / The laptop's key and an API token ══════════════════════════════════════════════════════
Step 'Laptop key added to the account, CLI token' -Critical {
    $key = "$env:USERPROFILE\.ssh\id_ed25519"
    New-Item -ItemType Directory -Force (Split-Path $key) | Out-Null
    if (-not (Test-Path $key)) { & $Keygen -q -t ed25519 -N '' -C runneradmin-laptop -f $key | Out-Null }
    $script:LaptopPub = (Get-Content "$key.pub" -Raw).Trim()
    Api Post '/api/reverse/user/keys' @{ key = $script:LaptopPub; host_friendly_name = 'lab-laptop' } | Out-Null
    $tok = Api Post '/api/auth/tokens' @{ name = 'windows-lab'; scopes = @('tunnels:read', 'ssh:exec', 'ssh:files', 'network:scan', 'browser:use', 'proxy:use', 'tunnels:manage'); tunnel_ids = $null; expires_at = (Get-Date).AddDays(7).ToString('yyyy-MM-dd') }
    $env:TELEPY_URL = $Api; $env:TELEPY_TOKEN = $tok.secret
    "laptop key + token $($tok.token.id)"
}

# ══ 裝置：照精靈一步一步來 / The device, step by step as the wizard says ════════════════════════════════════════════
Step 'Device key made by tpdev (ssh-keygen)' -Critical {
    $pub = AsDev @'
$k = "$env:USERPROFILE\.ssh\id_ed25519"
New-Item -ItemType Directory -Force (Split-Path $k) | Out-Null
if (-not (Test-Path $k)) { & ssh-keygen -q -t ed25519 -N '""' -f $k | Out-Null }
(Get-Content "$k.pub" -Raw).Trim()
'@
    Must ($pub -match '^ssh-ed25519 ') "no public key: $pub"
    $script:DevicePub = $pub
    $pub
}

Step 'Tunnel created (wizard step 1, my keys on the device)' -Critical {
    $tok = (Api Get '/api/reverse/issue/token').token
    $t = Api Post "/api/reverse/create/key/$tok" @{ key = $script:DevicePub; host_friendly_name = 'win-lab'; ssh_port = 22; key_list = 'mine' }
    $script:TunnelId = $t.id; $script:ServiceKey = $t.service_key; $script:ReversePort = $t.reverse_port
    $u = Api Post '/api/reverse/server/usernames' @{ reverse_server = $t.id; username = 'tpdev' }
    $script:UsernameId = $u.id
    "tunnel $($t.id), reverse port $($t.reverse_port), account tpdev ($($u.id))"
}

Step 'Wizard: authorize the service key (Windows PowerShell 5.1, as tpdev)' -Critical {
    $cmd = PageCommand @('authorize', $script:ServiceKey)
    $null = AsDev $cmd
    $null = AsDev $cmd   # 重跑不會重複 / re-running adds nothing twice
    $keys = AsDev 'Get-Content "$env:USERPROFILE\.ssh\authorized_keys"'
    $n = ([regex]::Matches($keys, [regex]::Escape(($script:ServiceKey -split ' ')[1]))).Count
    Must ($n -eq 1) "the service key is in authorized_keys $n times"
    "service key in tpdev's authorized_keys once (after two runs)"
}

# 腳本對話框可以指定金鑰路徑：資料夾有空白和 '（C:\Lab Keys\O'Brien）時，ssh 拿到的還是這個路徑（範本不再用
# Invoke-Expression 重新解析一次）。之後停掉，下一步照常從頭開始。/ The script dialog takes a key path: with a space and
# a ' in the folder (C:\Lab Keys\O'Brien), ssh still gets that path (the template no longer parses it a second time
# with Invoke-Expression). Stopped afterwards; the next step starts from scratch as before.
Step 'Wizard: a key path with a space and a quote (C:\Lab Keys\O''Brien, as tpdev)' -Critical {
    $key = "C:\Lab Keys\O'Brien\id_ed25519"
    $null = AsDev @'
$d = "C:\Lab Keys\O'Brien"
New-Item -ItemType Directory -Force $d | Out-Null
Copy-Item "$env:USERPROFILE\.ssh\id_ed25519", "$env:USERPROFILE\.ssh\id_ed25519.pub" $d -Force
# Windows OpenSSH refuses a private key others can read (C:\ hands Users read access down).
& icacls "$d\id_ed25519" /inheritance:r /grant:r "${env:USERNAME}:F" | Out-Null
'@
    $one = Api Post '/tunnels/server/script/one-time/token' @{ server_id = $script:TunnelId; ssh_port = 22; script_type = 'powershell'; transport = 'ssh'; key_path = $key }
    $cmd = PageCommand @('one-time', $one.url, $one.install_id)
    $loop = StartAsDev $cmd "$Logs\device-quoted-key.log"
    $null = WaitFor 'the tunnel to come online with the quoted key' 120 {
        $x = Api Get "/api/reverse/server/keys/$($script:TunnelId)"
        if ($x.way_in.live) { $x }
    }
    $ssh = @(Get-CimInstance Win32_Process -Filter "Name = 'ssh.exe'" | Where-Object { $_.CommandLine -match '-NR \*:0:' })
    $line = ($ssh | ForEach-Object CommandLine) -join "`n"
    Must ($line.Contains($key)) "ssh did not get the key path as written:`n$line"
    # 停掉這一輪：迴圈的 PowerShell 與它的 ssh（lab 是管理員，看得到 tpdev 的程序）。/ End this round: the loop's
    # PowerShell and its ssh (the lab is an administrator and sees tpdev's processes).
    Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match 'telepy-tunnel-[0-9a-z]+\.ps1|-NR \*:0:' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    if (-not $loop.HasExited) { Stop-Process -Id $loop.Id -Force -ErrorAction SilentlyContinue }
    $null = WaitFor 'the tunnel to go offline' 60 {
        $x = Api Get "/api/reverse/server/keys/$($script:TunnelId)"
        if (-not $x.way_in.live) { 'offline' }
    }
    "online with $key, then stopped; ssh: $line"
}

Step 'Wizard: the one-time PowerShell command starts the tunnel (cmd.exe, as tpdev)' -Critical {
    $one = Api Post '/tunnels/server/script/one-time/token' @{ server_id = $script:TunnelId; ssh_port = 22; script_type = 'powershell'; transport = 'ssh' }
    $cmd = PageCommand @('one-time', $one.url, $one.install_id)
    $script:DeviceLoop = StartAsDev $cmd "$Logs\device-loop.log"
    $t = WaitFor 'the tunnel to come online' 120 {
        $x = Api Get "/api/reverse/server/keys/$($script:TunnelId)"
        if ($x.way_in.live) { $x }
    }
    "online; way in: $($t.way_in | ConvertTo-Json -Compress)"
    "command: $cmd"
}

Step 'Telepy logs into the device as tpdev (wizard verify)' {
    $s = Api Get "/api/sftp/shell/$($script:TunnelId)/tpdev"
    $s | ConvertTo-Json -Compress
}

Step 'Telepy sees a Windows device (device facts)' {
    # Git for Windows 的 usr\bin 在 runner 的 PATH 上（使用者那邊也常見），uname 會答 MSYS_NT-…：仍要認成 Windows。
    # Git for Windows' usr\bin is on the runner's PATH (common for people too), so uname answers MSYS_NT-…: still Windows.
    $e = Api Post "/api/reverse/server/$($script:TunnelId)/probe"
    $e | ConvertTo-Json -Depth 6 | Set-Content "$Logs\device-probe.json"
    Must ("$($e.facts.os)" -match 'Windows' -and "$($e.facts.kernel)" -match '^Windows ' -and $e.facts.arch -and $e.facts.mem_total_kb -gt 0 -and $e.facts.uptime_s -gt 0) "device facts: $($e.facts | ConvertTo-Json -Compress)"
    "os: $($e.facts.os); kernel: $($e.facts.kernel); arch: $($e.facts.arch); cpu: $($e.facts.cpu_model); mem: $($e.facts.mem_total_kb) kB; uptime: $($e.facts.uptime_s) s"
}

Step 'What a plain account over SSH may ask Windows (record only)' {
    # 一般帳號經 SSH 登入時 WMI / CIM 拒絕：Telepy 在 Windows 裝置上的指令要避開哪些，這張表就是依據（只記錄，不算失敗）。
    # WMI / CIM refuse a plain account over SSH: which queries Telepy's device-side commands must avoid (recorded, never failing).
    AsDev -AllowFail @'
$checks = [ordered]@{
    'Get-CimInstance Win32_OperatingSystem' = { Get-CimInstance Win32_OperatingSystem -ErrorAction Stop | Out-Null }
    'Get-CimInstance Win32_Process' = { Get-CimInstance Win32_Process -ErrorAction Stop | Out-Null }
    'Get-NetIPAddress' = { Get-NetIPAddress -AddressFamily IPv4 -ErrorAction Stop | Out-Null }
    'Get-NetTCPConnection' = { Get-NetTCPConnection -State Listen -ErrorAction Stop | Out-Null }
    'Get-NetRoute' = { Get-NetRoute -DestinationPrefix '0.0.0.0/0' -ErrorAction Stop | Out-Null }
    'Get-NetNeighbor' = { Get-NetNeighbor -AddressFamily IPv4 -ErrorAction Stop | Out-Null }
    'Get-ScheduledTask' = { Get-ScheduledTask -ErrorAction Stop | Out-Null }
    'Get-LocalGroupMember Administrators' = { Get-LocalGroupMember -SID S-1-5-32-544 -ErrorAction Stop | Out-Null }
    'Get-Service' = { Get-Service -ErrorAction Stop | Out-Null }
    '.NET NetworkInterface' = { [Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces() | Out-Null }
    'netstat -ano' = { $o = netstat -ano; if ($LASTEXITCODE) { throw "exit $LASTEXITCODE" } }
    'route print' = { $o = route print; if ($LASTEXITCODE) { throw "exit $LASTEXITCODE" } }
    'arp -a' = { $o = arp -a; if ($LASTEXITCODE) { throw "exit $LASTEXITCODE" } }
}
foreach ($k in $checks.Keys) { try { & $checks[$k]; "ok      $k" } catch { "REFUSED $k : $($_.Exception.Message -replace '\s+', ' ')" } }
'@
}

Step 'Telepy puts my laptop key on the device' {
    $k = ($script:LaptopPub -split ' ')[1]
    WaitFor 'the laptop key in tpdev''s authorized_keys' 90 {
        $keys = AsDev 'Get-Content "$env:USERPROFILE\.ssh\authorized_keys"'
        if ($keys.Contains($k)) { 'laptop key synced to tpdev' }
    }
}

# ══ CLI ═══════════════════════════════════════════════════════════════════════════════════════════════════════════
Step 'VPN agent (Windows): the finder says none when tpdev has no carrier yet' {
    $out = AgentAsDev
    Must ($out -match 'TELEPY-AGENT-NONE' -and $out -notmatch 'TELEPY-AGENT 1') "expected none:`n$out"
    'none found, said so'
}

Step 'Files (Windows): Windows ignores case, so Foo into foo/sub is into itself; Foo -> foo is a rename' {
    $base = '/C:/Users/tpdev/lab-case'
    $disk = 'C:\Users\tpdev\lab-case'
    $sftpRoute = "/api/sftp/{0}/$($script:TunnelId)/tpdev"
    Remove-Item -LiteralPath $disk -Recurse -Force -ErrorAction SilentlyContinue
    try {
        foreach ($d in @($base, "$base/Foo", "$base/Foo/sub")) { Api Post ($sftpRoute -f 'mkdir') @{ path = $d } | Out-Null }
        $r = Api Post ($sftpRoute -f 'copy') @{ paths = @("$base/Foo"); destination = "$base/foo/sub" }
        Must (@($r.failed).Count -eq 1 -and $r.failed[0].code -eq 'into_itself') "copying Foo into foo/sub: $($r | ConvertTo-Json -Depth 5 -Compress)"
        $r2 = Api Post ($sftpRoute -f 'copy') @{ paths = @("$base/Foo"); destination = "$base/./foo./sub" }
        Must (@($r2.failed).Count -eq 1 -and $r2.failed[0].code -eq 'into_itself') "copying Foo into ./foo./sub: $($r2 | ConvertTo-Json -Depth 5 -Compress)"
        Must (-not (Test-Path -LiteralPath "$disk\Foo\sub\Foo")) 'something was created inside the folder itself'
        Api Post ($sftpRoute -f 'rename') @{ from = "$base/Foo"; to = "$base/foo" } | Out-Null
        $name = (Get-ChildItem -LiteralPath $disk -Directory).Name
        Must ($name -ceq 'foo') "after renaming Foo to foo the folder is '$name'"
        "copy Foo into foo/sub: into_itself, nothing created; Foo -> foo: renamed ($name)"
    } finally { Remove-Item -LiteralPath $disk -Recurse -Force -ErrorAction SilentlyContinue }
}

Step 'CLI: ls, exec, cp' {
    $ls = & $Telepy --plain ls 2>&1 | Out-String
    Must ($LASTEXITCODE -eq 0 -and $ls -match 'win-lab') "telepy ls: $ls"
    $who = & $Telepy exec win-lab@tpdev -- whoami 2>&1 | Out-String
    Must ($LASTEXITCODE -eq 0 -and $who -match 'tpdev') "telepy exec: $who"
    $up = "$Lab\cp-up.txt"; [IO.File]::WriteAllText($up, "telepy windows lab $(Get-Date -Format o)`n")
    & $Telepy cp $up 'win-lab@tpdev:lab-cp.txt' 2>&1 | Out-Null
    Must ($LASTEXITCODE -eq 0) 'telepy cp up failed'
    & $Telepy cp 'win-lab@tpdev:lab-cp.txt' "$Lab\cp-down.txt" 2>&1 | Out-Null
    Must ($LASTEXITCODE -eq 0) 'telepy cp down failed'
    Must ((Get-FileHash $up).Hash -eq (Get-FileHash "$Lab\cp-down.txt").Hash) 'the file came back different'
    "ls ok; exec whoami = $($who.Trim()); cp round trip ok"
}

# ══ CLI：每個指令 / Every CLI command ════════════════════════════════════════════════════════════════════════════
# 每個指令照使用者會打的樣子跑（runneradmin 的 PowerShell，Windows 內建的 ssh.exe 之外 PATH 上還有 Git 的）：該能用的
# 用 Must 擋；其他的只記下結果（token 的權限、伺服器沒有的功能，不算 Windows 的問題）。
# Every command as a person would type it (runneradmin's PowerShell; Git's ssh is on PATH next to Windows' own): what
# must work is asserted; the rest is recorded (a token's scopes or a feature the lab server lacks is no Windows bug).
# 跑一個 telepy 指令：stdin 是 $In（預設空的），最多 $Secs 秒；$NoEnv = 不帶 TELEPY_URL / TELEPY_TOKEN（存下的登入）。
# Runs one telepy command: stdin = $In (empty by default), at most $Secs; $NoEnv = without TELEPY_URL / TELEPY_TOKEN.
function TelepyRun([string[]]$ArgList, [int]$Secs = 90, [string]$In = '', [switch]$NoEnv) {
    $psi = [Diagnostics.ProcessStartInfo]::new($Telepy, ((@($ArgList) | ForEach-Object { QuoteArg $_ }) -join ' '))
    $psi.UseShellExecute = $false; $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
    $psi.Environment['NO_COLOR'] = '1'; $psi.Environment['TELEPY_NO_MASCOT'] = '1'
    if ($NoEnv) { [void]$psi.Environment.Remove('TELEPY_URL'); [void]$psi.Environment.Remove('TELEPY_TOKEN') }
    $p = [Diagnostics.Process]::Start($psi)
    $o = $p.StandardOutput.ReadToEndAsync(); $e = $p.StandardError.ReadToEndAsync()
    if ($In) { $p.StandardInput.Write($In) }
    $p.StandardInput.Close()
    $timedOut = -not $p.WaitForExit($Secs * 1000)
    if ($timedOut) { $p.Kill($true); $p.WaitForExit() }
    [void]$o.Wait(5000); [void]$e.Wait(5000)
    $text = ([string]$o.Result + [string]$e.Result).Trim()
    if ($timedOut) { $text += "`n(timed out after ${Secs}s)" }
    [pscustomobject]@{ Code = $(if ($timedOut) { -999 } else { $p.ExitCode }); Out = $text }
}
# 真的主控台（ConPTY，不經 SSH）：console.py 看到問題就打答案。/ A real console (ConPTY, no SSH): console.py types the
# answers when the questions show.
function RunAtConsole([string[]]$Command, [string[]]$Answers, [string]$Log) {
    $said = (& python "$Repo\scripts\windows-lab\console.py" $Log @Answers '--' @Command 2>&1 | Out-String)
    $m = [regex]::Match($said, 'exit=(-?\d+) asked=(\d+)')
    Must $m.Success "console.py: $said"
    [pscustomobject]@{ Code = [int]$m.Groups[1].Value; Asked = [int]$m.Groups[2].Value; Text = [IO.File]::ReadAllText($Log) }
}
# telepy 在真的主控台裡，選單與問題照答：打的字後面會自己加 Enter（`<看到的字>::<打的字>`）。GitHub 的執行環境設了 CI，
# telepy 在 CI 裡不出選單也不問，所以這裡把它拿掉；一次最多 $Secs 秒。
# telepy at a real console, its menus and questions answered: Enter follows what is typed (`<text seen>::<typed>`). The
# runner sets CI, where telepy shows no menu and asks nothing, so it is taken out here; $Secs at most for one run.
function TelepyAtConsole([string[]]$ArgList, [string[]]$Answers, [string]$Log, [int]$Secs = 240) {
    $ci = $env:CI
    try {
        Remove-Item Env:CI -ErrorAction SilentlyContinue
        $env:CONSOLE_LIMIT = "$Secs"
        RunAtConsole (@($Telepy) + $ArgList) $Answers $Log
    } finally { $env:CI = $ci; Remove-Item Env:CONSOLE_LIMIT -ErrorAction SilentlyContinue }
}
# 背景跑一個會一直開著的 telepy 指令（forward / proxy）。/ A telepy command that keeps running, in the background.
function CliBg([string[]]$ArgList, [string]$Log) {
    Start-Process $Telepy -ArgumentList (((@($ArgList) | ForEach-Object { QuoteArg $_ }) -join ' ')) -NoNewWindow -PassThru -RedirectStandardOutput $Log -RedirectStandardError "$Log.err"
}
$script:CliTable = [Collections.Generic.List[string]]::new()
# 一列結果；$Ok = $null 表示只記錄。/ One row of results; $Ok = $null = recorded only.
function CliRow([string]$Cmd, $R, $Ok) {
    $first = (($R.Out -split "`r?`n") | Where-Object { $_.Trim() } | Select-Object -First 3) -join ' | '
    $mark = if ($null -eq $Ok) { 'rec ' } elseif ($Ok) { 'ok  ' } else { 'FAIL' }
    $script:CliTable.Add(('{0} {1,-46} exit {2,-4} {3}' -f $mark, $Cmd, $R.Code, ($first -replace '\s+', ' ').Substring(0, [Math]::Min(220, ($first -replace '\s+', ' ').Length))))
    [IO.File]::AppendAllText("$Logs\cli-every.log", "=== $Cmd (exit $($R.Code))`n$($R.Out)`n`n")
}
function Has2([string]$Text, [string]$Needle) { $Text.IndexOf($Needle, [StringComparison]::OrdinalIgnoreCase) -ge 0 }

Step 'CLI: every command on Windows' {
    $fails = [Collections.Generic.List[string]]::new()
    function MustCli([string]$Cmd, $R, [bool]$Ok) { CliRow $Cmd $R $Ok; if (-not $Ok) { $fails.Add("$Cmd (exit $($R.Code)): $(($R.Out -split "`n" | Select-Object -Last 4) -join ' | ')") } }
    $t = 'win-lab@tpdev'

    $r = TelepyRun @('whoami'); MustCli 'whoami' $r ($r.Code -eq 0 -and (Has2 $r.Out 'winadmin'))
    $r = TelepyRun @('whoami', '--json'); MustCli 'whoami --json' $r ($r.Code -eq 0 -and ($r.Out | ConvertFrom-Json).user.username -eq 'winadmin')
    $r = TelepyRun @('status', 'win-lab'); MustCli 'status win-lab' $r ($r.Code -eq 0 -and (Has2 $r.Out 'win-lab'))
    $r = TelepyRun @('ls', '--json'); MustCli 'ls --json' $r ($r.Code -eq 0 -and [bool](@($r.Out | ConvertFrom-Json) | Where-Object { "$($_.name)$($_.host_friendly_name)" -match 'win-lab' }))
    $r = TelepyRun @('examples'); MustCli 'examples' $r ($r.Code -eq 0 -and $r.Out.Length -gt 200)
    $r = TelepyRun @('examples', 'ssh'); MustCli 'examples ssh' $r ($r.Code -eq 0)

    # ssh：三種方式，一行遠端指令。/ ssh: the three ways, one remote command.
    foreach ($via in @('', 'auto', 'ssh', 'web')) {
        $a = @('ssh', $t); if ($via) { $a += @('--via', $via) }; $a += @('--', 'whoami')
        $r = TelepyRun $a 120; MustCli ("ssh " + $(if ($via) { "--via $via " } else { '' }) + "$t -- whoami") $r ($r.Code -eq 0 -and (Has2 $r.Out 'tpdev'))
    }
    # scp：上去再下來。/ scp: up and back down.
    $up = "$Lab\scp-up.txt"; [IO.File]::WriteAllText($up, "scp from windows $(Get-Date -Format o)`n")
    $r = TelepyRun @('scp', $up, "${t}:scp-lab.txt") 120; MustCli 'scp up' $r ($r.Code -eq 0)
    Remove-Item "$Lab\scp-down.txt" -ErrorAction SilentlyContinue
    $r = TelepyRun @('scp', "${t}:scp-lab.txt", "$Lab\scp-down.txt") 120
    MustCli 'scp down' $r ($r.Code -eq 0 -and (Test-Path "$Lab\scp-down.txt") -and ((Get-Content "$Lab\scp-down.txt" -Raw) -eq (Get-Content $up -Raw)))
    # sftp：指令從 stdin 來。/ sftp: commands on stdin.
    $r = TelepyRun @('sftp', $t) 120 "ls`nbye`n"; MustCli 'sftp (ls, bye on stdin)' $r ($r.Code -eq 0 -and (Has2 $r.Out 'scp-lab.txt'))
    # rsync：Windows 通常沒有 rsync，要說清楚。/ rsync: Windows usually has none; it must say so.
    $r = TelepyRun @('rsync', $up, "${t}:rsync-lab.txt") 60; CliRow 'rsync (no rsync on Windows)' $r $null
    if ($r.Code -eq 0 -or -not (Has2 $r.Out 'rsync')) { $fails.Add("rsync without rsync installed should fail and name rsync: $($r.Out)") }

    # forward：裝置的 sshd 轉到本機的 port。/ forward: the device's sshd onto a local port.
    $fw = CliBg @('forward', $t, 'localhost:22', '-l', '23022') "$Logs\cli-forward.log"
    try {
        $banner = WaitFor 'the forwarded port' 60 {
            $c = [Net.Sockets.TcpClient]::new(); try { $c.Connect('127.0.0.1', 23022); $s = $c.GetStream(); $s.ReadTimeout = 5000; $b = [byte[]]::new(64); $n = $s.Read($b, 0, 64); $x = [Text.Encoding]::ASCII.GetString($b, 0, $n); if ($x -like 'SSH-*') { $x.Trim() } } catch { $null } finally { $c.Close() }
        }
        CliRow 'forward win-lab@tpdev localhost:22 -l 23022' ([pscustomobject]@{ Code = 0; Out = "banner: $banner" }) $true
    } catch { MustCli 'forward win-lab@tpdev localhost:22 -l 23022' ([pscustomobject]@{ Code = -1; Out = "$_ $(Get-Content "$Logs\cli-forward.log*" -Raw)" }) $false }
    finally { if (-not $fw.HasExited) { $fw.Kill($true) } }

    # proxy：經裝置出去的網頁 proxy。/ proxy: the web proxy leaving through the device.
    $r = TelepyRun @('proxy', '--json'); CliRow 'proxy --json (the list)' $r $null
    $px = CliBg @('proxy', 'win-lab', '-p', '28118') "$Logs\cli-proxy.log"
    try {
        $got = WaitFor 'an answer through the proxy' 60 { $o = & curl.exe -s -m 10 --noproxy '' -x http://127.0.0.1:28118 http://127.0.0.1:18981/api/auth/setup-status 2>&1; if ("$o" -match 'first_time_setup') { "$o" } }
        CliRow 'proxy win-lab -p 28118 + curl -x' ([pscustomobject]@{ Code = 0; Out = $got }) $true
    } catch { MustCli 'proxy win-lab -p 28118 + curl -x' ([pscustomobject]@{ Code = -1; Out = "$_ $(Get-Content "$Logs\cli-proxy.log*" -Raw)" }) $false }
    finally { if (-not $px.HasExited) { $px.Kill($true) } }

    # config install / update / remove，中間用 Windows 自己的 ssh.exe 連一次。/ config install / update / remove, with
    # Windows' own ssh.exe in between.
    $r = TelepyRun @('config', 'install', 'win-lab') 120; MustCli 'config install win-lab' $r ($r.Code -eq 0)
    # One file per (server, account) under ~/.ssh/telepy.d, Included from ~/.ssh/config.
    $conf = "$env:USERPROFILE\.ssh\telepy.d"
    $alias = @(Get-ChildItem "$conf\*.conf" -ErrorAction SilentlyContinue | Get-Content | Where-Object { $_ -match '^Host\s+(\S*win-lab\S*)' } | ForEach-Object { $Matches[1] }) | Select-Object -First 1
    if ($alias) {
        # No account given: the installed file's own User (the tunnel's default account, tpdev) must be right.
        $o = & $Ssh -o BatchMode=yes $alias whoami 2>&1 | Out-String
        MustCli "ssh.exe $alias whoami (after config install)" ([pscustomobject]@{ Code = $LASTEXITCODE; Out = $o }) ($LASTEXITCODE -eq 0 -and (Has2 $o 'tpdev'))
    } else { $fails.Add("config install wrote no win-lab host into $conf") }
    $r = TelepyRun @('config', 'update') 120; MustCli 'config update' $r ($r.Code -eq 0)
    # 你自己寫的、經過這個名稱的主機：移除時說出來，一個字都不動。/ A host of your own that goes through the name: the
    # removal names it and changes nothing in it.
    $mine = "$env:USERPROFILE\.ssh\config"; $own = "Host lab-behind`n    HostName 10.255.0.9`n    ProxyJump $alias`n"
    [IO.File]::AppendAllText($mine, "`n$own")
    $r = TelepyRun @('config', 'remove', '--all') 120
    $left = @(Get-ChildItem "$conf\*.conf" -ErrorAction SilentlyContinue | Get-Content | Where-Object { $_ -match '^Host\s+\S*win-lab' })
    $text = [IO.File]::ReadAllText($mine)
    MustCli 'config remove --all (a host of your own goes through it)' $r ($r.Code -eq 0 -and $left.Count -eq 0 -and (Has $r.Out 'left as they are: lab-behind') -and $text.Contains($own))
    [IO.File]::WriteAllText($mine, $text.Replace($own, ''))
    # The page's PowerShell install below must write the gateway's keys itself: nothing of this one stays behind.
    Remove-Item "$env:USERPROFILE\.ssh\telepy_known_hosts" -ErrorAction SilentlyContinue

    # 其他：只記錄。/ The rest: recorded.
    foreach ($a in @(@('sessions'), @('recordings', 'ls'), @('snippets', 'ls'), @('keys'), @('keys', 'check', 'win-lab'), @('lan', 'ls', 'win-lab'),
                     @('api', 'tokens'), @('api', 'activity', '--limit', '5'), @('admin', 'users'), @('browse', 'ls'), @('update', '--check'),
                     @('uninstall', '--dry-run'), @('doctor'))) {
        $r = TelepyRun $a 120; CliRow ($a -join ' ') $r $null
    }
    # run：先存一個 snippet。/ run: a snippet saved first.
    try { Api Post '/api/snippets' @{ name = 'lab-whoami'; command = 'whoami'; scope = 'user' } | Out-Null } catch { CliRow 'POST /api/snippets' ([pscustomobject]@{ Code = -1; Out = "$_" }) $null }
    $r = TelepyRun @('run', 'lab-whoami', $t, '-y') 120; CliRow "run lab-whoami $t -y" $r $null

    # completions：PowerShell 的補完真的能載入、能補。/ completions: PowerShell's actually loads and completes.
    $r = TelepyRun @('completions', 'powershell'); MustCli 'completions powershell' $r ($r.Code -eq 0 -and $r.Out.Length -gt 100)
    $comp = "$Lab\telepy-completion.ps1"; [IO.File]::WriteAllText($comp, $r.Out)
    $check = & pwsh -NoProfile -Command "`$env:Path = '$(Split-Path $Telepy);' + `$env:Path; . '$comp'; (TabExpansion2 -inputScript 'telepy ss' -cursorColumn 9).CompletionMatches.CompletionText -join ','" 2>&1 | Out-String
    MustCli 'completions powershell: TabExpansion2 "telepy ss"' ([pscustomobject]@{ Code = 0; Out = $check }) ($check -match '\bssh\b')

    # login --token：存進 Windows 的認證管理員，之後不靠環境變數也能用；logout 再拿掉。/ login --token: kept in Windows'
    # Credential Manager, used without the environment variables; logout removes it.
    $r = TelepyRun @('login', $Api, '--with-token', $env:TELEPY_TOKEN) 60 -NoEnv; MustCli 'login <url> --with-token (Credential Manager)' $r ($r.Code -eq 0 -and (Has2 $r.Out 'system keyring'))
    $r = TelepyRun @('whoami') 60 -NoEnv; MustCli 'whoami (signed in, no env)' $r ($r.Code -eq 0 -and (Has2 $r.Out 'winadmin'))
    $r = TelepyRun @('logout') 60 -NoEnv; MustCli 'logout' $r ($r.Code -eq 0)
    $r = TelepyRun @('whoami') 60 -NoEnv; MustCli 'whoami after logout (not signed in)' $r ($r.Code -ne 0 -and $r.Code -ne -999 -and (Has2 $r.Out 'Not signed in'))

    $script:CliTable -join "`n"
    if ($fails.Count) { throw ("{0} command(s) failed:`n{1}`n`n{2}" -f $fails.Count, ($fails -join "`n"), ($script:CliTable -join "`n")) }
}

# 裝置上的金鑰檔被人動過：`telepy keys check` 每次都去裝置上看，不照 Telepy 的紀錄說；少掉的那一把 Telepy 自己放回去。
# 要放回去時剛好有人開著那個檔也一樣（Windows 不讓人換掉別人開著的檔）：這裡由這台自己開著它，check 回來一秒多才放開，
# 所以 Telepy 一定碰得到，等一下再試就好——沒有那幾次再試，要等到兩分鐘後才放得回去。
# Somebody changed the key file on the device: `telepy keys check` looks there every time instead of going by Telepy's
# records, and Telepy puts the missing key back by itself. Also when somebody has the file open just then (Windows lets
# nobody replace a file that is open): this machine holds it open until a second or so after the check, so Telepy is sure
# to meet that and tries again a moment later; without those tries the key would be back two minutes on.
Step 'CLI (Windows): keys check goes by the device''s key file as it is now' {
    $blob = ($script:LaptopPub -split '\s+')[1]
    $file = '$f = "$env:USERPROFILE\.ssh\authorized_keys"; $lines = @([IO.File]::ReadAllText($f) -split "(?<=\n)"); '
    $others = { AsDev ($file + '-join @($lines | Where-Object { -not $_.Contains("' + $blob + '") })') }
    $r = TelepyRun @('keys', 'check', 'win-lab')
    Must ($r.Code -eq 0 -and (Has2 $r.Out 'your key is installed')) "before (exit $($r.Code)):`n$($r.Out)"
    $before = & $others
    AsDev ($file + '[IO.File]::WriteAllText($f, (-join @($lines | Where-Object { -not $_.Contains("' + $blob + '") })))') | Out-Null
    $log = "$Logs\server.log"; $said = @(Get-Content $log).Count
    # 像一般讀檔的程式那樣開著：別人讀得到、也寫得進去，就是換不掉。/ Open as a program that reads it would have it: others may read and write it, but not replace it.
    $held = [IO.File]::Open('C:\Users\tpdev\.ssh\authorized_keys', 'Open', 'Read', 'ReadWrite')
    try { $r = TelepyRun @('keys', 'check', 'win-lab'); Start-Sleep -Milliseconds 1500 } finally { $held.Dispose() }
    Must ($r.Code -eq 1 -and (Has2 $r.Out 'on the key list, not installed yet')) "with the key gone from the file (exit $($r.Code)):`n$($r.Out)"
    $t = [Diagnostics.Stopwatch]::StartNew()
    WaitFor 'the key to be put back' 20 { $x = TelepyRun @('keys', 'check', 'win-lab'); if ($x.Code -eq 0 -and (Has2 $x.Out 'your key is installed')) { $x } } | Out-Null
    $waited = Get-Content $log | Select-Object -Skip $said | Select-String 'the key file was in use on the device' | Select-Object -Last 1
    Must ($null -ne $waited) "the key is back, but Telepy never met the open file, so this step proved nothing about it:`n$((Get-Content $log | Select-Object -Skip $said | Select-String 'device_keys' | Select-Object -Last 20) -join "`n")"
    $n = AsDev ($file + '@($lines | Where-Object { $_.Contains("' + $blob + '") }).Count')
    Must ($n -eq '1') "the key is in the file $n time(s)"
    $after = & $others
    Must ($after -eq $before) "the other lines changed:`n$before`n---`n$after"
    "installed; taken out by hand: said at once; written once the open file was free ($([regex]::Match(("$waited" -replace '\x1b\[[0-9;]*m'), 'waited_ms=\d+').Value)), back $([int]$t.Elapsed.TotalSeconds) s after that, the other lines as they were"
}

# ══ 裝置後面的主機 / A machine behind the device ══════════════════════════════════════════════════════════════════════
# `telepy ssh <通道>/<主機>`：這台自己的區網位址當作「裝置後面的主機」，登入那裡用的是筆電自己的金鑰或密碼。最後一跳必須是
# 裝置上的 sshd 連過去的：在那一頭看來源的 port 是哪個程式開的；筆電自己直接連的話會是 ssh。
# `telepy ssh <tunnel>/<host>`: this machine's own LAN address plays the host behind the device, and the sign-in there is
# the laptop's own key or a password. The last hop has to come from sshd on the device: the far end looks which program
# opened the port it was reached from; had the laptop connected by itself, that would be ssh.
Step 'CLI (Windows): telepy ssh <tunnel>/<host> reaches a machine behind the device (key, password, menu, its own known_hosts)' {
    # 這台從哪個位址出門：問一個 UDP socket（什麼都不會送）。Get-NetIPConfiguration 有一次把同一張網卡列了兩次，自己就停了。
    # The address this machine goes out from, asked of a UDP socket (nothing is sent). Get-NetIPConfiguration once listed an adapter twice and stopped on it.
    $out = [Net.Sockets.UdpClient]::new('192.0.2.1', 9)
    $ip = "$($out.Client.LocalEndPoint.Address)"
    $out.Dispose()
    Must ($ip -match '^\d+(\.\d+){3}$') "no LAN address: $ip"
    $code = @'
$c = $env:SSH_CONNECTION -split ' '
$owner = netstat -ano | ForEach-Object { $f = -split $_; if ($f.Count -ge 5 -and $f[1].EndsWith(":$($c[1])") -and $f[2].EndsWith(":$($c[3])")) { $f[4] } } | Select-Object -First 1
"me=$(whoami) at=$($c[2]) opened-by=$((Get-Process -Id $owner -ErrorAction SilentlyContinue).ProcessName)"
'@
    $probe = @('--', 'powershell', '-NoProfile', '-NonInteractive', '-EncodedCommand', [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code)))
    $batch = @('--ssh-opt', '-o BatchMode=yes'); $new = @('--ssh-opt', '-o StrictHostKeyChecking=accept-new')
    function There([string]$What, [string[]]$ArgList) {
        $r = TelepyRun (@('ssh') + $ArgList + $batch + $probe) 120
        $m = [regex]::Match($r.Out, 'me=\S+ at=\S+ opened-by=\S*').Value
        Must ($r.Code -eq 0 -and $m -match '\\tpdev at=' -and $m -match 'opened-by=sshd') "$What (exit $($r.Code)):`n$($r.Out)"
        "${What}: $m"
    }
    # 第一次收下那台的主機金鑰，之後就認得它，不必再收一次。/ The first run takes the machine's host key; after that it is known.
    There 'by its address' (@("win-lab@tpdev/tpdev@$ip") + $new)
    There 'by its address, --via ssh' @("win-lab@tpdev/tpdev@$ip", '--via', 'ssh')
    There 'by its address, --via web' @("win-lab@tpdev/tpdev@$ip", '--via', 'web')
    # 它的主機金鑰記在這條通道自己的檔，不在 ~/.ssh/known_hosts：私有位址到處重複。/ Its host key is kept in a file of this
    # tunnel's own, not in ~/.ssh/known_hosts: private addresses repeat everywhere.
    $kept = @(Get-ChildItem "$env:USERPROFILE\.ssh\telepy\lan" -Recurse -File)
    Must ($kept.Count -eq 1 -and $kept[0].Name -eq "$($script:TunnelId).known_hosts" -and [IO.File]::ReadAllText($kept[0].FullName).Contains($ip)) "the host key is kept in: $($kept.FullName -join ', ')"
    Must (-not "$(Get-Content "$env:USERPROFILE\.ssh\known_hosts" -Raw -ErrorAction SilentlyContinue)".Contains($ip)) 'the host key went into ~/.ssh/known_hosts'
    $r = TelepyRun (@('ssh', "win-lab/tpdev@$ip") + $batch + @('--', 'exit', '7')) 120
    Must ($r.Code -eq 7) "the command's exit status (exit $($r.Code)):`n$($r.Out)"
    # 清單裡的一台：名稱由裝置自己去查，帳號用存著的。/ One of the list: the device looks its name up, and the saved login is used.
    $h = Api Post "/api/reverse/server/$($script:TunnelId)/lan/hosts" @{ address = $env:COMPUTERNAME; label = 'lab-nas'; username = 'tpdev' }
    $name = $env:COMPUTERNAME.ToLower()
    try {
        There 'by its label, with the saved login' (@('win-lab/lab-nas') + $new)
        # 使用者名稱有空白、有中文的電腦很多：telepy 給 ssh 的檔放在那樣的路徑裡。/ Many PCs have a user name with a space or
        # Chinese in it: the files telepy hands to ssh in a path like that.
        $env:TELEPY_SSH_DIR = "$Lab\王 小明\.ssh\telepy"
        There 'with a space and Chinese in the path' (@("win-lab/tpdev@$ip") + $new)
        # 人坐在主控台前：選一台、答應主機金鑰、打密碼、在那台的 shell 裡打字。/ A person at a console: a host picked, its
        # key agreed to, the password typed, then the shell over there.
        $c = TelepyAtConsole @('ssh', 'win-lab/', '--ssh-opt', '-o PubkeyAuthentication=no') @('Choose a host behind win-lab to open a shell on::lab-nas', 'continue connecting::yes', "'s password::$DevPassword", 'C:\Users\tpdev>::whoami', 'C:\Users\tpdev>::exit') "$Logs\ssh-lan-console.log" 120
        Must ($c.Code -eq 0 -and $c.Asked -eq 5 -and (Has $c.Text "telepy ssh win-lab/$name") -and (Has $c.Text "Connecting to tpdev@$name through win-lab as tpdev") -and (Has $c.Text "$name\tpdev")) "at a console: exit $($c.Code), asked $($c.Asked):`n$($c.Text)"
        "at a console: picked from the menu, the key agreed to, the password typed: a shell on $name"
    } finally {
        Remove-Item Env:TELEPY_SSH_DIR -ErrorAction SilentlyContinue
        Api Delete "/api/reverse/server/$($script:TunnelId)/lan/hosts/$($h.id)" | Out-Null
    }
}

# ══ 筆電的 ssh config（PowerShell 指令）/ The laptop's ssh config (PowerShell commands) ══════════════════════════════
Step 'LAN: a scan through a plain Windows account (no CIM: .NET interfaces, arp -a, .NET names)' {
    # tpdev 是一般帳號：Get-NetIPAddress / Get-NetNeighbor（CIM）經 SSH 會被拒，以前這裡就是「找不到私有網路」。
    # tpdev is a plain account: Get-NetIPAddress / Get-NetNeighbor (CIM) are refused over SSH, which used to end here
    # as "could not find the device's private networks".
    # 掃描之前的鄰居表（之後才出現的不算：掃描讀表時它們還不在）。類型那個字依語系而不同：不看它，只略過廣播與群播。
    # The neighbour table before the scan (entries that appear later do not count: they were not there when the scan
    # read it). The type word is in the system's language: ignored, only broadcast and multicast are skipped.
    $mine = @(arp -a | ForEach-Object { if ($_ -match '^\s*(\d+\.\d+\.\d+\.\d+)\s+([0-9a-f]{2}(-[0-9a-f]{2}){5})\s+\S+') { [pscustomobject]@{ Ip = $Matches[1]; Mac = $Matches[2] } } } | Where-Object { $_.Mac -notmatch '^(ff-ff-ff-ff-ff-ff|01-00-5e-)' })
    $r = TelepyRun @('lan', 'scan', 'win-lab', '--json', '--no-identify') 300
    $at = $r.Out.IndexOf('{')
    Must ($r.Code -eq 0 -and $at -ge 0) "lan scan failed:`n$($r.Out)"
    $j = $r.Out.Substring($at) | ConvertFrom-Json
    Must ($j.scan.phase -eq 'done' -and @($j.scan.networks).Count -gt 0) "no networks / not done:`n$($r.Out)"
    # 同一台機器的鄰居表：裡面有掃描範圍內的動態項目，掃描結果就要有它和它的 MAC。/ The same machine's neighbour table:
    # a dynamic entry inside the scanned networks must come back from the scan with its MAC.
    $inScan = @($mine | Where-Object { $ip = $_.Ip; @($j.scan.networks) | Where-Object { $n, $bits = $_ -split '/'; $m = [uint32]0; if ([int]$bits) { $m = [uint32]([math]::Pow(2, 32) - [math]::Pow(2, 32 - [int]$bits)) }; $a = [BitConverter]::ToUInt32(([Net.IPAddress]::Parse($ip).GetAddressBytes()[3..0]), 0); $b = [BitConverter]::ToUInt32(([Net.IPAddress]::Parse($n).GetAddressBytes()[3..0]), 0); ($a -band $m) -eq ($b -band $m) } })
    # 失敗時附上 tpdev 經 SSH 看到的 `arp -a` 與閘道（掃描讀的就是這些）。/ On failure, what tpdev sees over SSH (what
    # the scan reads) comes with it.
    $seen = { "--- arp -a as tpdev:`n$(& $Telepy exec win-lab@tpdev -- arp -a 2>&1 | Out-String)`n--- the server's LAN lines:`n$((Get-Content "$Logs\server.log" -ErrorAction SilentlyContinue | Select-String 'LAN scan' | Select-Object -Last 40) -join "`n")" }
    foreach ($e in $inScan) {
        $h = @($j.hosts) | Where-Object { $_.address -eq $e.Ip }
        if (-not ([bool]$h -and "$($h.mac)" -eq ($e.Mac -replace '-', ':'))) { throw "the scan lost $($e.Ip) ($($e.Mac)) from the neighbour table:`n$($r.Out)`n$(& $seen)" }
    }
    if (-not $j.lan.gateway) { throw "no gateway:`n$($r.Out)`n$(& $seen)" }
    "networks: $(@($j.scan.networks) -join ', '); hosts: $(@($j.hosts).Count); neighbours checked: $($inScan.Count)`n" + ((@($j.hosts) | ForEach-Object { "$($_.address) $($_.mac) $($_.hostname)" }) -join "`n")
}

Step 'DefaultShell = PowerShell: device facts, the administrators probe, a LAN scan and the VPN carrier finder still work' {
    # sshd 的 DefaultShell 改成 PowerShell 時，外層會先展開雙引號裡的 `$`：Telepy 的 PowerShell 一律編碼送出。sshd 啟動時
    # 讀這個值，所以改了要重啟（連線池的連線跟著斷，Telepy 會重連）。/ With sshd's DefaultShell set to PowerShell the outer
    # shell expands `$` inside double quotes first: Telepy's PowerShell always goes encoded. sshd reads the value when it
    # starts, so it is restarted (the pooled connections drop with it; Telepy connects again).
    $k = 'HKLM:\SOFTWARE\OpenSSH'
    $before = (Get-ItemProperty -LiteralPath $k -ErrorAction SilentlyContinue).DefaultShell
    $since = (Get-Date).ToUniversalTime()
    New-ItemProperty -Path $k -Name DefaultShell -Value "$env:WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe" -PropertyType String -Force | Out-Null
    Restart-Service sshd
    try {
        # 外層真的是 PowerShell：cmd 會把這行原樣印出來。/ The outer shell really is PowerShell: cmd would print the line as it is.
        $shell = (& $Ssh @DevArgs '$PSVersionTable.PSEdition' 2>&1 | Out-String).Trim()
        Must ($shell -eq 'Desktop') "the default shell is not Windows PowerShell: $shell"
        $script:ProbeErr = ''
        try {
            $e = WaitFor 'a fresh device probe' 120 {
                try { $x = Api Post "/api/reverse/server/$($script:TunnelId)/probe" } catch { $script:ProbeErr = "$_"; return $null }
                if (-not $x.probe_error -and $x.facts_at -and ([DateTime]$x.facts_at).ToUniversalTime() -gt $since) { $x } else { $script:ProbeErr = "probe_error: $($x.probe_error); facts_at: $($x.facts_at)"; $null }
            }
        } catch { throw "$_`nlast answer: $script:ProbeErr" }
        Must ("$($e.facts.os)" -match 'Windows' -and $e.facts.mem_total_kb -gt 0 -and @($e.lan).Count -gt 0) "device facts under PowerShell: $($e | ConvertTo-Json -Depth 5 -Compress)"
        # 管理員偵測：立即同步會忘掉平台、重新探測。/ The administrators probe: a sync forgets the platform and probes again.
        Api Post "/api/reverse/server/$($script:TunnelId)/device-keys/sync" @{} | Out-Null
        $dk = Api Get "/api/reverse/server/$($script:TunnelId)/device-keys"
        Must ($dk.platform.windows -and -not $dk.platform.error) "administrators probe under PowerShell: $($dk.platform | ConvertTo-Json -Compress)"
        $r = TelepyRun @('lan', 'scan', 'win-lab', '--json', '--no-identify') 300
        $at = $r.Out.IndexOf('{')
        Must ($r.Code -eq 0 -and $at -ge 0) "lan scan under PowerShell:`n$($r.Out)"
        $j = $r.Out.Substring($at) | ConvertFrom-Json
        Must (@($j.scan.networks).Count -gt 0 -and $j.lan.gateway) "no networks or gateway under PowerShell:`n$($r.Out)"
        # VPN 的 carrier 尋找指令（tpdev 這時還沒有 carrier：要說「沒有」，而不是 PowerShell 的語法錯誤）。/ The VPN's
        # carrier finder (tpdev has no carrier yet: it must say none, not fail as PowerShell syntax).
        $agent = AgentAsDev
        Must ($agent -match 'TELEPY-AGENT-NONE') "the carrier finder under PowerShell:`n$agent"
        "shell: $shell; facts: $($e.facts.os) at $($e.facts_at); LAN: $(@($e.lan) -join ', '); administrators probe: windows; scan: $(@($j.scan.networks) -join ', '), gateway $($j.lan.gateway), $(@($j.hosts).Count) hosts; finder: none"
    } finally {
        if ($before) { Set-ItemProperty -LiteralPath $k -Name DefaultShell -Value $before } else { Remove-ItemProperty -LiteralPath $k -Name DefaultShell -ErrorAction SilentlyContinue }
        Restart-Service sshd
    }
}

Step 'SSH config: the PowerShell install command (Windows PowerShell 5.1), then ssh win-lab' {
    $cfg = Api Get "/tunnels/server/config/$($script:TunnelId)?username_ids=$($script:UsernameId)&transport=auto"
    $cfg | ConvertTo-Json -Depth 8 | Set-Content -Encoding utf8 "$Lab\config.json"
    $install = PageCommand @('ssh-install', "$Lab\config.json")
    [IO.File]::WriteAllText("$Logs\ssh-install.ps1", $install)
    foreach ($round in 1, 2) {   # 第二次 = 重跑不會多一份 / the second run must not add a second copy
        $out = & powershell -NoProfile -ExecutionPolicy Bypass -File "$Logs\ssh-install.ps1" 2>&1 | Out-String
        [IO.File]::WriteAllText("$Logs\ssh-install-run$round.log", $out)
        Must ($LASTEXITCODE -eq 0) "install run $round failed: $out"
        Must (Test-Path "$env:USERPROFILE\.ssh\telepy.conf") "install run $round wrote no telepy.conf; it said:`n$out"
    }
    $conf = Get-Content "$env:USERPROFILE\.ssh\telepy.conf" -Raw
    $blocks = ([regex]::Matches($conf, '(?m)^# >>> telepy win-lab >>>')).Count
    Must ($blocks -eq 1) "telepy.conf has $blocks win-lab blocks after two runs"
    $top = (Get-Content "$env:USERPROFILE\.ssh\config" -TotalCount 3) -join ' '
    Must ($top -match 'Include telepy.conf') "~/.ssh/config does not start with the Include: $top"
    $who = & $Ssh -o BatchMode=yes -o ConnectTimeout=30 win-lab whoami 2>&1 | Out-String
    Must ($LASTEXITCODE -eq 0 -and $who -match 'tpdev') "ssh win-lab: $who"
    "installed twice → one block; ssh win-lab whoami = $($who.Trim())"
    $carDir = "$env:LOCALAPPDATA\telepy"
    Must (Test-Path "$carDir\telepy-carrier.exe") "telepy-carrier.exe was not installed in $carDir"
    Must (([Environment]::GetEnvironmentVariable('Path', 'User') -split ';') -contains $carDir) "$carDir is not on the user PATH"
    Must ($conf -notmatch '%d/') "a %d is left in telepy.conf:`n$conf"
}

Step 'SSH config: the hand-pasted block names telepy-carrier only, and Windows'' ssh finds it through PATH' {
    # 照「手動貼上」做：區塊貼進 ~/.ssh/telepy.conf、~/.ssh/config 只有 Include（原本的兩個檔先備份、最後放回）。裝置區塊的
    # `ssh -W` 子程序讀的也是這兩個檔，所以裡面只剩只寫程式名的那一份。用像新開的終端機那樣的 PATH（登錄裡的使用者 + 系統）
    # 跑 Windows 的 ssh.exe；拿掉 %LOCALAPPDATA%\telepy 就該是「找不到程式」（證明是 PATH 找到的）。放進 WindowsApps 的結果
    # 只記錄（不採用，見筆記）。
    # Done as "Paste by hand" says: the blocks in ~/.ssh/telepy.conf, ~/.ssh/config only the Include (both files backed
    # up first and put back at the end). The device block's `ssh -W` child reads these files too, so only the
    # name-only copy is there. Windows' ssh.exe runs with a PATH like a new terminal's (the registry's user + machine
    # PATH); without %LOCALAPPDATA%\telepy it must be "program not found" (so PATH found it). The WindowsApps result
    # is recorded only (not used, see the notes).
    $manual = PageCommand @('ssh-manual', "$Lab\config.json")
    Must ($manual -match '(?m)^\s*ProxyCommand telepy-carrier --stay ' -and $manual -notmatch '%d') "the hand-pasted block:`n$manual"
    [IO.File]::WriteAllText("$Logs\ssh-manual.conf", $manual)
    $sshd = "$env:USERPROFILE\.ssh"
    $carDir = "$env:LOCALAPPDATA\telepy"
    $fresh = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
    $without = (($fresh -split ';') | Where-Object { $_ -and $_.TrimEnd('\') -ne $carDir }) -join ';'
    $saved = $env:Path
    Copy-Item "$sshd\config" "$Lab\config.saved" -Force
    Copy-Item "$sshd\telepy.conf" "$Lab\telepy.conf.saved" -Force
    try {
        [IO.File]::WriteAllText("$sshd\config", "Include telepy.conf`n")
        [IO.File]::WriteAllText("$sshd\telepy.conf", $manual)
        $env:Path = $fresh
        $who = & $Ssh -o BatchMode=yes -o ConnectTimeout=30 win-lab whoami 2>&1 | Out-String
        Must ($LASTEXITCODE -eq 0 -and $who -match 'tpdev') "ssh win-lab with the hand-pasted block and the user PATH: $who"
        $env:Path = $without
        $miss = & $Ssh -o BatchMode=yes -o ConnectTimeout=15 win-lab whoami 2>&1 | Out-String
        Must ($LASTEXITCODE -ne 0 -and $miss -match 'error:2|No such file|cannot find|not found|not recognized') "without $carDir on PATH it should not find telepy-carrier: exit $LASTEXITCODE, $miss"
        $apps = "$env:LOCALAPPDATA\Microsoft\WindowsApps"
        $note = 'WindowsApps: not tried (the folder is missing)'
        if (Test-Path $apps) {
            Copy-Item "$carDir\telepy-carrier.exe" "$apps\telepy-carrier.exe" -Force
            $env:Path = (@($without, $apps) | Where-Object { $_ }) -join ';'
            $viaApps = & $Ssh -o BatchMode=yes -o ConnectTimeout=30 win-lab whoami 2>&1 | Out-String
            $note = "WindowsApps (record only): exit $LASTEXITCODE, $($viaApps.Trim())"
            Remove-Item "$apps\telepy-carrier.exe" -Force -ErrorAction SilentlyContinue
        }
    } finally {
        $env:Path = $saved
        Copy-Item "$Lab\config.saved" "$sshd\config" -Force
        Copy-Item "$Lab\telepy.conf.saved" "$sshd\telepy.conf" -Force
    }
    "with %LOCALAPPDATA%\telepy on PATH: ssh win-lab whoami = $($who.Trim())"
    "without it: $((($miss -split "`n") | Where-Object { $_.Trim() } | Select-Object -Last 1))"
    $note
}

# 網頁上的一段 PowerShell 照貼的樣子跑（Windows PowerShell 5.1），腳本與輸出留在 log。/ A PowerShell command of the page
# run as pasted (Windows PowerShell 5.1); the script and what it said stay in the logs.
function RunPage([string]$Name, [string[]]$ArgList) {
    [IO.File]::WriteAllText("$Logs\$Name.ps1", (PageCommand $ArgList))
    $out = & powershell -NoProfile -ExecutionPolicy Bypass -File "$Logs\$Name.ps1" 2>&1 | Out-String
    [IO.File]::WriteAllText("$Logs\$Name-run.log", $out)
    Must ($LASTEXITCODE -eq 0) "$Name failed: $out"
    $out
}
$OwnHost = "Host lab-behind`n    HostName 10.255.0.9`n    ProxyJump win-lab`n"
function ConfText { "$(Get-Content "$env:USERPROFILE\.ssh\telepy.conf" -Raw -ErrorAction SilentlyContinue)" }

# 設了名稱前綴：新名稱裝上去，舊名稱照「這個區塊是哪台裝置的」拿掉（網頁不知道舊名稱是什麼）；你自己寫的、經過舊名稱的
# 主機說出來，不動它。/ A name prefix is set: the new name is installed, and the old one goes by which device its block is
# for (the page does not know what it was called); a host of your own that goes through it is named and left alone.
Step 'SSH config: after a prefix, the old name goes by what its block is, and a host of your own through it is named' {
    $mine = "$env:USERPROFILE\.ssh\config"
    [IO.File]::AppendAllText($mine, "`n$OwnHost")
    try {
        Api Post '/api/user/settings' @{ ssh_alias_prefix = 'work-' } | Out-Null
        Api Get "/tunnels/server/config/$($script:TunnelId)?username_ids=$($script:UsernameId)&transport=auto" | ConvertTo-Json -Depth 8 | Set-Content -Encoding utf8 "$Lab\config-work.json"
        RunPage 'ssh-install-work' @('ssh-install', "$Lab\config-work.json") | Out-Null
        $both = ConfText
        Must ($both -match '(?m)^Host win-lab\s*$' -and $both -match '(?m)^Host work-win-lab\s*$') "both names after the second install:`n$both"
        $out = RunPage 'ssh-others' @('ssh-others', "$Lab\config-work.json")
        Must ((Has $out 'blocks under other names: win-lab') -and (Has $out 'lab-behind (through win-lab)')) "what it said:`n$out"
        $now = ConfText
        Must ($now -notmatch '(?m)^Host win-lab\s*$' -and $now -match '(?m)^Host work-win-lab\s*$') "only the new name is to stay:`n$now"
        Must ([IO.File]::ReadAllText($mine).Contains($OwnHost)) 'the host of your own was changed'
        $who = & $Ssh -o BatchMode=yes -o ConnectTimeout=30 work-win-lab whoami 2>&1 | Out-String
        Must ($LASTEXITCODE -eq 0 -and $who -match 'tpdev') "ssh work-win-lab: $who"
        $again = RunPage 'ssh-others-again' @('ssh-others', "$Lab\config-work.json")
        Must ((Has $again 'nothing was changed') -and -not (Has $again 'lab-behind')) "the second time:`n$again"
        "win-lab gone, work-win-lab stays: ssh work-win-lab whoami = $($who.Trim()); lab-behind (through win-lab) named, unchanged; a second run finds nothing"
    } finally {
        Api Post '/api/user/settings' @{ ssh_alias_prefix = '' } | Out-Null
        RunPage 'ssh-remove-work' @('ssh-remove', "$Lab\config-work.json") | Out-Null
        RunPage 'ssh-install-again' @('ssh-install', "$Lab\config.json") | Out-Null
    }
}

Step 'SSH config: the PowerShell remove command' {
    Must (Test-Path "$env:USERPROFILE\.ssh\telepy.conf") 'nothing to remove: the install step wrote no telepy.conf'
    $mine = "$env:USERPROFILE\.ssh\config"
    Must ([IO.File]::ReadAllText($mine).Contains($OwnHost)) 'the host of your own is not there (the step before this one adds it)'
    $out = RunPage 'ssh-remove' @('ssh-remove', "$Lab\config.json")
    Must (Has $out 'lab-behind (through win-lab)') "the host of your own is not named:`n$out"
    $text = [IO.File]::ReadAllText($mine)
    Must ($text.Contains($OwnHost)) 'the host of your own was changed'
    [IO.File]::WriteAllText($mine, $text.Replace($OwnHost, ''))
    $all = (Get-Content "$env:USERPROFILE\.ssh\telepy.conf" -Raw -ErrorAction SilentlyContinue) + (Get-Content "$env:USERPROFILE\.ssh\config" -Raw)
    Must (-not ($all -match '(?m)^\s*Host\s+win-lab\s*$')) 'a Host win-lab block is still there'
    $g = & $Ssh -G win-lab 2>&1 | Select-String '^hostname ' | Out-String
    Must ($g -match 'hostname win-lab') "ssh still resolves win-lab to something: $g"
    'win-lab block gone; ssh -G win-lab = the bare name'
}

# ══ telepy vpn（Wintun）══════════════════════════════════════════════════════════════════════════════════════════
$VpnNet = '198.51.100.0/24'   # TEST-NET-2：沒有人用，路由一看就知道是誰加的 / unused, so its route can only be ours
# 開一個自己的主控台跑 telepy vpn，輸出寫進檔案（Ctrl+C 要送進那個主控台）。
# Starts telepy vpn in a console of its own, output to a file (Ctrl+C has to go to that console).
function StartVpn([string]$Name, [string[]]$More = @(), [string]$Target = 'win-lab@tpdev') {
    $log = "$Logs\vpn-$Name.log"
    $line = "`"$Telepy`" vpn $Target $VpnNet $($More -join ' ') > `"$log`" 2>&1"
    # cmd /c 會剝掉整行最外面那對引號，所以整行再包一層。/ cmd /c strips the line's outer quotes: wrap it once more.
    $p = Start-Process cmd.exe -ArgumentList "/c `"$line`"" -WindowStyle Hidden -PassThru
    [pscustomobject]@{ Cmd = $p; Log = $log }
}
function VpnRoute { Get-NetRoute -DestinationPrefix $VpnNet -ErrorAction SilentlyContinue }
function VpnLog($v) { Get-Content $v.Log -Raw -ErrorAction SilentlyContinue }
function TelepyPid($v) { (Get-CimInstance Win32_Process -Filter "ParentProcessId=$($v.Cmd.Id) AND Name='$(Split-Path $Telepy -Leaf)'").ProcessId }
# Ctrl+C 送進 telepy vpn 的主控台：另開一個 Windows PowerShell 掛上那個主控台再送，自己不受影響。
# Ctrl+C into telepy vpn's console: a separate Windows PowerShell attaches to that console and sends it.
# $Times：連按幾下，每 50 毫秒一下（人看畫面沒動就會這樣按）。/ $Times: pressed that often, 50 ms apart (what people do when nothing seems to happen).
function SendCtrlC([int]$ProcessId, [int]$Times = 1) {
    $code = @"
Add-Type -Namespace W -Name K -MemberDefinition '[DllImport("kernel32.dll")] public static extern bool FreeConsole(); [DllImport("kernel32.dll")] public static extern bool AttachConsole(uint p); [DllImport("kernel32.dll")] public static extern bool SetConsoleCtrlHandler(System.IntPtr h, bool add); [DllImport("kernel32.dll")] public static extern bool GenerateConsoleCtrlEvent(uint e, uint g);'
[W.K]::FreeConsole() | Out-Null
if (-not [W.K]::AttachConsole($ProcessId)) { exit 3 }
[W.K]::SetConsoleCtrlHandler([System.IntPtr]::Zero, `$true) | Out-Null
foreach (`$i in 1..$Times) { if (-not [W.K]::GenerateConsoleCtrlEvent(0, 0)) { exit 4 }; Start-Sleep -Milliseconds 50 }
Start-Sleep -Milliseconds 500
"@
    $enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))
    $h = Start-Process powershell -ArgumentList '-NoProfile', '-EncodedCommand', $enc -WindowStyle Hidden -PassThru -Wait
    Must ($h.ExitCode -eq 0) "could not send Ctrl+C (helper exit $($h.ExitCode))"
}

if (-not $SkipVpn) {
    Step 'VPN: --check, and TCP through the Windows device''s sshd (--probe)' {
        # --probe 不經路由，直接經裝置的 sshd（ssh -D）連：127.0.0.1:18981 只有這台自己（裝置）連得到，到了就是 Windows
        # 裝置的 sshd 替我們開的連線。/ --probe skips the routes and goes through the device's sshd (ssh -D): only the
        # device itself reaches 127.0.0.1:18981, so getting there means Windows' sshd opened it for us.
        $out = & $Telepy vpn win-lab@tpdev $VpnNet --check --probe 127.0.0.1:18981 2>&1 | Out-String
        [IO.File]::WriteAllText("$Logs\vpn-check.log", $out)
        Must ($LASTEXITCODE -eq 0 -and $out -match '127\.0\.0\.1:18981: reached') "telepy vpn --check --probe exit $LASTEXITCODE`n$out"
        $out
    }

    Step 'VPN: from an SSH login without a terminal (what sshd leaves in the environment)' {
        # Windows 的 sshd 在沒有終端機的登入裡留著一個變數，說的是它自己開的那幾條管子；telepy 開的 ssh.exe 信了它就卡住，什麼
        # 都不說。變數從真的登入讀來（tpdev），所以 Windows 哪天改了名稱，這一步會說。
        # In a login without a terminal Windows' sshd leaves a variable about the pipes it made itself; an ssh.exe that telepy
        # starts believed it and hung without a word. It is read from a real login (tpdev), so this step says so should
        # Windows ever rename it.
        $name = 'c28fc6f98a2c44abbbd89d6a3037d0d9_POSIX_FD_STATE'
        $left = AsDev "[Environment]::GetEnvironmentVariable('$name')"
        Must ([bool]$left) "sshd leaves no $name in a login without a terminal any more"
        Set-Item "Env:$name" $left
        try {
            $r = TelepyRun @('vpn', 'win-lab@tpdev', $VpnNet, '--check', '--probe', '127.0.0.1:18981')
            Must ($r.Code -eq 0 -and $r.Out -match '127\.0\.0\.1:18981: reached') "telepy vpn --check --probe exit $($r.Code)`n$($r.Out)"
            $v = StartVpn 'no-terminal'
        } finally {
            # 拿掉，不是設成空的：PowerShell 把 $null 當成 "" 交給 .NET，ssh.exe 讀到空的就當掉，後面每一步都跟著失敗。
            # Taken away, not made empty: PowerShell hands .NET a $null as "", and every ssh.exe after that crashes on reading it.
            Remove-Item "Env:$name"
            Must (-not (Test-Path "Env:$name")) "$name is still set"
        }
        try {
            WaitFor "route $VpnNet" 90 { VpnRoute } | Out-Null
            WaitFor 'the look for a carrier to end' 30 { (VpnLog $v) -match 'No Telepy carrier that can help is in this account''s ~/\.ssh on the device' } | Out-Null
            SendCtrlC (TelepyPid $v)
            WaitFor 'the route to go' 30 { -not (VpnRoute) } | Out-Null
            "$name=$left`n--check --probe and a whole run: up, the device looked at, Ctrl+C, down"
        } catch { throw "$_`n--- telepy vpn said:`n$(VpnLog $v)" } finally { if (-not $v.Cmd.HasExited) { Stop-Process -Id $v.Cmd.Id -Force -ErrorAction SilentlyContinue } }
    }

    Step 'VPN: up (Wintun adapter + route + name rule), Ctrl+C, everything gone' {
        $since = Get-Date
        $v = StartVpn 'ctrlc' @('--dns-domain', 'lab.telepy.test')
        try {
            $r = WaitFor "route $VpnNet" 90 { VpnRoute }
            $nrpt = WaitFor 'the NRPT rule' 30 { Get-DnsClientNrptRule | Where-Object { $_.Comment -eq 'telepy vpn' -and $_.Namespace -contains '.lab.telepy.test' } }
            $ad = Get-NetAdapter -IncludeHidden | Where-Object InterfaceDescription -match 'Wintun'
            $up = "route via if $($r.ifIndex) ($($r.InterfaceAlias)); adapter: $($ad.Name -join ',') [$($ad.InterfaceDescription -join ',')]; NRPT: $($nrpt.Namespace -join ',')"
            # 跑著的時候裝置被登入幾次（每次 = sshd 的一個 Accepted）：ssh -D 一次，找 carrier 一次（tpdev 還沒有，
            # 指令說沒有就不再找）；以前每 2 秒登入一次。
            # How often the device is logged into while it runs (one sshd "Accepted" each): ssh -D's, and one to look
            # for the carrier (tpdev has none yet, the finder says so and nobody looks again); it used to log in every 2 s.
            Start-Sleep -Seconds 15
            $logins = @(Get-WinEvent -FilterHashtable @{ LogName = 'OpenSSH/Operational'; StartTime = $since } -ErrorAction SilentlyContinue | Where-Object { $_.Message -match 'Accepted publickey for tpdev' }).Count
            Must ($logins -le 3) "the device was logged into $logins times in about 20 s: the VPN keeps logging in"
            Must ((VpnLog $v) -match 'No Telepy carrier that can help is in this account''s ~/\.ssh on the device') "telepy vpn never said the device has no carrier:`n$(VpnLog $v)"
            Must ((VpnLog $v) -notmatch 'is not recognized') "telepy vpn ran a POSIX command on the Windows device:`n$(VpnLog $v)"
            $tp = TelepyPid $v
            Must ([bool]$tp) 'telepy.exe not found under its console'
            # 連按好幾下：第一下就開始收，後面的不能把它在收到一半時打斷（名稱規則要開 PowerShell 才收得掉，夠久）。
            # Pressed again and again: the first press starts the clean-up and the others must not end it half way
            # (taking the name rule out starts a PowerShell, so there is time for them).
            SendCtrlC $tp 12
            WaitFor 'telepy vpn to end after Ctrl+C' 30 { $v.Cmd.HasExited -or -not (Get-Process -Id $tp -ErrorAction SilentlyContinue) } | Out-Null
            WaitFor 'the route to go' 15 { -not (VpnRoute) } | Out-Null
            Must (-not (Get-DnsClientNrptRule | Where-Object Comment -eq 'telepy vpn')) 'the NRPT rule is still there'
            Must ("$(VpnLog $v)".TrimEnd().EndsWith('VPN down.')) "'VPN down.' is not the last thing telepy vpn said:`n$(VpnLog $v)"
            $up
            "logins into the device while up (about 20 s): $logins"
            'after Ctrl+C, twelve times in a row: route and NRPT rule gone, "VPN down." the last line'
        } catch { throw "$_`n--- telepy vpn said:`n$(VpnLog $v)" } finally { if (-not $v.Cmd.HasExited) { Stop-Process -Id $v.Cmd.Id -Force -ErrorAction SilentlyContinue } }
    }

    Step 'VPN: a killed run leaves its name rule; the next run sweeps it' {
        # 硬殺時網卡跟著消失，/24 路由也就沒了；留得下來的是系統設定——NRPT 名稱規則。下一次啟動（不帶這個網域）要把它清掉。
        # A hard kill takes the adapter and its /24 route with it; what survives is system state — the NRPT rule. The
        # next start (without that domain) must remove it.
        $v = StartVpn 'killed' @('--dns-domain', 'killed.telepy.test')
        try {
            WaitFor 'the killed run''s NRPT rule' 90 { Get-DnsClientNrptRule | Where-Object { $_.Comment -eq 'telepy vpn' -and $_.Namespace -contains '.killed.telepy.test' } } | Out-Null
            # 等它說「VPN up」才殺：那時它的紀錄一定已經寫好（殺在中途是另一個問題，留給 VPN 那邊）。
            # Killed only once it says "VPN up", when its record is surely written (a kill midway is a VPN-side matter).
            WaitFor 'telepy vpn to say it is up' 60 { (VpnLog $v) -match 'VPN up' } | Out-Null
            $tp = TelepyPid $v
            # 它的 ssh -D：telepy 被硬殺時跟著結束（job object），不留著開 SOCKS port。/ Its ssh -D ends with a hard-killed
            # telepy (a job object) instead of keeping the SOCKS port open.
            $ssh = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$tp AND Name='ssh.exe'" | Where-Object { $_.CommandLine -match ' -D ' })
            Must ($ssh.Count -ge 1) 'no ssh -D under telepy vpn'
            Stop-Process -Id $tp -Force
            WaitFor 'its ssh -D to end with it' 15 { if (-not (Get-Process -Id $ssh[0].ProcessId -ErrorAction SilentlyContinue)) { 'gone' } } | Out-Null
            Start-Sleep -Seconds 3
            Must ([bool](Get-DnsClientNrptRule | Where-Object { $_.Namespace -contains '.killed.telepy.test' })) 'the rule went with the hard kill: nothing left to test'
        } catch { throw "$_`n--- telepy vpn said:`n$(VpnLog $v)" } finally { Stop-Process -Id $v.Cmd.Id -Force -ErrorAction SilentlyContinue }
        $w = StartVpn 'sweep'
        try {
            WaitFor "route $VpnNet again" 90 { VpnRoute } | Out-Null
            $left = @(Get-DnsClientNrptRule | Where-Object { $_.Namespace -contains '.killed.telepy.test' })
            Must ($left.Count -eq 0) "the next run left the killed run's NRPT rule:`n$(VpnLog $w)"
            SendCtrlC (TelepyPid $w)
            WaitFor 'the route to go' 30 { -not (VpnRoute) } | Out-Null
            'killed run: its NRPT rule survived the kill; the next run removed it, then cleaned up on Ctrl+C'
        } catch { throw "$_`n--- telepy vpn said:`n$(VpnLog $w)" } finally { if (-not $w.Cmd.HasExited) { Stop-Process -Id $w.Cmd.Id -Force -ErrorAction SilentlyContinue } }
    }
}

# ══ 刪通道：Telepy 清裝置 / Deleting the tunnel: Telepy cleans the device ═════════════════════════════════════════════
Step 'Delete the tunnel with the device clean-up (remove_tunnel.ps1)' {
    # 誘餌：裝置上這個人自己的東西，刪通道時一個都不能動。/ Decoys: the person's own things, which a delete must not touch.
    $decoys = AsDev (@'
Set-Content -Encoding ASCII "$HOME\backup.cmd" "ssh -L REVPORT:localhost:5432 db"
Set-Content -Encoding ASCII "$HOME\scp-notes.ps1" "scp -i $HOME\.ssh\id_ed25519 notes.txt db:"
'ok'
'@ -replace 'REVPORT', $script:ReversePort)
    # 一個像反向通道、用預設金鑰、telepy@、但連的不是 gateway 的 port 的程序（gateway 的 port 只出現在轉送目標）。
    # A process that looks like a reverse tunnel with the default key and telepy@, to another port (the gateway's port
    # only as the forward's target).
    $script:Decoy = StartAsDev "powershell -NoProfile -Command `"Start-Sleep 900; # ssh -o StrictHostKeyChecking=no -p 2222 -NR 0:localhost:24981 telepy@other.example`"" "$Logs\decoy.log"
    WaitFor 'the decoy process' 30 { Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match 'telepy@other\.example' } } | Out-Null
    $check = Api Get "/api/reverse/server/$($script:TunnelId)/delete-check"
    $check | ConvertTo-Json -Depth 8 | Set-Content "$Logs\delete-check.json"
    $r = Api Delete "/api/reverse/server/keys/$($script:TunnelId)?remove_device_keys=true&remove_service=true"
    $r | ConvertTo-Json -Depth 8 | Set-Content "$Logs\delete-report.json"
    $svc = @($r.service.accounts)[0]
    $seen = ($svc.items | ForEach-Object { '{0} {1}: {2}' -f $_.kind, $_.what, $_.detail }) -join "`n"
    Must ($svc.platform -eq 'windows' -and -not $svc.error) "the clean-up took the device for '$($svc.platform)' ($($svc.os)): $($svc.error)`n$seen"
    Must ([bool]($svc.items | Where-Object { $_.kind -eq 'found' -and $_.what -eq 'process' })) "the clean-up found no tunnel process:`n$seen"
    Must ([bool]($svc.items | Where-Object { $_.kind -eq 'found' -and $_.what -eq 'loop' })) "the clean-up did not find the PowerShell loop:`n$seen"
    Must ($r.service.launched -and $r.service.stopped -and -not $r.service.came_back) "launched=$($r.service.launched) stopped=$($r.service.stopped) came_back=$($r.service.came_back):`n$seen"
    # 裝置那邊的 ssh -R 跟它外面的 PowerShell 迴圈都該停了（迴圈每 5 秒會重開 ssh）。
    # The device's ssh -R and the PowerShell loop around it should both be stopped (the loop restarts ssh every 5 s).
    WaitFor 'the device loop to stop' 45 {
        if (-not (Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match 'telepy-tunnel(-[0-9a-z]+)?\.ps1|-NR \*:0:' })) { 'none' }
    } | Out-Null
    $after = AsDev @'
"tunnel script: " + $(if (Get-ChildItem "$HOME\telepy-tunnel*.ps1" -ErrorAction SilentlyContinue) { 'left' } else { 'gone' })
"backup.cmd: " + $(if (Test-Path "$HOME\backup.cmd") { 'kept' } else { 'deleted' })
"scp-notes.ps1: " + $(if (Test-Path "$HOME\scp-notes.ps1") { 'kept' } else { 'deleted' })
"authorized_keys: " + [string](Get-Content "$HOME\.ssh\authorized_keys" -Raw -ErrorAction SilentlyContinue)
'@
    Must ($after -match 'tunnel script: gone') "the wizard's script is still there:`n$after`n$seen"
    Must ($after -match 'backup\.cmd: kept' -and $after -match 'scp-notes\.ps1: kept') "a decoy file was deleted:`n$after`n$seen"
    Must ([bool](Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match 'telepy@other\.example' })) "the decoy process was stopped:`n$seen"
    Must (-not $after.Contains(($script:ServiceKey -split ' ')[1])) 'the service key is still in authorized_keys'
    Must (-not $after.Contains(($script:LaptopPub -split ' ')[1])) 'my laptop key is still in authorized_keys'
    $seen
    'decoys kept: backup.cmd (-L with the tunnel''s number), scp-notes.ps1 (the key, no -R), a telepy@ process to another port'
}

# ══ Windows 一行加入 / The Windows one-command join ═══════════════════════════════════════════════════════════════
# 網頁給的那一行（command_windows）照原樣跑：一般帳號 tpdev 經 SSH（cmd.exe）；管理員 runneradmin 在 OpenSSH Server
# 停掉時：沒有終端機 → 停、答 n → 停、答 y → 裝好並加入（開機啟動的工作排程、administrators_authorized_keys）。
# 「答 n / y」要一個真的終端機：第二個 sshd（服務 sshd_lab2，只聽 127.0.0.1:2222）讓 ssh -tt 拿到 ConPTY。
# The line the page gives (command_windows), run as is: the plain account tpdev over SSH (cmd.exe); the administrator
# runneradmin with OpenSSH Server stopped: no terminal → stops, "n" → stops, "y" → installs and joins (a boot task,
# administrators_authorized_keys). Answering needs a real terminal: a second sshd (service sshd_lab2, 127.0.0.1:2222
# only) gives ssh -tt a ConPTY.
function NewJoin([string]$Name, [string]$Transport = '') {
    $b = @{ name = $Name }
    if ($Transport) { $b.transport = $Transport }
    $j = Api Post '/api/reverse/join' $b
    Must ($j.command_windows -match '-Token tpj_') "no Windows command: $($j | ConvertTo-Json -Compress)"
    $j
}
function JoinPhase($J) { (Api Get "/api/reverse/join/$($J.id)").phase }
# 一行文字交給 tpdev 的 cmd.exe（stdin 是空的 = 沒有終端機），等它跑完。/ A line for tpdev's cmd.exe (empty stdin = no
# terminal), waited for.
function RunLineAsDev([string]$Line, [string]$Log) {
    $argLine = ((@('-n') + $DevArgs + @($Line)) | ForEach-Object { QuoteArg $_ }) -join ' '
    $p = Start-Process $Ssh -ArgumentList $argLine -NoNewWindow -PassThru -Wait -RedirectStandardOutput $Log -RedirectStandardError "$Log.err"
    [pscustomobject]@{ Code = $p.ExitCode; Text = ((Get-Content $Log -Raw) + (Get-Content "$Log.err" -Raw)) }
}
$AdminArgs = @('-i', "$Lab\driver", '-o', 'BatchMode=yes', '-o', 'StrictHostKeyChecking=no', '-o', "UserKnownHostsFile=$Lab\driver_known_hosts", '-o', 'LogLevel=ERROR', '-p', '2222', 'runneradmin@127.0.0.1')
# runneradmin 經第二個 sshd、帶終端機（-tt）；看到 [Y/n] 才把 $Answer 打進去，stdin 一直開著到結束（stdin 一結束，
# ssh -tt 就把它當成 Ctrl+C 送過去）。/ runneradmin through the second sshd with a terminal (-tt); $Answer is typed once
# [Y/n] shows, and stdin stays open to the end (when stdin ends, ssh -tt hands the other side a Ctrl+C).
function RunLineAsAdminTty([string]$Line, [string]$Answer, [string]$Log) {
    $psi = [Diagnostics.ProcessStartInfo]::new($Ssh, (((@('-tt') + $AdminArgs + @($Line)) | ForEach-Object { QuoteArg $_ }) -join ' '))
    $psi.UseShellExecute = $false; $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
    $p = [Diagnostics.Process]::Start($psi)
    $errTask = $p.StandardError.ReadToEndAsync()
    $out = [Text.StringBuilder]::new()
    $buf = [char[]]::new(4096)
    $sent = $false
    $deadline = (Get-Date).AddMinutes(5)
    $read = $p.StandardOutput.ReadAsync($buf, 0, $buf.Length)
    while ((Get-Date) -lt $deadline) {
        if ($read.Wait(500)) {
            if ($read.Result -eq 0) { break }
            [void]$out.Append($buf, 0, $read.Result)
            $read = $p.StandardOutput.ReadAsync($buf, 0, $buf.Length)
        }
        if (-not $sent -and (Has (Clean $out.ToString()) '[Y/n]')) { Start-Sleep -Milliseconds 300; $p.StandardInput.Write($Answer); $p.StandardInput.Flush(); $sent = $true }
    }
    # Output ended: the command should end too, within what is left of the five minutes.
    $left = [int][Math]::Max(1000, ($deadline - (Get-Date)).TotalMilliseconds)
    if (-not $p.WaitForExit($left)) { $p.Kill($true); [void]$out.Append("`n(killed after 5 minutes)") }
    $p.WaitForExit()
    $text = Clean ($out.ToString() + $errTask.Result)
    [IO.File]::WriteAllText($Log, $text)
    [pscustomobject]@{ Code = $p.ExitCode; Text = $text; Asked = $sent }
}
# 盤點會等的幾樣東西各要多久，在跟 Telepy 自己一樣的登入裡量（runneradmin 經第二個 sshd，Windows PowerShell 5.1）：每做完一樣
# 印一行，所以卡住的話看得出卡在哪一樣（它那一行沒有）。盤點通過時記一次當基準，盤點相關的步驟失敗時再記一次。
# How long each thing a survey waits for takes, measured in a login like Telepy's own (runneradmin through the second
# sshd, Windows PowerShell 5.1): one line as each finishes, so a stall shows where (its line is missing). Recorded once
# when the survey passes, as the baseline, and again when a step that surveys fails.
function SurveyTimes {
    $code = @'
$parts = @(
    @('compiling C# (Add-Type)', { Add-Type -TypeDefinition ('public static class TelepyLabProbe' + [Guid]::NewGuid().ToString('N') + ' { public static int One() { return 1; } }'); 'done' }),
    @('processes (CIM)', { @(Get-CimInstance Win32_Process).Count }),
    @('scheduled tasks', { @(Get-ScheduledTask).Count }),
    @('services (CIM)', { @(Get-CimInstance Win32_Service).Count }),
    @('docker ps', { if (Get-Command docker -ErrorAction SilentlyContinue) { $n = @(docker ps -aq 2>$null).Count; "$n, exit $LASTEXITCODE" } else { 'no docker' } })
)
foreach ($c in $parts) { $t = [Diagnostics.Stopwatch]::StartNew(); $n = ''; try { $n = & $c[1] } catch { $n = "error: $_" }; '{0}: {1:n1} s ({2})' -f $c[0], $t.Elapsed.TotalSeconds, $n }
'@
    $enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))
    $log = "$Lab\survey-times.txt"
    Remove-Item $log, "$log.err" -Force -ErrorAction SilentlyContinue
    $argLine = ((@('-n') + $AdminArgs + @("powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand $enc")) | ForEach-Object { QuoteArg $_ }) -join ' '
    $p = Start-Process $Ssh -ArgumentList $argLine -NoNewWindow -PassThru -RedirectStandardOutput $log -RedirectStandardError "$log.err"
    $ended = $p.WaitForExit(150000)
    if (-not $ended) { $p.Kill($true) }
    $said = @("$(Get-Content $log -Raw -ErrorAction SilentlyContinue)".Trim() -split "\r?\n" | Where-Object { $_ })
    ($said -join '; ') + $(if (-not $ended) { '; then nothing more for 150 s' })
}

Step 'Join (Windows): a plain account over SSH, the whole join (Run key)' {
    # Someone's own startup item next to Telepy's: the join must keep it.
    $null = AsDev '$k = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"; if (-not (Test-Path $k)) { New-Item $k | Out-Null }; Set-ItemProperty -LiteralPath $k -Name LabSentinel -Value "notepad.exe"'
    $j = NewJoin 'win-join-dev'
    $took = [Diagnostics.Stopwatch]::StartNew()
    $r = RunLineAsDev $j.command_windows "$Logs\join-dev.log"
    $secs = [int]$took.Elapsed.TotalSeconds
    Must ($r.Code -eq 0 -and $r.Text -match "Done: 'win-join-dev' is connected and Telepy can log in as tpdev") "exit $($r.Code):`n$($r.Text)"
    # Each ssh.exe handshake ends at once. One run into its limit adds 30 s (three host keys, then the gateway: 139 s before).
    Must ($secs -lt 30) "the join took $secs s: is an ssh.exe handshake running into its time limit again (Run-Ssh)?`n$($r.Text)"
    Must ($r.Text -match 'warning: started from an SSH login') "no word about the SSH login:`n$($r.Text)"
    Must ((JoinPhase $j) -eq 'verified') 'the ticket is not verified'
    $run = AsDev '(Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run").PSObject.Properties | Where-Object Name -like "Telepy tunnel *" | ForEach-Object { "$($_.Name) = $($_.Value)" }'
    Must ($run -match 'Telepy tunnel \w+ = .*-File ".*\\telepy-\w+\.ps1"') "no Run value: $run"
    $sentinel = AsDev '(Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run").LabSentinel'
    Must ($sentinel -eq 'notepad.exe') "another startup item was lost: '$sentinel'"
    $script:JoinDevId = (Api Get "/api/reverse/join/$($j.id)").tunnel_id
    "tunnel $($script:JoinDevId), joined in $secs s; Run key: $run"
    ($r.Text -split "`n" | Select-Object -Last 12) -join "`n"
}

Step 'Join (Windows): the web port only (websocket) through telepy-carrier, a plain account' {
    $j = NewJoin 'win-join-ws' 'websocket'
    $r = RunLineAsDev $j.command_windows "$Logs\join-ws.log"
    # tpdev 的金鑰前面已經註冊過：這是同一條通道重新加入（名稱沿用）。/ tpdev's key is registered already: this rejoins
    # the same tunnel (its name kept).
    Must ($r.Code -eq 0 -and $r.Text -match "Done: '[^']+' is connected") "exit $($r.Code):`n$($r.Text)"
    Must ($r.Text -match 'transport: the web port \(ws' -and $r.Text -match 'carrier: telepy-carrier .*checksum verified') "no word about the web port and the carrier:`n$($r.Text)"
    $car = AsDev '(Get-ChildItem "$env:USERPROFILE\.ssh" -Filter "telepy-*-ws.exe" | Select-Object -First 1).FullName'
    Must ([bool]$car) "no carrier next to the launcher:`n$($r.Text)"
    $l = AsDev "Get-Content (Join-Path `$env:USERPROFILE '.ssh\$([IO.Path]::GetFileName($car) -replace '-ws\.exe$', '.ps1')') -Raw"
    Must ($l -match 'ProxyCommand=' -and $l -notmatch '--tcp') "the launcher does not go through the carrier (web port only):`n$l"
    "carrier: $car"
    ($r.Text -split "`n" | Select-Object -Last 14) -join "`n"
}

# token 從檔案來：讀完就刪，畫面上沒有它；腳本自己建的那種檔案只有這個帳號與管理員讀得到。
# The token from a file: gone once read and never on the screen; the file the script itself makes is readable by this
# account and the administrators only.
Step 'Join (Windows): the token from a file, which is removed; the script''s own token file is private' {
    $j = NewJoin 'win-join-file' 'websocket'
    $token = [regex]::Match($j.command_windows, 'tpj_[A-Za-z0-9_-]+').Value
    $null = AsDev "Invoke-WebRequest -UseBasicParsing '$($j.install_url_windows)' -OutFile `"`$env:USERPROFILE\join-install.ps1`"; [IO.File]::WriteAllText(`"`$env:USERPROFILE\join-token`", '$token')"
    $r = RunLineAsDev 'powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File %USERPROFILE%\join-install.ps1 -TokenFile %USERPROFILE%\join-token' "$Logs\join-file.log"
    Must ($r.Code -eq 0 -and $r.Text -match "Done: '[^']+' is connected") "exit $($r.Code):`n$($r.Text)"
    Must (-not $r.Text.Contains($token)) 'the token is in the output'
    Must ((JoinPhase $j) -eq 'verified') 'the ticket is not verified'
    Must ((AsDev 'Test-Path "$env:USERPROFILE\join-token"') -eq 'False') 'the token file is still there'
    $own = AsDev '$t = [IO.File]::ReadAllText("$env:USERPROFILE\join-install.ps1"); Invoke-Expression ($t.Substring($t.IndexOf("function Say"), $t.IndexOf("function Invoke-TelepyJoin") - $t.IndexOf("function Say"))); $h = New-TokenFile "tpj_lab"; $f = $h.Path; (Get-Acl -LiteralPath $f).Access | ForEach-Object { $_.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value }; "read=" + (Read-TokenFile $f); $h.Handle.Dispose(); $h2 = New-TokenFile "tpj_x"; $h2.Handle.Dispose(); "left=" + ((Test-Path -LiteralPath $f) -or (Test-Path -LiteralPath $h2.Path)); "me=" + [Security.Principal.WindowsIdentity]::GetCurrent().User.Value'
    $me = [regex]::Match($own, 'me=(S-[0-9-]+)').Groups[1].Value
    $who = @([regex]::Matches($own, '(?m)^S-[0-9-]+') | ForEach-Object Value | Sort-Object -Unique)
    Must ($me -and ($who -join ' ') -eq ((@($me, 'S-1-5-32-544', 'S-1-5-18') | Sort-Object -Unique) -join ' ')) "who may read it: $own"
    Must ($own -match 'read=tpj_lab' -and $own -match 'left=False') "the file does not round-trip, or stays: $own"
    $null = AsDev 'Remove-Item "$env:USERPROFILE\join-install.ps1"'
    "readers: $($who -join ', ')"
}

Step 'VPN agent (Windows): the finder starts the join''s carrier as tpdev' {
    $out = AgentAsDev
    Must ($out -match 'TELEPY-AGENT 1' -and $out -notmatch 'TELEPY-AGENT-NONE') "no agent:`n$out"
    'the agent said hello'
}

# 一個 vpn-agent 程序：讀開場、Hello，送一個 Ping frame 給 127.0.0.1，等 Pong。/ One vpn-agent process: its opening and
# Hello, one Ping frame to 127.0.0.1, then its Pong.
function PingThroughAgent([string]$Exe, [string[]]$ArgList) {
    $psi = [Diagnostics.ProcessStartInfo]::new($Exe, ((@($ArgList) | ForEach-Object { QuoteArg $_ }) -join ' '))
    $psi.UseShellExecute = $false; $psi.RedirectStandardInput = $true; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
    $p = [Diagnostics.Process]::Start($psi)
    try {
        $in = $p.StandardInput.BaseStream; $o = $p.StandardOutput.BaseStream
        $read = { param([int]$n) $b = [byte[]]::new($n); $got = 0; while ($got -lt $n) { $t = $o.ReadAsync($b, $got, $n - $got); if (-not $t.Wait(30000) -or $t.Result -le 0) { throw "the agent stopped after $got of $n bytes; stderr: $($p.StandardError.ReadToEnd())" }; $got += $t.Result }; ,$b }
        # 登入時的雜訊略過，直到開場那一行。/ Login noise is skipped up to the opening line.
        $line = ''
        do { $line = ''; while (-not $line.EndsWith("`n")) { $line += [char](& $read 1)[0] } } until ($line.Trim() -eq 'TELEPY-AGENT 1' -or $line.Trim() -eq 'TELEPY-AGENT-NONE')
        Must ($line.Trim() -eq 'TELEPY-AGENT 1') "opening: $line"
        $frame = { $h = & $read 4; $len = [int]$h[0] * 16777216 + [int]$h[1] * 65536 + [int]$h[2] * 256 + [int]$h[3]; ,(& $read $len) }
        $hello = & $frame
        Must ($hello[0] -eq 1 -and ($hello[1] -band 1)) "the agent says it cannot ping (hello flags $($hello[1]))"
        # Ping：種類 5、id 7、127.0.0.1、seq 1、"abc"。/ Ping: kind 5, id 7, 127.0.0.1, seq 1, "abc".
        $body = [byte[]](5, 0, 0, 0, 7, 127, 0, 0, 1, 0, 1, 97, 98, 99)
        $in.Write([byte[]](0, 0, 0, $body.Length), 0, 4); $in.Write($body, 0, $body.Length); $in.Flush()
        do { $f = & $frame } until ($f[0] -eq 6)
        Must ($f[4] -eq 7 -and $f[5] -eq 0) "pong id $($f[4]) status $($f[5]) (0 = answered)"
    } finally { try { $p.StandardInput.Close() } catch { }; if (-not $p.WaitForExit(10000)) { $p.Kill() } }
}

Step 'VPN agent (Windows): ping through IcmpSendEcho, here and over SSH through the finder' {
    # 這次編的 carrier 在本機；再經 SSH 以 tpdev 跑找 carrier 的指令（編碼的 PowerShell → Start-Process cmd → 加入裝的
    # carrier，也是這次編的）：二進位的 frame 一來一回都要完整。/ This commit's carrier here; then over SSH as tpdev
    # through the finder (encoded PowerShell → Start-Process cmd → the join's carrier, also this commit's build): the
    # binary frames must come through whole both ways.
    PingThroughAgent (Join-Path (Split-Path $Telepy) 'telepy-carrier.exe') @('vpn-agent')
    PingThroughAgent $Ssh (@($DevArgs) + @($AgentFinder))
    'ping 127.0.0.1 through the agent: answered, here and over SSH through the finder'
}

# 裝置資訊沒寫是什麼系統（DEVICE_PROBE=false，加入不讀裝置資訊）：telepy vpn 先問裝置一次 uname，認出 Windows，
# 用 cmd 的寫法找到加入裝的 carrier。以前用 POSIX 的寫法找，Windows 上只會說沒有。
# The device facts name no system (DEVICE_PROBE=false; a join reads no device facts): telepy vpn asks the device
# `uname` once, sees Windows, and finds the join's carrier the cmd way. It used to look the POSIX way and find none.
if (-not $SkipVpn) {
    Step 'VPN (Windows): no device facts, telepy vpn asks the device and finds the join''s carrier' {
        $t = Api Get "/api/reverse/server/keys/$($script:JoinDevId)"
        Must (-not "$($t.endpoint.facts.os)" -and -not "$($t.endpoint.facts.kernel)") "the join's tunnel has device facts already, nothing to prove: $($t.endpoint.facts | ConvertTo-Json -Compress)"
        # Run 值的 launcher 只在登入時啟動：在一個開著的 SSH 工作階段裡以 tpdev 跑它。/ The Run value's launcher only
        # starts at sign-in: run it as tpdev inside an SSH session held open.
        # 筆電的金鑰（telepy vpn 登入用）：前面刪通道時從 tpdev 拿掉了，加入的金鑰清單又是空的。/ The laptop's key (telepy
        # vpn logs in with it): deleting a tunnel earlier took it off tpdev, and the join's key list is empty.
        $null = AsDev (PageCommand @('authorize', $script:LaptopPub))
        $runLine = AsDev '(Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run").PSObject.Properties | Where-Object Name -like "Telepy tunnel *" | Select-Object -First 1 -ExpandProperty Value'
        Must ([bool]$runLine) 'no Telepy Run value for tpdev'
        $driver = StartAsDev $runLine "$Logs\vpn-join-launcher.log"
        $v = $null
        try {
            WaitFor 'the join''s tunnel to come online' 90 { if ((Api Get "/api/reverse/server/keys/$($script:JoinDevId)").way_in.live) { 'online' } } | Out-Null
            $v = StartVpn 'nofacts' @() "$($t.name)@tpdev"
            WaitFor "route $VpnNet" 90 { VpnRoute } | Out-Null
            $agent = WaitFor 'the carrier''s vpn-agent on the device' 60 { Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match 'telepy-\w+-ws\.exe"?\s+vpn-agent' } }
            Must ((VpnLog $v) -notmatch 'No Telepy carrier') "telepy vpn said there is no carrier:`n$(VpnLog $v)"
            Must ((VpnLog $v) -notmatch 'is not recognized') "telepy vpn ran a POSIX command on the Windows device:`n$(VpnLog $v)"
            "agent: $(@($agent)[0].CommandLine)"
        } catch { throw "$_`n--- telepy vpn said:`n$(if ($v) { VpnLog $v })" } finally {
            if ($v -and -not $v.Cmd.HasExited) { $tp = TelepyPid $v; if ($tp) { try { SendCtrlC $tp } catch { } }; try { WaitFor 'telepy vpn to end' 30 { $v.Cmd.HasExited } | Out-Null } catch { }; if (-not $v.Cmd.HasExited) { Stop-Process -Id $v.Cmd.Id -Force -ErrorAction SilentlyContinue } }
            Stop-Process -Id $driver.Id -Force -ErrorAction SilentlyContinue
            # 遠端的 launcher、它的 ssh 和 carrier 不會跟著 SSH 工作階段一起結束：一起停掉，後面的步驟才看不到它們。
            # The launcher, its ssh and its carrier on the far side don't end with the SSH session: stopped here, so the
            # later steps never see them.
            Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match '(?i)users[\\/]tpdev[\\/]\.ssh[\\/]telepy-' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
        }
    }
}

Step 'Join (Windows): second sshd for answering on a terminal, OpenSSH Server stopped' -Critical {
    $alt = "$env:ProgramData\ssh\sshd_lab2_config"
    $text = [IO.File]::ReadAllText("$env:ProgramData\ssh\sshd_config")
    $text = [regex]::Replace($text, '(?ms)^Match .*', '')   # 管理員也讀實驗室的金鑰檔 / administrators read the lab's key file too
    $text = "Port 2222`nListenAddress 127.0.0.1`n" + [regex]::Replace($text, '(?m)^#?(Port|ListenAddress)\s.*$', '')
    [IO.File]::WriteAllText($alt, $text)
    if (-not (Get-Service sshd_lab2 -ErrorAction SilentlyContinue)) {
        New-Service -Name sshd_lab2 -BinaryPathName "`"$env:WINDIR\System32\OpenSSH\sshd.exe`" -f `"$alt`"" -StartupType Manual | Out-Null
    }
    Start-Service sshd_lab2
    $who = WaitFor 'runneradmin over port 2222' 30 { $o = & $Ssh @AdminArgs whoami 2>&1; if ($LASTEXITCODE -eq 0 -and "$o".Trim() -match '\\runneradmin$') { $o } }
    Stop-Service sshd -Force
    Set-Service sshd -StartupType Disabled
    WaitFor 'port 22 to close' 20 { try { $c = [Net.Sockets.TcpClient]::new('127.0.0.1', 22); $c.Close(); $null } catch { 'closed' } } | Out-Null
    "driver: $who; sshd stopped and disabled"
}

Step 'Join (Windows): missing sshd, no terminal = stops, nothing installed or used' {
    $j = NewJoin 'win-join-admin'
    $script:AdminJoin = $j
    $empty = "$Lab\empty.txt"; [IO.File]::WriteAllText($empty, '')
    $p = Start-Process cmd.exe -ArgumentList "/c $($j.command_windows)" -NoNewWindow -PassThru -Wait -RedirectStandardInput $empty -RedirectStandardOutput "$Logs\join-notty.log" -RedirectStandardError "$Logs\join-notty.err"
    $out = (Get-Content "$Logs\join-notty.log" -Raw) + (Get-Content "$Logs\join-notty.err" -Raw)
    Must ($p.ExitCode -ne 0) "exit 0:`n$out"
    Must ($out -match "Missing: a running SSH server" -and $out -match 'Set-Service -Name sshd -StartupType Automatic; Start-Service -Name sshd' -and $out -match 'no terminal here to ask') "no explanation / commands / reason:`n$out"
    Must ((Get-Service sshd).Status -ne 'Running') 'sshd was started without asking'
    Must ((JoinPhase $j) -eq 'waiting') 'the command was used'
    ($out -split "`n" | Select-String 'Missing|Why|commands|error') -join "`n"
}

Step 'Join (Windows): missing sshd, answered n = stops, nothing installed or used' {
    $j = $script:AdminJoin
    $r = RunLineAsAdminTty $j.command_windows "n`r" "$Logs\join-n.log"
    # Windows' sshd with a terminal reports exit 0 whatever the command ended with (seen here): the exit code is
    # checked on the run without a terminal only.
    Must ($r.Asked -and -not (Has $r.Text 'killed after 5 minutes') -and (Has $r.Text 'you answered no')) "exit $($r.Code), asked: $($r.Asked):`n$($r.Text)"
    Must ((Get-Service sshd).Status -ne 'Running') 'sshd was started after a no'
    Must ((JoinPhase $j) -eq 'waiting') 'the command was used'
    ($r.Text -split "`n" | Select-String 'Missing|Run them|error') -join "`n"
}

Step 'Join (Windows): missing sshd, answered y = sshd installed, an administrator joins (boot task)' {
    $j = $script:AdminJoin
    $r = RunLineAsAdminTty $j.command_windows "y`r" "$Logs\join-y.log"
    Must ($r.Asked -and -not (Has $r.Text 'killed after 5 minutes') -and (Has $r.Text "Done: 'win-join-admin' is connected and Telepy can log in as runneradmin")) "exit $($r.Code), asked: $($r.Asked):`n$($r.Text)"
    $svc = Get-Service sshd
    Must ($svc.Status -eq 'Running' -and $svc.StartType -eq 'Automatic') "sshd: $($svc.Status) $($svc.StartType)"
    $admin = "$env:ProgramData\ssh\administrators_authorized_keys"
    $acl = (& icacls.exe $admin) -join '; '
    Must ((Get-Content $admin -Raw) -match 'telepy-tunnel-') "no service key in $admin"
    $task = Get-ScheduledTask -TaskPath '\Telepy\' -ErrorAction Stop
    Must ($task.Triggers[0].CimClass.CimClassName -eq 'MSFT_TaskBootTrigger' -and $task.Principal.LogonType -eq 'S4U') "task: $($task | Format-List | Out-String)"
    $script:JoinAdminId = (Api Get "/api/reverse/join/$($j.id)").tunnel_id
    # 工作排程跑的服務不靠那個 SSH 登入：登入結束後通道還在。/ The task's service does not depend on that SSH login:
    # the tunnel stays up after it ended.
    Start-Sleep -Seconds 5
    $t = Api Get "/api/reverse/server/keys/$($script:JoinAdminId)"
    Must ([bool]$t.way_in.live) 'the tunnel went down with the SSH login'
    "task $($task.TaskPath)$($task.TaskName) ($($task.State)); acl: $acl"
    ($r.Text -split "`n" | Select-String 'Missing|Run them|Running|authorized keys|starts at boot|Done') -join "`n"
}

Step 'Device keys: the shared administrators file on real Windows (a second administrator, then not one)' {
    # Telepy 的金鑰清單寫進 Windows 共用的 administrators_authorized_keys；帳號被移出 Administrators 之後，那行由還是管理員
    # 的 runneradmin 清掉，金鑰改裝到帳號自己的檔。/ Telepy's key list written into Windows' shared
    # administrators_authorized_keys; once the account leaves Administrators, runneradmin (still one) cleans that line
    # and the key goes into the account's own file.
    Must ([bool]$script:JoinAdminId) 'no tunnel from the administrator''s join'
    $t = $script:JoinAdminId
    $pw = 'Tp-' + [Guid]::NewGuid().ToString('N').Substring(0, 16) + '!a1'
    if (-not (Get-LocalUser tpadm2 -ErrorAction SilentlyContinue)) {
        New-LocalUser tpadm2 -Password (ConvertTo-SecureString $pw -AsPlainText -Force) -PasswordNeverExpires -AccountNeverExpires | Out-Null
    } else { Set-LocalUser tpadm2 -Password (ConvertTo-SecureString $pw -AsPlainText -Force) }
    Add-LocalGroupMember -Group Administrators -Member tpadm2 -ErrorAction SilentlyContinue
    $cred = [pscredential]::new('tpadm2', (ConvertTo-SecureString $pw -AsPlainText -Force))
    Start-Process cmd.exe -ArgumentList '/c exit' -Credential $cred -LoadUserProfile -WindowStyle Hidden -Wait
    $u = Api Post '/api/reverse/server/usernames' @{ reverse_server = $t; username = 'tpadm2' }
    $kid = @(Api Get '/api/reverse/user/keys')[0].id
    $bare = (($script:LaptopPub -split ' ')[0..1]) -join ' '
    $admin = "$env:ProgramData\ssh\administrators_authorized_keys"
    $own = 'C:\Users\tpadm2\.ssh\authorized_keys'
    Api Post "/api/reverse/server/$t/device-keys" @{ user_key_ids = @($kid); accounts = @($u.id) } | Out-Null
    $sync = { try { Api Post "/api/reverse/server/$t/device-keys/sync" @{} | Out-Null } catch { } }
    WaitFor 'the key in the shared administrators file' 60 { & $sync; if ((Get-Content $admin -Raw) -match [regex]::Escape(($bare -split ' ')[1])) { 'in' } else { Start-Sleep 5; $null } } | Out-Null
    $who = & $Telepy ssh 'win-join-admin@tpadm2' -- whoami 2>&1 | Out-String
    Must ($LASTEXITCODE -eq 0 -and $who -match 'tpadm2') "telepy ssh as tpadm2 (an administrator, key in the shared file): $who"

    # 管理員自己的檔也放了服務金鑰（sshd 現在不讀它）：降級之後 Telepy 重新登入就靠它。/ The administrator's own file holds
    # the service key too (sshd ignores it for now): after the demotion Telepy's fresh logins rely on it.
    WaitFor 'the service key in tpadm2''s own file' 60 { & $sync; if ((Test-Path $own) -and ((Get-Content $own -Raw) -match "telepy-tunnel-$t\b")) { 'there' } else { Start-Sleep 5; $null } } | Out-Null
    Remove-LocalGroupMember -Group Administrators -Member tpadm2
    $moved = WaitFor 'the key to move to tpadm2''s own file' 120 {
        & $sync
        $inAdmin = (Get-Content $admin -Raw) -match [regex]::Escape(($bare -split ' ')[1])
        $inOwn = (Test-Path $own) -and ((Get-Content $own -Raw) -match [regex]::Escape(($bare -split ' ')[1]))
        if ($inOwn -and -not $inAdmin) { 'moved' } else { Start-Sleep 6; $null }
    }
    $who = & $Telepy ssh 'win-join-admin@tpadm2' -- whoami 2>&1 | Out-String
    Must ($LASTEXITCODE -eq 0 -and $who -match 'tpadm2') "telepy ssh as tpadm2 (no longer an administrator, key in its own file): $who"
    "admin file: $((& icacls.exe $admin) -join '; ')"
    "after the demotion: $moved; tpadm2 logs in with the key from $own"
}

Step 'Device keys (Windows): an authorized_keys file PowerShell wrote (UTF-8 BOM, UTF-16) is read, and written back as plain UTF-8' {
    # Windows PowerShell 5.1 的 Out-File / `>` 寫 UTF-16LE，`-Encoding utf8` 寫帶 BOM 的 UTF-8。Telepy 照 BOM 讀；寫回
    # 一律是不帶 BOM 的 UTF-8。/ Windows PowerShell 5.1's Out-File / `>` write UTF-16LE, `-Encoding utf8` UTF-8 with a
    # BOM. Telepy reads by the BOM and always writes UTF-8 without one.
    Must ([bool]$script:JoinAdminId) 'no tunnel from the administrator''s join'
    $t = $script:JoinAdminId
    $own = 'C:\Users\tpadm2\.ssh\authorized_keys'
    $plain = [IO.File]::ReadAllText($own)
    $bare = (($script:LaptopPub -split ' ')[0..1]) -join ' '
    $audit = { @((Api Get "/api/reverse/server/$t/authorized-keys").accounts) | Where-Object username -eq 'tpadm2' }
    $sync = { try { Api Post "/api/reverse/server/$t/device-keys/sync" @{} | Out-Null } catch { } }
    & $audit | Out-Null   # 連線池的連線先在檔案還正常時開好 / the pooled connection opened while the file is plain
    $seen = @()
    try {
        foreach ($c in @(@('UTF-8 with a BOM', (New-Object Text.UTF8Encoding $true)), @('UTF-16LE', [Text.Encoding]::Unicode))) {
            [IO.File]::WriteAllText($own, $plain, $c[1])
            # stdin 是空的、有時限：sshd 讀不懂這個檔時 ssh 會改問密碼，不能卡在那裡。/ Empty stdin and a time limit:
            # when sshd cannot read the file ssh asks for a password instead, which must not hang the step.
            $login = (TelepyRun @('ssh', 'win-join-admin@tpadm2', '--', 'whoami') 60).Out
            $acct = & $audit
            $kinds = @($acct.lines | ForEach-Object { $_.kind })
            Must ($acct.ok -and $kinds.Count -ge 2 -and $kinds -notcontains 'invalid') "$($c[0]): Telepy read $($acct | ConvertTo-Json -Depth 5 -Compress)"
            $seen += "$($c[0]): Telepy reads $($kinds -join ', '); Windows' sshd logs tpadm2 in: $([bool]($login -match 'tpadm2'))"
        }
        # 這時檔案是 UTF-16、金鑰都對：同步照樣把它整理成不帶 BOM 的 UTF-8。/ Now the file is UTF-16 with the right keys:
        # the sync tidies it into UTF-8 without a BOM all the same.
        $clean = { $b = [IO.File]::ReadAllBytes($own); -not ($b.Length -ge 2 -and $b[0] -eq 0xFF -and $b[1] -eq 0xFE) -and -not ($b.Length -ge 3 -and $b[0] -eq 0xEF -and $b[1] -eq 0xBB) -and $b -notcontains 0 }
        WaitFor 'the UTF-16 file tidied' 20 { & $sync; if (& $clean) { 'tidied' } else { Start-Sleep 5; $null } } | Out-Null
        $seen += 'UTF-16 with the right keys: the sync wrote it back as plain UTF-8'
        # 受管的那行拿掉、存成 UTF-16：同步把它加回來，整份寫成不帶 BOM 的 UTF-8。/ The managed line taken out and the
        # file saved as UTF-16: the sync adds it back and writes the whole file as UTF-8 without a BOM.
        $without = (($plain -split "`r?`n") | Where-Object { $_ -and -not $_.Contains(($bare -split ' ')[1]) }) -join "`n"
        [IO.File]::WriteAllText($own, $without + "`n", [Text.Encoding]::Unicode)
        WaitFor 'the key written back' 20 { & $sync; $b = [IO.File]::ReadAllBytes($own); if ([Text.Encoding]::UTF8.GetString($b).Contains(($bare -split ' ')[1])) { 'back' } else { Start-Sleep 5; $null } } | Out-Null
        $b = [IO.File]::ReadAllBytes($own)
        Must (-not ($b.Length -ge 2 -and $b[0] -eq 0xFF -and $b[1] -eq 0xFE) -and -not ($b.Length -ge 3 -and $b[0] -eq 0xEF -and $b[1] -eq 0xBB) -and $b -notcontains 0) "written back with a BOM or as UTF-16: $(($b[0..7] | ForEach-Object { '{0:X2}' -f $_ }) -join ' ')"
        $who = TelepyRun @('ssh', 'win-join-admin@tpadm2', '--', 'whoami') 60
        Must ($who.Code -eq 0 -and $who.Out -match 'tpadm2') "telepy ssh as tpadm2 after the rewrite: $($who.Out)"
        $seen += 'rewritten from UTF-16 as plain UTF-8 (no BOM), and tpadm2 logs in'
    } finally {
        if ([IO.File]::ReadAllBytes($own) -contains 0) { [IO.File]::WriteAllText($own, $plain, (New-Object Text.UTF8Encoding $false)) }
    }
    $seen -join "`n"
}

Step 'Device install (Windows): the survey lists an administrator''s join (boot task) as its own, nothing to rename or tidy' {
    Must ([bool]$script:JoinAdminId) 'no tunnel from the administrator''s join'
    $v = $null
    $script:SurveyErr = ''
    try {
        WaitFor 'the survey' 90 { try { $script:Survey = Api Post "/api/reverse/server/$($script:JoinAdminId)/device-install/survey"; 'done' } catch { $script:SurveyErr = "$_"; $null } } | Out-Null
    } catch { throw "$_`nlast answer: $script:SurveyErr" }
    $v = $script:Survey
    $v | ConvertTo-Json -Depth 8 | Set-Content "$Logs\device-install-survey.json"
    $seen = (@($v.parts) | ForEach-Object { '{0} {1} {2} private={3}' -f $_.kind, $_.what, $_.name, $_.private }) -join "`n"
    Must (-not $v.survey_error) "survey error: $($v.survey_error)"
    Must ([bool](@($v.parts) | Where-Object { $_.what -eq 'task' -and $_.private })) "the boot task is not listed as the tunnel's own:`n$seen"
    Must (-not (@($v.parts) | Where-Object { $_.kind -eq 'service' -and -not $_.private })) "a service not named after the install id:`n$seen"
    Must ($v.rename.blocker -eq 'nothing_to_rename') "rename: $($v.rename.blocker)`n$seen"
    Must ($v.tidy.blocker -eq 'nothing_extra') "tidy: $($v.tidy.blocker)`n$seen"
    # 自動方式的加入也裝了 carrier（伺服器有 Windows 的版本）：盤點列成這條通道自己的。/ The automatic join installed
    # the carrier too (the server has a Windows build): the survey lists it as the tunnel's own.
    $script:AdminCarrier = (@($v.parts) | Where-Object { $_.what -eq 'carrier' -and $_.private } | Select-Object -First 1).name
    Must ([bool]$script:AdminCarrier) "the join's carrier is not listed:`n$seen"
    "what a survey waits for: $(SurveyTimes)"
    "install id $($v.install_id); rename $($v.rename.blocker); tidy $($v.tidy.blocker); switch $($v.switch.blocker)`n$seen"
}

Step 'Device carrier (Windows): the device''s older carrier is replaced by the server''s newer one' {
    Must ([bool]$script:AdminCarrier) 'no carrier from the administrator''s join'
    # 加入時拿到的是這次編的（0.1.0）；伺服器改給 release 那份（有版本，較新）。/ The join got this commit's build
    # (0.1.0); the server now hands out the release's copy (with a version, newer).
    $before = [string](& $script:AdminCarrier --version 2>&1 | Select-Object -First 1)
    $sums = & wsl.exe -u root -- sh -c 'test -f /root/winlab/carriers-release/sha256 && cp /root/winlab/carriers-release/* /root/winlab/carriers/x86_64-pc-windows-msvc/ && cat /root/winlab/carriers-release/sha256' 2>&1
    Must ($LASTEXITCODE -eq 0 -and "$sums" -match ' v\d') "no release carrier to serve: $sums"
    $want = 'telepy-carrier ' + ((("$sums".Trim()) -split '\s+')[1] -replace '^v', '')
    $v = Api Post "/api/reverse/server/$($script:JoinAdminId)/device-install/carrier"
    $c = $v.carrier
    Must ($c.state -eq 'updated') "the check: $($c | ConvertTo-Json -Compress)"
    $after = [string](& $script:AdminCarrier --version 2>&1 | Select-Object -First 1)
    Must ($after -eq $want) "the device's carrier says '$after', expected '$want'"
    # 跑著的舊版改名留在旁邊，等它的 ssh 結束後由啟動腳本刪（刪通道那一步檢查都清掉了）。/ The running old one was
    # renamed aside; the launcher deletes it once its ssh ends (the delete step checks everything is gone).
    $aside = @(Get-ChildItem -LiteralPath (Split-Path -Parent $script:AdminCarrier) -Filter "$([IO.Path]::GetFileNameWithoutExtension($script:AdminCarrier)).old-*.exe" -ErrorAction SilentlyContinue).Count
    "before: $before; after: $after; renamed copies still running: $aside"
}

# 換連線方式（Windows，一鍵加入裝的開機工作排程）：只走 SSH port → 只走網頁 port（裝置上沒有 carrier 了，從 Telepy 下載）→
# 自動。每次都是新的安裝代號、新的工作排程，舊的整個拿掉，金鑰留著，通道一直在。
# Switching the way in (Windows, a one-command join's boot task): the SSH port only → the web port only (no carrier
# left on the device: downloaded from Telepy) → automatic. A fresh install id and task each time, the old one removed
# whole, the key kept, the tunnel up throughout.
Step 'Device install (Windows): switching the administrator''s boot task (SSH port, web port, automatic)' {
    Must ([bool]$script:JoinAdminId) 'no tunnel from the administrator''s join'
    $id = $script:JoinAdminId
    $v = Api Get "/api/reverse/server/$id/device-install"
    Must ($v.switch.possible) "the switch is not offered: $($v.switch | ConvertTo-Json -Compress)"
    $key = @(Get-ChildItem "$env:USERPROFILE\.ssh" -Filter 'telepy_tunnel_*' -File | Where-Object Extension -ne '.pub' | Select-Object -First 1).FullName
    $seen = @()
    foreach ($way in 'ssh', 'websocket', 'auto') {
        $before = (Api Get "/api/reverse/server/$id/device-install").install_id
        $r = (Api Post "/api/reverse/server/$id/device-install/switch" @{ transport = $way }).report
        $r | ConvertTo-Json -Depth 8 | Set-Content "$Logs\switch-$way.json"
        $steps = (@($r.steps) | ForEach-Object { "$($_.id)=$($_.state)" }) -join ' '
        if (-not $r.ok) {
            # 失敗時裝置那邊是什麼樣子：一個指令來回多久、再盤點一次看到什麼、哪些程序在跑。/ What the device looked like
            # when it failed: how long one command takes, what a fresh survey sees, what is running.
            $was = ''
            try { $st = Api Get "/api/reverse/server/$id/device-install"; $was = "survey_error='$($st.survey_error)' accounts=$(@($st.accounts) | ConvertTo-Json -Compress) saw: $((@($st.parts) | ForEach-Object { '{0} {1} {2} private={3}' -f $_.account, $_.what, $_.name, $_.private }) -join ' || ')" } catch { $was = "$_" }
            $t0 = [Diagnostics.Stopwatch]::StartNew(); $who = TelepyRun @('ssh', 'win-join-admin', '--', 'whoami') 120; $whoSecs = [int]$t0.Elapsed.TotalSeconds
            $t0.Restart(); $sv = $null; $svErr = ''
            try { $sv = Api Post "/api/reverse/server/$id/device-install/survey" } catch { $svErr = "$_" }
            $svSecs = [int]$t0.Elapsed.TotalSeconds
            if ($sv) { $sv | ConvertTo-Json -Depth 8 | Set-Content "$Logs\switch-$way-survey-after.json" }
            $parts = (@($sv.parts) | ForEach-Object { '{0} {1} {2} {3} private={4}' -f $_.account, $_.kind, $_.what, $_.name, $_.private }) -join "`n"
            $procs = (Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match 'telepy' -and $_.ProcessId -ne $PID } | ForEach-Object { '{0} cpu={1}s {2}' -f $_.ProcessId, [int](($_.KernelModeTime + $_.UserModeTime) / 1e7), "$($_.CommandLine)".Substring(0, [Math]::Min(200, "$($_.CommandLine)".Length)) }) -join "`n"
            $busy = (Get-Process | Sort-Object CPU -Descending | Select-Object -First 6 | ForEach-Object { '{0} {1} cpu={2:n0}s' -f $_.Id, $_.ProcessName, $_.CPU }) -join '; '
            throw "switch to $way failed: $($r.code) $($r.error); steps: $steps; install: $(@($r.install) | ConvertTo-Json -Compress); log: $($r.log)`n--- the survey the switch itself made: $was`n--- telepy ssh whoami: ${whoSecs}s exit $($who.Code) $($who.Out)`n--- a survey right after: ${svSecs}s error='$svErr' survey_error='$($sv.survey_error)' accounts=$(@($sv.accounts) | ConvertTo-Json -Compress) switch=$($sv.switch | ConvertTo-Json -Compress)`n$parts`n--- what a survey waits for: $(SurveyTimes)`n--- processes:`n$procs`n--- busiest: $busy"
        }
        $after = (Api Get "/api/reverse/server/$id/device-install").install_id
        Must ($after -and $after -ne $before) "the install id stayed $before"
        Must ([bool](Get-ScheduledTask -TaskPath '\Telepy\' -TaskName "telepy-$after" -ErrorAction SilentlyContinue)) "no task telepy-$after"
        Must (-not (Get-ScheduledTask -TaskPath '\Telepy\' -TaskName "telepy-$before" -ErrorAction SilentlyContinue)) "the old task telepy-$before is still there"
        WaitFor "the old launcher telepy-$before to stop" 45 { if (-not (Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match "telepy-$before(?![a-z0-9])" })) { 'gone' } } | Out-Null
        $t = WaitFor "the tunnel online, set up as $way" 60 { $x = Api Get "/api/reverse/server/keys/$id"; if ($x.way_in.live -and $x.way_in.setup -eq $way) { $x } }
        $carrier = Join-Path "$env:USERPROFILE\.ssh" "telepy-$after-ws.exe"
        if ($way -eq 'ssh') { Must (-not (Test-Path -LiteralPath $carrier)) "a carrier for the SSH port only: $carrier" }
        else { Must (Test-Path -LiteralPath $carrier) "no carrier at $carrier" }
        Must (Test-Path -LiteralPath $key) "the tunnel's key went: $key"
        $who = TelepyRun @('ssh', 'win-join-admin@tpadm2', '--', 'whoami') 60
        Must ("$($who.Out)" -match 'tpadm2') "telepy ssh after switching to ${way}: $($who.Out)"
        $seen += "${way}: $before -> $after, live: $($t.way_in | ConvertTo-Json -Compress)"
    }
    $script:AdminCarrier = Join-Path "$env:USERPROFILE\.ssh" "telepy-$after-ws.exe"
    $seen -join "`n"
}

# 重新加入管理員的開機工作排程：Telepy 自己經通道跑（--now），再來是在這台電腦上跑（--here）；本機的 `telepy join` 不碰它。
# Setting the administrator's boot task up again: Telepy runs it through the tunnel (--now), then this computer does
# (--here); `telepy join` here leaves it alone.
function LauncherPid([string]$Id) { ([IO.File]::ReadAllText("$env:USERPROFILE\.ssh\telepy-$Id.pid").Trim() -split '\s+')[0] }
function RejoinLeftovers {
    @(Get-ScheduledTask -TaskPath '\Telepy\' -ErrorAction SilentlyContinue | Where-Object TaskName -like 'telepy-rejoin-*' | ForEach-Object TaskName) +
    @(Get-ChildItem ([IO.Path]::GetTempPath()) -Force -ErrorAction SilentlyContinue | Where-Object { $_.Name -like 'telepy-rejoin-*' -or $_.Name -like 'telepy-join-*' -or $_.Name -like 'telepy-token-*' } | ForEach-Object Name)
}
Step 'Rejoin (Windows): Telepy runs it on the administrator''s PC through the tunnel (telepy rejoin --now)' {
    Must ([bool]$script:JoinAdminId) 'no tunnel from the administrator''s join'
    $id = $script:JoinAdminId
    $install = (Api Get "/api/reverse/server/$id/device-install").install_id
    $before = LauncherPid $install
    $r = TelepyRun @('rejoin', 'win-join-admin', '--now') 420
    $r.Out | Set-Content "$Logs\rejoin-now.log"
    if (-not ($r.Code -eq 0 -and (Has $r.Out "'win-join-admin' rejoined"))) {
        # 再盤點一次：花多久、每個帳號答了什麼、看到哪些東西。/ One more survey: how long, what each account answered,
        # what it saw.
        $was = ''
        try { $st = Api Get "/api/reverse/server/$id/device-install"; $was = "survey_error='$($st.survey_error)' accounts=$(@($st.accounts) | ConvertTo-Json -Compress) saw: $((@($st.parts) | ForEach-Object { '{0} {1} {2} private={3}' -f $_.account, $_.what, $_.name, $_.private }) -join ' || ')" } catch { $was = "$_" }
        $t0 = [Diagnostics.Stopwatch]::StartNew(); $sv = $null; $svErr = ''
        try { $sv = Api Post "/api/reverse/server/$id/device-install/survey" } catch { $svErr = "$_" }
        $parts = (@($sv.parts) | ForEach-Object { '{0} {1} {2} {3} private={4}' -f $_.account, $_.kind, $_.what, $_.name, $_.private }) -join "`n"
        throw "exit $($r.Code):`n$($r.Out)`n--- the survey the rejoin itself made: $was`n--- a survey right after: $([int]$t0.Elapsed.TotalSeconds)s error='$svErr' survey_error='$($sv.survey_error)' accounts=$(@($sv.accounts) | ConvertTo-Json -Compress)`n$parts`n--- what a survey waits for: $(SurveyTimes)"
    }
    Must ("$($r.Out)" -notmatch 'tpj_') 'the token is in the output'
    $after = LauncherPid $install
    Must ($after -and $after -ne $before) "the launcher is still $before"
    WaitFor 'the run''s task and folder to go' 60 { if (-not (RejoinLeftovers)) { 'gone' } } | Out-Null
    WaitFor 'the tunnel online' 60 { $x = Api Get "/api/reverse/server/keys/$id"; if ($x.way_in.live) { $x } } | Out-Null
    "launcher $before -> $after`n" + (($r.Out -split "`n" | Select-Object -Last 6) -join "`n")
}
# 同一件事，通道與做法都從選單選（`telepy rejoin`，什麼都沒寫）：重啟通道之前要明確答 y，Enter 是「不」。
# The same with the tunnel and the way picked from the menus (`telepy rejoin` and nothing else): a plain y is wanted
# before the tunnel restarts, and Enter is a no.
Step 'Rejoin (Windows): the tunnel and --now picked from the menus at a console; Enter at the question changes nothing, a y has Telepy run it' {
    Must ([bool]$script:JoinAdminId) 'no tunnel from the administrator''s join'
    $id = $script:JoinAdminId
    $install = (Api Get "/api/reverse/server/$id/device-install").install_id
    $before = LauncherPid $install
    $pick = @('Choose a tunnel to set up again on its device::win-join-admin', 'How to set win-join-admin up again::--now')
    $no = TelepyAtConsole @('rejoin') ($pick + 'Continue? [y/N]::') "$Logs\rejoin-menu-no.log" 120
    Must ($no.Code -eq 1 -and $no.Asked -eq 3 -and (Has $no.Text 'telepy rejoin win-join-admin --now') -and (Has $no.Text 'Nothing was changed.')) "Enter at the question: exit $($no.Code), asked $($no.Asked):`n$($no.Text)"
    Must ((LauncherPid $install) -eq $before) 'Enter at the question restarted the tunnel'
    $r = TelepyAtConsole @('rejoin') ($pick + 'Continue? [y/N]::y') "$Logs\rejoin-menu-now.log" 480
    Must ($r.Code -eq 0 -and $r.Asked -eq 3 -and (Has $r.Text 'telepy rejoin win-join-admin --now') -and (Has $r.Text "'win-join-admin' rejoined")) "exit $($r.Code), asked $($r.Asked):`n$($r.Text)"
    Must ("$($r.Text)" -notmatch 'tpj_') 'the token is in the output'
    $after = LauncherPid $install
    Must ($after -and $after -ne $before) "the launcher is still $before"
    WaitFor 'the run''s task and folder to go' 60 { if (-not (RejoinLeftovers)) { 'gone' } } | Out-Null
    WaitFor 'the tunnel online' 60 { $x = Api Get "/api/reverse/server/keys/$id"; if ($x.way_in.live) { $x } } | Out-Null
    "Enter: nothing changed (launcher $before); y: launcher $before -> $after"
}
Step 'Join (Windows): telepy join leaves this PC''s tunnel alone, telepy rejoin --here sets it up again' {
    $id = $script:JoinAdminId
    $install = (Api Get "/api/reverse/server/$id/device-install").install_id
    $before = LauncherPid $install
    $r = TelepyRun @('join', '--yes', '--name', 'another-name') 180
    $r.Out | Set-Content "$Logs\join-here.log"
    Must ($r.Code -eq 1 -and (Has $r.Out "already is the tunnel 'win-join-admin'") -and (Has $r.Out 'was cancelled')) "exit $($r.Code):`n$($r.Out)"
    Must ((LauncherPid $install) -eq $before) 'telepy join touched the tunnel that is already here'
    $r = TelepyRun @('rejoin', 'win-join-admin', '--here', '--yes') 240
    $r.Out | Set-Content "$Logs\rejoin-here.log"
    Must ($r.Code -eq 0 -and (Has $r.Out "'win-join-admin' rejoined")) "exit $($r.Code):`n$($r.Out)"
    Must ("$($r.Out)" -notmatch 'tpj_') 'the token is in the output'
    $after = LauncherPid $install
    Must ($after -ne $before) "the launcher is still $before"
    Must (-not (RejoinLeftovers)) "left behind: $(RejoinLeftovers)"
    "launcher $before -> $after"
}
# `--here` 也從選單選：這台電腦就是裝置，答了 y 才動手。/ `--here` picked from the menus as well: this computer is the
# device, and it goes ahead only after a y.
Step 'Rejoin (Windows): the tunnel and --here picked from the menus at a console, after a y' {
    $id = $script:JoinAdminId
    $install = (Api Get "/api/reverse/server/$id/device-install").install_id
    $before = LauncherPid $install
    $r = TelepyAtConsole @('rejoin') @('Choose a tunnel to set up again on its device::win-join-admin', 'How to set win-join-admin up again::--here', 'Continue? [y/N]::y') "$Logs\rejoin-menu-here.log" 300
    Must ($r.Code -eq 0 -and $r.Asked -eq 3 -and (Has $r.Text 'telepy rejoin win-join-admin --here') -and (Has $r.Text "'win-join-admin' rejoined")) "exit $($r.Code), asked $($r.Asked):`n$($r.Text)"
    Must ("$($r.Text)" -notmatch 'tpj_') 'the token is in the output'
    $after = LauncherPid $install
    Must ($after -ne $before) "the launcher is still $before"
    Must (-not (RejoinLeftovers)) "left behind: $(RejoinLeftovers)"
    WaitFor 'the tunnel online' 60 { $x = Api Get "/api/reverse/server/keys/$id"; if ($x.way_in.live) { $x } } | Out-Null
    "launcher $before -> $after"
}


# 這台電腦既是裝置、又裝了 CLI：移除 CLI（連 ssh 主機一起，--purge）之後通道重新連得上。2.48.0 以前會刪掉它用來確認伺服器的
# telepy_known_hosts，下次重連就離線：模擬那個樣子，再看重新加入救不救得回來。
# This PC is a device and has the CLI: after the CLI is removed (its ssh hosts too, --purge) the tunnel still reconnects.
# Up to 2.48.0 that deleted the telepy_known_hosts it checks the server with, and it stayed offline from its next reconnect
# on: made so by hand, then the rejoin has to bring it back.
function RestartTunnelSsh([string]$Id) {
    $was = ([IO.File]::ReadAllText("$env:USERPROFILE\.ssh\telepy-$Id.pid").Trim() -split '\s+')[2]
    Stop-Process -Id $was -Force -ErrorAction SilentlyContinue
    WaitFor 'another ssh of the launcher' 90 { $now = ([IO.File]::ReadAllText("$env:USERPROFILE\.ssh\telepy-$Id.pid").Trim() -split '\s+')[2]; if ($now -ne $was) { "$was -> $now" } }
}
Step 'CLI (Windows): uninstall --purge on a PC that is a device leaves its tunnel working; one that lost its known_hosts comes back with a rejoin' {
    $id = $script:JoinAdminId
    $install = (Api Get "/api/reverse/server/$id/device-install").install_id
    $kh = "$env:USERPROFILE\.ssh\telepy_known_hosts"
    Must (Select-String -LiteralPath "$env:USERPROFILE\.ssh\telepy-$install.ps1" -SimpleMatch 'telepy_known_hosts' -Quiet) 'the launcher does not read telepy_known_hosts: this step tests nothing'
    $r = TelepyRun @('config', 'install', '--all')
    Must ($r.Code -eq 0) "config install: $($r.Out)"
    $dir = "$env:TEMP\telepy-purge"; New-Item -ItemType Directory -Force $dir | Out-Null
    Copy-Item $Telepy "$dir\telepy.exe" -Force
    $keep = $script:Telepy; $script:Telepy = "$dir\telepy.exe"
    try { $r = TelepyRun @('uninstall', '--yes', '--purge') } finally { $script:Telepy = $keep }
    $r.Out | Set-Content "$Logs\uninstall-purge-device.log"
    Must ($r.Code -eq 0 -and (Has $r.Out 'is kept: a tunnel on this computer')) "uninstall: exit $($r.Code):`n$($r.Out)"
    Must (Test-Path -LiteralPath $kh) 'telepy_known_hosts is gone'
    $first = RestartTunnelSsh $install
    WaitFor 'the tunnel online after the uninstall and a reconnect' 90 { $x = Api Get "/api/reverse/server/keys/$id"; if ($x.way_in.live) { $x } } | Out-Null
    # 舊版做的事。/ What the older ones did.
    Copy-Item -LiteralPath $kh "$dir\known_hosts" -Force
    Remove-Item -LiteralPath $kh -Force
    RestartTunnelSsh $install | Out-Null
    Start-Sleep 25
    Must (-not (Api Get "/api/reverse/server/keys/$id").way_in.live) 'online without its known_hosts: the older behaviour is not what this step thinks'
    $r = TelepyRun @('rejoin', 'win-join-admin', '--here', '--yes') 240
    $r.Out | Set-Content "$Logs\rejoin-after-purge.log"
    Must ($r.Code -eq 0 -and (Has $r.Out "'win-join-admin' rejoined")) "rejoin: exit $($r.Code):`n$($r.Out)"
    Must (Test-Path -LiteralPath $kh) 'the rejoin did not write telepy_known_hosts'
    WaitFor 'the tunnel online after the rejoin' 60 { $x = Api Get "/api/reverse/server/keys/$id"; if ($x.way_in.live) { $x } } | Out-Null
    "after the uninstall: ssh $first, online; without the file: offline; after rejoin --here: online"
}
Step 'Join (Windows): deleting the administrator''s tunnel removes its task and launcher' {
    Must ([bool]$script:JoinAdminId) 'no tunnel from the administrator''s join'
    # 同一把金鑰撥另一台 Telepy 伺服器（別的 port）的程序：不是這條通道的，刪的時候不碰，金鑰也留著。
    # A process dialling another Telepy server (another port) with the same key: not this tunnel's, left alone by
    # the delete, and the key stays.
    $adminKey = @(Get-ChildItem "$env:USERPROFILE\.ssh" -Filter 'telepy_tunnel_*' -File | Where-Object Extension -ne '.pub' | Select-Object -First 1).FullName
    Must ([bool]$adminKey) 'no tunnel key in the administrator''s .ssh'
    $other = Start-Process powershell -ArgumentList '-NoProfile', '-Command', "Start-Sleep 900; # ssh -i $adminKey -p 2222 -NR *:0:localhost:22 telepy-other@other.example" -WindowStyle Hidden -PassThru
    # 檔案：別台的批次檔（tab、^ 換行）、只用這把金鑰登入的備份腳本，都要留著；自己的、檔名有空白的要刪。
    # Files: another server's batch file (a tab, ^ line ends) and a backup that only logs in with the key stay; this
    # server's own, with a space in its name, goes.
    $tab = "`t"
    $otherFile = "$env:USERPROFILE\other tunnel.cmd"; $backup = "$env:USERPROFILE\backup.ps1"; $mine = "$env:USERPROFILE\my tunnel.ps1"
    Set-Content -LiteralPath $otherFile "@echo off`r`n:loop`r`nssh -i ""$adminKey"" ^`r`n  -p${tab}2222 ^`r`n  -NR${tab}*:0:localhost:22 telepy-other@other.example`r`ngoto loop"
    Set-Content -LiteralPath $backup "scp -i ""$adminKey"" notes.txt backup@nas:"
    Set-Content -LiteralPath $mine "`$port = '24981'`r`nssh${tab}-i '$adminKey' -p `$port -NR${tab}*:0:localhost:22 telepy@127.0.0.1"
    $r = Api Delete "/api/reverse/server/keys/$($script:JoinAdminId)?remove_device_keys=true&remove_service=true"
    $r | ConvertTo-Json -Depth 8 | Set-Content "$Logs\join-delete-report.json"
    $svc = @($r.service.accounts)[0]
    $seen = ($svc.items | ForEach-Object { '{0} {1}: {2}' -f $_.kind, $_.what, $_.detail }) -join "`n"
    if (-not ($svc.items | Where-Object { $_.kind -eq 'removed' -and $_.what -eq 'task' })) { throw "the task was not removed:`n$seen`n--- the accounts' answers: $(@($r.service.accounts) | ForEach-Object { "$($_.account): $($_.error)" })`n--- what a survey waits for: $(SurveyTimes)" }
    WaitFor 'the launcher and its ssh to stop' 45 {
        if (-not (Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match 'telepy-\w+\.ps1|-NR 0:127\.0\.0\.1:' })) { 'none' }
    } | Out-Null
    Must (-not (Get-ScheduledTask -TaskPath '\Telepy\' -ErrorAction SilentlyContinue)) 'a Telepy task is left'
    Must (-not $other.HasExited) "the other server's process was stopped:`n$seen"
    Must ([bool]($svc.items | Where-Object { $_.kind -eq 'kept' -and $_.what -eq 'other-server' })) "no word about the other server:`n$seen"
    Must (Test-Path -LiteralPath $adminKey) "the key the other server's tunnel uses was deleted:`n$seen"
    Must (Test-Path -LiteralPath $otherFile) "the other server's batch file was deleted:`n$seen"
    Must (Test-Path -LiteralPath $backup) "a backup script that uses the key was deleted:`n$seen"
    Must (-not (Test-Path -LiteralPath $mine)) "this server's own script is still there:`n$seen"
    Remove-Item -LiteralPath $otherFile, $backup -Force
    Stop-Process -Id $other.Id -Force -ErrorAction SilentlyContinue
    if ($script:AdminCarrier) {
        WaitFor 'the carrier to be removed' 30 { if (-not (Test-Path -LiteralPath $script:AdminCarrier)) { 'gone' } } | Out-Null
        $stem = [IO.Path]::GetFileNameWithoutExtension($script:AdminCarrier)
        WaitFor 'its renamed copy and the sign-in clean-up value to go' 30 {
            $copies = @(Get-ChildItem -LiteralPath (Split-Path -Parent $script:AdminCarrier) -Filter "$stem.old-*.exe" -ErrorAction SilentlyContinue)
            $ro = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\RunOnce' -ErrorAction SilentlyContinue).PSObject.Properties | Where-Object Name -like 'Telepy cleanup *'
            if (-not $copies -and -not $ro) { 'clean' }
        } | Out-Null
    }
    $seen
}

# ══ 在裝置上自己解除安裝 / The device's own uninstall ═════════════════════════════════════════════════════════════
# launcher 的 -Uninstall 由人執行：通道的服務拿掉之後告訴 Telepy（Telepy 只做標記，不刪），再問留下的兩把金鑰。
# 經 SSH 登入執行時只拿掉通道（那條通道可能就是這次登入走的路），而且先講清楚。
# The launcher's -Uninstall run by a person: once the tunnel's service is gone Telepy is told (it only marks the tunnel,
# never deletes it), then the two keys that stay are asked about. Run from an SSH login it only removes the tunnel (which
# may be what carries that login), and says so first.
function Launchers([string]$SshDir) { @(Get-ChildItem -LiteralPath $SshDir -Filter 'telepy-*.ps1' -ErrorAction SilentlyContinue) }
# launcher 自己記下的：通道金鑰、sshd 讀的金鑰檔、Telepy 在裡面的那一行。/ What the launcher itself recorded: the tunnel's
# key, the keys file sshd reads, Telepy's line in it.
function LauncherFacts([string]$Path) {
    $text = [IO.File]::ReadAllText($Path)
    $f = @{}
    foreach ($n in 'Key', 'AuthFile', 'AuthLine') { $f[$n] = [regex]::Match($text, "(?m)^\`$$n = '(.*)'\s*$").Groups[1].Value -replace "''", "'" }
    Must ($f.Key -and $f.AuthFile -and $f.AuthLine) "the launcher $Path does not record its key, keys file and line:`n$(($text -split "`n" | Select-Object -First 30) -join "`n")"
    $f.Blob = [regex]::Match($f.AuthLine, '(?:ssh-|ecdsa-|sk-)\S+\s+(\S+)').Groups[1].Value
    Must ([bool]$f.Blob) "no key on Telepy's line: $($f.AuthLine)"
    $f
}
# 金鑰檔拿掉 Telepy 那一行之後該有的內容：其他每個位元組照舊。/ What the keys file must hold once Telepy's line is out:
# every other byte as it was.
function WithoutLine([string]$Text, [string]$Blob) { -join @($Text -split '(?<=\n)' | Where-Object { -not $_.Contains($Blob) }) }
function HasBom([string]$Path) { $b = [IO.File]::ReadAllBytes($Path); ($b.Length -ge 3 -and $b[0] -eq 0xEF -and $b[1] -eq 0xBB) -or ($b.Length -ge 2 -and $b[0] -eq 0xFF -and $b[1] -eq 0xFE) }
# Telepy 記下「已在裝置上移除」的時間（連線中是 null）。/ When Telepy noted "removed on its device" (null while connected).
function TunnelName($Id) { $t = Api Get "/api/reverse/server/keys/$Id"; if ($t.host_friendly_name) { "$($t.host_friendly_name)" } else { "$($t.name)" } }
function LeftAt($Id) { (Api Get "/api/reverse/server/$Id/delete-check").left_at }

Step 'Uninstall (Windows): run from an SSH login it only removes the tunnel and says so (a plain account)' {
    Must ([bool]$script:JoinDevId) 'no tunnel from tpdev''s join'
    $l = @(Launchers 'C:\Users\tpdev\.ssh')
    Must ($l.Count -eq 1) "tpdev's launchers: $($l.Name -join ', ')"
    $f = LauncherFacts $l[0].FullName
    $r = RunLineAsDev "powershell -NoProfile -ExecutionPolicy Bypass -File $($l[0].FullName) -Uninstall" "$Logs\uninstall-ssh.log"
    Must ($r.Code -eq 0 -and $r.Text -match 'Run from an SSH login' -and $r.Text -match 'Telepy tunnel \w+ removed\.') "exit $($r.Code):`n$($r.Text)"
    Must ($r.Text -notmatch 'Telepy was told|Telepy could not be told|\[y/N\]') "it told Telepy or asked, from an SSH login:`n$($r.Text)"
    Must (-not (Test-Path -LiteralPath $l[0].FullName)) 'the launcher is still there'
    $run = AsDev '(Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -ErrorAction SilentlyContinue).PSObject.Properties | Where-Object Name -like "Telepy tunnel *" | ForEach-Object Name'
    Must (-not $run) "the Run value stayed: $run"
    Must (Test-Path -LiteralPath $f.Key) "the tunnel's key was deleted: $($f.Key)"
    Must ([IO.File]::ReadAllText($f.AuthFile).Contains($f.Blob)) "Telepy's line left $($f.AuthFile)"
    Must (-not (LeftAt $script:JoinDevId)) 'Telepy marked the tunnel as removed'
    ($r.Text -split "`n" | Where-Object { $_.Trim() }) -join "`n"
}

Step 'Uninstall (Windows): a plain account at the PC, -Keys: Telepy is told and both keys go (Windows PowerShell 5.1, no SSH)' {
    # 留下的金鑰重新加入 = 同一條通道。/ Joining again with the kept key = the same tunnel.
    $j = NewJoin 'win-leave-dev'
    $r = RunLineAsDev $j.command_windows "$Logs\leave-dev-join.log"
    Must ($r.Code -eq 0 -and $r.Text -match "Done: '[^']+' is connected") "exit $($r.Code):`n$($r.Text)"
    $id = (Api Get "/api/reverse/join/$($j.id)").tunnel_id
    Must ("$id" -eq "$($script:JoinDevId)") "the kept key made tunnel $id, not $($script:JoinDevId) again"
    $name = TunnelName $id
    $l = @(Launchers 'C:\Users\tpdev\.ssh')
    Must ($l.Count -eq 1) "tpdev's launchers: $($l.Name -join ', ')"
    $f = LauncherFacts $l[0].FullName
    $before = [IO.File]::ReadAllText($f.AuthFile)
    Must ($before.Contains($f.Blob)) "Telepy's line is not in $($f.AuthFile)"
    # 以 tpdev 在這台電腦上執行（不是 SSH 登入）：launcher 註解裡寫給人的那一行，加 -Keys。/ As tpdev on this PC (not
    # an SSH login): the line the launcher's own comment gives a person, with -Keys.
    $cred = [pscredential]::new('tpdev', (ConvertTo-SecureString $DevPassword -AsPlainText -Force))
    $log = "$Logs\uninstall-keys.log"
    $p = Start-Process powershell.exe -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$($l[0].FullName)`" -Uninstall -Keys" -Credential $cred -LoadUserProfile -WorkingDirectory 'C:\Users\tpdev' -WindowStyle Hidden -Wait -PassThru -RedirectStandardOutput $log -RedirectStandardError "$log.err"
    $text = ([string](Get-Content $log -Raw) + [string](Get-Content "$log.err" -Raw))
    Must ($text -notmatch 'could not be listed') "a plain account at the PC could not list what is running:`n$text"
    Must ($p.ExitCode -eq 0) "exit $($p.ExitCode):`n$text"
    Must ($text -match 'Telepy was told that the tunnel was removed here') "Telepy was not told:`n$text"
    Must ($text -match "Removed Telepy's login key from" -and $text -match 'Deleted the key') "the keys were not removed:`n$text"
    Must (-not (Test-Path -LiteralPath $l[0].FullName)) 'the launcher is still there'
    Must (-not (Test-Path -LiteralPath $f.Key) -and -not (Test-Path -LiteralPath "$($f.Key).pub")) "the tunnel's key is still there: $($f.Key)"
    $after = [IO.File]::ReadAllText($f.AuthFile)
    Must ($after -ceq (WithoutLine $before $f.Blob)) "the keys file is not what it was without Telepy's line:`n--- before`n$before`n--- after`n$after"
    Must (-not (HasBom $f.AuthFile)) 'the keys file was written with a byte-order mark'
    $at = WaitFor 'Telepy to mark the tunnel as removed on its device' 30 { LeftAt $id }
    $ls = TelepyRun @('ls') 60
    $row = @($ls.Out -split "`n" | Where-Object { $_ -match [regex]::Escape($name) }) -join ' '
    Must ($row -match 'removed') "telepy ls does not say removed for ${name}:`n$($ls.Out)"
    "tunnel $id ($name) left_at $at; telepy ls: $($row.Trim())"
    ($text -split "`n" | Where-Object { $_.Trim() }) -join "`n"
}

Step 'Uninstall (Windows): an administrator at a console answers the two questions (ConPTY, Windows PowerShell 5.1): Telepy''s login key goes, the tunnel''s own stays' {
    Must (-not (Launchers "$env:USERPROFILE\.ssh")) "a launcher is left from before: $((Launchers "$env:USERPROFILE\.ssh").Name -join ', ')"
    $j = NewJoin 'win-leave-admin'
    $r = RunLineAsAdminTty $j.command_windows "y`r" "$Logs\leave-admin-join.log"
    Must (-not (Has $r.Text 'killed after 5 minutes') -and (Has $r.Text "Done: 'win-leave-admin' is connected and Telepy can log in as runneradmin")) "exit $($r.Code):`n$($r.Text)"
    $id = (Api Get "/api/reverse/join/$($j.id)").tunnel_id
    $script:LeaveAdminId = $id
    WaitFor 'the tunnel online' 60 { if ((Api Get "/api/reverse/server/keys/$id").way_in.live) { 'online' } } | Out-Null
    $l = @(Launchers "$env:USERPROFILE\.ssh")
    Must ($l.Count -eq 1) "the administrator's launchers: $($l.Name -join ', ')"
    $f = LauncherFacts $l[0].FullName
    Must ($f.AuthFile -like '*administrators_authorized_keys') "the keys file is $($f.AuthFile)"
    $before = [IO.File]::ReadAllText($f.AuthFile)
    $acl = (& icacls.exe $f.AuthFile) -join '; '
    Must ($before.Contains($f.Blob)) "Telepy's line is not in $($f.AuthFile)"
    $r = RunAtConsole @('powershell.exe', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $l[0].FullName, '-Uninstall') @('Remove it? [y/N]::y', 'Delete it? [y/N]::n') "$Logs\uninstall-console.log"
    Must ($r.Asked -eq 2) "asked $($r.Asked) of 2 questions (UserInteractive here: $([Environment]::UserInteractive)):`n$($r.Text)"
    Must ($r.Code -eq 0) "exit $($r.Code):`n$($r.Text)"
    Must (Has $r.Text 'Telepy was told that the tunnel was removed here') "Telepy was not told:`n$($r.Text)"
    Must ((Has $r.Text "Removed Telepy's login key from") -and (Has $r.Text 'joining again with it brings back the same tunnel')) "not what was answered (yes, then no):`n$($r.Text)"
    Must (-not (Get-ScheduledTask -TaskPath '\Telepy\' -ErrorAction SilentlyContinue)) 'a Telepy task is left'
    Must (-not (Test-Path -LiteralPath $l[0].FullName)) 'the launcher is still there'
    Must (Test-Path -LiteralPath $f.Key) "the tunnel's key was deleted after a no: $($f.Key)"
    $after = [IO.File]::ReadAllText($f.AuthFile)
    Must ($after -ceq (WithoutLine $before $f.Blob)) "the administrators' keys file is not what it was without Telepy's line:`n--- before`n$before`n--- after`n$after"
    Must (-not (HasBom $f.AuthFile)) 'the administrators'' keys file was written with a byte-order mark'
    $aclNow = (& icacls.exe $f.AuthFile) -join '; '
    Must ($aclNow -eq $acl) "the file's permissions changed:`n$acl`n$aclNow"
    $at = WaitFor 'Telepy to mark the tunnel as removed on its device' 30 { LeftAt $id }
    "tunnel $id left_at $at; acl: $aclNow"
    ($r.Text -split "`n" | Where-Object { $_.Trim() }) -join "`n"
}

Step 'Uninstall (Windows): joining again with the kept key is the same tunnel; telepy rm deletes it and cleans this PC' {
    Must ([bool]$script:LeaveAdminId) 'no tunnel from the step before'
    $j = NewJoin 'win-leave-again'
    $r = RunLineAsAdminTty $j.command_windows "y`r" "$Logs\leave-admin-rejoin.log"
    Must (-not (Has $r.Text 'killed after 5 minutes') -and (Has $r.Text 'is connected and Telepy can log in as runneradmin')) "exit $($r.Code):`n$($r.Text)"
    $id = (Api Get "/api/reverse/join/$($j.id)").tunnel_id
    Must ("$id" -eq "$($script:LeaveAdminId)") "the kept key made tunnel $id, not $($script:LeaveAdminId) again"
    WaitFor 'the tunnel online' 60 { if ((Api Get "/api/reverse/server/keys/$id").way_in.live) { 'online' } } | Out-Null
    # 標記有沒有清掉這裡看不到：通道連線中 left_at 一律不給（清除是伺服器的事，tests/tunnel_left.rs）。/ Whether the mark
    # was cleared cannot be seen here: left_at is never given while the tunnel is connected (clearing it is the
    # server's, tests/tunnel_left.rs).
    $name = TunnelName $id
    # 刪通道是另外給的權限，建 token 時要再確認一次。/ Deleting is a permission given apart, confirmed once more when the
    # token is made.
    $refused = $null
    try { Api Post '/api/auth/tokens' @{ name = 'windows-lab-delete-unconfirmed'; scopes = @('tunnels:read', 'tunnels:delete'); tunnel_ids = $null; expires_at = (Get-Date).AddDays(1).ToString('yyyy-MM-dd') } | Out-Null } catch { $refused = "$_" }
    Must ($refused -match 'confirm') "a token that may delete was made without the confirmation: $refused"
    $tok = Api Post '/api/auth/tokens' @{ name = 'windows-lab-delete'; scopes = @('tunnels:read', 'tunnels:delete'); confirm = @('tunnels:delete'); tunnel_ids = $null; expires_at = (Get-Date).AddDays(1).ToString('yyyy-MM-dd') }
    $mine = $env:TELEPY_TOKEN
    try {
        # 原本的 token 沒有這個權限：什麼都沒刪。/ The lab's usual token has no such permission: nothing is deleted.
        $no = TelepyRun @('rm', $name, '--yes') 60
        Must ($no.Code -ne 0 -and $no.Out -match 'tunnels:delete') "telepy rm without the permission: exit $($no.Code):`n$($no.Out)"
        Must ([bool](Api Get "/api/reverse/server/keys/$id").id) 'the tunnel went without the permission'
        $env:TELEPY_TOKEN = $tok.secret
        # 從選單選：選了不算確認，名稱打錯就什麼都沒刪。/ Picked from the menu: a pick is no confirmation, and a wrong
        # name deletes nothing.
        $menu = TelepyAtConsole @('rm') @("Choose a tunnel to delete::$name", "Type the tunnel's name ($name)::not-$name") "$Logs\telepy-rm-menu.log" 120
        Must ($menu.Code -eq 1 -and $menu.Asked -eq 2 -and (Has $menu.Text "telepy rm $name") -and (Has $menu.Text 'nothing was deleted')) "telepy rm from the menu: exit $($menu.Code), asked $($menu.Asked):`n$($menu.Text)"
        Must ([bool](Api Get "/api/reverse/server/keys/$id").id) 'the tunnel went after a wrong name'
        $rm = TelepyRun @('rm', $name, '--yes') 180
    } finally { $env:TELEPY_TOKEN = $mine }
    $rm.Out | Set-Content "$Logs\telepy-rm.log"
    Must ($rm.Code -eq 0) "telepy rm: exit $($rm.Code):`n$($rm.Out)"
    $gone = $null
    try { Api Get "/api/reverse/server/keys/$id" | Out-Null } catch { $gone = "$_" }
    Must ($gone -match '404|Not Found|not found') "the tunnel is still in Telepy: $gone"
    WaitFor 'the launcher and its ssh to stop' 45 {
        if (-not (Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match 'telepy-\w+\.ps1|-NR 0:127\.0\.0\.1:' })) { 'none' }
    } | Out-Null
    Must (-not (Get-ScheduledTask -TaskPath '\Telepy\' -ErrorAction SilentlyContinue)) 'a Telepy task is left'
    Must (-not (Launchers "$env:USERPROFILE\.ssh")) "a launcher is left: $((Launchers "$env:USERPROFILE\.ssh").Name -join ', ')"
    "without the permission: $(($no.Out -split "`n" | Where-Object { $_.Trim() } | Select-Object -First 2) -join ' | ')"
    $rm.Out
}

Step 'CLI: uninstall on Windows (telepy.exe goes; the folder and its PATH entry stay while telepy-carrier.exe is there; another program''s wintun.dll stays, an identical one too unless it is marked as Telepy''s)' {
    # 隔離：假的 LOCALAPPDATA / 家目錄 / 設定目錄，系統服務不碰；只有使用者 PATH 是真的（測完還原）。
    # Isolated: a fake LOCALAPPDATA / home / config dir, the system service untouched; only the user PATH is real
    # (restored afterwards).
    $fake = "$Lab\uninstall"; $la = "$fake\la"; $dir = "$la\telepy"
    Remove-Item -Recurse -Force $fake -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $dir, "$fake\home", "$fake\cfg" | Out-Null
    $k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
    $orig = [string]$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
    $onPath = { @(([string]$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames')) -split ';') -contains $dir }
    $run = {
        param([byte[]]$ForeignDll, [string]$In = $dir)
        Copy-Item $Telepy "$In\telepy.exe" -Force
        if ($ForeignDll) { [IO.File]::WriteAllBytes("$In\wintun.dll", $ForeignDll) }
        else { Copy-Item (Join-Path (Split-Path $Telepy) 'wintun.dll') $In -Force -ErrorAction SilentlyContinue }
        $psi = [Diagnostics.ProcessStartInfo]::new("$In\telepy.exe", 'uninstall --yes')
        $psi.UseShellExecute = $false; $psi.RedirectStandardOutput = $true; $psi.RedirectStandardError = $true
        foreach ($n in 'HOME', 'USERPROFILE') { $psi.Environment[$n] = "$fake\home" }
        $psi.Environment['LOCALAPPDATA'] = $la; $psi.Environment['TELEPY_CONFIG_DIR'] = "$fake\cfg"
        $psi.Environment['TELEPY_UNINSTALL_SKIP_SERVICE'] = '1'; $psi.Environment['NO_COLOR'] = '1'
        [void]$psi.Environment.Remove('TELEPY_URL'); [void]$psi.Environment.Remove('TELEPY_TOKEN')
        $p = [Diagnostics.Process]::Start($psi); $o = $p.StandardOutput.ReadToEndAsync(); $e = $p.StandardError.ReadToEndAsync()
        if (-not $p.WaitForExit(60000)) { $p.Kill($true) }
        "exit $($p.ExitCode): $(([string]$o.Result + [string]$e.Result).Trim())"
    }
    try {
        $k.SetValue('Path', ((@($orig.TrimEnd(';'), $dir) | Where-Object { $_ }) -join ';'), 'ExpandString')
        # 1. 網頁裝的 carrier 還在：telepy.exe 走，資料夾與 PATH 留著。/ The web's carrier is there: telepy.exe goes,
        #    the folder and the PATH entry stay.
        [IO.File]::WriteAllText("$dir\telepy-carrier.exe", 'stand-in')
        # 旁邊的 wintun.dll 是別的程式的：留著。/ The wintun.dll beside it is another program's: it stays.
        $foreign = [Text.Encoding]::ASCII.GetBytes('MZ another program''s driver')
        $out1 = & $run $foreign
        WaitFor 'telepy.exe to be removed (carrier kept)' 30 { if (-not (Test-Path "$dir\telepy.exe")) { 'gone' } } | Out-Null
        Must (Test-Path "$dir\telepy-carrier.exe") "the carrier went too:`n$out1"
        Must ((Test-Path "$dir\wintun.dll") -and ([Convert]::ToBase64String([IO.File]::ReadAllBytes("$dir\wintun.dll")) -eq [Convert]::ToBase64String($foreign))) "another program's wintun.dll was deleted or changed:`n$out1"
        Remove-Item -LiteralPath "$dir\wintun.dll" -Force
        Must (& $onPath) "the PATH entry went while the carrier is there:`n$out1"
        # 2. 沒有 carrier：資料夾與 PATH 都走（一般 PATH 字串，`\\?\` 前綴不能讓比對失敗）。/ No carrier: the folder and
        #    the PATH entry go (plain paths: a `\\?\` prefix must not break the comparison).
        Remove-Item -Force "$dir\telepy-carrier.exe"
        $out2 = & $run
        WaitFor 'the telepy folder to be removed' 30 { if (-not (Test-Path $dir)) { 'gone' } } | Out-Null
        Must (-not (& $onPath)) "the PATH entry stayed:`n$out2"
        Must ($k.GetValueKind('Path') -eq 'ExpandString') "PATH is $($k.GetValueKind('Path')) now"
        # 3. 可攜的資料夾（不是安裝指令的）：一模一樣的 wintun.dll 沒有標記 = 可能是別的程式的，留著；有 Telepy 的標記
        #    = 刪掉（連標記）。/ A portable folder (not the install command's): an identical wintun.dll without the marker
        #    may be another program's and stays; with Telepy's marker it goes (the marker too).
        $pd = "$fake\portable"; $out3 = @()
        foreach ($marked in $false, $true) {
            New-Item -ItemType Directory -Force $pd | Out-Null
            if ($marked) { [IO.File]::WriteAllText("$pd\wintun.dll.telepy", 'Telepy put wintun.dll here') }
            $o = & $run $null $pd; $out3 += $o
            WaitFor "the portable telepy.exe to be removed (marked: $marked)" 30 { if (-not (Test-Path "$pd\telepy.exe")) { 'gone' } } | Out-Null
            Start-Sleep -Seconds 1
            Must ((Test-Path "$pd\wintun.dll") -ne $marked) "marked: $marked, wintun.dll left: $(Test-Path "$pd\wintun.dll"):`n$o"
            Must (-not $marked -or -not (Test-Path "$pd\wintun.dll.telepy")) "the marker stayed:`n$o"
        }
        "$out1`n---`n$out2`n---`n$($out3 -join "`n---`n")"
    } finally {
        $k.SetValue('Path', $orig, 'ExpandString')
    }
}

# ══ 收尾 / Wrap up ═══════════════════════════════════════════════════════════════════════════════════════════════
foreach ($bg in @($script:DeviceLoop, $script:Decoy)) { if ($bg -and -not $bg.HasExited) { $bg.Kill($true) } }
Stop-Service sshd_lab2 -ErrorAction SilentlyContinue

$md = [Text.StringBuilder]::new()
[void]$md.AppendLine('## Windows lab').AppendLine().AppendLine('| | Step | s |').AppendLine('|---|---|---|')
foreach ($r in $Results) {
    $mark = @{ pass = '✅'; FAIL = '❌'; skip = '⏭️' }[$r.State]
    [void]$md.AppendLine("| $mark | $($r.Name) | $($r.Secs) |")
}
foreach ($r in $Results | Where-Object State -ne 'pass') {
    [void]$md.AppendLine().AppendLine("### $($r.State): $($r.Name)").AppendLine('```').AppendLine($r.Note).AppendLine('```')
}
[void]$md.AppendLine().AppendLine('<details><summary>Notes from passing steps</summary>').AppendLine()
foreach ($r in $Results | Where-Object State -eq 'pass') { [void]$md.AppendLine("**$($r.Name)**").AppendLine('```').AppendLine($r.Note).AppendLine('```') }
[void]$md.AppendLine('</details>')
$md.ToString() | Set-Content "$Logs\summary.md"
if ($env:GITHUB_STEP_SUMMARY) { $md.ToString() | Add-Content $env:GITHUB_STEP_SUMMARY }
$failed = @($Results | Where-Object State -ne 'pass').Count
Write-Host "$($Results.Count - $failed) of $($Results.Count) steps passed"
exit ([int]($failed -gt 0))
