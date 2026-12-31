# `telepy` 指令速查與疑難排解

<p align="center"><a href="./cli-reference.md">English</a> | <b>繁體中文</b> | <a href="./cli-reference.ja.md">日本語</a></p>

這一頁列出 `telepy` 的指令與各自需要的 scope、結束碼、環境變數、出問題時怎麼辦，以及發行版怎麼建置。安裝與登入在 [CLI 指南](cli.zh-TW.md)，實際的例子在[日常指令](cli-commands.zh-TW.md)與[裝置的網路](cli-vpn.zh-TW.md)。

## 指令速查

每個指令也都接受 `--server <url>` 和 `--token tpt_…`（或 `TELEPY_URL`、`TELEPY_TOKEN`），用來指定這一次要用哪台伺服器、哪個憑證；顏色則用 `--color auto|always|never` 選。

在終端機裡，只缺「哪一個」的指令不會直接失敗，而是列出清單讓你選：`ssh`、`sftp`、`status`、`vpn`、`proxy`、`forward`、`run`、`keys check` 與 `lan` 各指令（`lan add` 除外）的通道，`lan check`／`wake`／`os`／`watch`／`show`／`edit`／`rm` 的主機，`forward` 要連到的 port，`run` 的 snippet，`sessions end` 的 session，`recordings play` 的錄影，`browse close`／`text`／`shot` 的瀏覽器，`admin users approve`／`decline` 的註冊，`config install`／`config remove` 的通道，`share add`／`edit`／`rm` 的通道和對象，`share approve`／`decline` 的申請，以及 `share group edit`／`rm` 的群組。選完之後，`vpn`、`forward`、`proxy`、`lan scan` 與 `recordings play` 會先列出設定與預設值才開始（Enter 開始，← → 更改）。接到管線、加了 `--plain` 或 `--json`、或在 CI 裡就什麼都不問。單獨打 `telepy`、後面什麼都不加，也會用同樣的方式列出指令讓你選（按 Esc 照舊印出純文字的清單，Ctrl+C 直接離開）；`telepy --help` 永遠是純文字。

<details>
<summary>所有指令、用途與需要的 scope</summary>

不管最後一欄怎麼寫，要在你的清單裡找到一條通道（寫出名稱，或從選單挑），都還需要 `tunnels:read`。

