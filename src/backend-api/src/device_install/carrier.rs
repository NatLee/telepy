//! 裝置上的載體保持最新：伺服器的快取每天會更新（`carriers.rs`），這裡把新的那份送到已經裝好的裝置上。
//! 只動 Telepy 自己裝的那個檔（盤點看到的跑著的指令指出來的：內建 client 的 `telepy-carrier`，或 ProxyCommand 的
//! `telepy-<id>-ws.sh` 旁邊的 `.bin` / `.py`）。新檔經**目前這條連線**的 stdin 送過去（不需要 SFTP，也不需要裝置連得到
//! 網頁 port），核對 sha256、跑一次 `--version`，再一次改名換上；正在跑的那份照舊（它開著舊的 inode），下次重連才用新的。
//! 絕不降版，也不碰看不出版本的（手動放的）。這裡是純函式；連線與排程在 `mod.rs` 的 `carrier_*`。
//! Keeping device carriers current: the server's cache is refreshed daily (`carriers.rs`); this hands the new copy to
//! devices that already have one. Only the file Telepy installed is touched — the one the running command points at:
//! the built-in client's `telepy-carrier`, or the `.bin` / `.py` next to a ProxyCommand's `telepy-<id>-ws.sh`. The new
//! file goes over **the current connection's** stdin (no SFTP, no need for the device to reach the web port), its
//! sha256 is checked, it runs `--version` once, and one rename puts it in place; the running copy goes on (it holds the
//! old inode) and the next reconnect uses the new one. Never a downgrade, never a file whose version can't be read
//! (placed by hand). Pure functions here; the connection and the schedule are `carrier_*` in `mod.rs`.

use serde::Serialize;

use super::plan::parse_ssh;
use crate::tunnel_service::{ps_quote, sh_quote, AccountResult, Item, Platform};

/// 裝置上載體的樣子。/ What kind of carrier the device runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// 預編的 `telepy-carrier`（ProxyCommand 包裝腳本旁的 `.bin`，或內建 client 本身）。/ The prebuilt binary.
    Binary,
    /// `telepy-ws.py`（python3 的備胎）。/ The python3 fallback.
    Python,
}

/// 盤點找到的載體在哪、用哪個帳號動它。/ Where the survey found the carrier, and which account may change it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Located {
    /// 登入哪個帳號（跑它的那個帳號，或能用 root 的帳號）。/ The login account to act as.
    pub account: String,
    /// 要經 `sudo -n`（檔案是 root 的服務裝的，登入的不是 root）。/ Whether `sudo -n` is needed.
    pub sudo: bool,
    /// 內建 client：binary 本身的路徑；ProxyCommand：包裝腳本的路徑（載體在它旁邊）。
    /// The built-in client: the binary itself; a ProxyCommand: the wrapper (the carrier sits next to it).
    pub hint: String,
    pub builtin: bool,
    /// Windows 裝置：`hint` 就是 `telepy-<id>-ws.exe` 本身，探查與換檔用 PowerShell。/ A Windows device: `hint` is the
    /// `telepy-<id>-ws.exe` itself, and the probe and swap are PowerShell.
    pub windows: bool,
}

/// 為什麼不能動（給畫面顯示）。/ Why it can't be done (shown on the page).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Skip {
    /// 還沒盤點過。/ Never surveyed.
    NotSurveyed,
    /// 跑著的指令沒有用載體（只走 SSH 的 port）。/ The running command uses no carrier (the SSH port only).
    NoCarrier,
    /// 舊的紀錄（Windows 裝置以前沒有載體）；現在不再給。/ Older records (Windows devices used to have no carrier); no
    /// longer given.
    Windows,
    /// 跑它的帳號不能登入，也沒有能用 root 的帳號。/ Its account can't be logged in to, and no account can use root.
    NeedsRoot,
    /// 看不出版本（手動放的、或不是 Telepy 的）：不碰。/ No version to read (placed by hand, or not Telepy's): left alone.
    Unknown,
    /// 這台機器沒有預編的載體。/ No prebuilt carrier for this machine.
    NoBuild,
    /// 伺服器的快取裡沒有可以送的（還沒抓到、或抓不到）。/ Nothing in the server's cache to send.
    NotCached,
    /// 在 Docker 容器裡跑：載體掛在容器裡，換檔案不會換到它；重新執行 Docker 的一行指令就是新的。/ Runs in a Docker
    /// container: the carrier is mounted there, so replacing the file does not reach it; the Docker command run again does.
    Container,
    /// 有帳號看到一半斷了，載體沒看到：不能說它沒有。/ The look at an account broke off and no carrier was seen: not "there
    /// is none".
    LookFailed,
}

