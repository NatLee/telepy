# `telepy` 命令列與個人 API token

<p align="center"><a href="./cli.md">English</a> | <b>繁體中文</b> | <a href="./cli.ja.md">日本語</a></p>

`telepy` 就是終端機裡的 Telepy。它能列出你的通道、用 `ssh`、`scp`、`sftp` 直接連進裝置、在一台裝置或所有帶某個標籤的裝置上跑指令、複製檔案、查看與結束即時連線、播放終端機錄影，還能執行工具箱片段。為了跑一個 `uptime` 還得打開網頁，覺得太大費周章的人，用這個就對了。

腳本和 CI 用的是同一套指令，只是不走瀏覽器登入，而是帶一把**個人 API token**。

token 和 CLI 登入都在網頁的 **API** 頁面管理（側邊欄**整合 → API**），裡面有四個分頁：

- **CLI 登入**：每一台執行過 `telepy login` 的電腦。
- **你的 token**：建立、查看、撤銷 token。
- **token 能呼叫什麼**：每一個端點，附上可直接複製的 `curl` 與對應的 `telepy` 指令。
- **活動**：你的 token 和 CLI 登入做了哪些事。

這一頁講安裝與登入，其餘內容各有自己的頁面：

- [日常指令](cli-commands.zh-TW.md)：找通道、SSH、你的 SSH 金鑰與 `~/.ssh/config`、執行指令、複製檔案、區網主機、連接埠轉發、指令頁。
- [裝置的網路](cli-vpn.zh-TW.md)：`telepy vpn` 與 `telepy browse`。
- [Token、腳本與呼叫紀錄](cli-tokens.zh-TW.md)：token 能做什麼、scope、通道 token、CI、curl、MCP 用戶端、呼叫紀錄。
- [指令速查](cli-reference.zh-TW.md)：各個指令與它需要的 scope、結束碼、環境變數、疑難排解、發行版建置。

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
try { $k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey("Environment"); $raw = [string]$k.GetValue("Path", "", "DoNotExpandEnvironmentNames")
if (@($raw -split ";" | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd("\") }) -notcontains $dir) { $k.SetValue("Path", ((@($raw.TrimEnd(";"), $dir) | Where-Object { $_ }) -join ";"), "ExpandString"); [Environment]::SetEnvironmentVariable("TelepyPathRefresh", "1", "User"); [Environment]::SetEnvironmentVariable("TelepyPathRefresh", $null, "User") } } catch { Write-Warning "Could not add $dir to your PATH ($_); run telepy as $dir\telepy.exe" }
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

需要 Rust 1.89 以上：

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

如果 telepy 裝在只有管理員能改的資料夾（安裝指令放的 `/usr/local/bin` 就是），照樣打 `telepy update` 就好：下載前它會先說 sudo 可能會問密碼，而且只有最後「換上新檔」那一步經過 sudo，那一步也會自己再核對一次簽章和 SHA-256。不想給密碼、或打錯了，什麼都不會動。沒有人能打密碼的地方（腳本、cron），它在下載前就會停下來；那裡請用 root 執行：`sudo telepy update`。用 `cargo install` 或 Homebrew 裝的 telepy，就交給那些工具更新。在 Windows 上，執行中的檔案刪不掉，所以舊的 `.exe` 會先改名，下次執行時再清掉。

發行版建置也會自己留意有沒有新版：

- 每天最多一次，在背景進行，逾時兩秒；
- 只在 stderr 是終端機、而且沒有設定 `CI` 時才檢查；
- 有新版時，會在指令成功之後多印一行提醒。

設定 `TELEPY_NO_UPDATE_CHECK=1` 就能關掉。`TELEPY_RELEASES_URL` 可以讓檢查和 `telepy update` 都改用 `https://github.com/NatLee/telepy/releases` 的鏡像。最新的 tag 是從 `/latest` 的重新導向讀出來的，所以不受 GitHub API 的速率限制。

`telepy doctor` 會顯示版本，以及有沒有新版（只是警告，不算失敗）。自己建置的 telepy 不會主動檢查。

### 移除 telepy CLI

這裡移除的是 `telepy` 這個指令，不是通道。你的通道都還在 Telepy，在這台電腦上跑的也照常運作。要刪除通道，用 `telepy rm <tunnel>` 或網頁；要把通道從執行它的裝置上拿掉，看 [Linux、macOS](./device-join.zh-TW.md#移除) 或 [Windows](./device-join.zh-TW.md#先測留下什麼移除) 的做法。

```sh
telepy uninstall --dry-run   # 只看列表：哪些會拿掉、哪些留著
telepy uninstall             # 先列出來，問 ssh 設定要怎麼處理，再問「Remove …? [y/N]」
```

`telepy uninstall` 動手之前，會先列出 CLI 放在這台電腦上的每樣東西。ssh 主機一台一列，另外還有登入、設定資料夾、`~/.ssh/telepy` 裡的工作檔、Telepy VPN 服務、shell 設定檔裡的補全那一行，以及 telepy 自己。

ssh 設定有兩種處理方式可以選。**保留**是預設：主機都留著，伺服器區塊拿掉 `telepy _carrier` 那一跳、改成直接連 Telepy 的 SSH port，所以沒有 CLI 之後，`ssh <裝置>` 和 VS Code 照樣能用。**移除**（按 `r`，或加 `--purge`）會拿掉 `~/.ssh/telepy.conf`、`~/.ssh/telepy.d` 裡的檔、`~/.ssh/config` 裡的 Include 和 Telepy 區塊，以及 `~/.ssh/telepy_known_hosts`；你自己寫的設定都會留著。這台電腦上還有通道用最後那個檔確認 Telepy 的身分時（用一行指令加入的 Windows 電腦就是），它也會留著。改到的檔案都會留 `.bak`。

用網頁登入的 CLI 授權，離開時會在伺服器上撤銷；用 API token 登入的話，token 要到 API 頁面自己撤銷，否則會一直有效。移除 VPN 服務、或刪掉放在 `/usr/local/bin` 的 telepy 都需要管理員權限，所以 sudo（或 Windows 的提示）可能會問你。VPN 服務拿不掉的話，CLI 也會留著，方便你再跑一次。用 Homebrew 或 `cargo install` 裝的 telepy，交給那些工具處理。加 `--yes` 就不問。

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

除了指令和選項，Tab 也補得出你的通道名稱、帳號（打 `box@` 再按 Tab）、`--label`、`--group`、`telepy run` 的工具箱片段，`cp` / `scp` 裝置那一邊（`box:`），以及裝置後面的區網主機（`ssh box/`、`cp box/`、`forward box`、`lan show box` 之後按 Tab）。每按一次 Tab 都會問 telepy，它從設定目錄裡的小快取回答，最多每 30 秒向伺服器更新一次，而且最多只等兩秒。伺服器連不上時只會慢那一下，之後照樣用快取裡的名字。登出時快取會一起刪掉。Tab 補得出名字，但到底想重開哪一台，還是得你自己決定。

舊的 shell：bash 那一行在 macOS 內建的 bash 3.2 也能用（那裡的 `source <(…)` 什麼都不做，所以用 `eval`）。如果 `~/.zshrc` 沒有載入 zsh 的補完系統，zsh 那一行會幫你載入。純 `sh`、`dash` 和 BusyBox 的 `ash`（OpenWrt）沒有可程式化的補完，所以沒什麼可加的，Tab 照舊只補檔名。PowerShell 要 5.0 以上。

### 顏色

在終端機裡，telepy 會替幾樣東西上色：`ls` 和 `status` 的通道狀態（上線是綠色、降級是黃色、離線是淡色）、`doctor` 的 ✓ / ✗ / !、`exec` 同時跑好幾台時每台的前綴和結束碼、`api activity` 的 HTTP 狀態碼，還有 `--help`。只用 16 個基本色加上粗體和淡色，所以會跟著你終端機自己的配色走，老終端機也看得懂。裝置自己印出來的東西（`exec` 的輸出）原樣轉過去，不會被動到。

以下情況不上色：

- 輸出導到管線或檔案（`telepy ls | grep …` 拿到的是純文字）；
- 設了 `NO_COLOR`，或 `CLICOLOR=0`；
- `TERM` 是 `dumb`，或根本沒設（cron、某些服務）；
- Windows 主控台開不了 ANSI 模式（Windows 10 以前）：這時印的是純文字，不會是一堆控制碼。

`--color always`（或 `CLICOLOR_FORCE=1`）連管線也上色，例如搭配 `less -R`；`--color never` 只關掉這一次。指令上的選項優先於環境變數。

**網址可以直接點。** 在已知認得終端機超連結的終端機裡（VS Code、iTerm2、WezTerm、Ghostty、kitty、Alacritty、foot、Windows Terminal、Konsole、GNOME Terminal 等 VTE 終端機），telepy 印出來的網址都是連結：按住 Cmd 或 Ctrl 點一下就會打開；網址在括號裡時，括號和後面的句點也不會被算進去。有沒有連結，看到的文字都一樣。telepy 印出來的句子裡，很長的網址不會被切成兩行：整個留在自己那一行，交給終端機去折，所以在任何終端機都點得到、複製得到完整的網址。排在標籤旁邊的值（`telepy status`、`telepy doctor` 列出來的那種），或 telepy 會重畫的畫面（選單、`telepy examples`）上，很長的網址仍可能排成兩行；網址是連結的終端機裡，兩段點下去都是完整的網址。其他終端機、以及在 tmux 或 screen 裡面，網址維持純文字，終端機自己認得出網址的話照樣能點。終端機 telepy 不認得但其實支援的話，設 `FORCE_HYPERLINK=1` 打開；`FORCE_HYPERLINK=0` 則關掉。跟顏色一樣，連結不會進到管線或檔案裡，`--color never` 時也沒有。

**兩種格式：一種給你看，一種給腳本讀。** 在終端機上，telepy 會把內容排成好讀的樣子：`doctor`、`status`、`whoami` 分成幾小組、標籤對齊成一欄，時間換成你這台電腦的時區並附上「多久以前」，指令做了什麼前面有 ✓ / ! / ✗，等伺服器回應時有轉圈。句子照視窗的寬度折行（最寬 100 格），句子裡的指令整條留在同一行，複製下來不會斷。表格太寬時用 `…` 縮到視窗放得下。還是放不下的話，`api activity` 這種很長的清單會先不印比較次要的幾欄，並在表格底下說少了哪些；欄位還是太多的表格（80 格寬的視窗裡的 `api tokens`）就改成一筆一段，不讓終端機把一列折成兩行。`--help` 也跟著視窗的寬度，`telepy --help` 的指令清單照用途分組。輸出導到管線或檔案時，每個指令印的是穩定的格式：不分組、不折行、不切字、時間照伺服器給的、沒有轉圈。那就是腳本一直以來讀的格式，沒有改過。加 `--plain`（或設 `TELEPY_PLAIN=1`）在終端機上也用那種格式；指令有 `--json` 的話，要解析還是用它最好。

**名字沒辦法在你的終端機上動手腳。** 通道、標籤、區網主機、app 的名字都是別人取的，而終端機會照著控制字元做事：一段跳脫序列就能清掉畫面、改寫已經印出來的那一行、或改掉視窗標題。Telepy 送來的每一段文字，telepy 在印出或存下來之前都會先拿掉這些字元（以及會把文字倒過來或藏起來的不可見字元）；表格的一格永遠只有一行，所以名字做不出假的一列。有兩樣東西維持原樣：你用 `exec` 或 `run` 跑的指令的輸出（那是裝置自己的輸出，跟 `ssh` 一樣），以及裝置上的路徑。

### 語言

telepy 會說英文、繁體中文（`zh-TW`）和日文（`ja`）：`--help`、`telepy examples`、選單、指令印出來的話，還有錯誤訊息，錯誤也會告訴你下一步做什麼。預設跟著你電腦的語言。第一次 `telepy login` 會問一次（設了 `TELEPY_LANG`、用 `--with-token` 或在管線裡就不問），之後隨時可以改：

```sh
telepy language            # 用選單挑
telepy language ja         # 直接換成日文
telepy language auto       # 改回跟著這台電腦
TELEPY_LANG=en telepy ls   # 只有這一次
```

以下情況維持英文：

- 輸出導到管線或檔案，或加了 `--plain`、`--json`：腳本在每台電腦上讀到的字都一樣；
- 終端機可能顯示不出這些字：字元集不是 UTF-8、`TERM` 是 `linux`（Linux 機器自己的文字主控台）或 `dumb`，或是系統語言不同的舊版 Windows 主控台。設了 `TELEPY_LANG` 就照樣顯示；
- 你的電腦用的是其他語言。簡體中文的電腦會看到繁體中文。

如果終端機印出來的是一格一格的方塊，那是字型裡沒有這些字：打 `telepy language en` 就好，這一行刻意只用英文字母。指令、選項、路徑、scope 在每種語言裡都一樣，裝置和伺服器說的話也維持原樣。Tab 補全的說明是英文。這幾頁裡的輸出範例都是英文版的。

## 登入

```sh
telepy login                                            # 會問伺服器的網址；按 Enter 就用上次那一台
telepy login https://telepy.example.com                 # 瀏覽器登入：OAuth + PKCE，回呼到本機
telepy login https://telepy.example.com --scope "tunnels:read"            # 只要求比全部少的權限
telepy login https://telepy.example.com --no-browser    # 只印出登入網址，不自動開瀏覽器（還是要在這台電腦上核准）
telepy login https://telepy.example.com --device        # 用代碼登入：在任何裝置上核准，例如透過 SSH 時
telepy login https://telepy.example.com --no-device     # 不用代碼，透過 SSH 也一樣
telepy login https://telepy.example.com --token tpt_…   # 用個人 API token（API 頁面 → 你的 token）；--with-token 也可以
telepy whoami                                           # 你是誰、用哪個 token / app、scope、通道與到期日
telepy logout
```

沒寫網址的話，在終端機裡會問你：照瀏覽器網址列上的樣子打就好（貼上某一頁的完整網址也行），打錯了會再問一次。預設是你上次登入的那台伺服器，`telepy logout` 之後也還記得。在腳本裡不會問：請把網址寫在指令上。

不必先執行 `telepy login`。在終端機裡，需要登入的指令在沒有登入、存著的登入不見了、或登入過期時，會當場問你要不要登入，登入完就接著做你打的那件事：

```
$ telepy ls
你在 telepy.example.com 的登入已經過期。現在重新登入嗎？[Y/n]
```

它是在指令做任何事之前問的，回答「不要」就是平常那個錯誤。腳本不會被問（沒有終端機、`--json`、`--plain`、CI，或用 `--token` / `TELEPY_TOKEN` 給了 token）：照舊得到那個錯誤與結束碼。登入剛剛才被撤銷、存取權杖卻還沒到期的情況，要到指令的第一個請求才會發現，那時照舊失敗。

瀏覽器登入會要求 CLI 平常用得到的權限（`tunnels:read ssh:exec ssh:files network:scan browser:use proxy:use tunnels:join`），要給哪些由你在同意頁上決定。讓 `telepy join` 把機器加進你帳號的 `tunnels:join`，在那裡預設不勾。有兩個則不會一開始就要求：決定誰能用你的通道的 `tunnels:share`，和刪除通道的 `tunnels:delete`。用瀏覽器登入的話，在終端機裡執行用得到它的指令（例如 `telepy share add` 或 `telepy rm`）時，會帶你重新登入去補，同意頁要你先確認才勾得上。用 token、不在終端機上，或加了 `--yes` 的 `telepy share …`，則會停下來說缺了什麼。只列出分享的 `telepy share ls` 沒有它也能用，只是少了登入帳號、期限和群組自己的那幾列，並且會說明原因。比較舊的伺服器還不認得的 scope 會自動省略。每個 scope 能做什麼，請看 [Scope](cli-tokens.zh-TW.md#scope)。

核准之後，瀏覽器會停在 Telepy 的「已登入」頁面，列出 CLI 現在能做什麼，再附上幾個可以試試的指令。它的外觀跟著**網站設定 → 登入**裡核准頁面的設定走。較舊的 Telepy 伺服器沒有這個頁面，就改由 CLI 自己畫一個小頁面。

### 用代碼登入

一般的登入要回到這台電腦：核准頁把結果交給 telepy 在這裡開的一個 port。透過 SSH 連進來、或是電腦根本沒有桌面時，這裡就沒有瀏覽器能做這件事。用代碼登入就是為此而生（也就是 OAuth 的 device authorization grant，RFC 8628）：

```text
$ telepy login https://telepy.example.com --device
To approve the CLI, open this address on any device and enter the code:

  https://telepy.example.com/oauth/device

  Code: BCDF-GHJK

Waiting for approval… (Ctrl+C to stop)
✓ Signed in to https://telepy.example.com as alice (credentials in the config file).
```

在手機或筆電上打開那個網址，還沒登入 Telepy 就先登入，輸入代碼，再像平常的同意頁一樣選 CLI 能做什麼。按下核准之後幾秒，終端機那邊就會完成登入。一組代碼只能用一次，10 分鐘後失效。

- **會自己判斷**：沒加 `--device` 時，看起來是 SSH 連線（有 `SSH_CONNECTION` 或 `SSH_TTY`），或在 Linux 與 BSD 上沒有桌面（`DISPLAY` 和 `WAYLAND_DISPLAY` 都沒有），`telepy login` 就改用代碼，並用一行字說明原因。有設 `BROWSER` 就算有瀏覽器：VS Code Remote 靠它把網址送回你自己的電腦，在那裡一般的登入就行得通。`--device` 在哪裡都用代碼，`--no-device` 從不用代碼，`--no-browser` 的意思不變（一般的登入、在這台電腦上核准、不自動開瀏覽器）。
- **管理員打開之前是關著的**，位置在**網站設定 → 登入**。伺服器沒開時，照舊用一般的登入，並說明要在這台電腦上核准；加了 `--device` 則會直接停下來告訴你。
- **只輸入你自己終端機上剛出現的代碼**：如果有人傳代碼或連結給你、要你核准，那是有人想進你的帳號。核准頁也會這樣提醒，並把請求來自哪裡和你人在哪裡並排列出來。
- **信任少一點**：CLI 報上來的電腦名稱沒辦法查證，所以用代碼的登入不會取代「同一台電腦」之前的登入（下面每人 10 筆的上限照樣算），也不能執行 `telepy admin users`。它也拿不到 `tunnels:share`，因為分享出去的，登入撤銷之後還在：要在那台電腦上分享，請用 [API token](cli-tokens.zh-TW.md#用-token-分享通道)。

### CLI 登入不是 MCP app

瀏覽器登入和 MCP app 用的是同一套 OAuth 核准流程，所以核准頁面看起來似曾相識。不過 CLI 並不是 MCP app：

- 它列在 **API** 頁面的 **CLI 登入**分頁，每台電腦一筆（用代碼的登入則是每次一筆），它的呼叫也算在 API 活動裡。它不會出現在 MCP app 之中。
- 要登出，就到那裡登出，或執行 `telepy logout`。
- 在同一台電腦上再執行一次 `telepy login`，會問你要不要取代之前的登入（用代碼的不會，見上一節）。
- 每個人最多保留 10 筆 CLI 登入，第 11 筆會把最久沒用的那筆登出。
- 瀏覽器登入受 **MCP app** 功能控制，管理員可以把它關掉（**管理 → 使用者與權限 → 功能權限**）。token 不受影響，照樣能用。

### 登入資料存在哪

CLI 會存下一組 access token 與 refresh token：

- **macOS**：存在鑰匙圈，經 Apple 自己的 `security` 工具存取。鑰匙圈信任的是那支工具而不是 telepy，所以每次 `telepy update` 之後不會再跳出視窗要你的 Mac 密碼（舊版存的登入搬過來時，最多再問一次）。
- **Windows**：存在認證管理員。
- **Linux**，以及設定了 `TELEPY_NO_KEYRING=1`、或鑰匙圈出問題的環境：存在設定目錄裡的 `credentials.json`，權限 0600。設定目錄是 `TELEPY_CONFIG_DIR`，沒設的話就是 `$XDG_CONFIG_HOME/telepy` 或 `~/.config/telepy`（Windows 為 `%APPDATA%\telepy`）。

`telepy logout` 會忘掉登入資料；如果是瀏覽器登入，還會在伺服器上撤銷它。token 則要等你到 API 頁面撤銷才會失效。

在 CI 裡什麼都不用存，請看[在 CI 裡](cli-tokens.zh-TW.md#在-ci-裡)。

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
- **沒有密碼的帳號**（用 Google、單一登入或 passkey 登入）在這裡沒有東西可以打。第一個驗證器到網頁的**偏好設定 → 安全性**設定，那裡可以由 Google 或單一登入確認是你。已經有 passkey 的話，在這裡用 `telepy mfa totp add` 也行，它會問一組復原碼。第一個密碼也在網頁的同一個地方設定；有了第二因素之後，用 `telepy password` 也可以。例外是透過單一登入登入的帳號：身分提供者開著的時候[不能設密碼](./accounts.zh-TW.md#設定第一個密碼)，`telepy password` 會在你打任何東西之前就說。
- **第一個驗證器要你的密碼**：帳號還沒有任何第二因素時，`telepy mfa totp add` 會問你的 Telepy 密碼。這樣從你筆電上被複製走的登入，就沒辦法自己綁一個驗證器，再拿它通過每一次「確認是你」。有了第二因素以後，之後的變更（`totp remove`、`recovery-codes`、再加一個）改問驗證器 App 的代碼或一組復原碼。telepy 只問你的帳號還有的：復原碼用完之後，就只問驗證器 App 的代碼；這時只有 passkey 的帳號沒有代碼可以打，telepy 會請你到網頁的**偏好設定 → 安全性**。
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

這就是網頁**使用者**頁上給管理員的帳號操作，搬到終端機裡。它們要你自己電腦上 `telepy login` 的瀏覽器登入：用代碼的登入、API token（`TELEPY_TOKEN`、`--token`）、通道 token 或 MCP app 一律被拒絕，連列清單也一樣（所以請在自己的電腦上、用瀏覽器登入的 `telepy login` 來執行）。而且每個變更都要一組驗證器 App 的代碼或一組復原碼，每一次都要，就算一分鐘前才輸入過。道理很簡單：從你筆電上被複製走的登入只是一個登入，不是你的手機。有這兩條規則，它就沒辦法自己建立帳號，也發不出重設連結。所以還沒有兩步驟登入的管理員要先打開它（`telepy mfa totp add`）。驗證器的代碼只能用一次，同一個半分鐘裡做兩個變更就要兩組代碼：等下一組。代碼是在提示後輸入的，從不放在指令列上，所以這些指令需要終端機。

- **角色和群組直接打名稱**：`--role` 和 `--group` 收的是**使用者與權限**裡看到的名稱（整個名稱、不分大小寫；要多個就重複這個旗標）。對不到任何一個、或同時對到好幾個的名稱，會在建立任何東西之前就被拒絕，你輸入的代碼也不會被用掉。
- **連結還是臨時密碼**：新帳號預設拿到一條一次性的設定連結（`--expires 1h|24h|3d|7d`，沒指定就是 3 天）。`reset-password` 發的是同一種連結：密碼由對方自己選，兩步驟登入保留，對方所有瀏覽器的登入都會登出（加 `--keep-sign-ins` 就保留）。連結會印出來，也畫成 QR code。Telepy 不寄信，郵差就是你：請私下傳給對方，因為打開連結的人就能決定密碼。
- **臨時密碼**（`create --temporary-password`、`reset-password --temporary`）是在你電腦上產生的 16 個字元，沒有 0 和 O 這類容易看錯的字，只顯示一次。對方下次登入時要換掉它，而且它只能用 7 天：telepy 會印出最後一天，過了之後對方需要另一組，或一條重設連結。臨時密碼的重設還會移除對方的兩步驟登入、登出所有地方，因為它是給什麼都弄丟的人用的；之後對方要重新設定兩步驟登入。
- **Google**：`create --google --email <地址>` 建立的帳號，會在對方第一次用 email 完全相同、而且驗證過的 Google 帳號登入時連起來。伺服器要先設定好 Google 登入。
- **註冊申請**：`ls --pending` 列出誰申請、用什麼方式、留言和來源。`approve` 讓對方進來（`--role`、`--group`、`--admin` 跟 `create` 一樣）。`decline --reason` 讓帳號維持停用，7 天後刪除；對方用正確密碼登入時會看到理由。
- **這裡沒有的**：停用帳號、把現有帳號設成管理員、重設別人的兩步驟登入、角色與權限。這些仍在網頁上做。

### 認識 Tapi

在終端機裡，`telepy login` 和一次全部通過的 `telepy doctor` 會在結果旁邊顯示 Tapi，也就是 Telepy 的小幽靈。旁邊的文字會依終端機寬度換行；終端機窄一點時，文字會移到 Tapi 下方，非常窄時就乾脆不畫 Tapi。

輸出導到管線時不會出現 Tapi，`NO_COLOR` 會讓它不上色。怕見鬼的話，設定 `TELEPY_NO_MASCOT=1` 就再也不會看到它。
