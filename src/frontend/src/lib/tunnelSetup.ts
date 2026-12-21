/**
 * 建立通道精靈的純函式：公鑰解析、把金鑰加進 authorized_keys 的指令、一次性腳本指令、登入檢查錯誤分類。
 * Pure helpers for the create-tunnel wizard: public-key parsing, the "append to authorized_keys" command,
 * one-time script commands and login-check error classification.
 */

export type KeyAlgo = "ED25519" | "RSA" | "ECDSA" | "DSA";

const ALGOS: Record<string, KeyAlgo> = {
    "ssh-ed25519": "ED25519",
    "ssh-rsa": "RSA",
    "ecdsa-sha2-nistp256": "ECDSA",
    "ecdsa-sha2-nistp384": "ECDSA",
    "ecdsa-sha2-nistp521": "ECDSA",
    "ssh-dss": "DSA",
};

export type KeyCheck =
    | { kind: "empty" }
    | { kind: "private" }
    | { kind: "invalid" }
    | { kind: "valid"; algo: KeyAlgo; comment: string; tail: string; normalized: string };

/**
 * 貼上的內容常帶換行或被終端機折行：去頭尾空白、把內部空白壓成一格。
 * Pasted keys often carry newlines or terminal wrapping: trim and collapse inner whitespace.
 */
export function normalizePublicKey(raw: string): string {
    return raw.trim().split(/\s+/).join(" ");
}

/**
 * 去掉註解的公鑰（`<type> <base64>`）：比對兩把是不是同一把，跟後端一樣不看註解。
 * The key without its comment (`<type> <base64>`), to tell whether two lines are the same key — comments ignored, like the backend.
 */
export function bareKey(raw: string): string {
    return normalizePublicKey(raw).split(" ").slice(0, 2).join(" ");
}

/** 解析使用者貼上的公鑰；私鑰要特別警告。/ Parse a pasted public key; private keys get a dedicated warning. */
export function checkPublicKey(raw: string): KeyCheck {
    const text = raw.trim();
    if (!text) return { kind: "empty" };
    if (/-----BEGIN [A-Z ]*PRIVATE KEY-----/.test(text)) return { kind: "private" };
    const normalized = normalizePublicKey(text);
    const [type, body, ...rest] = normalized.split(" ");
    const algo = ALGOS[type];
    if (!algo || !body || !/^[A-Za-z0-9+/]+={0,3}$/.test(body) || body.length < 16) return { kind: "invalid" };
    return { kind: "valid", algo, comment: rest.join(" "), tail: body.slice(-10), normalized };
}

/** 公鑰註解的「user」部分（natlee@macbook → natlee），拿來建議登入帳號。/ The user part of a key comment, used to suggest an account. */
export function commentUser(comment: string): string | null {
    const user = comment.split("@")[0]?.trim();
    return user && /^[a-z_][a-z0-9._-]{0,31}$/i.test(user) ? user : null;
}

// 名稱規則在 `lib/tunnelName.ts`（與後端同一份）。/ Name rules live in `lib/tunnelName.ts` (same as the backend).

const shQuote = (s: string) => `'${s.replace(/'/g, `'\\''`)}'`;
const psQuote = (s: string) => `'${s.replace(/'/g, "''")}'`;

export type DeviceOs = "unix" | "windows";

/**
 * 把金鑰「附加」到目前帳號的 authorized_keys：已存在的金鑰保留、重跑不會重複；
 * 檔案結尾沒有換行時先補一個，避免新金鑰黏在最後一行後面。
 * Append keys to the current account's authorized_keys: existing keys are kept, re-running adds nothing twice,
 * and a missing trailing newline is fixed first so the new key never glues onto the last line.
 */