| 指令 | 用途 | Scope |
| --- | --- | --- |
| `telepy login [url]` | 用瀏覽器登入（沒寫 `url` 時，在終端機裡會問伺服器的網址），透過 SSH 時用代碼登入（[用代碼登入](cli.zh-TW.md#用代碼登入)：`--device` / `--no-device`）；`--token` / `--with-token` 改用 token 登入，`--scope` 與 `--no-browser` 見[登入](cli.zh-TW.md#登入) | — |
| `telepy logout` | 忘掉登入資料；瀏覽器登入還會在伺服器上撤銷 | — |
| `telepy whoami` | 你是誰、用哪個 token 或 app、scope、通道與到期日 | — |
| `telepy password` | 改你的 Telepy 密碼；除非加 `--keep-sign-ins`，帳號在每個瀏覽器上的登入都會登出 | — |
| `telepy mfa` | 兩步驟登入：看設定了什麼（`--json`）；`totp add`（`--no-qr`、`--save-codes`）、`totp remove`、`recovery-codes`（`--save-codes`）、`passkey add`（在瀏覽器裡） | — |
| `telepy admin users` | 管理員用：所有帳號（`--pending`：等待核准的申請，`--json`）；`create <名稱>`（`--email`、`--admin`、`--role`、`--group`、`--google`、`--temporary-password`、`--expires`）、`reset-password <名稱>`（`--temporary`、`--keep-sign-ins`）、`approve <名稱>`、`decline <名稱>`（`--reason`）。只限 `telepy login`，每個變更都要代碼 | — |
| `telepy ls` | 列出通道與健康狀態、延遲、帳號、標籤和群組（`?` = 這次問不到；`--json` 是 `null`）；`--label`、`--group`、`--online`、`--json` | `tunnels:read` |
| `telepy status [<tunnel>]` | 單一通道：健康狀態、對外 IP 與內網位址、上線時間、裝置資訊與警告；帳號問不到時一樣是 `?`／`null` | `tunnels:read` |
| `telepy ssh [<target>]` | SSH 進裝置，寫成 `<tunnel>/<host>` 就是進它後面的機器；`-N`、`-L`、`-R`、`-D`、`-i`、`--ssh-opt`、`--via`、`--new`（重新登入，不用留著的連線），`--` 後面接指令 | `tunnels:read` + 你的 SSH 金鑰 |
| `telepy scp [-r] <from>… <to>` | 複製檔案與資料夾，在終端機上顯示一個總進度；遠端寫成 `<tunnel>[@account]:<path>` | `tunnels:read` + 你的 SSH 金鑰 |
| `telepy sftp [<target>]` | 在提示字元瀏覽裝置上的檔案：`ls`、`cd`、`get`、`put`、`rm` 等 sftp 指令，在終端機上每次複製顯示一個總進度 | `tunnels:read` + 你的 SSH 金鑰 |
| `telepy rsync [rsync 選項…] <from>… <to>` | 用同一個 ssh 跑 rsync 同步，在終端機上顯示一個總進度；`--identity`、`--ssh-opt`、`--via` 放在 rsync 的選項前面 | `tunnels:read` + 你的 SSH 金鑰 |
| `telepy forward <target> <host>[:port]` | 把裝置後面的一個 port 開到這台電腦（`ssh -L`）；`--open`、`--local`、`--https` | `tunnels:read` + 你的 SSH 金鑰 |
| `telepy vpn-service [status\|install\|remove]` | 選用的服務，裝了之後 `telepy vpn` 啟動時不必每次取得管理員權限；`status`（預設）顯示目前裝了什麼、用哪一種 | 不需要 |
| `telepy config vpn-admin [ask\|touchid\|password\|service]` | 顯示或選擇這台電腦上 `telepy vpn` 怎麼取得管理員權限（`ask` = 下次執行時再問；`touchid` 只有 macOS） | 不需要 |
| `telepy vpn [<target>] [<network>…]` | 直到按 Ctrl+C 前，全部流量都經過裝置，或只有你寫的網段（`--lan-only` = 裝置自己的網段）（TCP 與 DNS，`--dns-domain` 底下的名稱，可用 `--dns-server` 指定 DNS；裝置有 carrier 時 ping 和 UDP 也通）；加 `--no-carrier` 時裝置上不跑任何東西；斷了會自己重連；需要管理員權限，照你選的方式取得 | `tunnels:read` + 你的 SSH 金鑰 |
| `telepy config install` | 把裝置放進 `~/.ssh/telepy.d/` 裡專屬的檔，由 `~/.ssh/config` 最上面引進來；指定通道（`box@root` 只裝一個帳號）或 `--all`（兩個都沒給時，在終端機裡會列出來讓你勾）、`--print`、`--file`，`--via ssh` 或 `--via web` 只走一個連接埠，`--take-over` | `tunnels:read` |
| `telepy config update` | 讓那個檔跟上 Telepy；`--check`、`--json`、`--take-over` | `tunnels:read` |
| `telepy config remove`（或 `rm`） | 把通道從那個檔拿掉；不填通道，在終端機裡會列出來讓你勾；`--all` 刪掉整個檔 | — |
| `telepy config tidy` | 簡化 ssh 設定檔；`--check`、`--wildcards`、`--yes`、`--file`；不需要登入 | — |
| `telepy exec <targets> -- <command>` | 在一台或多台裝置上執行指令；`--label`、`--group`、`-u`、`--timeout`（預設 60，最多 600）、`--wait-approval`、`--json` | `ssh:exec` |
| `telepy cp <from> <to>` | 經 SFTP 在裝置（或它後面的機器：`<tunnel>/[login@]<host>:<path>`）與本機之間複製檔案 | `ssh:files` |
| `telepy sessions`（或 `sessions ls`） | 你的通道上的即時連線；筆電的 ssh 由 `VIA` 欄說明它從 Telepy 的哪個連接埠進來 | `tunnels:read` |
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
| `telepy lan rm <tunnel> <host>`（或 `remove`） | 用 id、位址或標籤移除主機 | `tunnels:manage` |
| `telepy browse <target> [url]` | 開一個腳本化瀏覽器並印出它的 id（等同 `browse open`） | `browser:use` |
| `telepy browse ls` / `go` / `text` / `shot` / `click` / `type` / `close` | 列出這個登入開著的瀏覽器，或用 id 操作其中一個 | `browser:use` |
| `telepy api tokens` | 你的 token 與呼叫摘要 | — |
| `telepy api activity` | 你的 token 與 CLI 登入發出的呼叫（見[呼叫紀錄](cli-tokens.zh-TW.md#呼叫紀錄)） | — |
| `telepy keys` | 你在 Telepy 的 SSH 金鑰，以及這台電腦有哪幾把；`--json` | — |
| `telepy keys add [file]` | 加入這台電腦的金鑰：打開已填好的金鑰頁，在網頁上確認；`--name`、`--device <target>`（裝置離線也可以） | —（`--device`：`tunnels:read`、`ssh:exec`） |
| `telepy keys check <target>` | 一關一關檢查 `telepy ssh` 進不進得去；`--yes` 把你的金鑰放上裝置那個帳號的清單，`--json` | `tunnels:read`（`--yes`：`ssh:exec`） |
| `telepy join` | 加入執行它的這台電腦；先問過你（`--yes` 跳過），需要時才用 sudo；`--name`、`--via auto\|ssh\|web`、`--no-sudo`。只會新增：這個帳號在這裡已有的通道不會動 | `tunnels:join` |
| `telepy join --print` | 發一個加入裝置的一次性指令，單獨印在標準輸出；`--name`、`--via auto\|ssh\|web`、`--no-sudo`、`--docker`、`--compose`、`--windows` 或 `--openwrt`、`--wait`、`--json` | `tunnels:join` |
| `telepy join status <id>` / `wait <id>` / `cancel <id>` | 加入指令到哪一步了；等到裝置加入；取消還沒人用過的；`status --json` | `tunnels:join` |
| `telepy rejoin <tunnel> --here` | 在這台電腦上做同一件事，它必須是那條通道的裝置；先問過你（`--yes` 跳過），在 SSH 連線裡會拒絕 | `tunnels:join` |
| `telepy rejoin <tunnel> --now` | 由 Telepy 透過通道在裝置上執行那次重新加入（只限擁有者；Linux、OpenWrt 與 Windows）；不會重試 | `tunnels:join`、`ssh:exec` |
| `telepy rejoin <tunnel> --print` | 在那條通道的裝置上用它自己的金鑰重新裝好通道的指令（只限擁有者）；`--no-sudo`、`--docker`、`--compose`、`--windows` 或 `--openwrt`、`--wait`、`--json` | `tunnels:join` |
| `telepy rm <tunnel>` | 永久刪除一條通道：先列出會一起消失的東西，再請你輸入通道名稱；裝置連著時也會清理裝置；查看裝置時中斷了會再問你一次。每一步做完就顯示；按 Ctrl+C 只是不等了，刪除會繼續做完。`--yes`、`--keep-device`、`--revoke-apps`、`--json` | `tunnels:delete` |
| `telepy share` | 你管理的每一條通道，一條一行：誰能用它、有幾個存取申請在等你；`--json` | `tunnels:read` |
| `telepy share ls [<tunnel>]` | 同上，或只看一條通道：每個人和群組、權限、可以登入的帳號、什麼時候結束；`--who <使用者>` 看某個人能用哪些通道，`--members` 列出每個群組裡的人，`--json`。帳號、期限和群組還需要 `tunnels:share`。讀不到的寫成 `?`，`--json` 是 `null`（`allowed_target_usernames` 是 `null` 的，`expires_at` 也是不知道） | `tunnels:read` |
| `telepy share add <tunnel> <誰>` | 把通道分享給一個人，或寫成 `group:<名稱>` 的群組；`--permission view\|edit\|admin`（預設 `view`）、`--account <帳號>`（可重複）或 `--no-accounts`、`--for 8h` 或 `--until <日期\|never>`、`--yes`、`--json`。在終端機裡，沒寫的會在一頁設定裡問 | `tunnels:read`、`tunnels:share` |
| `telepy share edit <tunnel> <誰>` | 改對方能做什麼，選項一樣；沒寫的照舊。`--keep-token <名稱>` 留下對方建立、本來會失效的通道 token | `tunnels:read`、`tunnels:share` |
| `telepy share rm <tunnel> <誰>`（或 `remove`） | 不再分享給對方，動手前先說會連帶影響什麼；`--keep-token <名稱>`、`--back-to-group`（對方還能透過群組進來時）、`--yes`、`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share requests [<tunnel>]` | 還在等你回答的存取申請，先來的在前面：誰要什麼、多久、為什麼；`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share approve <編號>` | 核准一個申請，動手前先說對方會多了什麼、到什麼時候。`--for 8h` 改成別的長度（`15m` 到 `7d`）；`--yes`、`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share decline <編號>` | 婉拒：對方現在有的不變，也可以再申請；`--yes`、`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share group`（或 `group ls`） | 你建立的群組：裡面有誰、分享了哪些通道；`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share group add <名稱> [<人>…]` | 建立一個群組，這時還沒有分享任何東西；`--yes`、`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share group edit <群組>` | `--add <人>`、`--remove <人>`（都可重複），或用 `--name <名稱>` 改名；動手前先說誰在哪條通道上多了或少了什麼。都沒寫的話，在終端機裡會列出所有人讓你勾；`--yes`、`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share group rm <群組>`（或 `remove`） | 刪除一個群組，動手前先說誰會失去什麼。通道都還在；`--yes`、`--json` | `tunnels:read`、`tunnels:share` |
| `telepy doctor` | 檢查伺服器、登入、scope、到期日、本機的 ssh 工具與版本；`--json` | — |
| `telepy language [en\|zh-TW\|ja\|auto]` | telepy 用哪個語言跟你說話；不給就用選單挑（接管線時印出目前的代號）。`auto` 跟著這台電腦。不用登入 | — |
| `telepy update` | 更新 telepy；`--check`、`--to <version>` | — |
| `telepy uninstall` | 移除這台電腦上的 telepy CLI，會先列出它放在這裡的東西；你的通道都還在（刪除通道用 `telepy rm`）；`--dry-run`、`--yes`、`--purge`（連 ssh 主機一起） | — |
| `telepy completions [shell]` | 印出 bash、zsh、fish、powershell 或 elvish 的 Tab 補完腳本；不給 shell 就告訴你該加哪一行、加在哪 | — |
| `telepy examples [topic\|command\|words]` | 依主題（`forward`、`network`…）、依指令（`lan wake`）或用隨便幾個字（`copy folder`）找範例；不給就照主題列出全部，一個範例一頁慢慢看（接管線時列出主題）。在終端機裡，`<tunnel>` 這類佔位字會換成你自己的名稱（取自上次 `telepy ls` 看到的）；接管線時維持原樣。加 `--output` 連每個範例印出來的樣子一起列。不用登入 | — |

</details>

### 結束碼

- 對單一目標執行的 `exec` 和 `run`，會以遠端指令的結束碼結束。逾時並被終止時是 124，Telepy 拒絕或無法執行時是 255。
- 有多個目標時，只要其中一個失敗，`exec` 就以 1 結束。
- `ssh`、`scp`、`sftp` 以 OpenSSH 的結束碼結束；金鑰檢查在 OpenSSH 之前就擋下時是 1（會印出原因）。
- `keys check` 在 Telepy 看到 ssh 現在進得去時以 0 結束，有東西擋著是 1。`keys add --device` 在裝置離線、金鑰已經在它的清單上、也沒有別的擋著時也是 0。要把金鑰放上裝置，而這個登入不能放（沒有 `ssh:exec`）時，腳本不等待，直接得到 4；在終端機裡，telepy 會打開可以自己放的那一頁，等你放好。
- `telepy scp` 自己複製時（在終端機上），有東西沒複製成功是 1，連線中斷是 255，按 Ctrl+C 是 130。
- `telepy sftp` 用自己的提示字元時（在終端機上），離開就是 0，不管裡面的指令成不成功；登不進去或連線中斷是 255。
- `rsync` 不管有沒有顯示 telepy 的進度，一律以 rsync 自己的結束碼結束（按 Ctrl+C 是 20）。
- Telepy 不接受這個登入（HTTP 401：token 過期、被撤銷或打錯）時以 3 結束，讓 CI 分得出「該換 token」。
- Telepy 接受了但不准這個請求（HTTP 403：少了 scope、功能或權限）時以 4 結束。
- `vpn` 按 Ctrl+C 結束是 0；有人在即時連線頁按了結束（你自己按的也算）是 **5**；連線因為權限被拿掉或功能被關掉而收掉是 4。5 不拿來表示別的事，所以顧著 VPN 的程式分得出「被要求停下來」和「故障」：systemd 單元用 `Restart=on-failure` 時加上 `RestartPreventExitStatus=4 5`，shell 迴圈遇到它們就停。只有確定是它自己那一條才算數：「結束」跟它的連線斷掉發生在同一刻，而且被結束的那條連線活的時間跟它的一樣長。其他情況都當成網路斷線，照舊重連。
- 用 Ctrl+C 停掉 `exec`、`run` 或 `cp`，會先關掉它在伺服器上開著的東西，再照那個訊號結束（shell 看到的是 130）；再按一次就立刻離開。用 `nohup` 跑的話，關掉終端機也會繼續做完。
- 在裝置或帳號的清單（`ssh`、`sftp`、`status`、`vpn`）按 Esc 或 Ctrl+C 取消，以 130 結束。
- `share add`／`edit`／`rm`／`approve` 和 `share group edit`／`rm` 因為有話要先說清楚而什麼都沒做時，以 2 結束：在腳本裡，同意照列出來的做要加 `--yes`，對方還能透過群組進來要加 `--back-to-group`。會改變什麼印在標準錯誤。回答「不」是 1，在清單按 Esc 離開是 130。
- `join --wait` 和 `join wait` 在 Telepy 經通道登入成功時以 0 結束；加入失敗、過期或 Telepy 已經不認得這個指令時以 1 結束；按 Ctrl+C 以 130 結束，指令照樣能用。沒給 `--print` 的 `join`，以及 `--print`、`--now` 都沒給的 `rejoin`，以 2 結束。`rejoin --now` 驗證成功時以 0 結束；失敗、被拒（離線、平台、登入規則）或看不出結果時以 1 結束。
- Telepy 的其他錯誤一律以 1 結束，並印出伺服器的訊息。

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
| `TELEPY_SSH_KEEP` | 進去打字的連線登入後留幾分鐘給下一次 `telepy ssh` 用（預設 5；`0` = 不留） |
| `TELEPY_NO_UPDATE_CHECK=1` | 不做每天一次的新版檢查 |
| `TELEPY_NO_KEY_CHECK=1` | `ssh` / `scp` / `sftp` / `forward` 之前不檢查金鑰，等同 `--no-check` |
| `TELEPY_RELEASES_URL` | 發行版頁面的鏡像，給更新檢查與 `telepy update` 用 |
| `TELEPY_RELEASE_KEYS` | 改信任這些發行公鑰，取代內建的（給重新簽名的鏡像用） |
| `TELEPY_NO_MASCOT=1` | `login` 與 `doctor` 旁邊不顯示 Tapi |
| `TELEPY_LANG` | 這一次用 `en`、`zh-TW` 或 `ja`，優先於存下的選擇；終端機可能顯示不出來時也照用 |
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
- **「cannot reach …」**：同一行就說為什麼：沒有這個名稱、那裡沒有東西在聽、等太久沒有回應、憑證不受信任，或那個連接埠講的不是 https；下一行說該檢查什麼。對你登入的那台伺服器，`telepy doctor` 也會說同樣的原因。
- **「something in front of Telepy answered with a web page」**：回答的是代理或別的網站，不是 Telepy；括號裡是那個網頁的標題。遇到 502、503、504 時，多半是 Telepy 正在重新啟動，等一下再試；一直這樣就去看代理。
- **401**：telepy 會說被拒絕的是哪一個登入（`TELEPY_TOKEN` 的 token、存在這台電腦的 token、瀏覽器登入），以及怎麼換。
- **`Permission denied (publickey)`**：執行 `telepy keys check <tunnel>[@account]`，它會說金鑰被哪一關擋下（Telepy 不認得、過期了、沒放到裝置那個帳號、要 step-up……），加 `--yes` 能修的就修好。它看的是裝置上現在的金鑰檔，所以有人在裝置上手動加進去或拿掉的金鑰，馬上就算數；拿掉的要是 Telepy 裝的那把，會再放回去。說不準的時候（看不到，或裝置上不只一個金鑰檔）會說為什麼，不會放任何東西回去；看失敗了，最快十秒後才再看一次。`telepy ssh` 本身也會先跑同樣的檢查。網頁上這條通道的 **SSH 設定**對話框（「確認你的金鑰進得去」）照 Telepy 的紀錄列出你的金鑰在哪些帳號上，但看不出那把金鑰在不在這台電腦上。
- **ssh 警告「connection is not using a post-quantum key exchange algorithm」**：OpenSSH 10.1 起，最後連到的那台 SSH 伺服器沒有後量子金鑰交換時，就會印出這樣的三行。在 Telepy 這裡，它說的是裝置自己的 SSH 伺服器，不是 Telepy：Telepy 的 SSH 連接埠有後量子金鑰交換，警告講的是最後一段，也就是你的電腦到裝置 sshd 的那一段。把裝置的 OpenSSH 升到 9.0 以上就不會再出現（也看一下它的 `KexAlgorithms` 有沒有把這類演算法拿掉）。`telepy vpn` 會把那三行換成一句這樣的說明。這是警告不是錯誤：連線照常可用，加密也跟以前一樣。
- **`telepy vpn` 說「DNS server … can't be asked through the device」**：你的電腦送給那台 DNS 伺服器的查詢進了 VPN，而裝置從它那裡拿不到答案。那一行的後半句會說接下來怎麼處理：那台伺服器留在你自己的網路上（它本來就是你這邊的）、改由裝置自己查名稱，或是沒有辦法、問那台伺服器的名稱都解析不出來。最後一種情況，請改用裝置連得到的 DNS 伺服器，或讓裝置有 Telepy 的 carrier（用「自動」方式重新設定它的服務），讓 DNS 以 UDP 從裝置送出。
- **Telepy 的兩個連接埠都連不上**：telepy 會說每一個各回了什麼。只放行 HTTPS 的網路也通得到網頁連接埠，所以兩個都失敗時，通常是伺服器本身停了，或從這裡連不到；`telepy doctor` 會檢查伺服器。用了 `--via ssh` 或 `--via web` 就只會試那一個。
- **403 `token_scope`**：這個 token 缺少指令需要的 scope（見 [Scope](cli-tokens.zh-TW.md#scope)）。建立一把有這個 scope 的 token，或加上 `--scope` 重新登入。
- **403 `token_route`**：這個端點根本不開放給 token：你的帳號、兩步驟驗證和 token 本身，都只能在網頁上管理。
- **網頁上看得到的通道卻回 404**：這個 token 限定的是別的通道。
- **403 `feature_disabled`**：管理員替你關掉了那個功能，token 得到的回應和網頁一樣。
- **通道拒絕你的 token 或 `browse`**：它要求先確認身分（step-up）。token 和腳本化瀏覽器沒辦法確認是你本人，這條通道請改用網頁。
- **帳號被停用後什麼都被拒**：token 和 CLI 登入只是暫停，不是撤銷。管理員重新啟用帳號後就會恢復。
- **`exec` 卡在指令規則**：有規則把指令攔下來等核准。加上 `--wait-approval` 就會繼續等（最多 10 分鐘）。
- **`telepy update` 換不掉執行檔**：在只有管理員能改的資料夾（`/usr/local/bin`）裡，最後一步會經過 sudo，所以要有終端機可以問密碼，你的帳號也要能用 sudo；在腳本裡請用 `sudo telepy update`。如果它先下載完才說 `can't write to /usr/local/bin`，表示你的 telepy 還是不會問密碼的舊版：用 `sudo telepy update` 更新一次就好。如果是用 `cargo install` 或 Homebrew 裝的，就用那些工具更新。
- **出現「Only admins can see other people's API activity.」**：拿掉 `--all` / `--user` 就能看你自己的。

## 給維護者：發行版建置

<details>
<summary>GitHub release 怎麼建置、簽名並附上 CLI</summary>

發佈 GitHub release（`gh release create v3.0.0 …`）會執行 `.github/workflows/release-cli.yml`：

1. 從那個 tag 建置五個目標平台，`TELEPY_VERSION` 設為去掉 `v` 的 tag。
2. 每個建置都做冒煙測試：`telepy --version` 和 `telepy-carrier --version` 必須印出那個版本。一起建置的 32 位元 ARM 路由器用的 `telepy-carrier`，用 QEMU 跑這一步。只有 Intel Mac 的建置不試跑。
3. 檔案出具來源證明後，連同各自的 `.sha256` 附到 release 上。
4. 伺服器的三個映像以 amd64 與 arm64 建置，以去掉 `v` 的版本號推到 `ghcr.io/natlee/telepy-server`、`-frontend` 與 `-kasm-browser`（[安裝伺服器](./install.zh-TW.md)用的就是它們）。安裝程式 `install.sh` 和它下載的 `telepy-server.tar.gz` 也一起附上。
5. 再加上一份涵蓋以上所有檔案、用 `RELEASE_SIGNING_KEY` secret（一把 OpenSSH ed25519 私鑰）簽名的 `SHA256SUMS`。沒有這個 secret，release 這一步就會失敗。

也可以在 Actions 分頁手動執行這個 workflow。帶 tag 就是把檔案（重新）附到那個既有的 release；不帶 tag 則是試建置，檔案只會留在那次執行的 artifacts 裡。

它會用現在的步驟建置那個 tag，所以 `v2.24.0` 之前的沒辦法這樣建置：它們少了某一步要用的東西（`telepy-carrier`，或 Windows 的 Wintun）。從 `v2.8.0` 起，每個 Telepy 發行版都附有用它建置的 CLI，沒有另外的 CLI tag。

</details>
