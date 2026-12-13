# `telepy` 命令列與個人 API token

<p align="center"><a href="./cli.md">English</a> | <b>繁體中文</b> | <a href="./cli.ja.md">日本語</a></p>

`telepy` 就是終端機裡的 Telepy。它能列出你的通道、用 `ssh`、`scp`、`sftp` 直接連進裝置、在一台裝置或所有帶某個標籤的裝置上跑指令、複製檔案、查看與結束即時連線、播放終端機錄影，還能執行工具箱片段。為了跑一個 `uptime` 還得打開網頁，覺得太大費周章的人，用這個就對了。

腳本和 CI 用的是同一套指令，只是不走瀏覽器登入，而是帶一把**個人 API token**。

token 和 CLI 登入都在網頁的 **API** 頁面管理（側邊欄**整合 → API**），裡面有四個分頁：

- **CLI 登入**：每一台執行過 `telepy login` 的電腦。
- **你的 token**：建立、查看、撤銷 token。
- **token 能呼叫什麼**：每一個端點，附上可直接複製的 `curl` 與對應的 `telepy` 指令。
- **活動**：你的 token 和 CLI 登入做了哪些事。

## 安裝

最省事的做法是網頁上的**指令**頁（側邊欄**指令**）：清單最上面一組「**telepy CLI：安裝與說明**」會依你的瀏覽器挑出這台電腦的安裝指令、給你這台伺服器的登入指令，也列出所有指令。範例就在同一頁，直接填好你自己的通道、帳號、標籤、群組和片段；終端機裡的 `telepy examples` 是同一份。

手動安裝也不難。從 `v2.8.0` 起，每個 Telepy 發行版都附有這些平台的 CLI：

- macOS arm64 與 x86_64
- Linux x86_64 與 arm64（靜態連結、musl）
- Windows x86_64

每個平台的 CLI 都從該發行版的 tag 建置，回報的版本也一樣（`telepy --version`）。檔名不帶版本號，所以 `releases/latest/download/…` 永遠拿到最新版。

```sh
# macOS / Linux
TARGET=aarch64-apple-darwin   # x86_64-apple-darwin, x86_64-unknown-linux-musl, aarch64-unknown-linux-musl
curl -fsSL "https://github.com/NatLee/telepy/releases/latest/download/telepy-$TARGET.tar.gz" | tar xz telepy
sudo mkdir -p /usr/local/bin && sudo install -m 755 telepy /usr/local/bin/ && rm telepy
telepy --version
```

```powershell
# Windows：解壓縮到 %LOCALAPPDATA%\telepy，並把它加進 PATH（只會加一次）
$dir = "$env:LOCALAPPDATA\telepy"
Invoke-WebRequest https://github.com/NatLee/telepy/releases/latest/download/telepy-x86_64-pc-windows-msvc.zip -OutFile "$env:TEMP\telepy.zip"
Expand-Archive "$env:TEMP\telepy.zip" $dir -Force
$p = [Environment]::GetEnvironmentVariable("Path", "User")
if (($p -split ";") -notcontains $dir) { [Environment]::SetEnvironmentVariable("Path", "$p;$dir", "User") }
$env:Path += ";$dir"
telepy --version
```

要指定版本，就改用 `…/releases/download/v2.11.0/telepy-$TARGET.tar.gz`。

`ssh`、`scp`、`sftp` 另外需要 PATH 裡有系統的 OpenSSH 用戶端，`telepy doctor` 會幫你檢查。

### 確認下載的檔案

每個壓縮檔旁邊都有一個 `.sha256`，每個發行版也都有一份 `SHA256SUMS`：`curl -fsSL …/telepy-$TARGET.tar.gz.sha256 | sha256sum -c`（macOS 用 `shasum -a 256 -c`）。

這個執行檔沒有 Apple 或 Microsoft 的簽章。如果你是用瀏覽器而不是 `curl` 下載，macOS 要先執行 `xattr -d com.apple.quarantine telepy` 才肯讓它跑。

另外還有兩種方法，能證明發行檔真的出自 Telepy，兩種都不需要任何帳號：

- **建置來源證明**：發行版的每個檔案都由建置流程本身出具證明（GitHub artifact attestation）。`gh attestation verify telepy-$TARGET.tar.gz --repo NatLee/telepy` 會告訴你是哪個 commit、哪一次 workflow 執行產出了這些位元組。
- **簽過名的雜湊清單**：`SHA256SUMS` 用 Telepy 的發行金鑰簽名。那是一把 OpenSSH ed25519 金鑰，公鑰放在 [`src/backend-api/src/release_key.rs`](../src/backend-api/src/release_key.rs)。簽章檔是 `SHA256SUMS.sig`，採用 OpenSSH 的簽章格式，所以光靠 OpenSSH 就能驗證：

  ```sh
  echo "telepy-release $(sed -n 's/^ *"\(ssh-ed25519 [^"]*\)".*/\1/p' release_key.rs | head -1)" > allowed_signers
  ssh-keygen -Y verify -f allowed_signers -I telepy-release -n telepy-release -s SHA256SUMS.sig < SHA256SUMS
  sha256sum -c --ignore-missing SHA256SUMS
  ```

  也可以手動把那個檔案裡的公鑰貼進去：`allowed_signers` 只有一行，就是 `telepy-release <公鑰>`。

`telepy update` 會自己做這個檢查，Telepy 伺服器從發行版下載裝置端的輔助程式時也一樣。只要 `SHA256SUMS` 不見了、或不是 Telepy 發行金鑰簽的，兩者都會拒絕。用自己的金鑰重新簽名的鏡像站，可以設定 `TELEPY_RELEASE_KEYS`（一行或多行公鑰，用換行或 `;` 分隔）來取代內建的公鑰。

### 自己建置

需要 Rust 1.88 以上：

```sh
cargo install --locked --git https://github.com/NatLee/telepy telepy-cli
```

這樣建出來的版本會是 Cargo.toml 裡的 `0.1.0`。建置時設定 `TELEPY_VERSION`，就能標上別的版本。

### 更新

```sh
telepy update --check        # 有新版了嗎？
telepy update                # 下載新版，對照發行版簽過名的 SHA256SUMS 檢查後，換掉現在這個 telepy
telepy update --to v2.9.0    # 指定某個發行版（也能用來退回舊版）
```

`telepy update` 會做這幾件事：

1. 從發行版下載這個平台的壓縮檔。
2. `SHA256SUMS` 不是 Telepy 發行金鑰簽的，或壓縮檔的 SHA-256 對不上，就拒絕使用。
3. 把新的執行檔寫在舊檔旁邊、換上去，再執行它的 `--version`。在 macOS 和 Linux 上，舊檔先用連結留一份，新檔一次改名就蓋上去，所以那個路徑任何時候都有一個 telepy。
4. 如果失敗，就把舊檔放回去。

在終端機裡會有一條進度條，顯示下載到哪裡、速度多快、還要多久；視窗拉寬拉窄它會跟著排，幾秒沒收到資料也會直接說。換檔之前按 Ctrl+C，會停下來，什麼都不會動；換檔中按的話，它會先換完再停，不會讓你突然沒有 telepy 可用。管線和腳本拿到的還是原本那幾行。

它需要 telepy 所在資料夾的寫入權限（裝在 `/usr/local/bin` 就要用 `sudo telepy update`）。用 `cargo install` 或 Homebrew 裝的 telepy，就交給那些工具更新。在 Windows 上，執行中的檔案刪不掉，所以舊的 `.exe` 會先改名，下次執行時再清掉。

發行版建置也會自己留意有沒有新版：

- 每天最多一次，在背景進行，逾時兩秒；
- 只在 stderr 是終端機、而且沒有設定 `CI` 時才檢查；
- 有新版時，會在指令成功之後多印一行提醒。

設定 `TELEPY_NO_UPDATE_CHECK=1` 就能關掉。`TELEPY_RELEASES_URL` 可以讓檢查和 `telepy update` 都改用 `https://github.com/NatLee/telepy/releases` 的鏡像。最新的 tag 是從 `/latest` 的重新導向讀出來的，所以不受 GitHub API 的速率限制。

`telepy doctor` 會顯示版本，以及有沒有新版（只是警告，不算失敗）。自己建置的 telepy 不會主動檢查。

### 移除 telepy

```sh
telepy uninstall --dry-run   # 只看列表：哪些會拿掉、哪些留著
telepy uninstall             # 先列出來，問 ssh 設定要怎麼處理，再問「Remove …? [y/N]」
```

`telepy uninstall` 動手之前，會先列出 telepy 放在這台電腦上的每樣東西。ssh 主機一台一列，另外還有登入、設定資料夾、`~/.ssh/telepy` 裡的工作檔、Telepy VPN 服務、shell 設定檔裡的補全那一行，以及 telepy 自己。

ssh 設定有兩種處理方式可以選。**保留**是預設：主機都留著，伺服器區塊拿掉 `telepy _carrier` 那一跳、改成直接連 Telepy 的 SSH port，所以沒有 telepy 之後，`ssh <裝置>` 和 VS Code 照樣能用。**移除**（按 `r`，或加 `--purge`）會拿掉 `~/.ssh/telepy.conf`、`~/.ssh/telepy.d` 裡的檔、`~/.ssh/config` 裡的 Include 和 Telepy 區塊，以及 `~/.ssh/telepy_known_hosts`；你自己寫的設定都會留著。改到的檔案都會留 `.bak`。

用網頁登入的 CLI 授權，離開時會在伺服器上撤銷；用 API token 登入的話，token 要到 API 頁面自己撤銷，否則會一直有效。移除 VPN 服務、或刪掉放在 `/usr/local/bin` 的 telepy 都需要管理員權限，所以 sudo（或 Windows 的提示）可能會問你。VPN 服務拿不掉的話，telepy 也會留著，方便你再跑一次。用 Homebrew 或 `cargo install` 裝的 telepy，交給那些工具處理。加 `--yes` 就不問。

### Tab 補完

`telepy completions` 會告訴你該在 shell 的設定檔加哪一行。以 zsh 為例：

```sh
eval "$(telepy completions zsh)"     # 加在 ~/.zshrc
```

| Shell | 設定檔 | 要加的那一行 |
| --- | --- | --- |
| bash | `~/.bashrc`（macOS：`~/.bash_profile`） | `eval "$(telepy completions bash)"` |
| zsh | `~/.zshrc` | `eval "$(telepy completions zsh)"` |
| fish | `~/.config/fish/config.fish` | `telepy completions fish \| source` |
| PowerShell | `$PROFILE` | `telepy completions powershell \| Out-String \| Invoke-Expression` |
| elvish | `~/.config/elvish/rc.elv` | `eval (telepy completions elvish \| slurp)` |

除了指令和選項，Tab 也補得出你的通道名稱、帳號（打 `box@` 再按 Tab）、`--label`、`--group`、`telepy run` 的工具箱片段，以及 `cp` / `scp` 裝置那一邊（`box:`）。每按一次 Tab 都會問 telepy，它從設定目錄裡的小快取回答，最多每 30 秒向伺服器更新一次，而且最多只等兩秒。伺服器連不上時只會慢那一下，之後照樣用快取裡的名字。登出時快取會一起刪掉。Tab 補得出名字，但到底想重開哪一台，還是得你自己決定。

舊的 shell：bash 那一行在 macOS 內建的 bash 3.2 也能用（那裡的 `source <(…)` 什麼都不做，所以用 `eval`）。如果 `~/.zshrc` 沒有載入 zsh 的補完系統，zsh 那一行會幫你載入。純 `sh`、`dash` 和 BusyBox 的 `ash`（OpenWrt）沒有可程式化的補完，所以沒什麼可加的，Tab 照舊只補檔名。PowerShell 要 5.0 以上。

### 顏色

在終端機裡，telepy 會替幾樣東西上色：`ls` 和 `status` 的通道狀態（上線是綠色、降級是黃色、離線是淡色）、`doctor` 的 ✓ / ✗ / !、`exec` 同時跑好幾台時每台的前綴和結束碼、`api activity` 的 HTTP 狀態碼，還有 `--help`。只用 16 個基本色加上粗體和淡色，所以會跟著你終端機自己的配色走，老終端機也看得懂。裝置自己印出來的東西（`exec` 的輸出）原樣轉過去，不會被動到。

以下情況不上色：

- 輸出導到管線或檔案（`telepy ls | grep …` 拿到的是純文字）；
- 設了 `NO_COLOR`，或 `CLICOLOR=0`；
- `TERM` 是 `dumb`，或根本沒設（cron、某些服務）；
- Windows 主控台開不了 ANSI 模式（Windows 10 以前）：這時印的是純文字，不會是一堆控制碼。

`--color always`（或 `CLICOLOR_FORCE=1`）連管線也上色，例如搭配 `less -R`；`--color never` 只關掉這一次。指令上的選項優先於環境變數。