/// 沒看到載體：盤點有看到一半斷掉的帳號時，不能當成沒有。/ No carrier seen: not "none" while an account's look broke off.
fn not_seen(survey: &[AccountResult], why: Skip) -> Skip {
    if survey.iter().any(|a| a.interrupted) {
        Skip::LookFailed
    } else {
        why
    }
}

/// 從盤點找出載體：跑著的、這條隧道的 ssh（或內建 client）指令。/ Find the carrier from the survey: the running ssh (or
/// built-in client) command of this tunnel.
pub fn locate(survey: &[AccountResult], install_id: &str) -> Result<Located, Skip> {
    if survey.is_empty() || survey.iter().all(|a| a.platform.is_none()) {
        return Err(Skip::NotSurveyed);
    }
    if survey.iter().any(|a| a.platform == Some(Platform::Windows)) {
        return locate_windows(survey, install_id);
    }
    if super::plan::in_container(survey, &super::names::Names::new(install_id)) {
        return Err(Skip::Container);
    }
    let mut found: Option<(String, bool, String)> = None; // (hint, builtin, run user)
    for a in survey {
        for i in a.items.iter().filter(|i| i.kind == "found" && i.what == "process") {
            let Some(spec) = parse_ssh(&i.detail) else { continue };
            let hint = if spec.builtin.is_some() {
                Some((spec.program.clone(), true))
            } else {
                spec.proxy_command.as_deref().and_then(wrapper_in).map(|w| (w, false))
            };
            let Some((hint, builtin)) = hint else { continue };
            let pid = i.detail.split_whitespace().next().unwrap_or("");
            let owner = owner_of(a, pid).unwrap_or_default();
            found = Some((hint, builtin, owner));
            break;
        }
        if found.is_some() {
            break;
        }
    }
    let Some((hint, builtin, owner)) = found else { return Err(not_seen(survey, Skip::NoCarrier)) };
    if !hint.starts_with('/') || !safe_path(&hint) {
        return Err(Skip::Unknown);
    }
    // 跑它的帳號就是登入帳號：用它；不然（root 的服務）找能用 root 的帳號。/ The running account if it is a login
    // account; otherwise (a root service) an account that can use root.
    if let Some(a) = survey.iter().find(|a| !owner.is_empty() && a.account == owner) {
        return Ok(Located { account: a.account.clone(), sudo: false, hint, builtin, windows: false });
    }
    let root = |a: &&AccountResult| a.items.iter().any(|i| i.kind == "platform" && i.detail.ends_with("root=1"));
    let roots: Vec<&AccountResult> = survey.iter().filter(root).collect();
    match roots.iter().find(|a| a.account == "root").or(roots.first()) {
        Some(a) => Ok(Located { account: a.account.clone(), sudo: a.account != "root", hint, builtin, windows: false }),
        None => Err(not_seen(survey, Skip::NeedsRoot)),
    }
}

/// Windows：這條通道的 ssh 指令列裡 `ProxyCommand=` 指的 `telepy-<id>-ws.exe`（加入時裝的；寫成正斜線，路徑有空白時加
/// 引號）。盤點只列出這個帳號自己的程序，所以就以找到它的帳號去動它。/ Windows: the `telepy-<id>-ws.exe` the tunnel's
/// ssh names in `ProxyCommand=` (the join's; forward slashes, quoted when the path has a space). The survey lists an
/// account's own processes, so the account that found it acts on it.
fn locate_windows(survey: &[AccountResult], install_id: &str) -> Result<Located, Skip> {
    // 每個帳號的盤點回報它自己 `~\.ssh` 裡這條通道的 carrier（`remove_tunnel.ps1` 的 `found carrier`）：就是那個帳號
    // 的檔案，由它自己動手（同一把金鑰也可能是別台 Telepy 的通道在用，名稱帶著代號就分得開）。
    // Each account's survey reports this tunnel's carrier in its own `~\.ssh` (`found carrier` in `remove_tunnel.ps1`):
    // that account's file, acted on by that account (the same key may serve another Telepy server's tunnel; the id in
    // the name tells them apart).
    if install_id.is_empty() {
        return Err(Skip::NotSurveyed);
    }
    let name = format!("telepy-{install_id}-ws.exe").to_ascii_lowercase();
    for a in survey {
        for i in a.items.iter().filter(|i| i.kind == "found" && i.what == "carrier") {
            let path = i.detail.trim();
            if path.to_ascii_lowercase().rsplit('\\').next() != Some(name.as_str()) {
                continue;
            }
            if !safe_windows_path(path) {
                return Err(Skip::Unknown);
            }
            return Ok(Located { account: a.account.clone(), sudo: false, hint: path.to_string(), builtin: false, windows: true });
        }
    }
    Err(not_seen(survey, Skip::NoCarrier))
}

