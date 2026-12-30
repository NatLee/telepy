# 一台沒有人裝過任何東西的 Windows 上（Windows lab 的 `clean` job；怎麼來的見 .claude/rules/windows-lab.md）：
#   第一段：telepy.exe 與 telepy-carrier.exe 跑得起來（不需要另外裝執行期）；`telepy vpn` 把 IPv6 收進來拒絕掉（scripts/windows-lab/vpnv6.py），
#           指定網段和全部流量各一次；然後把 IPv6 整個關掉（登錄檔），重開機。
#   第二段（重開機之後，同一個工作）：沒有 IPv6 的 Windows 上 `telepy vpn` 照樣起來。
# 做到哪裡記在 C:\OEM\out 的檔案裡，同時複製到主機看得到的 \\host.lan\Data；最後寫 result：ok，或哪裡不對。
#
# On a Windows nobody installed anything on (the Windows lab's `clean` job; where it comes from: .claude/rules/windows-lab.md):
#   Part one: telepy.exe and telepy-carrier.exe start (no runtime to install first); `telepy vpn` takes IPv6 in and refuses it
#             (scripts/windows-lab/vpnv6.py), once with a named network and once with everything; then IPv6 is turned off for the
#             whole computer (the registry) and Windows restarts.
#   Part two (after the restart, the same task): `telepy vpn` comes up on a Windows without IPv6.
# How far it got is kept in files in C:\OEM\out, copied to \\host.lan\Data where the host sees them; at the end `result` says ok,
# or what is wrong.
$ErrorActionPreference = 'Continue'
$out = 'C:\OEM\out'
New-Item -ItemType Directory -Force $out | Out-Null
function Share { foreach ($to in '\\host.lan\Data', 'Z:\') { try { Copy-Item "$out\*" $to -Force -ErrorAction Stop; return $true } catch { } }; return $false }
# 結果一定要送到主機：那邊只看得到共用資料夾。送不到就再試（最多五分鐘）。/ The result has to reach the host, which sees the shared folder only: tried again until it does (five minutes at most).
function Publish { foreach ($try in 1..30) { if (Share) { return }; Start-Sleep 10 } }
function Note($text) { Add-Content "$out\progress.log" "$(Get-Date -Format o) $text"; $null = Share }
function Wrong($text) { Add-Content "$out\wrong.txt" $text; Note "WRONG: $text" }
$python = 'C:\OEM\py\python.exe'
function Cases($log, $more) {
    cmd /c "$python C:\OEM\vpnv6.py C:\OEM\bin\telepy.exe $more > $out\$log 2>&1"
    if ($LASTEXITCODE -ne 0) { Wrong "$log ended with $LASTEXITCODE" } else { Note "${log}: all as it should be" }
}
if (-not (Test-Path "$out\part1")) {
    Start-Sleep 45   # 安裝的最後幾步先做完。/ The installation's own last steps first.
    Note "part one as $(whoami) on $((Get-CimInstance Win32_OperatingSystem).Caption) $([Environment]::OSVersion.Version)"
    Note "the runtime in System32: [$(@(Get-ChildItem C:\Windows\System32\vcruntime140*.dll -ErrorAction SilentlyContinue | ForEach-Object Name) -join ', ')]"
    foreach ($exe in 'telepy.exe', 'telepy-carrier.exe') {
        # 用 .NET 自己啟動：Start-Process 給的物件，程式結束得快的話讀不到結束碼。
        # Started through .NET itself: the object Start-Process gives has no exit code when the program ends quickly.
        $start = New-Object System.Diagnostics.ProcessStartInfo "C:\OEM\bin\$exe", '--version'
        $start.UseShellExecute = $false
        $start.RedirectStandardOutput = $true
        $start.CreateNoWindow = $true
        $p = [System.Diagnostics.Process]::Start($start)
        $reading = $p.StandardOutput.ReadToEndAsync()
        $ended = $p.WaitForExit(30000)
        if (-not $ended) { $p.Kill() }
        $said = if ($ended) { "$($reading.Result)".Trim() } else { '' }
        $how = if ($ended) { 'exit 0x{0:X}' -f $p.ExitCode } else { 'no end after 30 s' }
        if ($ended -and $p.ExitCode -eq 0 -and $said) { Note "$exe --version: $said" } else { Wrong "$exe does not start on a Windows as installed ($how, said '$said')" }
    }
    Expand-Archive C:\OEM\python.zip C:\OEM\py -Force
    Cases 'ipv6.log' 'plain,way-out --rounds 2'
    Cases 'ipv6-everything.log' 'plain,way-out --everything --rounds 2'
    reg add HKLM\SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters /v DisabledComponents /t REG_DWORD /d 255 /f | Out-Null
    if ($LASTEXITCODE -ne 0) { Wrong "IPv6 could not be turned off in the registry (reg add ended with $LASTEXITCODE)" }
    Note 'restarting with IPv6 turned off (DisabledComponents = 0xFF)'
    # part1 = 第一段做完了，裡面寫的是到這裡為止說了幾行：主機那邊靠它分辨重開機之後 Windows 有沒有再說話，不靠兩個檔案誰先送到。
    # part1 = part one is done, and it holds how many lines had been said by now: the host tells from it whether Windows has spoken
    # since the restart, not from which of two files reached it first.
    Set-Content "$out\part1" (@(Get-Content "$out\progress.log").Count)
    $null = Share
    shutdown /r /t 5 /f
} elseif (-not (Test-Path "$out\result")) {
    # 先說一聲再做別的：沒有下文時，看得出是 Windows 沒起來，還是起來之後卡在哪一步。
    # Said before anything else: with nothing after it, it shows whether Windows never came up or where it stopped after it did.
    Note "part two as $(whoami)"
    Start-Sleep 30
    # 還有 IPv6 的話，後面測的就不是「關掉 IPv6 的 Windows」了。問不到也不算「沒有」：全部位址一起問（IPv4 的一定有），自己挑。
    # With IPv6 still there, what follows would not be "a Windows with IPv6 turned off". No answer is not "none" either: every
    # address is asked for (there is always an IPv4 one) and the IPv6 ones are picked here.
    try {
        $all = @(Get-NetIPAddress -ErrorAction Stop)
        $left = @($all | Where-Object { $_.IPAddress -match ':' -and $_.InterfaceAlias -notmatch 'Loopback' } | ForEach-Object IPAddress)
        Note "addresses now: $($all.Count), IPv6 among them: [$($left -join ', ')]"
        if (-not $all) { Wrong 'Windows names no address at all after the restart, so whether IPv6 is off is not known' }
        if ($left) { Wrong "IPv6 is still on after the restart: $($left -join ', ')" }
    } catch { Wrong "the addresses could not be read after the restart: $_" }
    Cases 'no-ipv6.log' 'off --rounds 2'
    Cases 'no-ipv6-everything.log' 'off --everything --rounds 1'
    $wrong = if (Test-Path "$out\wrong.txt") { Get-Content "$out\wrong.txt" -Raw } else { 'ok' }
    Set-Content "$out\result" $wrong
    Note 'done'
    Publish
} else {
    # 做完了，但上一次可能沒送到。/ Done already, and the last time it may not have got there.
    Publish
}