**網址可以直接點。** 在已知認得終端機超連結的終端機裡（VS Code、iTerm2、WezTerm、Ghostty、kitty、Alacritty、foot、Windows Terminal、Konsole、GNOME Terminal 等 VTE 終端機），telepy 印出來的網址都是連結：按住 Cmd 或 Ctrl 點一下就會打開；很長的網址被折成兩行時，兩段點下去都是完整的網址，網址在括號裡時，括號和後面的句點也不會被算進去。看到的文字跟以前一模一樣。其他終端機、以及在 tmux 或 screen 裡面，網址維持純文字，終端機自己認得出網址的話照樣能點。終端機 telepy 不認得但其實支援的話，設 `FORCE_HYPERLINK=1` 打開；`FORCE_HYPERLINK=0` 則關掉。跟顏色一樣，連結不會進到管線或檔案裡，`--color never` 時也沒有。

**兩種格式：一種給你看，一種給腳本讀。** 在終端機上，telepy 會把內容排成好讀的樣子：`doctor`、`status`、`whoami` 分成幾小組、標籤對齊成一欄，時間換成你這台電腦的時區並附上「多久以前」，指令做了什麼前面有 ✓ / ! / ✗，等伺服器回應時有轉圈。句子照視窗的寬度折行（最寬 100 格），句子裡的指令整條留在同一行，複製下來不會斷。表格太寬時用 `…` 縮到視窗放得下。還是放不下的話，`api activity` 這種很長的清單會先不印比較次要的幾欄，並在表格底下說少了哪些；欄位還是太多的表格（80 格寬的視窗裡的 `api tokens`）就改成一筆一段，不讓終端機把一列折成兩行。`--help` 也跟著視窗的寬度，`telepy --help` 的指令清單照用途分組。輸出導到管線或檔案時，每個指令印的是穩定的格式：不分組、不折行、不切字、時間照伺服器給的、沒有轉圈。那就是腳本一直以來讀的格式，沒有改過。加 `--plain`（或設 `TELEPY_PLAIN=1`）在終端機上也用那種格式；指令有 `--json` 的話，要解析還是用它最好。

**名字沒辦法在你的終端機上動手腳。** 通道、標籤、區網主機、app 的名字都是別人取的，而終端機會照著控制字元做事：一段跳脫序列就能清掉畫面、改寫已經印出來的那一行、或改掉視窗標題。Telepy 送來的每一段文字，telepy 在印出或存下來之前都會先拿掉這些字元（以及會把文字倒過來或藏起來的不可見字元）；表格的一格永遠只有一行，所以名字做不出假的一列。有兩樣東西維持原樣：你用 `exec` 或 `run` 跑的指令的輸出（那是裝置自己的輸出，跟 `ssh` 一樣），以及裝置上的路徑。

## 登入

```sh
telepy login https://telepy.example.com                 # 瀏覽器登入：OAuth + PKCE，回呼到本機
telepy login https://telepy.example.com --scope "tunnels:read"            # 只要求比全部少的權限
telepy login https://telepy.example.com --no-browser    # 只印出登入網址，不自動開瀏覽器
telepy login https://telepy.example.com --token tpt_…   # 用個人 API token（API 頁面 → 你的 token）；--with-token 也可以
telepy whoami                                           # 你是誰、用哪個 token / app、scope、通道與到期日
telepy logout
```