/// Windows 的路徑：磁碟機代號開頭，只有安全的字（空白可以，引號不行）。/ A Windows path: a drive letter, then safe
/// characters only (a space is fine, a quote is not).
fn safe_windows_path(p: &str) -> bool {
    let b = p.as_bytes();
    matches!(b, [d, b':', b'\\', ..] if d.is_ascii_alphabetic()) && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"\\:._-+~@ ()".contains(&c))
}

fn owner_of(a: &AccountResult, pid: &str) -> Option<String> {
    a.items.iter().filter(|i| i.kind == "found" && i.what == "owner").find_map(|i| {
        let mut w = i.detail.splitn(3, ' ');
        (w.next() == Some(pid)).then(|| w.next().unwrap_or("").to_string())
    })
}

/// ProxyCommand 裡 Telepy 的包裝腳本（`…/telepy-<id>-ws.sh`）。/ Telepy's wrapper in a ProxyCommand.
fn wrapper_in(proxy: &str) -> Option<String> {
    // 新格式沒有包裝腳本：ProxyCommand 是這個安裝自己的啟動腳本，載體一樣在 `telepy-<代號>-ws.*`，所以給同一個形狀的提示。
    // The new layout has no wrapper: the ProxyCommand is the install's own launcher, and the carrier is still
    // `telepy-<id>-ws.*`, so the hint has the same shape.
    if let Some(base) = super::plan::launcher_carrier(proxy) {
        return Some(format!("{base}-ws.sh"));
    }
    proxy.split_whitespace().find(|w| w.ends_with("-ws.sh") && w.rsplit('/').next().is_some_and(|f| f.starts_with("telepy-"))).map(str::to_string)
}

/// 路徑只有安全的字（會放進腳本）。/ A path of safe characters only (it goes into a script).
fn safe_path(p: &str) -> bool {
    !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-+~@".contains(&b))
}

/// 探查：載體檔在哪、什麼版本、這台機器是什麼、sha256、能不能算 sha256。輸出 `TELEPY|carrier|<kind>|<path>` 等行。
/// The probe: which carrier file, its version, the machine, its sha256, and whether sha256 can be computed. Prints
/// `TELEPY|carrier|<kind>|<path>` and friends.
pub fn probe_script(loc: &Located) -> String {
    let find = if loc.builtin {
        format!("f={}; [ -f \"$f\" ] && k=binary", sh_quote(&loc.hint))
    } else {
        // 包裝腳本旁邊的 `.bin`，沒有就 `.py`。/ The `.bin` next to the wrapper, else the `.py`.
        let base = loc.hint.trim_end_matches(".sh");
        format!("if [ -f {b} ]; then f={b}; k=binary; elif [ -f {p} ]; then f={p}; k=python; fi", b = sh_quote(&format!("{base}.bin")), p = sh_quote(&format!("{base}.py")))
    };
    format!(
        "exec </dev/null\nf=; k=\n{find}\n[ -n \"$k\" ] || {{ echo 'TELEPY|carrier|none|'; exit 0; }}\n\
         echo \"TELEPY|carrier|$k|$f\"\n\
         [ \"$k\" = binary ] && echo \"TELEPY|version||$(\"$f\" --version 2>/dev/null | head -n 1)\"\n\
         echo \"TELEPY|uname||$(uname -s 2>/dev/null) $(uname -m 2>/dev/null)\"\n\
         {SHA_FN}\n\
         echo \"TELEPY|sha||$(sum256 \"$f\")\"\n"
    )
}

/// Windows 的探查：同樣的 `TELEPY|…` 行，用 PowerShell。x64 的 Windows（以及會跑 x64 程式的 ARM64）報 `x86_64`，
/// 對到 `x86_64-pc-windows-msvc`。/ The Windows probe: the same `TELEPY|…` lines, in PowerShell. x64 Windows (and
/// ARM64, which runs x64 programs) reports `x86_64`, which maps to `x86_64-pc-windows-msvc`.
pub fn probe_script_windows(file: &str) -> String {
    format!(
        "$f = {f}\n\
         if (-not (Test-Path -LiteralPath $f)) {{ 'TELEPY|carrier|none|'; exit 0 }}\n\
         'TELEPY|carrier|binary|' + $f\n\
         $v = ''; try {{ $v = [string](& $f --version 2>$null | Select-Object -First 1) }} catch {{ }}\n\
         'TELEPY|version||' + $v\n\
         $a = [string]$env:PROCESSOR_ARCHITECTURE; if ($env:PROCESSOR_ARCHITEW6432) {{ $a = [string]$env:PROCESSOR_ARCHITEW6432 }}\n\
         if ($a -in 'AMD64', 'ARM64') {{ $a = 'x86_64' }}\n\
         'TELEPY|uname||Windows ' + $a\n\
         'TELEPY|sha||' + (Get-FileHash -Algorithm SHA256 -LiteralPath $f).Hash.ToLowerInvariant()\n",
        f = ps_quote(file)
    )
}