export function authorizeKeysCommand(keys: string[], os: DeviceOs): string {
    if (keys.length === 0) return "";
    if (os === "windows") {
        // 整份讀進來（ReadAllText 照 BOM 解碼：Windows PowerShell 的 Out-File / `>` 寫 UTF-16，`-Encoding utf8` 帶 BOM），
        // 寫回不帶 BOM 的 UTF-8（sshd 讀得懂）。Add-Content 會把 ASCII 接在 UTF-16 後面，BOM 也會遮住第一把金鑰。
        // Read whole (ReadAllText follows a BOM: Windows PowerShell's Out-File / `>` write UTF-16, `-Encoding utf8` a
        // BOM), written back as UTF-8 without a BOM (what sshd reads). Add-Content would append ASCII to UTF-16, and a BOM
        // hides the first key.
        // 整段包成一個 scriptblock、遇錯就停：讀不到檔時絕不寫回一份空的（$ErrorActionPreference 也不會留在使用者的視窗）。
        // 沒有 BOM 但有 NUL 的是 UTF-16。/ One script block that stops on any error: a file that could not be read is never
        // written back empty (and $ErrorActionPreference does not stay in the person's window). NULs without a BOM = UTF-16.
        return [
            `& {`,
            `$ErrorActionPreference = 'Stop'`,
            `$f = "$env:USERPROFILE\\.ssh\\authorized_keys"`,
            `New-Item -ItemType Directory -Force -Path (Split-Path -LiteralPath $f) | Out-Null`,
            `$raw = ''`,
            `if (Test-Path -LiteralPath $f) {`,
            `    $b = [IO.File]::ReadAllBytes($f); $enc = $null; $skip = 0`,
            `    if ($b.Length -ge 3 -and $b[0] -eq 0xEF -and $b[1] -eq 0xBB -and $b[2] -eq 0xBF) { $enc = New-Object Text.UTF8Encoding($false, $true); $skip = 3 }`,
            `    elseif ($b.Length -ge 2 -and $b[0] -eq 0xFF -and $b[1] -eq 0xFE) { $enc = New-Object Text.UnicodeEncoding($false, $false, $true); $skip = 2 }`,
            `    elseif ($b.Length -ge 2 -and $b[0] -eq 0xFE -and $b[1] -eq 0xFF) { $enc = New-Object Text.UnicodeEncoding($true, $false, $true); $skip = 2 }`,
            `    elseif ($b -contains 0) { $odd = 0; $even = 0; for ($i = 0; $i -lt $b.Length; $i++) { if ($b[$i] -eq 0) { if ($i % 2) { $odd++ } else { $even++ } } }; $enc = New-Object Text.UnicodeEncoding(($odd -lt $even), $false, $true) }`,
            `    if (-not $enc) { $raw = [Text.Encoding]::UTF8.GetString($b) } else {`,
            `        $mixed = "$f is in mixed encodings: save it as UTF-8 first"`,
            `        if (($enc -is [Text.UnicodeEncoding]) -and (($b.Length - $skip) % 2)) { throw $mixed }`,
            `        $raw = $enc.GetString($b, $skip, $b.Length - $skip)`,
            `        if ($raw.Contains([string][char]0) -or (($enc -is [Text.UnicodeEncoding]) -and $raw -cmatch '[^\\x00-\\x7F]')) { throw $mixed }`,
            `    }`,
            `}`,
            `$lines = @(if ($raw) { $raw.TrimEnd("\`r", "\`n") -split "\`r?\`n" })`,
            `foreach ($k in @(`,
            keys.map((k) => `    ${psQuote(k)}`).join(",\n"),
            `)) { if (-not ($lines | Where-Object { $_.Contains($k) })) { $lines += $k } }`,
            `[IO.File]::WriteAllText($f, (($lines -join "\`n") + "\`n"), (New-Object Text.UTF8Encoding $false))`,
            `}`,
        ].join("\n");
    }
    return [
        `mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys`,
        `[ -n "$(tail -c1 ~/.ssh/authorized_keys)" ] && echo >> ~/.ssh/authorized_keys`,
        `for k in \\`,
        keys.map((k) => `  ${shQuote(k)}`).join(" \\\n") + `; do`,
        `  grep -qxF "$k" ~/.ssh/authorized_keys || echo "$k" >> ~/.ssh/authorized_keys`,
        `done`,
    ].join("\n");
}

export type ConnectMethod = "ssh" | "autossh" | "autossh-service" | "docker-run" | "docker-compose" | "powershell";

/**
 * 一次性網址 → 在裝置上貼上就能跑的指令（精靈與 ServerScriptModal 共用這一份）。docker-compose 跟其他一樣是 sh（寫出
 * compose 檔與主機金鑰，再用自己的專案啟動）。PowerShell 版：檔名帶安裝代號（同一個
 * 資料夾裝兩條通道、兩台 Telepy 的也不會互蓋）；下載失敗就停（不會跑到上次留下的舊檔）。Bypass 只影響這個 powershell 行程，否則預設的
 * Restricted 政策會擋下載下來的腳本。
 * One-time URL → the paste-ready command (the wizard and ServerScriptModal share this one). docker-compose is a sh like
 * the others (it writes the compose file and the host keys, then starts its own project). PowerShell: the file name
 * carries the install id (two tunnels set up from one folder, even from two Telepy servers, never overwrite each other), and a failed download stops
 * there (never running a file an earlier one left). Bypass is for this powershell process only; the default Restricted
 * policy would refuse the downloaded script.
 */
export function oneTimeCommand(method: ConnectMethod, url: string, name: string): string {
    // 檔名只放小寫字母和數字（安裝代號或通道 id）。/ Only lower-case letters and digits go into the file name.
    const id = /^[a-z0-9]{1,32}$/.test(name) ? name : "tunnel";
    if (method === "powershell") {
        const file = `telepy-tunnel-${id}.ps1`;
        // 連不到伺服器是只結束那一句的錯誤（-ErrorAction Stop 不管用）：catch 再丟出去，整段才會停。指令裡沒有 $，貼進
        // PowerShell 時外層不會先展開它。/ An unreachable server is an error that ends only its own statement
        // (-ErrorAction Stop does not change that): rethrown from catch, it ends the whole command. No $ in it, so a
        // PowerShell it is pasted into does not expand anything first.
        return `powershell -ExecutionPolicy Bypass -Command "try { Invoke-WebRequest -UseBasicParsing '${url}' -OutFile '${file}' -ErrorAction Stop } catch { throw }; & '.\\${file}'"`;
    }
    return `curl -fsSL '${url}' | bash`;
}

export const METHOD_LANGUAGE: Record<ConnectMethod, string> = {
    ssh: "bash",
    autossh: "bash",
    "autossh-service": "bash",
    "docker-run": "bash",
    "docker-compose": "yaml",
    powershell: "powershell",
};

export type LoginFailure = "auth" | "offline" | "other";

/**
 * `/api/sftp/shell` 的錯誤訊息是 anyhow 最外層 context：認證失敗是 "device auth"，
 * 連不到裝置是 "connect to 127.0.0.1:<port>" 或逾時。
 * The /api/sftp/shell error is anyhow's outer context: "device auth" when the key is refused,
 * "connect to 127.0.0.1:<port>" or a timeout when the tunnel is down.
 */
export function classifyLoginError(message: string): LoginFailure {
    const m = message.toLowerCase();
    if (m.includes("device auth")) return "auth";
    if (m.includes("connect to") || m.includes("timed out")) return "offline";
    return "other";
}