瀏覽器登入會要求 CLI 用得到的全部權限（`tunnels:read ssh:exec ssh:files network:scan browser:use proxy:use`），要給哪些由你在同意頁上決定。比較舊的伺服器還不認得的會自動省略。每個 scope 能做什麼，請看 [Scope](#scope)。

核准之後，瀏覽器會停在 Telepy 的「已登入」頁面，列出 CLI 現在能做什麼，再附上幾個可以試試的指令。它的外觀跟著**網站設定 → 登入**裡核准頁面的設定走。較舊的 Telepy 伺服器沒有這個頁面，就改由 CLI 自己畫一個小頁面。

### CLI 登入不是 MCP app

瀏覽器登入和 MCP app 用的是同一套 OAuth 核准流程，所以核准頁面看起來似曾相識。不過 CLI 並不是 MCP app：

- 它列在 **API** 頁面的 **CLI 登入**分頁，每台電腦一筆，它的呼叫也算在 API 活動裡。它不會出現在 MCP app 之中。
- 要登出，就到那裡登出，或執行 `telepy logout`。
- 在同一台電腦上再執行一次 `telepy login`，會問你要不要取代之前的登入。
- 每個人最多保留 10 筆 CLI 登入，第 11 筆會把最久沒用的那筆登出。
- 瀏覽器登入受 **MCP app** 功能控制，管理員可以把它關掉（**管理 → 使用者與權限 → 功能權限**）。token 不受影響，照樣能用。

### 登入資料存在哪

CLI 會存下一組 access token 與 refresh token：

- **macOS**：存在鑰匙圈，經 Apple 自己的 `security` 工具存取。鑰匙圈信任的是那支工具而不是 telepy，所以每次 `telepy update` 之後不會再跳出視窗要你的 Mac 密碼（舊版存的登入搬過來時，最多再問一次）。
- **Windows**：存在認證管理員。
- **Linux**，以及設定了 `TELEPY_NO_KEYRING=1`、或鑰匙圈出問題的環境：存在設定目錄裡的 `credentials.json`，權限 0600。設定目錄是 `TELEPY_CONFIG_DIR`，沒設的話就是 `$XDG_CONFIG_HOME/telepy` 或 `~/.config/telepy`（Windows 為 `%APPDATA%\telepy`）。

`telepy logout` 會忘掉登入資料；如果是瀏覽器登入，還會在伺服器上撤銷它。token 則要等你到 API 頁面撤銷才會失效。

在 CI 裡什麼都不用存，請看[在 CI 裡](#在-ci-裡)。

### 你的密碼與兩步驟登入

```sh
telepy password                                    # 改你的 Telepy 密碼
telepy mfa                                         # 看設定了什麼：驗證器 App、passkey、還剩幾組復原碼
telepy mfa totp add --save-codes telepy-codes.txt  # 設定驗證器 App，QR code 直接畫在終端機裡
telepy mfa totp remove                             # 關掉它（換手機：先 remove 再 add）
telepy mfa recovery-codes                          # 換一組新的復原碼
telepy mfa passkey add                             # 新增 passkey，在瀏覽器裡完成
```

這幾個指令會邊做邊問，所以需要終端機。密碼打的時候不會顯示；代碼會，因為每組只能用一次：打錯了一眼就看得出來，旁邊有人偷看也撿不到便宜。祕密不會出現在指令列上，也不從管線讀，所以沒辦法寫進腳本裡跑。

- **`telepy password`** 會問目前的密碼，新密碼問兩次，送出前先照網頁的同一套規則檢查（至少 8 個字元、不能是帳號名稱、不能跟目前的一樣）。改完會登出你帳號在每個瀏覽器上的登入，連這台電腦的也算在內：CLI 不是瀏覽器，沒有「目前這個瀏覽器」可以留下。加 `--keep-sign-ins` 就全部保留。不管哪一種，這個 telepy、你其他的 CLI 登入和 API token 都照常能用。
- **沒有密碼的帳號**（只用 Google、單一登入或 passkey 登入）要在網頁設定第一個密碼：剛登入之後到**偏好設定 → 安全性**。帳號已經有兩步驟登入的話，`telepy password` 也能在你輸入代碼之後幫你設。
- **第一個驗證器要你的密碼**：帳號還沒有任何第二因素時，`telepy mfa totp add` 會問你的 Telepy 密碼。這樣從你筆電上被複製走的登入，就沒辦法自己綁一個驗證器，再拿它通過每一次「確認是你」。有了第二因素以後，之後的變更（`totp remove`、`recovery-codes`、再加一個）改問驗證器 App 的代碼或一組復原碼。
- **QR code** 不管終端機是什麼配色，都畫成白底黑碼，深色、淺色主題下手機都掃得到。底下也會印出設定金鑰（四個字一組）和 `otpauth://` 連結，方便手動輸入。終端機比 QR code 窄，或加了 `--no-qr`，就不畫。
- **復原碼**只顯示一次：設定第一個第二因素時，以及你要一組新的時候。加 `--save-codes <檔案>` 會另外寫進一個新檔案：在 macOS 和 Linux 上只有你讀得到（權限 0600）；Windows 上的檔案權限跟著所在的資料夾，請放在自己的資料夾裡。已經存在的檔案，telepy 絕不覆寫。帳號原本就有第二因素時，加上驗證器 App 不會產生新的復原碼，telepy 會告訴你沒有寫檔。
- **passkey 要經過瀏覽器**：passkey 是你的瀏覽器或手機跟 Telepy 自己的頁面一起做出來的（WebAuthn），終端機插不上手。`telepy mfa passkey add` 會在瀏覽器打開**偏好設定 → 安全性**，印出連結並畫成 QR code，讓手機也能新增自己的 passkey，接著最多等 10 分鐘，新的 passkey 一出現就告訴你它叫什麼。重新命名和移除 passkey 也在那裡。

### 管理員：在終端機裡管理帳號

```sh
telepy admin users                                     # 所有帳號：是不是管理員、兩步驟登入、上次登入、在等什麼
telepy admin users ls --pending                        # 等待核准的註冊申請
telepy admin users create alice --email alice@example.com --role ops --group sre
telepy admin users create bob --email bob@example.com --google
telepy admin users create carol --temporary-password
telepy admin users reset-password dave                 # 一次性的重設連結
telepy admin users reset-password dave --temporary     # 改成臨時密碼
telepy admin users approve erin --role ops
telepy admin users decline frank --reason "Not on the team"
```

這就是網頁**使用者**頁上給管理員的帳號操作，搬到終端機裡。它們要你自己電腦上 `telepy login` 的瀏覽器登入：API token（`TELEPY_TOKEN`、`--token`）、通道 token 或 MCP app 一律被拒絕，連列清單也一樣。而且每個變更都要一組驗證器 App 的代碼或一組復原碼，每一次都要，就算一分鐘前才輸入過。道理很簡單：從你筆電上被複製走的登入只是一個登入，不是你的手機。有這兩條規則，它就沒辦法自己建立帳號，也發不出重設連結。所以還沒有兩步驟登入的管理員要先打開它（`telepy mfa totp add`）。驗證器的代碼只能用一次，同一個半分鐘裡做兩個變更就要兩組代碼：等下一組。代碼是在提示後輸入的，從不放在指令列上，所以這些指令需要終端機。

- **角色和群組直接打名稱**：`--role` 和 `--group` 收的是**使用者與權限**裡看到的名稱（整個名稱、不分大小寫；要多個就重複這個旗標）。對不到任何一個、或同時對到好幾個的名稱，會在建立任何東西之前就被拒絕，你輸入的代碼也不會被用掉。
- **連結還是臨時密碼**：新帳號預設拿到一條一次性的設定連結（`--expires 1h|24h|3d|7d`，沒指定就是 3 天）。`reset-password` 發的是同一種連結：密碼由對方自己選，兩步驟登入保留，對方所有瀏覽器的登入都會登出（加 `--keep-sign-ins` 就保留）。連結會印出來，也畫成 QR code。Telepy 不寄信，郵差就是你：請私下傳給對方，因為打開連結的人就能決定密碼。
- **臨時密碼**（`create --temporary-password`、`reset-password --temporary`）是在你電腦上產生的 16 個字元，沒有 0 和 O 這類容易看錯的字，只顯示一次。對方下次登入時要換掉它，而且它只能用 7 天：telepy 會印出最後一天，過了之後對方需要另一組，或一條重設連結。臨時密碼的重設還會移除對方的兩步驟登入、登出所有地方，因為它是給什麼都弄丟的人用的；之後對方要重新設定兩步驟登入。
- **Google**：`create --google --email <地址>` 建立的帳號，會在對方第一次用 email 完全相同、而且驗證過的 Google 帳號登入時連起來。伺服器要先設定好 Google 登入。
- **註冊申請**：`ls --pending` 列出誰申請、用什麼方式、留言和來源。`approve` 讓對方進來（`--role`、`--group`、`--admin` 跟 `create` 一樣）。`decline --reason` 讓帳號維持停用，7 天後刪除；對方用正確密碼登入時會看到理由。
- **這裡沒有的**：停用帳號、把現有帳號設成管理員、重設別人的兩步驟登入、角色與權限。這些仍在網頁上做。

### 認識 Tapi

在終端機裡，`telepy login` 和一次全部通過的 `telepy doctor` 會在結果旁邊顯示 Tapi，也就是 Telepy 的小幽靈。旁邊的文字會依終端機寬度換行；終端機窄一點時，文字會移到 Tapi 下方，非常窄時就乾脆不畫 Tapi。

輸出導到管線時不會出現 Tapi，`NO_COLOR` 會讓它不上色。怕見鬼的話，設定 `TELEPY_NO_MASCOT=1` 就再也不會看到它。

## 日常指令

![CLI 怎麼連到你的裝置](images/zh-TW/cli-flow.png)

目標就是一條通道，也可以加上裝置帳號：`box` 用這條通道的預設帳號，`box@pi` 用 `pi`（寫成 `pi@box` 也行）。`telepy <指令> --help` 會列出該指令的所有選項，最後附上它的範例；`telepy examples` 依主題（`telepy examples forward`）或依指令（`telepy examples lan wake`）列出範例。

### 找出你的通道

```sh
telepy ls                                  # NAME  HEALTH  LATENCY  ACCOUNTS  LABELS  GROUP  SEEN
telepy ls --label env=prod --online --json
telepy ls --group "Lab"
telepy status box                          # 健康狀態、對外 IP 與內網位址、上線時間、裝置資訊與警告
```

### SSH、scp 與 sftp

```sh
telepy ssh box                             # 用這條通道的預設帳號
telepy ssh box@pi -- uname -a              # <通道>@<帳號>（寫成 pi@box 也行）
telepy ssh box -N -L 8080:localhost:80     # 轉發一個連接埠、不開 shell（見「連接埠轉發」）
telepy ssh box -i ~/.ssh/id_work           # 兩段連線都用指定的金鑰
telepy ssh box --ssh-opt "-o ServerAliveInterval=30"   # 其他任何 ssh 選項（可重複；scp / sftp 也適用）
telepy scp ./build.tar.gz box@pi:/tmp/
telepy scp -r box@pi:/var/log/app ./logs
telepy sftp box@pi
telepy rsync -avz --progress ./site box@pi:~/site   # rsync 的選項照常寫；telepy 自己的（--identity、--ssh-opt、--via）放前面
```

這些指令執行的是你系統上的 OpenSSH，用**你的個人 SSH 金鑰**登入，經過 Telepy 的閘道和通道連到裝置。走的路就是網頁上 **SSH 設定**對話框幫你設好的那一條。

`telepy rsync` 把同一個 ssh 當成 `-e` 交給你系統上的 rsync，所以裝置上也要裝 rsync。rsync 自己的 `-i`（`--itemize-changes`）照舊，所以這裡的金鑰選項寫成 `--identity`；你自己給的 `-e` 會被拒絕，因為那樣就繞過 Telepy 了。

每次執行都會在 `~/.ssh/telepy/` 寫入兩個檔案（可以用 `TELEPY_SSH_DIR` 換資料夾）：

- `<alias>.conf`：產生出來的設定檔，裡面的 ProxyCommand 指回這個檔案本身；
- `known_hosts-<server>`：釘選好的 Telepy 閘道主機金鑰。

接著用 `-F` 啟動 OpenSSH。你自己的 `~/.ssh/config` 完全不會被碰到。

### 你的 SSH 金鑰

`ssh`、`scp`、`sftp`、`forward` 需要一把 Telepy 認得、而且裝置那個帳號也收的個人 SSH 金鑰。啟動 OpenSSH 之前，telepy 會先問 Telepy：這台電腦送出的金鑰（預設的金鑰檔、`-i`、ssh-agent 裡的）在每一關會怎樣。被擋的話，它會說是哪一關、怎麼修，不會只丟給你一句 OpenSSH 的 `Permission denied (publickey)`，再附贈一句 `Connection closed by UNKNOWN port 65535`。在終端機裡，它還會問你要不要當場修好：

- **Telepy 不認得你的金鑰**：打開網頁的金鑰頁並先填好這把金鑰，你在網頁上確認，telepy 等它出現。這台電腦還沒有金鑰的話，會先用 `ssh-keygen` 做一把。
- **金鑰不在裝置上**：telepy 把它放上這台裝置的金鑰清單，只放到這個帳號，然後等 Telepy 裝好。
- **這條通道要求 step-up**：打開通道頁請你確認身分，telepy 等你確認。

同樣的檢查和修法也可以單獨使用：

```sh
telepy keys                                # 你在 Telepy 的金鑰，以及這台電腦有哪幾把
telepy keys add                            # 加入這台電腦的金鑰（在瀏覽器裡確認）
telepy keys add ~/.ssh/id_work.pub --device box@pi   # 指定一把，順便放上 box 的 pi 帳號
telepy keys check box@pi                   # 一關一關看：ssh 會被哪裡擋下
telepy keys check box@pi --yes             # ……並把你的金鑰放上 box 的 pi 帳號清單
```

```text
✓ this computer    offers 1 key(s): ~/.ssh/id_ed25519
✓ Telepy           knows your key "laptop"
✓ box              online
✗ pi@box           your key isn't in authorized_keys
```

**為什麼加金鑰要走瀏覽器**：金鑰在加它的那個登入結束後還是有效，所以 token 和 CLI 登入可以讀你的金鑰、把你已經加過的放上裝置，但不能新增。新增留在網頁上按一下，旁邊就是 telepy 印出來的指紋可以對照。把金鑰放上裝置需要 `ssh:exec` 這個 scope，瀏覽器登入預設就有：能以那個帳號執行指令的人，本來就能自己把金鑰加進去。

沒有終端機時，telepy 只會說明。確定會被拒絕的情況，它在 OpenSSH 之前就停下；不能確定的情況（金鑰是手動加到裝置上的、讀不到的金鑰檔）照樣連線。`--no-check` 或 `TELEPY_NO_KEY_CHECK=1` 可以跳過檢查，例如 Telepy 看不到的硬體金鑰。

### 網頁連接埠還是 SSH 連接埠

`telepy ssh`、`scp`、`sftp`、`rsync`、`forward`、`vpn`，以及 `telepy config install` 寫的區塊，都先走 Telepy 的 **SSH 連接埠**，連不上才改走**網頁連接埠**。沒有東西要選，也沒有問題要回答：在家就是一般的 ssh，到了只放行 HTTPS 的網路，同一條 SSH 就包進 WebSocket（`/ws/gateway/`）走。那一段的 ProxyCommand 就是 `telepy` 自己，不需要 python3。

不管走哪邊，裡面的 SSH 都一樣：你的金鑰、釘選的主機金鑰、裝置自己的 sshd。改走網頁連接埠時，stderr 會留一行說明原因。接下來 30 分鐘會先試網頁連接埠，不必每次都等 SSH 連接埠逾時（大約 6 秒），之後再輪回 SSH 連接埠先試。已經走在網頁連接埠上的連線，不會因為 SSH 連接埠恢復就被切斷，編輯器存檔存到一半不會斷線。

`telepy doctor` 會列出裝的是哪一種，以及現在實際走哪個連接埠：

```text
✓ telepy ssh      on its SSH port, and through its web port when that
                  doesn't answer (carried by telepy)
✓ ssh config      on its SSH port, and through its web port when that
                  doesn't answer (carried by telepy) (~/.ssh/telepy.conf)
✓ right now       the SSH port telepy.example.com:24242 (the web port only
                  when it doesn't answer)
```

走網頁連接埠時，SSH 那一段每 30 秒送一次 keepalive，所以前面的代理（CDN、負載平衡器）不會把閒置的連線切掉。

走網頁連接埠時（還有對 HTTP 代理送 CONNECT 時），`telepy` 帶的是一般桌面 Chrome 的 User-Agent，只看這個標頭的代理會把它當瀏覽器放行。要換成別的字串，就設 `TELEPY_USER_AGENT`；`%20` 這類寫法會先解開。TLS 握手仍是 `telepy` 自己的，會比對指紋的服務還是看得出來。

想固定只走一個連接埠（你知道哪個網路只通哪一個，或想刻意試另一個）：

```sh
telepy ssh box --via ssh                   # 只走 Telepy 的 SSH 連接埠
telepy ssh box --via web                   # 只走網頁連接埠
```

`TELEPY_SSH_VIA` 對每個指令都有一樣的效果。指定了一個連接埠，連不上時 telepy 就說明原因並結束，不會去試另一個。走 SSH 連接埠時，Telepy 記到的可能是擋在前面那層的位址（OrbStack 或 Docker 的連接埠轉發、NAT），不是你的；想讓登入紀錄記到你真正的位址，就用 `--via web`。

舊版在改走 SSH 連接埠之前會先問你（`--fallback`、`telepy config fallback`）。這個問題已經拿掉了：旗標還收，但不做任何事；舊版寫的區塊照樣能用，也不會再問。

### 你的 `~/.ssh/config`

想把裝置放進你自己的 ssh 設定：

```sh
telepy config install box nas              # 這兩台；放在 ~/.ssh/telepy.d/，整個檔由 telepy 產生
telepy config install --all                # 你能用的每一條通道，之後新增的也會由 config update 補上
telepy config update                       # 讓檔案跟上 Telepy：新增、改名、刪除的通道，變動的帳號與金鑰
telepy config update --check               # 只回報；有東西要改時結束碼是 1（登入腳本、排程）
telepy config remove nas                   # 拿掉一台；之後 update 也不會放回來
telepy config install --all --file ~/.ssh/config   # 只寫進一個檔，跟以前一樣（update 不管它）
```

你登入的每台伺服器在 `~/.ssh/telepy.d/` 裡都有自己的檔，`~/.ssh/config` 最上面則加一行 `Include telepy.d/*.conf`，只加一次。ssh 採用第一個讀到的值，所以你寫在後面的 `Host *` 預設值，蓋不過 Telepy 的主機金鑰釘選和 keepalive。檔案開頭幾行記著這是誰的、裝了什麼，telepy 每次都整份重寫，所以改了名的通道就是換個名字，刪掉的就不見了。主機只在三件事都成立時才會被拿掉：這個檔是你在這台伺服器上裝的、沒人改過、你的登入沒有限定通道。有限定的話，telepy 分不出通道是被刪了還是你看不到，所以乾脆不替你管這個檔。手動改過會被發現、原樣留著（在終端機裡會問要不要換掉，你的版本會留一份備份）；自己的設定請寫在 `~/.ssh/config`。主機金鑰存在 `~/.ssh/telepy_known_hosts`，ssh 第一次連線時記下的金鑰也會留著。改動或刪掉的每個檔都會先備份到 telepy 設定資料夾裡的 `backups`（`~/.config/telepy/backups`），放在那裡是因為任何 `Include` 都讀不到它。`telepy doctor` 會告訴你這個檔是不是落後 Telepy 的通道清單。

網頁的 SSH 設定對話框或舊版 telepy 裝的主機在 `~/.ssh/telepy.conf`。`install` 或 `update` 在那裡找到這台伺服器的主機時會問你：換成新檔、全部刪掉，或是留著。留著的那些名字不會再寫進新檔，因為 ssh 會把兩個同名的主機一行一行拼在一起，結果誰都不像。沒有終端機就什麼都不問、什麼都不搬；腳本裡加 `--take-over` 就會換掉。和網頁對話框一樣，它不會去動屬於另一台 Telepy 伺服器的同名裝置。想讓兩邊並存，就在 SSH 設定對話框的「這台電腦上有好幾台 Telepy？」設一個名稱前綴。

`config tidy` 則是幫你簡化現有的設定檔：

```sh
telepy config tidy                         # 簡化 ~/.ssh/config：列出改了什麼與 diff，問過才寫入，並留下 config.bak
telepy config tidy --check                 # 只回報；還能更精簡或有值得一看的行，就以 1 結束（給 dotfiles 的 CI 用）
```

它不需要登入，也絕不會把檔案傳到任何地方。規則和網頁上的 **SSH config 編輯器**一樣（同一套引擎，靠共用的測試案例確保一致）：

- 好幾台主機共用的行只寫一次，放在它們後面的 `Host a b c` 區塊裡。自己設了不同值的主機會保留自己的值。
- `Host web1` 底下的 `HostName web1.example.com` 會變成 `HostName %h.example.com`。
- ssh 永遠讀不到的重複行會被刪掉。

改完之後，檔案裡的每個名稱都會重新解析一次，結果必須和之前一模一樣。不會有東西被搬過 `Match` 或 `Include`，Telepy 自己的區塊也會保留標記。它還會列出永遠不會生效的行，以及 ssh 不認得的選項。

`--wildcards` 允許在檔案裡沒有其他名稱會對到時改寫成 `Host web-*`。`--yes` 不問直接寫入（一樣會先備份）。`--file <path>` 用來簡化別的檔案。

### VS Code 與 VSCodium

在編輯器裡做遠端開發，底下就是一般的 ssh。VS Code 的 **Remote - SSH** 和 VSCodium 的 **Open Remote - SSH**（在 Open VSX 上）都會讀 `~/.ssh/config`、列出裡面每個 `Host`，所以跑過 `config install` 之後，裝置就已經在清單裡了。選一台，編輯器會像對待任何一台機器一樣，在裝置上裝好它的 server；中間隔著 Telepy 這件事，它完全不必知道。

```sh
telepy config install --all                # 先走 SSH 連接埠，連不上才走網頁連接埠（不需要 python3）
telepy config install --all --via web      # 只走網頁連接埠
telepy config install --all --via ssh      # 只走 SSH 連接埠
```

預設很適合在不同網路之間跑來跑去的筆電：在家就跟一般 ssh 一樣走 SSH 連接埠，到了只放行 HTTPS 的網路就不問、直接改走網頁連接埠，並在編輯器的 log 留一行說明原因。編輯器從來不必回答任何問題，這點很重要，因為它根本沒有終端機可以讓你回答。

連 Telepy 的那個區塊執行的是 `telepy _carrier`，跟 `telepy ssh` 用同一個載體。PATH 上找得到的就是這個 telepy 時，只寫 `telepy` 這個名字，同一份設定檔就能在好幾台電腦上共用。通道有增減時，`telepy config update` 會把整個檔更新到最新，連 Telepy 的那個區塊也一起。

裝置那邊要跑得動編輯器的 server：glibc 的 Linux（x64、arm64、armhf）、macOS 或 Windows。OpenWrt 這類 musl 系統的路由器通常不行，不過 `telepy ssh` 和網頁終端機在那裡照樣能用。裝置連不到外網時，可以讓電腦先下載 server 再傳過去（VS Code 的 `remote.SSH.localServerDownload`）。

### 執行指令

```sh
telepy exec box -- systemctl is-active nginx
telepy exec --label env=prod -- uptime     # 每條帶這個標籤的通道，平行執行，每行加上「名稱 | 」前綴
telepy exec --group Lab -u root --timeout 300 -- apt-get -y upgrade   # 你的某個通道群組、指定一個帳號、逾時 ≤ 600 秒
telepy exec box nas --json -- df -h /
telepy exec box --wait-approval -- sudo reboot   # 指令規則把它攔下等核准時，繼續等下去
```

`exec` 會透過 Telepy 替每條通道開一個短暫的連線、執行指令、再把它關掉（`POST /api/ai/sessions`，接著 `POST /api/ai/sessions/{id}/exec`）。這些連線和 MCP agent 的待遇一樣：同樣的清理機制、指令規則與稽核。沒有指定的話，逾時是 60 秒。每個人同時能開的這種連線有上限（網站設定的 **AI Sessions per User**，預設 3），所以目標比上限多時，多出來的會排隊等：指令還是每一台都會跑，只是一次幾台。你其他程式開著的連線（MCP agent、另一個 `exec`）也算在內；名額被它們佔滿時，這些目標會失敗，訊息裡會寫出上限。

這些指令會出現在 **AI 活動**頁面，顯示的是 token 的名稱；如果是瀏覽器登入，則顯示 CLI 的 app 名稱。

### 複製檔案

```sh
telepy cp box@pi:/var/log/syslog ./syslog
telepy cp ./config.yml box@pi:/etc/app/
telepy cp box/admin@nas:/srv/backup/db.tgz .   # 裝置後面的機器
```

`cp` 透過 Telepy 的 API 走 SFTP 複製，需要 `ssh:files` scope。要碰裝置後面的機器，就在斜線後面寫它：`<tunnel>[@account]/[login@]<host>:<path>`，主機用 `lan ls` 列出的標籤、位址或 id 都可以。由裝置的 sshd 開出這一跳，Telepy 用自己的金鑰登入那台；要改用密碼就設定 `TELEPY_LAN_PASSWORD`（只用這一次，不會存起來）。兩台機器都不用裝任何東西。`scp` 則是 OpenSSH 的做法，需要你的個人 SSH 金鑰。

裝置那一邊寫的是資料夾，或是指向資料夾的連結（Mac 上的 `/tmp` 就是）時，檔案會用原本的檔名放進去。

下載直接寫進磁碟（裝置上的資料夾會變成一個 zip）。上傳每 8 MiB 送一段，所以就算 Telepy 前面的代理限制了請求大小（Cloudflare 是 100 MB），大檔案也傳得過去，哪一段斷了就重送那一段。

### 連線、錄影與片段

```sh
telepy sessions                            # 你的通道上的即時連線
telepy sessions end 42
telepy recordings ls --tunnel box
telepy recordings play 17 --speed 2        # 照錄影的節奏播放，停頓最長 2 秒（--idle-limit 0 保留每一段停頓）
telepy snippets ls --tunnel box
telepy run "restart service" box --var svc=nginx   # -y 跳過「先確認」的確認
```

結束一條連線不等於撤銷權限：對方還是可以重新連上。

### 區網主機

```sh
telepy lan ls box                          # Telepy 知道的、在這台裝置背後的區網主機
telepy lan map box                         # 把裝置的網段畫成位址地圖（# 主機、G 閘道、D 裝置、x 沒看到、. 空著）
telepy lan add box 192.168.1.20 --label nas --user pi --port 22
telepy lan rm box nas                      # 用 id、位址或標籤指定
telepy lan scan box                        # 掃描它的網路（network:scan），等完成，列出並多 WHAT、NOTE 兩欄
telepy lan show box 192.168.1.20           # 每個 port 看到什麼：網頁標題、伺服器、憑證、banner
telepy lan check box 192.168.1.20          # 現在只再探那一台（network:scan）
telepy lan schedule box --every 6h         # 裝置在線時用你的身分定時重掃（1h、6h、12h、1d、1w；off 停掉）
telepy lan watch box 192.168.1.20          # 掃描發現它不見、回來或 port 變了就告訴你
telepy lan wake box 192.168.1.20           # 從裝置送網路喚醒封包（ssh:exec；需要掃描讀到的 MAC）
telepy lan os box 192.168.1.20             # 它跑什麼系統：ping 的 TTL、SSH 問候、SMB 名稱，裝置能的話再加 nmap -O（network:scan）
telepy lan edit box nas --labels rack-2,prod --note "top shelf"   # 標籤與備註（tunnels:manage）
```

列出與 `show` 只需要 `tunnels:read`；`scan` 需要 `network:scan`。新增和移除需要 `tunnels:manage`，而這個 scope 只有 API token 拿得到。

掃描預設會對每個開著的網頁 port 送一個 `GET /`（HTTPS 的還會看它的憑證），才分得出路由器、NAS 還是 Proxmox；那些機器的紀錄裡會看到一筆從裝置來的普通瀏覽器請求（桌面版 Chrome；管理員可以在網站設定 → 裝置與網路換成別的 User-Agent）。其他 port 只聽、不送。`--no-identify` 就不送那個 GET。

掃描也會列出裝置本機在聽的服務（一列，位址是 `localhost`：只回應裝置自己 localhost 的服務也從那裡打得開，沒先說話的 port 一樣只送一個 `GET /`）、標出裝置的預設閘道，並跟前一次掃描比較。`lan scan` 最後一行會像 `Since the previous scan: 1 new (192.168.1.40); 1 not seen (192.168.1.33); ports changed on 1 (192.168.1.20 +443 -80).`，表格的 NOTE 欄寫 `this device`、`gateway`、`new`、`+443 -80` 或 `not seen`。只比這次掃過的網段裡的機器，port 也只比這次有探的，所以 `--ports` 給得比較少，不會算成「關了」。`lan ls` 開頭會寫上次掃描的時間、網段與閘道。

**定時重掃**（`lan schedule`，或網頁掃描視窗裡的「定時重掃」）用設定的人的身分、在裝置在線時跑同一個掃描；那個人失去 owner / ADMIN 時會自己停掉。整個網段的掃描之後，清單裡沒有的位址會告訴 owner 與 ADMIN 被分享者（一個網路的第一次掃描不算）。**注意**一台主機（`lan watch`，網頁上的鈴鐺）後，掃描或 `lan check` 發現它不見、回來，或 port 開了、關了就會告訴你。兩種都有站內通知、桌面通知、推播與 webhook 事件 `lan.new_hosts` / `lan.watched_host`，照你的通知偏好。只掃一個位址時（像 `lan check`）每個 port 都會試，不只最小的那個。

**喚醒機器**：網路喚醒封包只在裝置自己的網路裡傳得到，所以 `lan wake`（或網頁主機面板的「喚醒」）由裝置送出：依序試 `wakeonlan`、`etherwake` / `ether-wake`（也用 `sudo -n` 試）與 `python3`，Windows 裝置用 PowerShell，廣播到那台主機的網段，UDP 9。那台機器要開啟 Wake-on-LAN，Telepy 也要知道它的 MAC 位址（機器開著時掃描一次，會從裝置的鄰居表讀到）。看得到這條通道、而且在那裡有能用帳號的人都能喚醒它的機器；每次喚醒都記在通道的日誌裡。**標籤與備註**（`lan edit`，或主機面板的「細節」分頁）由你自己寫，掃描不會動，網頁的搜尋也找得到（`label:rack-2`，或備註裡的任何一個字）。

### 連接埠轉發

```sh
telepy forward box 192.168.1.20:8080 --open   # 區網的網頁：把 port 轉到 localhost，再打開你的瀏覽器
telepy forward box@pi nas --open              # 用 `telepy lan ls` 裡的標籤指定主機；用它第一個網頁 port
telepy forward box localhost:3000 -l 13000    # 裝置自己的 3000 port，開在 localhost:13000
telepy ssh box -N -L 8080:localhost:80 -L 15432:localhost:5432   # 一次轉好幾個
telepy ssh box -N -D 1080                     # SOCKS 代理：每個網址都照裝置看到的連
telepy ssh box -N -R 9000:localhost:3000      # 反方向：裝置的 localhost:9000 連到你的 3000
```

| 你想要 | 用 | 連線方向 |
| --- | --- | --- |
| 裝置或它後面那台機器的一個連接埠 | `telepy forward` | 你的電腦 → 裝置 → 主機 |
| 好幾個連接埠，或同時要一個 shell | `telepy ssh -L`（`-N` = 不開 shell） | 你的電腦 → 裝置 → 主機 |
| 每個網址都照裝置看到的連 | `telepy ssh -D`，再設定瀏覽器的 SOCKS 代理 | 你的電腦 → 裝置 → 任何地方 |
| 讓裝置呼叫你電腦上的東西 | `telepy ssh -R` | 裝置 → 你的電腦 |

`-L`、`-R`、`-D` 的寫法跟 ssh 一樣，Telepy 只負責經通道的那段路。用 `-L`、`-D` 和 `forward` 時，連到目標主機的是裝置，所以只有裝置需要連得到它。`-R` 預設只開在裝置的 localhost，除非它的 sshd 允許更多（`GatewayPorts`）。`telepy examples forward` 在終端機印出這些範例，網頁的「指令速查」會用你自己的連接埠組好指令。

`forward` 寫好跟 `telepy ssh` 一樣的 ssh config，經裝置跑 `ssh -N -L 127.0.0.1:<本機>:<主機>:<port>`，等本機 port 接得通就印出網址，然後一直轉到按 Ctrl+C。本機 port 用同一個號碼（1024 以下加 10000），被佔用就往後找空的；`--local` 可以自己指定。它只聽 127.0.0.1，只有這台電腦能用。需要 `tunnels:read` 與你的個人 SSH 金鑰，跟 `telepy ssh` 一樣。在網頁上，網路拓撲頁則是用 Telepy 的遠端瀏覽器開同樣的網頁。

### 整個網段（VPN）

```sh
telepy vpn box 192.168.1.0/24                          # 那個網段上的每台機器，直接用它自己的位址連
telepy vpn box                                         # Telepy 知道的裝置網段（跟你自己重疊的會略過）
telepy vpn box 192.168.1.0/24 --dns-domain corp.lan    # corp.lan 底下的名稱也通，由裝置去找
telepy vpn box 192.168.1.0/24 --dns-domain corp.lan --dns-server 192.168.1.1   # …或改問那個網路的 DNS 伺服器
telepy vpn box 192.168.1.0/24 --no-carrier             # 只帶 TCP 與 DNS，裝置上什麼都不跑
telepy vpn box --all                                   # 全部流量都經過裝置：網站看到的是它的位址
telepy vpn box --all --check --probe 192.168.1.20:22   # 先試試看，不需要管理員權限
```

`telepy vpn` 讓這台電腦連得到裝置後面的網段，直到按 Ctrl+C：`ssh`、瀏覽器、資料庫工具，任何走 TCP 的程式連 `192.168.1.20` 都像人在那個網路上一樣。它會在這台電腦加一張網路卡和路由，所以需要管理員權限；第一次執行會問你要怎麼給（細節見下面的 **管理員權限**）。

**它不打擾裝置。** 裝置上什麼都不裝、不複製、不執行：沒有 shell、沒有腳本、也沒有 Python。每條連線都是裝置的 sshd 本來就會為 `ssh -L`、`ssh -D` 做的 TCP 轉送，所以只要 sshd 允許 TCP 轉送就能用（路由器上的 Dropbear 也行），裝置的紀錄裡也只會看到一次帶轉送的 SSH 登入。跟它很像的 sshuttle 會在裝置上跑一小段 Python 程式。`telepy vpn` 只會在裝置本來就有 Telepy carrier 時啟動它（見下面），而且只在 VPN 開著時跑；加 `--no-carrier` 連這個也不跑。

| | 會發生什麼事 |
| --- | --- |
| 這台電腦 | 一張網路卡（`utun` / `tun`；Windows 上是名叫 `telepy` 的 Wintun 網路卡），每個網段一條路由；用 `--dns-domain` 時再加上 `/etc/resolver/<網域>`（macOS）、這張網卡的 systemd-resolved 設定（Linux）或一條名稱解析原則規則（Windows）。按 Ctrl+C 全部收掉。如果 `telepy vpn` 是被強制結束（或電腦斷電），網路卡和它的路由會自己消失，其他留下的東西由下一次 `telepy vpn` 收掉。 |
| 中間 | 一條經過 Telepy 的 SSH 連線（127.0.0.1 上的 `ssh -D`）。斷了的話 `telepy vpn` 會隔 1、2、4… 最多 30 秒重連，這段期間網路卡會留著。如果是在 Telepy 的**即時連線**頁被結束的（你自己按的，或管理這條通道的人按的），它就不重連：說出是誰結束的、把 VPN 收掉，並以 5 結束。權限沒有被收回，同一行指令就能再開。如果連線是因為你的權限被拿掉而收掉的，它以 4 結束，再開也會被拒絕。 |
| 裝置上 | 它的 sshd 用你登入的帳號開出每條連線；裝置有 carrier 時還有它的 `vpn-agent`（加 `--no-carrier` 就沒有），只在 VPN 開著時跑 |
| 名稱（`--dns-domain`） | 這台電腦用 198.18.128.0/17 裡的替身位址回答這個網域底下的名稱；連到替身位址的連線會用名稱交給裝置，由裝置的 sshd 照裝置自己的方式查（`/etc/hosts`、它的 DNS 伺服器…） |
| 名稱（`--dns-server`） | 這個網域底下的名稱改問那台 DNS 伺服器，經裝置走 TCP：拿到真正的答案（各種紀錄都有），裝置是 Mac 也行 |
| 連線 | VPN 先從裝置連，連上了才讓你程式的連線接通，所以連到沒開的埠會馬上「連線被拒」，不會看起來像開著 |

**管理員權限。** 加網路卡和路由需要管理員權限，第一次執行 `telepy vpn` 時會問你要怎麼取得。*每次問*：sudo 問你的密碼（macOS、Linux），或 Windows 跳出「是否允許」的提示；什麼都不裝。*Touch ID*（macOS；這個帳號有登記指紋時才會列出並當成預設，所以沒有 Touch ID 鍵盤的 Mac mini 不會有）：sudo 改用你的指紋；telepy 會在 `/etc/pam.d/sudo_local` 加一行做了記號的設定，替整台 Mac 的 sudo 開啟 Touch ID，所以所有用 sudo 的地方都會改用指紋，不只 telepy。*Telepy VPN 服務*：安裝時問一次，之後不再問。`telepy config vpn-admin` 顯示目前用哪一種，也可以切換（`ask`、`touchid`、`password`、`service`），`telepy doctor` 也會列出來。用 root 或系統管理員的終端機執行時 `telepy vpn` 什麼都不問；`--check` 完全不需要這些。

**Telepy VPN 服務**（`telepy vpn-service install`、`remove`，不加任何字則顯示狀態）是一個常駐的小程式，替你建立網路卡：Windows 上是系統服務，macOS 上是 LaunchDaemon，Linux 上是 systemd 服務。它跟著電腦啟動，被砍掉時系統會把它再叫起來，所以不會第二次跟你要權限。它跑的是自己那份 telepy，放在只有管理員改得了的資料夾（`C:\Program Files\Telepy`、`/Library/PrivilegedHelperTools/telepy-vpn`、`/usr/local/lib/telepy-vpn`），只有安裝它的帳號能用，一次帶一個 VPN。它會跟著 `telepy update` 更新：發行檔交給服務，由它自己驗 Telepy 的簽章，而且只換成比較新的版本；落後的服務會在下一次 `telepy vpn` 時補上。`remove` 會刪掉服務、那個資料夾和你這個帳號的金鑰。

**在 Windows 上。** 網路卡由 `telepy.exe` 旁邊的 `wintun.dll` 建立：它是 WireGuard 專案的 Wintun 0.14.1，原封不動，用它自己的授權（發行 zip 裡的 `wintun-LICENSE.txt`），不是 Telepy 的一部分。檔案不在時（從比這版舊的版本 `telepy update` 上來），`telepy vpn` 會從同一個簽過的 Telepy 發行版拿，而且每次載入前都核對它的 SHA-256。路由用 `netsh` 加，按 Ctrl+C 或關掉視窗時跟著網路卡一起消失。一次只能開一個 VPN。

指令裡沒給網段時，`telepy vpn` 會用 Telepy 從裝置學到的網段，並略過這台電腦自己也在的網段（把自己的區網導走會斷線）；真的要導就自己指定。網段裡含有 Telepy 伺服器本身也沒關係：伺服器的位址會走原本的路，VPN 不會把自己的連線導進自己。預設只涵蓋裝置自己網卡所在的網段。雲端網路裡的裝置常常能經路由器連到別的子網：把那些也寫上，或用 `--all`。其他流量（包含網際網路）照舊從這台電腦出去，所以「查我的 IP」的網站看到的還是原本的位址；VPN 起來時 `telepy vpn` 會說這件事。

**全部流量都經過裝置（`--all`）。** 想「從裝置出去」的時候用：某個服務只放行裝置的位址，或是你要連的是裝置連得到的每個子網，而不只是它網卡所在的那一段。這時網站看到的是裝置的位址。

- 加兩條路由（`0.0.0.0/1` 與 `128.0.0.0/1`）指向 VPN。預設路由完全不動，所以就算當掉，這台電腦也不會沒有預設路由；按 Ctrl+C 會全部還原。
- 到 Telepy 伺服器的連線走原本的路（每個位址一條主機路由，每 30 秒重查一次），因為 VPN 自己的連線就是連到它。
- 這台電腦直接接著的網段照舊走本機：印表機和路由器都還在。
- 執行期間 IPv6 會被拒絕。不這樣做的話，有 IPv6 的電腦連雙協定的網站時會繞過 VPN，用自己的位址出去。程式會立刻改用 IPv4。
- **連進這台電腦的人照樣收得到回覆。** 這台電腦同時在服務別人時，回覆本來會被導進 VPN，對方永遠收不到。Telepy 伺服器本機就是這種電腦：每台裝置的通道都是連進來的連線，連這個 VPN 自己走的那條也是。所以每個連到這台電腦「在聽的埠」的位址，都會得到一條照原路回去的主機路由：VPN 啟動時已經連著的先加，之後新來的出現時再加（新來的第一次連線會多等大約一秒）。那條路由還在的期間，這台電腦自己連到那個位址的連線也不走 VPN。對方最後一條連線關閉十分鐘後，路由就拿掉。
- DNS 伺服器在你自己區網裡時，名稱仍由它查。公開的 DNS 伺服器（`1.1.1.1`）跟其他流量一樣經過裝置。
- 在你路由器後面、屬於你自己網路的 DNS 伺服器（例如公司內部、私有位址的那一台），裝置是連不到的。`telepy vpn` 在第一次查詢時會發現（大約要六秒），說明一句，之後那台伺服器就留在原本的路上，不經過 VPN。
- 其他原因讓裝置問不到的 DNS 伺服器（裝置的網路擋掉了，或那台伺服器不接 TCP 的查詢），改由裝置自己查：程式看到的是 198.18.128.0/17 裡的替身位址，跟 `--dns-domain` 一樣，連線時才把名稱交給裝置。會說明一句，而且每五分鐘再試一次那台伺服器。這需要裝置的 sshd 收得下名稱，所以沒有 carrier 的 Mac 裝置不行。

**兩邊是同一個網段。** 裝置那邊是 192.168.1.0/24、你這邊也是的話，整段導過去會切斷你自己的網路。`telepy vpn` 會略過這一段，改成把 Telepy 知道的那幾台主機一台一台導過去（來自 `telepy lan scan` 或 `telepy lan add`），並跳過在你這邊是自己電腦、閘道或 DNS 伺服器的位址。其他主機自己指定：`telepy vpn box 192.168.1.50`。

**先試試看（`--check`）。** `telepy vpn box --check` 什麼都不啟動，也不需要管理員權限。它會列出要導哪些流量、略過哪些與原因、哪些走原本的路，然後真的開 SSH 連線，經裝置去連幾台主機：掃描看過有開埠的，加上你用 `--probe 主機:埠` 指定的。這一步通了，VPN 就會通；不通的話，會寫出哪一台失敗、怎麼失敗。

**不用 SSH 金鑰（`--over proxy`）。** VPN 也可以改走 Telepy 的裝置代理，不用你自己的 SSH 連線：`telepy vpn box --over proxy`。每條連線經網頁的埠送到 Telepy，再由裝置的 sshd 照常開出去，所以裝置那邊什麼都沒變。它需要 `proxy:use`（而且裝置代理要開著），不需要 SSH 金鑰；通道 token 不用加這個參數，一律走這條路。`--dns-domain` 底下的名稱由 Telepy 用裝置自己的方式查，所以 Mac 裝置不加 `--dns-server` 也行。裝置的 carrier 需要 SSH 那條路，所以這裡不用它。Telepy 會把它記成通道上的一段代理，並套用站台的同時連線上限（站台設定 → **裝置代理** →「**每個憑證經每條通道的連線數**」，預設 128）。`--check` 一樣適用。

TCP 會轉送，DNS 也會：問裝置後面任何一台 DNS 伺服器的查詢（UDP 53 埠）會改走 TCP 送過去，DNS 伺服器本來就都接受 TCP。沒有裝置的 carrier 時，ping 和其他 UDP 不會過去，因為 SSH 只帶 TCP；它們會馬上收到「被過濾」，不會乾等到逾時，`telepy vpn` 第一次遇到也會說明。`--dns-domain` 以外的名稱留在本機。裝置是 Mac 而且沒有 carrier 時，`--dns-domain` 要搭配 `--dns-server`：Apple 的 sshd 被要求連一個名稱時會把整條 SSH 連線斷掉，所以請用那個網路的 DNS 伺服器、位址（`telepy lan ls box` 會列出來），或這台電腦的 `/etc/hosts`。閒置的連線只要兩端還留著就不會被切（SSH 放著一小時也沒事）。存取規則跟 `telepy ssh` 一樣：要有 `tunnels:read`、你的個人 SSH 金鑰，以及你在這台裝置上可以用的帳號，裝置的 sshd 也要允許 TCP 轉送（不允許時 `telepy vpn` 會告訴你）。執行期間，Telepy 會在這條通道上把你顯示成一個 SSH 連線。

**連線怎麼結束、同時能有幾條**：程式關掉的連線，裝置那頭也會馬上關掉。只關一半（送完資料、等對方回覆）也會照樣傳過去，所以這類程式收得到回覆。一頭講完之後，另一頭最多可以安靜兩分鐘，超過 VPN 就把這條連線收掉，Linux 的 NAT 路由器也是這個規則；兩頭都還開著的連線沒有這個時限。每條連線在這台電腦的 `ssh` 裡也要佔一個位置。macOS 與 Linux 上，`telepy vpn` 會替自己和 ssh 調高可以開啟的檔案數，夠放幾千條。Windows 的 ssh 最多只能開 256 個檔案，而且改不了，所以 VPN 同時大約帶 230 條連線：超過時新的連線會立刻被拒絕（會說明一次），其他連線一關掉就又連得上。用 `--over proxy` 時中間沒有 ssh，上限是裝置代理自己的（預設 128 條，網站設定可以改）。遠端一直不關的連線，ssh 自己會留到對方關為止。這種連線把 ssh 佔滿、而且連續 30 秒都沒空出來的話，`telepy vpn` 會把 ssh 重開：當下經 VPN 開著的連線會斷，程式會自己重連。裝置的 SSH 伺服器也有它自己的上限；滿的是它的時候，會另外說一句。裝置上的 carrier 是 v2.38.0 或更新的，連線就完全不經過 ssh 的轉送，上面這些 ssh 的上限都不適用：見下一段。

**裝置的 carrier：ping、UDP，以及走在同一條連線裡的 TCP。** 用「自動」或「網頁 port」方式加進來的裝置（以及用內建 SSH client 的裝置），登入帳號的 `~/.ssh` 裡本來就有 Telepy 的 carrier。裝置有 carrier 時，`telepy vpn` 會在 VPN 開著的期間啟動它的 `vpn-agent`，用同一條 SSH 連線裡的另一個工作階段（Windows 的 OpenSSH 不能共用連線，那裡會多開一條）；它只透過這條連線的輸入輸出工作，不寫任何檔案、不需要 root，連線一結束（按 Ctrl+C、連線斷了、`telepy` 被強制結束）它就跟著結束。加 `--no-carrier` 就不用它。多出來的能力：

- **ping**：只要那個帳號不用 root 就能 ping（Linux 看 `net.ipv4.ping_group_range`，macOS 一律可以）；
- **各種 UDP**（NTP、SNMP、syslog、走 UDP 的區網 DNS…），從裝置的位址送出；
- **`--dns-domain` 的名稱由裝置查**，裝置是 Mac 也行。
- **TCP 連線也走在同一條連線裡**（裝置上的 carrier 要是 v2.38.0 或更新的）。每條連線不再各佔你電腦上 `ssh` 的一個位置，也不佔裝置 SSH 伺服器的，所以兩邊的上限都不算（Windows 上 ssh 的 256 個檔案也是）。VPN 一放掉某條連線，裝置那頭就馬上關，就算遠端一直不關也一樣。連不上的連線會說原因：被拒絕、裝置到不了那裡，或沒有回應。用上這個功能時，`telepy vpn` 會說「TCP connections … go through it」；carrier 比較舊的話，TCP 照舊走 ssh 的轉送。裝置的 sshd 限制了轉送（關掉 `AllowTcpForwarding`，或設了 `PermitOpen`）時，TCP 會留在 sshd 的轉送上，讓那些規則照樣算數，並說明一句；`telepy vpn` 啟動時會請裝置連一個沒人用的 port 來判斷。

這不會替裝置安裝任何東西：裝置上沒有 carrier，或是舊版的 carrier，`telepy vpn` 會說明，然後照常只帶 TCP 與 DNS。裝置的服務重新設定一次（通道頁的「裝置連到 Telepy」分頁）就會換上新版 carrier。在這台電腦上，引擎經 127.0.0.1 的一個本機 port 接到那條連線，這個 port 只認一組一次性的通行碼，存在只有你讀得到的檔案裡。

### 裝置網路上的瀏覽器

```sh
telepy browse ports box                        # 裝置自己開了什麼：port 和對應的網址
ID=$(telepy browse box http://192.168.1.1/)   # 在裝置的網路上開一個瀏覽器（browser:use），印出它的 id
telepy browse text "$ID" --selector main
telepy browse shot "$ID" -o router.png
telepy browse click "$ID" --text "Status"
telepy browse type "$ID" "#q" "uptime" --enter
telepy browse go "$ID" http://192.168.1.1/logs
telepy browse ls
telepy browse close "$ID"
```

`browse` 操作的是一個**腳本化瀏覽器**：真正的 Chromium，瀏覽起來就像坐在裝置前面。它看得到裝置的區網、裝置的 localhost 和裝置的公網 IP，所以打得開路由器的管理頁面、內網的儀表板，或只允許那個 IP、那個地區的網站。

- 一次一個動作，每個動作最多 30 秒。
- 每個瀏覽器都是完整的 Chromium，會算進你個人的連線數上限（網站設定裡的「每位使用者的 AI 工作階段數」）。它適合腳本化的檢查、截圖和小規模的抓取；拿來大量爬網站的話，伺服器會先哭給你看。
- 瀏覽器閒置時會自己關掉。
- 每個動作都記在 AI 活動紀錄裡。輸入的文字只記長度，除非加上 `--show`。
- 要求先確認身分（step-up）的通道會拒絕它。

### 網頁上的指令頁

上面這些在網頁的**指令**頁也都有，而且已經填好你自己的通道和帳號，複製下來就能跑。全部在同一頁：左邊的清單一個功能一列（埠轉發、VPN、檔案、多台裝置…），右邊一次只顯示一件事。每一項都能用 telepy CLI 跑；系統內建的 ssh 也做得到的，右邊有個綠色的 `ssh` 標記（任務會連旗標一起標，例如 `ssh -L`）。上面的「用什麼跑」選了 ssh 的方式時，只有 telepy 做得到的那幾項會變淡，改標 `>_` 圖示。

![指令頁：左邊是功能清單，右邊是一個範例——指令、每一段是什麼、跑出來長什麼樣](images/zh-TW/sheet-topic.png)

- **填空任務**（埠轉發、VPN（全部流量或一個網段）、跳到另一台機器、複製檔案）排在各自功能的最前面：把空格填一填，指令就跟著變。滑鼠移到指令的任一段，就會說明那一段在做什麼，它用到的空格也會亮起來；反過來，正在改的那一格也會點亮指令裡對應的那一段。指令底下是「跑起來長這樣」，用的是你填的數字。成功時不會印任何東西的指令（`ssh -N`）會直接講明。

![指令頁的一個任務：指令一段一段解說，以及跑起來的樣子](images/zh-TW/sheet-task.png)

- **範例**就是 CLI 自己的那一份，一個範例一張卡片。最上面是指令，每一段有自己顏色的底線，下面一行用幾個字說每一段是什麼；接著是跑出來的樣子。輸出是實際跑出來的，裡面的名稱是示意的。沒有東西可印的指令（在裝置上開 shell、要到瀏覽器裡完成的登入、要先取得管理員權限的 VPN）會說明接下來會發生什麼。
- **搜尋**（`/`）會找遍每個任務和範例，中文、English、日本語都可以。
- **telepy CLI：安裝與說明**是清單最上面一組，CLI 本身的說明也在這一頁：安裝與登入（三步，附這台電腦的安裝指令）、所有指令、疑難排解。你的帳號還沒有從 telepy 登入過的時候，需要 telepy 的卡片上方會提醒你，並附一顆按鈕直接打開安裝步驟。舊的 CLI 頁連結會轉到這裡。
- **telepy 還是 ssh？** 把功能重疊的工具放在一起比：連到埠與網路的 `forward`、`ssh`、`proxy`、`vpn`，搬檔案的 `cp`、`scp`、`rsync`、`sftp`，執行指令的 `ssh`、`exec`、`run`。看得出每個做得到什麼、需要什麼、誰包含誰。

![連到埠與網路：forward、ssh、proxy、vpn 各自做得到的事](images/zh-TW/sheet-tools.png)

同一份範例輸出在終端機也看得到：`telepy examples everyday --output`。

## 指令速查

每個指令也都接受 `--server <url>` 和 `--token tpt_…`（或 `TELEPY_URL`、`TELEPY_TOKEN`），用來指定這一次要用哪台伺服器、哪個憑證；顏色則用 `--color auto|always|never` 選。

<details>
<summary>所有指令、用途與需要的 scope</summary>

| 指令 | 用途 | Scope |
| --- | --- | --- |
| `telepy login <url>` | 用瀏覽器登入；`--token` / `--with-token` 改用 token 登入，`--scope` 與 `--no-browser` 見上方 | — |
| `telepy logout` | 忘掉登入資料；瀏覽器登入還會在伺服器上撤銷 | — |
| `telepy whoami` | 你是誰、用哪個 token 或 app、scope、通道與到期日 | — |
| `telepy password` | 改你的 Telepy 密碼；除非加 `--keep-sign-ins`，帳號在每個瀏覽器上的登入都會登出 | — |
| `telepy mfa` | 兩步驟登入：看設定了什麼（`--json`）；`totp add`（`--no-qr`、`--save-codes`）、`totp remove`、`recovery-codes`（`--save-codes`）、`passkey add`（在瀏覽器裡） | — |
| `telepy admin users` | 管理員用：所有帳號（`--pending`：等待核准的申請，`--json`）；`create <名稱>`（`--email`、`--admin`、`--role`、`--group`、`--google`、`--temporary-password`、`--expires`）、`reset-password <名稱>`（`--temporary`、`--keep-sign-ins`）、`approve <名稱>`、`decline <名稱>`（`--reason`）。只限 `telepy login`，每個變更都要代碼 | — |
| `telepy ls` | 列出通道與健康狀態、延遲、帳號、標籤和群組；`--label`、`--group`、`--online`、`--json` | `tunnels:read` |
| `telepy status <tunnel>` | 單一通道：健康狀態、對外 IP 與內網位址、上線時間、裝置資訊與警告 | `tunnels:read` |
| `telepy ssh <target>` | SSH 進裝置；`-N`、`-L`、`-R`、`-D`、`-i`、`--ssh-opt`、`--via`，`--` 後面接指令 | `tunnels:read` + 你的 SSH 金鑰 |
| `telepy scp [-r] <from>… <to>` | 用 scp 複製；遠端寫成 `<tunnel>[@account]:<path>` | `tunnels:read` + 你的 SSH 金鑰 |
| `telepy sftp <target>` | 對裝置開 sftp | `tunnels:read` + 你的 SSH 金鑰 |
| `telepy rsync [rsync 選項…] <from>… <to>` | 用同一個 ssh 跑 rsync 同步；`--identity`、`--ssh-opt`、`--via` 放在 rsync 的選項前面 | `tunnels:read` + 你的 SSH 金鑰 |
| `telepy forward <target> <host>[:port]` | 把裝置後面的一個 port 開到這台電腦（`ssh -L`）；`--open`、`--local`、`--https` | `tunnels:read` + 你的 SSH 金鑰 |
| `telepy vpn-service [status\|install\|remove]` | 選用的服務，裝了之後 `telepy vpn` 啟動時不必每次取得管理員權限；`status`（預設）顯示目前裝了什麼、用哪一種 | 不需要 |
| `telepy config vpn-admin [ask\|touchid\|password\|service]` | 顯示或選擇這台電腦上 `telepy vpn` 怎麼取得管理員權限（`ask` = 下次執行時再問；`touchid` 只有 macOS） | 不需要 |
| `telepy vpn <target> [<network>…]` | 直到按 Ctrl+C 前，連得到裝置後面的整個網段（TCP 與 DNS，`--dns-domain` 底下的名稱，可用 `--dns-server` 指定 DNS；裝置有 carrier 時 ping 和 UDP 也通）；加 `--no-carrier` 時裝置上不跑任何東西；斷了會自己重連；需要管理員權限，照你選的方式取得 | `tunnels:read` + 你的 SSH 金鑰 |
| `telepy config install` | 把裝置放進 `~/.ssh/telepy.d/` 裡專屬的檔，由 `~/.ssh/config` 最上面引進來；指定通道（`box@root` 只裝一個帳號）或 `--all`、`--print`、`--file`，`--via ssh` 或 `--via web` 只走一個連接埠，`--take-over` | `tunnels:read` |
| `telepy config update` | 讓那個檔跟上 Telepy；`--check`、`--json`、`--take-over` | `tunnels:read` |
| `telepy config remove` | 把通道從那個檔拿掉；`--all` 刪掉整個檔 | — |
| `telepy config tidy` | 簡化 ssh 設定檔；`--check`、`--wildcards`、`--yes`、`--file`；不需要登入 | — |
| `telepy exec <targets> -- <command>` | 在一台或多台裝置上執行指令；`--label`、`--group`、`-u`、`--timeout`（預設 60，最多 600）、`--wait-approval`、`--json` | `ssh:exec` |
| `telepy cp <from> <to>` | 經 SFTP 在裝置（或它後面的機器：`<tunnel>/[login@]<host>:<path>`）與本機之間複製檔案 | `ssh:files` |
| `telepy sessions` | 你的通道上的即時連線；筆電的 ssh 由 `VIA` 欄說明它從 Telepy 的哪個連接埠進來 | `tunnels:read` |
| `telepy sessions end <id>` | 結束一條即時連線 | `tunnels:manage` |
| `telepy recordings ls` | 列出錄影，新的在前；`--tunnel` | `ssh:exec` |
| `telepy recordings play <id>` | 在這個終端機播放；`--speed`（預設 1）、`--idle-limit`（預設 2 秒） | `ssh:exec` |
| `telepy snippets ls` | 你的片段、全站的片段，加上 `--tunnel` 時再加該通道的 | `ssh:exec` |
| `telepy run <snippet> <target>` | 執行工具箱片段；`--var name=value`、`-y`、`--timeout` | `ssh:exec` |
| `telepy lan ls <tunnel>` | Telepy 知道的、在裝置背後的區網主機 | `tunnels:read` |
| `telepy lan map <tunnel>` | 把掃過的網段畫成每個 /24 一張 16 × 16 的地圖：主機、閘道、裝置自己、這次沒看到的、空著的位址（網頁的 IP 地圖） | `tunnels:read` |
| `telepy lan add <tunnel> <address>` | 手動新增主機；`--label`、`--user`、`--port` | `tunnels:manage` |
| `telepy lan scan <tunnel>` | 掃描裝置的網路並列出找到的，附上每台是什麼、跟前一次比變了什麼；`--subnet`、`--ports`、`--no-identify`、`--account`、`--json` | `network:scan` |
| `telepy lan show <tunnel> <host>` | 一台主機是什麼、每個 port 看到什麼 | `tunnels:read` |
| `telepy lan check <tunnel> <host>` | 現在再探一台：它開過的 port 加上預設的，只探這個位址；`--ports`、`--json` | `network:scan` |
| `telepy lan schedule <tunnel>` | 看或設定定時重掃；`--every 1h\|6h\|12h\|1d\|1w\|off`、`--subnet`、`--ports`、`--no-identify`、`--account` | 看要 `tunnels:read`，設定要 `network:scan` |
| `telepy lan watch <tunnel> <host>` | 掃描發現它不見、回來或 port 變了就告訴你；`--off` | `tunnels:manage` |
| `telepy lan wake <tunnel> <host>` | 從裝置送網路喚醒封包（用它上面的 wakeonlan、etherwake 或 python3）；`--account` | `ssh:exec` |
| `telepy lan os <tunnel> <host>` | 一台主機跑什麼系統，只在你要求時做：裝置 ping 它、讀它的 SSH 問候、問它 SMB 的 Windows 組建號（不登入），裝置上有 nmap 而且是 root 時也跑 `nmap -O`；印出猜測與每條線索；`--smb-port`、`--account`、`--json` | `network:scan` |
| `telepy lan edit <tunnel> <host>` | 改名稱、登入帳號、SSH port、標籤（`--labels a,b`）或備註（`--note`）；給空值就清掉 | `tunnels:manage` |
| `telepy lan rm <tunnel> <host>` | 用 id、位址或標籤移除主機 | `tunnels:manage` |
| `telepy browse <target> [url]` | 開一個腳本化瀏覽器並印出它的 id（等同 `browse open`） | `browser:use` |
| `telepy browse ls` / `go` / `text` / `shot` / `click` / `type` / `close` | 列出這個登入開著的瀏覽器，或用 id 操作其中一個 | `browser:use` |
| `telepy api tokens` | 你的 token 與呼叫摘要 | — |
| `telepy api activity` | 你的 token 與 CLI 登入發出的呼叫（見[呼叫紀錄](#呼叫紀錄)） | — |
| `telepy keys` | 你在 Telepy 的 SSH 金鑰，以及這台電腦有哪幾把；`--json` | — |
| `telepy keys add [file]` | 加入這台電腦的金鑰：打開已填好的金鑰頁，在網頁上確認；`--name`、`--device <target>` | — |
| `telepy keys check <target>` | 一關一關檢查 `telepy ssh` 進不進得去；`--yes` 把你的金鑰放上裝置那個帳號的清單，`--json` | `tunnels:read`（`--yes`：`ssh:exec`） |
| `telepy doctor` | 檢查伺服器、登入、scope、到期日、本機的 ssh 工具與版本 | — |
| `telepy update` | 更新 telepy；`--check`、`--to <version>` | — |
| `telepy uninstall` | 列出 telepy 放在這台電腦上的東西之後移除；`--dry-run`、`--yes`、`--purge`（連 ssh 主機一起） | — |
| `telepy completions [shell]` | 印出 bash、zsh、fish、powershell 或 elvish 的 Tab 補完腳本；不給 shell 就告訴你該加哪一行、加在哪 | — |
| `telepy examples [topic\|command]` | 依主題（`forward`、`network`…）或依指令（`lan wake`）列出範例；不給就列出主題。加 `--output` 連每個範例印出來的樣子一起列。不用登入 | — |

</details>

### 結束碼

- 對單一目標執行的 `exec` 和 `run`，會以遠端指令的結束碼結束。逾時並被終止時是 124，Telepy 拒絕或無法執行時是 255。
- 有多個目標時，只要其中一個失敗，`exec` 就以 1 結束。
- `ssh`、`scp`、`sftp` 以 OpenSSH 的結束碼結束；金鑰檢查在 OpenSSH 之前就擋下時是 1（會印出原因）。
- Telepy 不接受這個登入（HTTP 401：token 過期、被撤銷或打錯）時以 3 結束，讓 CI 分得出「該換 token」。
- Telepy 接受了但不准這個請求（HTTP 403：少了 scope、功能或權限）時以 4 結束。
- `vpn` 按 Ctrl+C 結束是 0；有人在即時連線頁按了結束（你自己按的也算）是 **5**；連線因為權限被拿掉或功能被關掉而收掉是 4。5 不拿來表示別的事，所以顧著 VPN 的程式分得出「被要求停下來」和「故障」：systemd 單元用 `Restart=on-failure` 時加上 `RestartPreventExitStatus=4 5`，shell 迴圈遇到它們就停。只有確定是它自己那一條才算數：「結束」跟它的連線斷掉發生在同一刻，而且被結束的那條連線活的時間跟它的一樣長。其他情況都當成網路斷線，照舊重連。
- Telepy 的其他錯誤一律以 1 結束，並印出伺服器的訊息。

## Token 與 scope

### 四種存取方式，四把鑰匙

![四種進入方式：撤銷其中一條，其他照常](images/zh-TW/ways-in.gif)

```
 這個瀏覽器 ─────────────────── 網頁登入工作階段 ────────────────────────┐
                                                                         │
 腳本 / CI ──────────────────── API token（範圍 · 通道 · 到期日） ───────┤
                                                                         │
 你電腦上的 telepy ──────────── CLI 登入（OAuth，每台電腦一個） ─────────├──▶ Telepy ──── 經由通道的 SSH ───▶ 你的裝置
                                                                         │
 一個 MCP app ───────────────── OAuth 授權（你核准過這個 app） ──────────┘

 撤銷 API token：
 腳本 / CI ─────────────✂── （立即被拒絕；它開著的 exec 連線會關閉）
 這個瀏覽器、CLI 登入、MCP app ── 照常運作
```

即時版的圖在 API 頁面的**四種存取方式**按鈕後面。上面的「如果我…」開關會讓你看到：撤銷 token、登出某台電腦的 CLI、中斷一個 app、或登出網頁，都只會切斷自己那一條路。每個 token 也有自己的版本，在**你的 token → 怎麼運作**。

### token 能做與不能做的事

- **token 就是你本人**：你的通道、你在通道上能用的帳號、管理員替你設的功能開關、指令規則，全都照樣適用。它永遠不會拿到比你更多的權限。
- **它不能背著你管理帳號**：它不能登入網頁、不能再建立 token，也不能新增 passkey。它可以改你的密碼和兩步驟登入（`telepy password`、`telepy mfa`），但每一次都要在同一個請求裡附上網頁也會要的證明：目前的密碼、一組代碼，或設定第一個第二因素時的帳號密碼。它只能呼叫白名單上的 REST 路由，每條各需要一個 scope。**token 能呼叫什麼**分頁就是用同一份清單產生的（`GET /api/auth/tokens/routes`），所以不可能和伺服器說的不一樣。
- **它不能管理別人的帳號**：管理員的帳號指令（`telepy admin users`）拒絕所有 token，管理員自己的也一樣：只收 `telepy login` 的瀏覽器登入，而且每個變更都要代碼（[管理員：在終端機裡管理帳號](#管理員在終端機裡管理帳號)）。
- **它不能新增 SSH 金鑰**：它可以讀你的金鑰清單，也能把你已經加過的金鑰放上裝置（要 `ssh:exec`），但新增金鑰要在網頁上做：`telepy keys add` 會幫你打開。
- **需要 step-up 的通道會拒絕它**：要求你先確認身分的通道一律拒絕 token，和 MCP agent 一樣。
- **什麼時候到期由你選**：可以選天數、日期，或**不會到期**。不會到期的 token 會一直有效到有人撤銷為止，所以建立時要先確認這件事，清單上會一直標著，連續 90 天沒用過時 Telepy 會提醒你一次（不會替你撤銷）。管理員在站台設定裡有兩個相關設定：「個人 API token 可以不到期」（預設開啟；關掉後新的個人 token 一定要有到期日），以及「API token 效期（天）」（設了之後新的 token 都必須在這個天數內到期，不論前一個開關，都不能再選**不會到期**）。已經建立的 token 不受影響。撤銷則是立即生效。
- **管理員可以關掉它**：管理員可以對所有人、某個角色或單一個人關閉 **API token** 功能（**管理 → 使用者與權限 → 功能權限**），那個人的 token 就會失效。管理員替你關掉的其他功能（網頁終端機、檔案管理員……）一樣會拒絕你的 token，回應 403 `feature_disabled`。
- **帳號被停用時它會暫停**：管理員停用你的帳號時，你的 token 和 CLI 登入是暫停，不是撤銷。帳號停用期間一律被拒，重新啟用後就恢復可用。

### Scope

| Scope | 在哪裡發生 | 讓 token 可以 | CLI 指令 |
| --- | --- | --- | --- |
| `tunnels:read` | 只在 Telepy | 列出通道、狀態、上線時間、帳號、產生的 ssh 設定檔、即時連線 | `ls`、`status`、`ssh`、`scp`、`sftp`、`config install`、`config update`、`sessions`、`lan ls` |
| `ssh:exec` | 在裝置上開 shell | 開 exec 連線並執行指令（指令規則照樣適用）、讀取錄影與片段 | `exec`、`run`、`recordings`、`snippets` |
| `ssh:files` | 在裝置上走 SFTP | 所有 SFTP 操作 | `cp` |
| `network:scan` | 從裝置連到它的區網 | 區網掃描（MCP 的 `lan_scan`、掃描用的 REST 路由） | — |
| `browser:use` | 瀏覽器在 Telepy，經裝置上網 | 經由裝置使用腳本化瀏覽器：MCP 的瀏覽器工具與 `/api/browser/sessions*` | `browse` |
| `proxy:use` | 從裝置往外連，不開 shell | 從裝置開出去的連線，到它到得了的任何 `host:port`（`/ws/proxy/`、代理位址） | `proxy`、`vpn` |
| `tunnels:manage` | 只在 Telepy | 建立 / 修改 / 刪除 / 分享通道、標籤、區網主機、結束連線（僅限 token） | `sessions end`、`lan add` / `rm` |

除了 `tunnels:read` 和 `tunnels:manage`，其他都會用通道的某個帳號登入裝置，而會在裝置上開 shell 的只有 `ssh:exec`。網頁上每個授權的地方，名稱旁邊都標著它的代號。

`tunnels:read` 也涵蓋裝置背後的區網主機（`telepy lan ls`、`GET /api/reverse/lan/topology`）。

`ssh`、`scp`、`sftp` 只需要 `tunnels:read`。Telepy 把 ssh 設定檔交給你，接下來由你系統上的 OpenSSH 用你的個人 SSH 金鑰經過閘道登入。

### 通道 token

個人 token 就是你本人。拿它給建置伺服器或夜間排程用並不合適：它看得到你能用的每一條通道，而且你的帳號停用那天它也跟著失效。**通道 token** 改成屬於一條通道。（舊版叫它機器 token，API 的路徑也還是這樣寫：`…/machine-tokens`。）

在通道的頁面建立：**存取 → 通道 token → 新增通道 token**。只有通道的擁有者，以及對它有 Admin 權限的人可以建立。

- **一條通道**：它只看得到、也只連得到那一條。分享、群組、角色都跟它無關。
- **一個帳號**：建立時選定裝置上的帳號，之後不能用別的帳號登入。那個帳號如果後來從通道移除，這把 token 就完全登不進去。
- **一定看得到自己的通道**：每把通道 token 都有 `tunnels:read`，沒有它其他事都做不了。
- **不能管理**：它拿不到 `tunnels:manage`，不能換金鑰、分享、刪除，也不能再發 token。`browser:use`、`proxy:use` 可以勾，但它們會走出這台裝置，勾的時候對話框會提醒。勾了 `proxy:use` 還可以只准它連到一份目的地清單，見[讓裝置只通往一個服務](proxy.zh-TW.md#讓裝置只通往一個服務)。
- **不能掃網路**：掃描要通道的擁有者或 Admin，token 永遠不是，所以它拿不到 `network:scan`。有 `ssh:exec` 的話，它還是能在裝置上自己跑掃描工具，指令規則照樣適用。
- **不能接 MCP**：`/mcp` 不收通道 token。MCP app 要由一個人登入、透過 OAuth 核准（見 [mcp.zh-TW.md](mcp.zh-TW.md)）；無人值守的系統用 `telepy` 或 REST API。
- **不是誰的帳號**：建立它的人離職或被停用，它照樣能用。通道刪除時它會被撤銷；管得了通道的人隨時可以撤銷它。
- **需要 step-up 的通道不發**：沒有人坐在前面的系統沒有第二因素。
- **誰建的，只在一個時候有差**：擁有者建的，不受擁有者帳號影響。有 Admin 權限的分享對象建的，在那個人失去 Admin、離開分享或被停用時失效；拿掉 Admin 的人可以勾選要留下哪些，之後由擁有者負責。
- **到期**的規則和個人 token 一樣，另有自己的站台開關：「通道 token 可以不到期」（預設開啟）。
- **管理員**用「通道 token」這個功能權限決定誰能建立。對所有人關掉時，通道 token 全部停用。

外部系統用的是同一個 `telepy`：

```bash
export TELEPY_URL=https://telepy.example.com
export TELEPY_TOKEN=tpt_…
telepy whoami                      # tunnel token of <通道>、logs in as <帳號>
telepy exec -- uptime              # 可以省略通道名稱：它只看得到自己那一條
telepy cp ./release.tar.gz :/tmp/  # :路徑 = 它的通道
telepy vpn 10.0.5.0/24             # 要有 proxy:use
```

通道 token 只看得到自己的通道，所以 `exec`、`status`、`run`、`proxy`、`vpn` 都可以省略通道名稱，`cp` 用 `:路徑` 即可（只能用一條通道的人也一樣）。

`telepy ssh`、`scp`、`sftp`、`rsync`、`forward` 走的是 SSH，需要個人的 SSH 金鑰，而通道 token 沒有。這些指令會直接說明，並指到 `exec`、`cp`、`proxy`、`vpn`。`telepy vpn` 可以用：它會自動改走 Telepy 的裝置代理（見 VPN 一節的**不用 SSH 金鑰**），所以要給 token `proxy:use`。

通道 token 做的每件事都有紀錄：建立與撤銷在通道的日誌，每個請求在它那一列的**呼叫**，指令與檔案在 **AI 活動**。

要一次看全部，請開 **API** 頁：「**通道 token**」分頁列出你擁有或擔任 Admin 的每一條通道上的通道 token，「**活動**」分頁則把它們的呼叫和你自己的列在一起（在「**Token 或登入**」選一把，就只看它的呼叫）。

## 腳本、CI 與其他用戶端

### 在 CI 裡

先在 API 頁面建立一把 token（**你的 token → 新增 token**），勾選這個工作需要的 scope。然後設定兩個環境變數，就不必登入：

```sh
export TELEPY_URL=https://telepy.example.com
export TELEPY_TOKEN=tpt_…
telepy exec --label env=prod -- uptime
```

也可以在每個指令上改用 `--server` 和 `--token`。runner 上不會存任何東西；設了 `CI` 時，CLI 也不會去檢查更新。

token 放在檔案裡的話（例如 Docker 或 Kubernetes 的 secret），用 `--token-file /run/secrets/telepy` 或 `TELEPY_TOKEN_FILE` 讀進來，結尾有換行也沒關係。要存在某台機器上、又不想留在 shell 歷史裡，就從管線送進去：`telepy login https://telepy.example.com --with-token - < token.txt`。token 在七天內到期時，每次執行都會在 stderr 說一次（stdout 維持腳本要的格式），CI 紀錄會在它失效之前先提醒你。

### 用 curl

```sh
curl -H "Authorization: Bearer $TELEPY_TOKEN" https://telepy.example.com/api/reverse/server/dashboard
```

**token 能呼叫什麼**分頁替每個端點都準備了一段 `curl`，基底網址已經填好，機密則寫成 `$TELEPY_TOKEN`。先 export 一次就好：頁面不會再顯示真正的機密。路徑變數也是 shell 變數（`$TUNNEL_ID`、`$ID`、`$HOST_ID`）。

### 在 MCP 用戶端裡

```json
{ "mcpServers": { "telepy": { "url": "https://telepy.example.com/mcp", "headers": { "Authorization": "Bearer tpt_…" } } } }
```

在 `/mcp` 上，token 的用法和 OAuth app 的 token 一樣：同樣的工具、scope 與通道限制。前提是你的 **API token** 和 **MCP app** 兩個功能都是開著的。工具清單請看 [mcp.zh-TW.md](mcp.zh-TW.md)。

## 呼叫紀錄

用個人 API token 或 CLI 的瀏覽器登入發出的每一個 REST 請求都會記下來，讀取也算在內。用個人 token 發出的每一次 MCP 工具呼叫也會記；MCP app 的工具呼叫則本來就在 AI 活動紀錄裡。

被拒絕的請求一樣會記下：`token_route`、`token_scope`，以及碰到 token 清單之外的通道時回應的 `404`。

每一筆包含時間、誰、哪個 token 或 app、方法與**路由範本**（絕不含查詢字串）、通道、狀態、耗時和 IP。MCP 的筆數寫成 `MCP <tool>`，狀態是 200；工具回傳錯誤時是 400，並附上錯誤訊息的開頭。

### 在網頁上

- **API → 活動**依日期列出你自己的呼叫。可以依 token 或 CLI 登入篩選（兩者的**呼叫紀錄**按鈕都會跳到這裡），也能依狀態（OK / 4xx / 5xx）、方法篩選或直接搜尋。
- **你的 token** 會顯示每個 token 最近 24 小時與 7 天的呼叫數、錯誤數和總數。舊的紀錄過期之後，總數（`call_count`）仍會繼續累計。
- 管理員可以在管理區的**全站活動 → API 活動**看到所有人的呼叫，並依人篩選。「管理使用者」對話框裡也有連結。

腳本也能讀同一份清單：`GET /api/auth/tokens/calls?scope=mine|all&token_id=&grant_id=&user_id=&username=&status=&method=&limit=&before=`。

### 在終端機裡

```sh
telepy api tokens                          # 你的 token：scope、到期日、最後使用、24 小時 / 7 天的呼叫數、錯誤
telepy api activity                        # 你的 token 與 CLI 登入最近 50 筆呼叫
telepy api activity --api-token ci --status 4xx --since 2h
telepy api activity --method DELETE --limit 200 --json
telepy api activity --follow               # 像 tail -f：每 2 秒印出新的呼叫，Ctrl+C 停止
telepy api activity --all --user bob       # 管理員：所有人的，或某一個人的
```

`telepy api activity` 會由新到舊印出清單：以你本地時區顯示的時間、token 或 app、方法、路由、通道、狀態、耗時和 IP。可用的篩選：

- `--api-token <name|id|prefix>`：只看某個 token 的呼叫。全域的 `--token` 已經拿去當登入的覆寫選項了，所以這個篩選換了名字。
- `--status ok|4xx|5xx|error` 與 `--method GET…|MCP`。
- `--since 30m|2h|7d|<RFC 3339>`。
- `--limit N`：預設 50，最多 1000。更舊的頁面會用 `before` 往前抓。
- `--all` / `--user <name|id>`：管理員檢視。其他人會看到「Only admins can see other people's API activity」。
- `--follow`：先由舊到新印出最近的呼叫，之後每來一筆新的就印一筆（每 2 秒一次；加上 `--json` 則每行一個物件）。它自己輪詢紀錄的請求不會列進去，免得一直盯著自己看。

`telepy api tokens` 會列出你的 token，附上同樣的每個 token 摘要。token 和 CLI 的瀏覽器登入不需要額外的 scope，就能讀這兩個端點（`GET /api/auth/tokens`、`GET /api/auth/tokens/calls`）。建立和撤銷 token 仍然只能在網頁上做。

### 還會記下什麼、保留多久

- 用 token 做的寫入操作（分享、標籤、區網主機、結束連線……）也會在該通道的**日誌**留下一筆 `token_call`。
- 紀錄是在背景批次寫入的。佇列滿了就丟棄並計數，請求絕不會因此卡住。
- 每個呼叫各有自己的一列與時間，不會合併。紀錄保留 90 天，使用者被刪除時一併移除。
- 每把 token 或每個登入保留最近 20,000 筆（站台設定），所以很忙的那一把（例如每秒輪詢的通道 token）只會擠掉自己的舊紀錄，擠不掉別人的。先清掉它最舊的成功讀取，失敗與變更留得最久。
- 數量不靠這些明細：活動清單上方的「**呼叫量**」與每把 token 的摘要讀的是每小時的統計（保留 400 天）。選一個期間（24 小時到 90 天），就能看呼叫與失敗隨時間的變化，以及最常呼叫的路由。
- 管理員在**站台設定 → 註冊與金鑰**設定三個上限：每把 token 的筆數、全站筆數、每小時統計的天數。某把 token 到達自己的上限時，只會清掉它自己最舊的紀錄，活動頁會寫出它的明細回溯到什麼時候。如果是全站到達上限，最舊的紀錄不分是誰的都會被清掉，「**所有 API 活動**」會提醒管理員調高。
- 呼叫紀錄沒有做雜湊鏈：量太大，而且只刪某個人的紀錄會把鏈弄斷。**日誌**裡的 `token_call` 事件則有雜湊鏈。

## 環境變數

| 變數 | 作用 |
| --- | --- |
| `TELEPY_URL` | Telepy 伺服器，等同 `--server` |
| `TELEPY_TOKEN` | API token（個人或通道），等同 `--token`；CI 用 |
| `TELEPY_TOKEN_FILE` | 放 API token 的檔案，等同 `--token-file` |
| `TELEPY_CONFIG_DIR` | 設定目錄（預設 `$XDG_CONFIG_HOME/telepy` 或 `~/.config/telepy`；Windows 為 `%APPDATA%\telepy`） |
| `TELEPY_NO_KEYRING=1` | 登入資料存在 `credentials.json`，不用系統的鑰匙圈 |
| `TELEPY_SSH_DIR` | `ssh` / `scp` / `sftp` 寫設定檔與 known_hosts 的地方（預設 `~/.ssh/telepy`） |
| `TELEPY_SSH_VIA` | `auto`（預設：先走 SSH 連接埠，不通才走網頁連接埠）、`ssh` 或 `web`，等同 `--via` |
| `TELEPY_NO_UPDATE_CHECK=1` | 不做每天一次的新版檢查 |
| `TELEPY_NO_KEY_CHECK=1` | `ssh` / `scp` / `sftp` / `forward` 之前不檢查金鑰，等同 `--no-check` |
| `TELEPY_RELEASES_URL` | 發行版頁面的鏡像，給更新檢查與 `telepy update` 用 |
| `TELEPY_RELEASE_KEYS` | 改信任這些發行公鑰，取代內建的（給重新簽名的鏡像用） |
| `TELEPY_NO_MASCOT=1` | `login` 與 `doctor` 旁邊不顯示 Tapi |
| `TELEPY_PLAIN=1` | 一律用給腳本讀的穩定格式，在終端機上也是；同 `--plain` |
| `NO_COLOR` | 不上色，Tapi 也是（`--color` 優先） |
| `CLICOLOR=0` | 一樣不上色 |
| `CLICOLOR_FORCE=1` | 導到管線或檔案也上色，同 `--color always` |
| `FORCE_HYPERLINK=1` / `0` | telepy 不認得的終端機也把網址做成可以點的連結／一律不要 |
| `CI` | 有設定時不檢查新版 |
| `TELEPY_VERSION` | 建置時用：要標進執行檔的版本 |

## 疑難排解

先跑 `telepy doctor`：

```sh
telepy doctor                              # 伺服器、登入、scope、到期日、ssh / scp / sftp
```

它會檢查伺服器、你的登入、scope 與到期日、本機的 `ssh` / `scp` / `sftp`、連接埠設定，以及有沒有新版的 telepy。

- **macOS 不讓你開執行檔**：用瀏覽器下載的檔案會這樣。執行一次 `xattr -d com.apple.quarantine telepy` 就好。
- **`ssh`、`scp` 或 `sftp` 跑不起來**：它們需要 PATH 裡有系統的 OpenSSH 用戶端。
- **`Permission denied (publickey)`**：執行 `telepy keys check <tunnel>[@account]`，它會說金鑰被哪一關擋下（Telepy 不認得、過期了、沒放到裝置那個帳號、要 step-up……），加 `--yes` 能修的就修好。`telepy ssh` 本身也會先跑同樣的檢查。網頁上這條通道的 **SSH 設定**對話框也看得到（「確認你的金鑰進得去」）。
- **ssh 警告「connection is not using a post-quantum key exchange algorithm」**：OpenSSH 10.1 起，最後連到的那台 SSH 伺服器沒有後量子金鑰交換時，就會印出這樣的三行。在 Telepy 這裡，它說的是裝置自己的 SSH 伺服器，不是 Telepy：Telepy 的 SSH 連接埠有後量子金鑰交換，警告講的是最後一段，也就是你的電腦到裝置 sshd 的那一段。把裝置的 OpenSSH 升到 9.0 以上就不會再出現（也看一下它的 `KexAlgorithms` 有沒有把這類演算法拿掉）。`telepy vpn` 會把那三行換成一句這樣的說明。這是警告不是錯誤：連線照常可用，加密也跟以前一樣。
- **`telepy vpn` 說「DNS server … can't be asked through the device」**：你的電腦送給那台 DNS 伺服器的查詢進了 VPN，而裝置從它那裡拿不到答案。那一行的後半句會說接下來怎麼處理：那台伺服器留在你自己的網路上（它本來就是你這邊的）、改由裝置自己查名稱，或是沒有辦法、問那台伺服器的名稱都解析不出來。最後一種情況，請改用裝置連得到的 DNS 伺服器，或讓裝置有 Telepy 的 carrier（用「自動」方式重新設定它的服務），讓 DNS 以 UDP 從裝置送出。
- **Telepy 的兩個連接埠都連不上**：telepy 會說每一個各回了什麼。只放行 HTTPS 的網路也通得到網頁連接埠，所以兩個都失敗時，通常是伺服器本身停了，或從這裡連不到；`telepy doctor` 會檢查伺服器。用了 `--via ssh` 或 `--via web` 就只會試那一個。
- **403 `token_scope`**：這個 token 缺少指令需要的 scope（見 [Scope](#scope)）。建立一把有這個 scope 的 token，或加上 `--scope` 重新登入。
- **403 `token_route`**：這個端點根本不開放給 token：你的帳號、兩步驟驗證和 token 本身，都只能在網頁上管理。
- **網頁上看得到的通道卻回 404**：這個 token 限定的是別的通道。
- **403 `feature_disabled`**：管理員替你關掉了那個功能，token 得到的回應和網頁一樣。
- **通道拒絕你的 token 或 `browse`**：它要求先確認身分（step-up）。token 和腳本化瀏覽器沒辦法確認是你本人，這條通道請改用網頁。
- **帳號被停用後什麼都被拒**：token 和 CLI 登入只是暫停，不是撤銷。管理員重新啟用帳號後就會恢復。
- **`exec` 卡在指令規則**：有規則把指令攔下來等核准。加上 `--wait-approval` 就會繼續等（最多 10 分鐘）。
- **`telepy update` 換不掉執行檔**：它需要 telepy 所在資料夾的寫入權限（`/usr/local/bin` 要用 `sudo telepy update`）。如果是用 `cargo install` 或 Homebrew 裝的，就用那些工具更新。
- **出現「Only admins can see other people's API activity.」**：拿掉 `--all` / `--user` 就能看你自己的。

## 給維護者：發行版建置

<details>
<summary>GitHub release 怎麼建置、簽名並附上 CLI</summary>

發佈 GitHub release（`gh release create v2.7.0 …`）會執行 `.github/workflows/release-cli.yml`：

1. 從那個 tag 建置五個目標平台，`TELEPY_VERSION` 設為去掉 `v` 的 tag。
2. 每個建置都做冒煙測試：`telepy --version` 必須印出那個版本。
3. 檔案出具來源證明後，連同各自的 `.sha256` 附到 release 上。
4. 再加上一份用 `RELEASE_SIGNING_KEY` secret（一把 OpenSSH ed25519 私鑰）簽名的 `SHA256SUMS`。沒有這個 secret，release 這一步就會失敗。

也可以在 Actions 分頁手動執行這個 workflow。帶 tag 就是把檔案（重新）附到那個既有的 release；不帶 tag 則是試建置，檔案只會留在那次執行的 artifacts 裡。

版本標記機制出現之前的 tag（例如 `v2.8.0`）也能用同樣方式補上建置，它的 CLI 會回報 Cargo.toml 的 `0.1.0`。從 `v2.8.0` 起，每個 Telepy 發行版都附有用它建置的 CLI，沒有另外的 CLI tag。

</details>