/// Windows 的換檔：新內容從 stdin 進來（原樣的位元組），寫成旁邊的 `<名稱>.new.exe`（要 .exe 才跑得起來），核對 sha256、
/// 跑一次 `--version`，再把正在跑的那份改名成 `.old-<亂數>.exe`（Windows 准改名、不准刪或覆蓋跑著的程式）、新的換上；
/// 換不上就把舊的改回來。舊的那份由啟動腳本在它的 ssh 結束後刪掉。輸出跟 POSIX 一樣的 `TELEPY|…` 行。
/// stdin 用原生的 handle 讀剛好 `size` 個位元組：主控台的串流在輸入晚到時會永遠卡住（`templates/stdin_base64.ps1`）。/ stdin is read through its native handle, exactly `size` bytes: the
/// console's stream hangs for good on input that comes late (`templates/stdin_base64.ps1`).
/// The Windows swap: the new content arrives on stdin (raw bytes) into `<name>.new.exe` next to it (it must end in .exe
/// to run), its sha256 is checked and it runs `--version` once; then the running copy is renamed to `.old-<r>.exe`
/// (Windows renames a running program but won't delete or overwrite it) and the new one put in place, the old one back
/// if that fails. The launcher deletes the old copy once its ssh has ended. Prints the same `TELEPY|…` lines.
pub fn swap_script_windows(file: &str, sha256: &str, version: &str, size: usize) -> String {
    format!(
        "$ErrorActionPreference = 'Stop'\n\
         $f = {f}; $dir = Split-Path -Parent $f; $stem = [IO.Path]::GetFileNameWithoutExtension($f)\n\
         $n = Join-Path $dir \"$stem.new.exe\"\n\
         try {{\n\
           Add-Type -Namespace TelepyIo -Name Std -MemberDefinition '[System.Runtime.InteropServices.DllImport(\"kernel32.dll\")] public static extern System.IntPtr GetStdHandle(int n);'\n\
           $h = New-Object Microsoft.Win32.SafeHandles.SafeFileHandle([TelepyIo.Std]::GetStdHandle(-10), $false)\n\
           $in = New-Object IO.FileStream($h, [IO.FileAccess]::Read)\n\
           $fs = [IO.File]::Create($n); $buf = New-Object byte[] 65536; $left = {size}\n\
           try {{ while ($left -gt 0) {{ $r = $in.Read($buf, 0, [Math]::Min($buf.Length, $left)); if ($r -le 0) {{ break }}; $fs.Write($buf, 0, $r); $left -= $r }} }} finally {{ $fs.Close() }}\n\
           if ($left -ne 0) {{ throw \"$left bytes short\" }}\n\
         }} catch {{ Remove-Item -LiteralPath $n -Force -ErrorAction SilentlyContinue; 'TELEPY|failed|write|' + $_.Exception.Message; exit 1 }}\n\
         $s = (Get-FileHash -Algorithm SHA256 -LiteralPath $n).Hash.ToLowerInvariant()\n\
         if ($s -ne {sha}) {{ Remove-Item -LiteralPath $n -Force -ErrorAction SilentlyContinue; 'TELEPY|failed|sha256|' + $s; exit 1 }}\n\
         $got = ''; try {{ $got = [string](& $n --version 2>$null | Select-Object -First 1) }} catch {{ }}\n\
         if ($got -ne {want}) {{ Remove-Item -LiteralPath $n -Force -ErrorAction SilentlyContinue; 'TELEPY|failed|run|' + $got; exit 1 }}\n\
         $old = $null\n\
         if (Test-Path -LiteralPath $f) {{ $old = \"$stem.old-\" + [guid]::NewGuid().ToString('N').Substring(0, 8) + '.exe'; try {{ Rename-Item -LiteralPath $f -NewName $old }} catch {{ Remove-Item -LiteralPath $n -Force -ErrorAction SilentlyContinue; 'TELEPY|failed|rename|' + $_.Exception.Message; exit 1 }} }}\n\
         try {{ Rename-Item -LiteralPath $n -NewName (Split-Path -Leaf $f) }} catch {{ if ($old) {{ Rename-Item -LiteralPath (Join-Path $dir $old) -NewName (Split-Path -Leaf $f) -ErrorAction SilentlyContinue }}; Remove-Item -LiteralPath $n -Force -ErrorAction SilentlyContinue; 'TELEPY|failed|rename|' + $_.Exception.Message; exit 1 }}\n\
         if ($old) {{ Remove-Item -LiteralPath (Join-Path $dir $old) -Force -ErrorAction SilentlyContinue }}\n\
         'TELEPY|updated||' + $f\n",
        f = ps_quote(file),
        sha = ps_quote(sha256),
        want = ps_quote(&format!("telepy-carrier {version}")),
    )
}

/// 算 sha256 的三種方法（跟加入腳本一樣：sha256sum / shasum / openssl）。/ Three ways to sha256 (as the join script).
const SHA_FN: &str = "sum256() { if command -v sha256sum >/dev/null 2>&1; then sha256sum \"$1\" | cut -d' ' -f1; elif command -v shasum >/dev/null 2>&1; then shasum -a 256 \"$1\" | cut -d' ' -f1; elif command -v openssl >/dev/null 2>&1; then openssl dgst -sha256 \"$1\" | sed 's/.*= *//'; fi; }";

/// 探查的結果。/ What the probe found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Probe {
    pub kind: Option<Kind>,
    pub file: String,
    /// `telepy-carrier 2.30.0` 的 `2.30.0`。/ The version `--version` printed.
    pub version: Option<String>,
    pub os: String,
    pub machine: String,
    pub sha256: Option<String>,
}

pub fn parse_probe(items: &[Item]) -> Probe {
    let mut p = Probe::default();
    for i in items {
        match i.kind.as_str() {
            "carrier" => {
                p.kind = match i.what.as_str() {
                    "binary" => Some(Kind::Binary),
                    "python" => Some(Kind::Python),
                    _ => None,
                };
                p.file = i.detail.clone();
            }
            "version" => p.version = i.detail.strip_prefix("telepy-carrier ").map(|v| v.trim().to_string()).filter(|v| crate::carriers::parse_version(v).is_some()),
            "uname" => {
                let mut w = i.detail.split_whitespace();
                p.os = w.next().unwrap_or("").to_string();
                p.machine = w.next().unwrap_or("").to_string();
            }
            "sha" => p.sha256 = Some(i.detail.trim().to_ascii_lowercase()).filter(|s| s.len() == 64),
            _ => {}
        }
    }
    p
}

/// 要送哪一份過去。/ What to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// 已經是最新（或比伺服器的新）。/ Already current (or newer than the server's).
    Current,
    /// 換成這個版本（binary）或這份內容（python）。/ Replace with this version / content.
    Update { version: Option<String> },
    Skip(Skip),
}

/// 該不該換：binary 比版本（伺服器的要比較新才換，絕不降版；裝置上的看不出版本 = 不碰）；python 比內容（不一樣就換成
/// 伺服器的那份——它沒有版本號，伺服器的就是 Telepy 現在要的）。純函式。
/// Whether to replace: a binary by version (only when the server's is newer, never a downgrade; no readable version on
/// the device = left alone); the python script by content (different = the server's, which has no version number and
/// is what Telepy wants now). Pure.
pub fn decide(probe: &Probe, cached: Option<(&str, Option<&str>)>, python_sha: &str) -> Decision {
    match probe.kind {
        None => Decision::Skip(Skip::NoCarrier),
        Some(Kind::Python) => match &probe.sha256 {
            Some(s) if s == python_sha => Decision::Current,
            Some(_) => Decision::Update { version: None },
            None => Decision::Skip(Skip::Unknown),
        },
        Some(Kind::Binary) => {
            let Some(have) = probe.version.as_deref() else { return Decision::Skip(Skip::Unknown) };
            if crate::carriers::target_for(&probe.os, &probe.machine).is_none() {
                return Decision::Skip(Skip::NoBuild);
            }
            let Some((sha, Some(tag))) = cached else { return Decision::Skip(Skip::NotCached) };
            if probe.sha256.as_deref() == Some(sha) {
                return Decision::Current;
            }
            if crate::carriers::newer(tag, have) {
                Decision::Update { version: Some(tag.trim_start_matches('v').to_string()) }
            } else {
                Decision::Current
            }
        }
    }
}

/// 換檔：新內容從 stdin 進來，寫到旁邊的暫存檔，核對 sha256、（binary）跑一次 `--version` 要印出預期的版本，再一次改名
/// 換上；任何一步不對就刪掉暫存檔，原本那份不動。`sudo` 時整段經 `sudo -n sh -c`。輸出 `TELEPY|updated|…` 或
/// `TELEPY|failed|<步驟>|<說明>`。
/// The swap: the new content arrives on stdin into a temp file next to the old one; its sha256 is checked, a binary
/// runs `--version` once and must print the expected version, then one rename puts it in place; any failed step
/// deletes the temp file and leaves the old one untouched. With `sudo` the whole thing runs under `sudo -n sh -c`.
/// Prints `TELEPY|updated|…` or `TELEPY|failed|<step>|<detail>`.
pub fn swap_script(file: &str, kind: Kind, sha256: &str, version: Option<&str>) -> String {
    let check = match (kind, version) {
        (Kind::Binary, Some(v)) => format!(
            "chmod 755 \"$n\" || {{ rm -f \"$n\"; echo 'TELEPY|failed|chmod|'; exit 1; }}\n\
             got=$(\"$n\" --version 2>/dev/null | head -n 1)\n\
             [ \"$got\" = {want} ] || {{ rm -f \"$n\"; echo \"TELEPY|failed|run|$got\"; exit 1; }}\n",
            want = sh_quote(&format!("telepy-carrier {v}"))
        ),
        _ => "chmod 644 \"$n\" 2>/dev/null\n".to_string(),
    };
    format!(
        "f={f}; n=\"$f.telepy-new\"\n\
         umask 022; cat > \"$n\" || {{ rm -f \"$n\"; echo 'TELEPY|failed|write|'; exit 1; }}\n\
         {SHA_FN}\n\
         s=$(sum256 \"$n\")\n\
         [ \"$s\" = {sha} ] || {{ rm -f \"$n\"; echo \"TELEPY|failed|sha256|$s\"; exit 1; }}\n\
         {check}\
         mv -f \"$n\" \"$f\" || {{ rm -f \"$n\"; echo 'TELEPY|failed|rename|'; exit 1; }}\n\
         echo \"TELEPY|updated||$f\"\n",
        f = sh_quote(file),
        sha = sh_quote(sha256),
    )
}

/// 在這個裝置上怎麼跑：Windows 是編碼過的 PowerShell，其他是 `sh -c`（`sudo -n` 時包一層）。/ How to run it on this
/// device: encoded PowerShell on Windows, else `sh -c` (wrapped for `sudo -n`).
pub fn command_for(loc: &Located, script: &str) -> String {
    if loc.windows {
        crate::tunnel_service::powershell_command(script)
    } else {
        command(script, loc.sudo)
    }
}

/// 怎麼在裝置上跑（`sudo -n` 時包一層）。/ How to run it on the device (wrapped for `sudo -n`).
pub fn command(script: &str, sudo: bool) -> String {
    if sudo {
        format!("sudo -n sh -c {}", sh_quote(script))
    } else {
        format!("sh -c {}", sh_quote(script))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tunnel_service::Item;

    fn item(kind: &str, what: &str, detail: &str) -> Item {
        Item { kind: kind.into(), what: what.into(), detail: detail.into() }
    }

    fn account_named(name: &str, items: Vec<Item>) -> AccountResult {
        AccountResult { account: name.into(), platform: None, os: None, items, error: None, interrupted: false }
    }

    fn account(name: &str, root: bool, items: Vec<Item>) -> AccountResult {
        let mut all = vec![item("platform", "posix", if root { "Linux root=1" } else { "Linux root=0" })];
        all.extend(items);
        AccountResult { account: name.into(), platform: Some(Platform::Posix), os: Some("Linux".into()), items: all, error: None, interrupted: false }
    }

    const WRAPPED: &str = "4242 ssh -N -o ProxyCommand=/home/pi/.ssh/telepy-ab12cd34-ws.sh -i /home/pi/.ssh/telepy-ab12cd34 -R 0:localhost:22 -p 24242 telepy@t.example";
    const BUILTIN: &str = "77 /usr/local/bin/telepy-carrier tunnel --server t.example:24242 --ws wss://t.example/ws/gateway/ --identity /root/.ssh/telepy-ab12cd34 --forward 0:localhost:22";

    #[test]
    fn the_carrier_is_found_from_the_running_command() {
        let pi = account("pi", false, vec![item("found", "process", WRAPPED), item("found", "owner", "4242 pi /home/pi")]);
        assert_eq!(locate(std::slice::from_ref(&pi), "ab12cd34"), Ok(Located { account: "pi".into(), sudo: false, hint: "/home/pi/.ssh/telepy-ab12cd34-ws.sh".into(), builtin: false, windows: false }));
        // root 的服務：登入的是能用 root 的帳號（不是 root 就 sudo）。/ A root service: an account that can use root.
        let admin = account("admin", true, vec![item("found", "process", BUILTIN), item("found", "owner", "77 root /root")]);
        assert_eq!(locate(&[admin], "ab12cd34"), Ok(Located { account: "admin".into(), sudo: true, hint: "/usr/local/bin/telepy-carrier".into(), builtin: true, windows: false }));
        let plain = account("pi", false, vec![item("found", "process", "1 ssh -N -i /home/pi/.ssh/k -R 0:localhost:22 -p 24242 telepy@t.example")]);
        assert_eq!(locate(std::slice::from_ref(&plain), "ab12cd34"), Err(Skip::NoCarrier));
        let nobody = account("pi", false, vec![item("found", "process", BUILTIN), item("found", "owner", "77 root /root")]);
        assert_eq!(locate(std::slice::from_ref(&nobody), "ab12cd34"), Err(Skip::NeedsRoot));
        assert_eq!(locate(&[], "ab12cd34"), Err(Skip::NotSurveyed));
        // 另一個帳號看到一半斷了：沒看到不等於沒有；看到了的照樣用。/ Another account's look broke off: not seen is not
        // "none"; one that was seen is used all the same.
        let cut = AccountResult { error: Some("the connection dropped".into()), interrupted: true, ..account_named("amy", vec![]) };
        assert_eq!(locate(&[plain, cut.clone()], "ab12cd34"), Err(Skip::LookFailed));
        assert_eq!(locate(&[nobody, cut.clone()], "ab12cd34"), Err(Skip::LookFailed));
        assert_eq!(locate(&[cut, pi], "ab12cd34").map(|l| l.account), Ok("pi".into()));
    }

    /// Windows：從 ssh 的 ProxyCommand 找到加入裝的 `telepy-<id>-ws.exe`（有空白的路徑帶引號）。/ Windows: the join's
    /// `telepy-<id>-ws.exe` found from ssh's ProxyCommand (a path with a space is quoted).
    #[test]
    fn a_windows_carrier_is_found_from_the_survey() {
        let win = |account: &str, items: Vec<Item>| {
            let mut a = account_named(account, items);
            a.platform = Some(Platform::Windows);
            a
        };
        let car = |p: &str| item("found", "carrier", p);
        let tpdev = win("tpdev", vec![car(r"C:\Users\tpdev\.ssh\telepy-ab12cd34-ws.exe")]);
        assert_eq!(locate(std::slice::from_ref(&tpdev), "ab12cd34"), Ok(Located { account: "tpdev".into(), sudo: false, hint: r"C:\Users\tpdev\.ssh\telepy-ab12cd34-ws.exe".into(), builtin: false, windows: true }));
        let ann = win("ann", vec![car(r"D:\Profiles\Ann Lee\.ssh\telepy-ab12cd34-ws.exe")]);
        assert_eq!(locate(&[ann], "ab12cd34").map(|l| (l.account, l.hint)), Ok(("ann".into(), r"D:\Profiles\Ann Lee\.ssh\telepy-ab12cd34-ws.exe".into())), "a profile anywhere");
        assert_eq!(locate(std::slice::from_ref(&tpdev), "otherid9"), Err(Skip::NoCarrier), "another server's tunnel with the same key");
        let copy = win("tpdev", vec![car(r"C:\Users\tpdev\.ssh\telepy-ab12cd34-ws.old-1a2b3c4d.exe")]);
        assert_eq!(locate(&[copy], "ab12cd34"), Err(Skip::NoCarrier), "a renamed copy is not the carrier");
        assert_eq!(locate(&[win("tpdev", vec![])], "ab12cd34"), Err(Skip::NoCarrier), "the SSH port only");
        let cut = AccountResult { interrupted: true, ..account_named("ann", vec![]) };
        assert_eq!(locate(&[win("tpdev", vec![]), cut], "ab12cd34"), Err(Skip::LookFailed), "another account's look broke off");
        assert_eq!(locate(&[tpdev], ""), Err(Skip::NotSurveyed));
    }

    /// Windows 的換檔：核對 sha256、跑 `--version`，之後才改名；全是 PowerShell 的字串。/ The Windows swap: sha256 and
    /// `--version` checked before any rename; all PowerShell strings.
    #[test]
    fn the_windows_swap_checks_before_it_renames() {
        let s = swap_script_windows(r"C:\Users\o'b\.ssh\telepy-ab12cd34-ws.exe", &"a".repeat(64), "2.40.0", 4_200_000);
        assert!(s.contains("$left = 4200000") && s.contains("GetStdHandle(-10)"), "{s}");
        // 最長的路徑也放得進 cmd 的一行。/ Even the longest path fits cmd's line.
        let long = format!(r"C:\Users\{}\.ssh\telepy-ab12cd34-ws.exe", "u".repeat(200));
        let loc = Located { account: "a".into(), sudo: false, hint: long.clone(), builtin: false, windows: true };
        assert!(command_for(&loc, &swap_script_windows(&long, &"a".repeat(64), "2.40.0", 99_999_999)).len() < crate::tunnel_service::CMD_LINE_MAX);
        let (sha, run, ren) = (s.find("$s -ne").unwrap(), s.find("& $n --version").unwrap(), s.find("Rename-Item -LiteralPath $f").unwrap());
        assert!(sha < run && run < ren, "{s}");
        assert!(s.contains("'telepy-carrier 2.40.0'") && s.contains(r"'C:\Users\o''b\.ssh\telepy-ab12cd34-ws.exe'"), "{s}");
        let p = probe_script_windows(r"C:\x\telepy-ab12cd34-ws.exe");
        assert!(p.contains("TELEPY|uname||Windows ") && p.contains("Get-FileHash"), "{p}");
        let loc = Located { account: "a".into(), sudo: false, hint: "C:\\x".into(), builtin: false, windows: true };
        assert!(command_for(&loc, "x").starts_with("powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand "));
        assert_eq!(crate::carriers::target_for("Windows", "x86_64"), Some("x86_64-pc-windows-msvc"));
    }

    #[test]
    fn probe_output_is_read() {
        let items = crate::tunnel_service::parse_items("TELEPY|carrier|binary|/home/pi/.ssh/telepy-ab12cd34-ws.bin\nTELEPY|version||telepy-carrier 2.29.0\nTELEPY|uname||Linux aarch64\nTELEPY|sha||ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789\n");
        let p = parse_probe(&items);
        assert_eq!((p.kind, p.file.as_str(), p.version.as_deref(), p.os.as_str(), p.machine.as_str()), (Some(Kind::Binary), "/home/pi/.ssh/telepy-ab12cd34-ws.bin", Some("2.29.0"), "Linux", "aarch64"));
        assert_eq!(p.sha256.as_deref(), Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"));
        let odd = parse_probe(&crate::tunnel_service::parse_items("TELEPY|carrier|binary|/x\nTELEPY|version||something else\n"));
        assert_eq!(odd.version, None);
    }

    /// 只往新的換、看不出版本不碰、python 照內容。/ Only upgrades, an unreadable version is left alone, python by content.
    #[test]
    fn only_newer_carriers_replace_old_ones() {
        let bin = |v: Option<&str>, sha: &str| Probe { kind: Some(Kind::Binary), file: "/x".into(), version: v.map(str::to_string), os: "Linux".into(), machine: "aarch64".into(), sha256: Some(sha.into()) };
        let cached = Some(("a".repeat(64).leak() as &str, Some("v2.30.0")));
        assert_eq!(decide(&bin(Some("2.29.0"), &"b".repeat(64)), cached, ""), Decision::Update { version: Some("2.30.0".into()) });
        assert_eq!(decide(&bin(Some("2.30.0"), &"b".repeat(64)), cached, ""), Decision::Current);
        assert_eq!(decide(&bin(Some("2.31.0"), &"b".repeat(64)), cached, ""), Decision::Current, "never a downgrade");
        assert_eq!(decide(&bin(Some("2.29.0"), &"a".repeat(64)), cached, ""), Decision::Current, "same bytes");
        assert_eq!(decide(&bin(None, &"b".repeat(64)), cached, ""), Decision::Skip(Skip::Unknown));
        assert_eq!(decide(&bin(Some("2.29.0"), &"b".repeat(64)), Some(("x", None)), ""), Decision::Skip(Skip::NotCached), "a hand-placed cache entry has no version");
        assert_eq!(decide(&bin(Some("2.29.0"), &"b".repeat(64)), None, ""), Decision::Skip(Skip::NotCached));
        let mips = Probe { machine: "mips".into(), ..bin(Some("2.29.0"), "b") };
        assert_eq!(decide(&mips, cached, ""), Decision::Skip(Skip::NoBuild));
        let py = |sha: &str| Probe { kind: Some(Kind::Python), file: "/x.py".into(), sha256: Some(sha.into()), ..Probe::default() };
        assert_eq!(decide(&py("s1"), None, "s1"), Decision::Current);
        assert_eq!(decide(&py("s0"), None, "s1"), Decision::Update { version: None });
    }

    #[test]
    fn the_swap_checks_before_it_renames() {
        let s = swap_script("/home/pi/.ssh/telepy-ab12cd34-ws.bin", Kind::Binary, &"a".repeat(64), Some("2.30.0"));
        let (sha, run, mv) = (s.find("[ \"$s\" =").unwrap(), s.find("--version").unwrap(), s.find("mv -f").unwrap());
        assert!(sha < run && run < mv, "{s}");
        assert!(s.contains("'telepy-carrier 2.30.0'") && s.contains("f='/home/pi/.ssh/telepy-ab12cd34-ws.bin'"), "{s}");
        assert!(!s.contains("$$"), "no $$ in device scripts");
        let py = swap_script("/x.py", Kind::Python, &"a".repeat(64), None);
        assert!(!py.contains("--version") && py.contains("chmod 644"), "{py}");
        assert!(command("echo hi", true).starts_with("sudo -n sh -c 'echo hi'"));
    }
}
