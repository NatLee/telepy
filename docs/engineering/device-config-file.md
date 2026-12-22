# 裝置上的設定收在一個檔案

狀態：設計第 2 版，擁有者已核准（2026-12-17）。第 1、2 個 PR 已合併（#687、#688），第 3 個 PR 實作了新格式（#689），第 4 個 PR 加上「更新檔案」與 dbclient；實作時的規則與測試在 `.claude/rules/device-install-settings.md`。第 1 版經過兩輪對照程式碼的審閱，這一版把查證過的問題都收進來了。

## 為什麼

一條通道在裝置上留下的檔案裡，同一組值（Telepy 網址、gateway 主機與 port、金鑰路徑、轉發目標、keepalive、
網頁 port 的網址）被寫了好幾次，沒有一個是來源：

| 檔案 | 現在寫死了什麼 |
|---|---|
| 服務檔（systemd unit / launchd plist / procd init 腳本 / 迴圈腳本） | 整條 ssh（或內建 client、dbclient）指令 |
| `telepy-<id>-ws.sh` | 網頁 port 的網址、`--tcp 主機:port`、HTTPS proxy、User-Agent |
| `telepy-<id>-uninstall.sh` | 服務名稱、檔案路徑 |
| `telepy-<id>.install` | 其中一部分再抄一次（`KEY=VALUE`），沒有任何東西讀它來連線 |

產生這些檔案的程式也有兩份：一鍵加入是 shell（`templates/join_install.sh`），改名與切換連線方式是 Rust
（`device_install/plan/render.rs`、`args.rs`）。兩邊各自拼同樣的檔案，Rust 那條路不寫 `.install`。
改一個值要記得改好幾個地方、兩種語言，這就是會漏的原因。

## 目標

- 一個安裝的所有值只出現在一個檔案，服務實際讀它，不是副本。
- 其他檔案的內容固定，不含會變的值。
- 寫這些檔案的程式只有一份，加入與遠端重裝用同一份。
- 舊裝置一條一條換；換的時候新的登入不中斷，失敗時舊的完全沒動。

## 不做

- Windows（PowerShell 那條路）：從沒在實機跑過，等 POSIX 這邊穩了再說。
- Docker（`docker-run` / `docker-compose`）：容器的環境變數本來就是一個地方。
- 連線頁上手動複製的腳本樣板（`ssh` / `autossh` / `autossh-service`）：之後再評估。
- 自動整批遷移；換回舊格式。
- 伺服器從遠端改寫一個正在用的設定檔（見「不變的規則」）。

## 不能發生的事

- 遷移讓裝置離線、或讓擁有者被鎖在外面。
- 這台機器本來需要的東西（`-4`、`HostKeyAlgorithms=+ssh-rsa`、`ServerAliveInterval=0`、擁有者自己的
  ProxyCommand / ProxyJump、HTTPS proxy）在換的過程中被悄悄丟掉或改掉。等價地重建不出來就停下來說原因。
- 自動的連線方式在遷移後悄悄降成只走 SSH port。
- 為某一類機器另開一種檔案形狀。
- 設定檔的內容被當成程式執行；權限較高的帳號執行權限較低的帳號改得動的檔案。
- 代理伺服器的帳密被送回 Telepy 或印在畫面上。
- 動到連往另一台 Telepy 伺服器的服務、或刪掉它還在用的金鑰。

## 做法比較

| | 做法 | 優點 | 問題 |
|---|---|---|---|
| **A（選這個）** | 設定檔 + 內容固定的啟動腳本，服務檔只呼叫啟動腳本 | 所有服務種類、三種 client 都是同一個形狀 | 多一支腳本；檢查與刪除要會讀新格式 |
| B | 用 ssh 自己的設定檔（`ssh -F`） | 最貼近上游 | dbclient 與內建 client 不讀它，會變成兩套 |
| C | 各服務用自己的機制（systemd `EnvironmentFile`…） | 不必多一支腳本 | launchd 沒有對應功能，一樣分岔 |

擁有者在 2026-12-17 選了 A。審閱也確認 A 的模型站得住：啟動腳本用 `exec` 換成 client，PID 不變，
systemd `Restart=always`、launchd `KeepAlive`、procd `respawn` 的行為都跟現在一樣。

## 裝置上的檔案（新格式）

放在舊安裝所在的目錄（預設 `~/.ssh/`，加入時可用 `--ssh-dir` 指定；tmpfs 的路由器靠這個），以安裝代號命名：

| 檔案 | 內容 | 因安裝而不同 |
|---|---|---|
| `telepy-<id>.install` | 所有的值，`KEY=VALUE` 一行一個，權限 600 | 會（唯一會的） |
| `telepy-<id>.sh` | 啟動腳本，從自己的檔名找到旁邊的 `.install` | 不會，逐位元組相同 |
| 服務檔 | 說明、帳號、`HOME`、`/bin/sh <絕對路徑>/telepy-<id>.sh` | 只有代號與路徑 |
| `telepy-<id>.known_hosts` | gateway 的主機金鑰（資料檔） | 會，但它是資料 |
| `telepy-<id>-ws.bin` / `-ws.py` | 載體程式本身 | 不會 |

- **檔名沿用 `.install`，不叫 `.conf`。** `~/.ssh/config` 裡有 `Include *.conf` 的人，ssh 會把我們的檔案
  當成 ssh 設定來讀、遇到不認得的鍵就整個失敗，連那個帳號別的 ssh 連線都壞掉。`.install` 已經是現有的
  紀錄檔名，升級成來源即可；檔案裡的 `FORMAT=1` 區分新舊。
- 服務檔一律寫 `/bin/sh` 加啟動腳本的絕對路徑兩個參數（home 掛成 `noexec` 也能跑）。
- 消失的檔案：`telepy-<id>-ws.sh`（改成 `ProxyCommand` 呼叫啟動腳本的 `carrier` 子指令）、
  `telepy-<id>-uninstall.sh`（改成 `uninstall` 子指令）。

### 誰擁有、誰執行

規則：**執行啟動腳本的帳號就是擁有這三個檔案（腳本、設定檔、所在目錄的寫入權）的帳號，權限較高的帳號
不執行它。**

- 系統服務在執行啟動腳本之前就降到跑通道的帳號（systemd `User=`、launchd `UserName`、procd `user`），
  現在就是這樣。
- 現在有一個例外要修：用 `sudo` 加入、又沒有服務管理器時，迴圈與 `@reboot` 是以 root 執行的，而檔案交給了
  一般帳號。新格式下那個帳號就能改 root 會執行的東西。改成：迴圈以跑通道的帳號執行（寫進它自己的 crontab），
  做不到時檔案歸 root。
- 啟動腳本自己也檢查：以 root 執行、而腳本或設定檔不屬於 root 時，拒絕執行並說原因。
  `sudo sh telepy-<id>.sh uninstall` 同樣受這條規則約束。

### 設定檔的鍵

1. **Telepy 管的**（下次重裝由 Telepy 決定，手改會被蓋掉）：`FORMAT`、`INSTALL_ID`、`TUNNEL_ID`、`SERVER`
   （網頁網址）、`GATEWAY_USER`、`LOGIN_TAG`（一次加入給新服務的標記，登入名稱是 `GATEWAY_USER-INSTALL_ID.LOGIN_TAG`；
   重新加入既有通道時才有，Telepy 驗證只認帶著它的連線）、`GATEWAY_HOST`、`GATEWAY_PORT`、`HOST_KEY_ALIAS`、`HOST_KEY_CHECK`
   （`yes` / `accept-new` / `no`，不是布林值）、`WAY`（`auto` / `ssh` / `websocket`）、`WS_URL`、`CLIENT`
   （`openssh` / `builtin` / `dbclient`）、`CLIENT_BIN`、`CARRIER`、`USER_AGENT`、`KNOWN_HOSTS`、`FORWARD`、
   `SERVICE`、`SERVICE_NAME`、`SERVICE_FILE`、`DOCKER_HOST`（容器在哪個引擎裡）、`RUN_USER`。
2. **這台機器的**（重裝時帶到新檔）：`KEY`（可以沒有：有的安裝靠帳號預設的金鑰登入）、`KEEPALIVE`、
   `KEEPALIVE_COUNT`、`ARG`（可重複、有順序，一行一個完整的參數，例如 `-4`、`-o`、
   `HostKeyAlgorithms=+ssh-rsa`）、`PROXY_COMMAND`、`PROXY_JUMP`、`HTTP_PROXY`。
3. **紀錄用**（沒有東西讀它來連線）：`INSTALLED_AT`、`INSTALLER`、`SYSTEM`、`SHELL`、`SSH_SERVER`、
   `HOST_KEY_SOURCE`、`AUTHORIZED_KEYS`、`KEY_FORMAT`、`COMPAT`。
4. **這個安裝在共用檔案裡加過的東西**：`DBCLIENT_KNOWN_HOSTS`、`KNOWN_HOSTS_LINE`（可重複）。

不再有「這個安裝的檔案清單」這個鍵。安裝自己的檔案由目錄與代號推得（上表那幾個加服務檔）；金鑰是借用的，
`authorized_keys` 與共用 known_hosts 裡只有第 4 組列的那幾行是我們的。

**祕密：** 金鑰內容、密碼、token 不進設定檔。唯一的例外是 `HTTP_PROXY` 可能帶帳密（公司的代理），它現在就
寫在包裝腳本裡。處理方式：設定檔 600；它只在裝置上從舊檔搬到新檔，不經過伺服器；survey 只回報允許清單上的
鍵，網址裡的帳密一律遮掉；`show` 與加入結尾的摘要也遮。

### 啟動腳本

POSIX sh，dash、BusyBox ash、macOS `/bin/sh` 都要能跑。子指令：

- 沒有子指令（服務呼叫的）：讀設定檔，依 `CLIENT` 組出參數，`exec` 那個 client。
- `carrier`：給 `ProxyCommand` 用。在其他任何事之前分派；保留原本的 stdin，stdout 只能有協定資料。
- `uninstall`：停自己那個服務，刪安裝自己的檔案與共用檔案裡第 4 組列的行，最後刪自己。不刪金鑰、
  不動 `authorized_keys`（跟現在的卸載腳本一樣）。
- `show`：印出會執行的指令但不執行（帳密遮掉）。

實作上的要求：

- 讀設定檔用 `while IFS= read -r line; do … done < "$file"`，在同一個 shell 裡用 `set -- "$@" …` 累加參數。
  **絕不 `.` / `source`**，也不用「管線接 `while`」（那樣迴圈結束後參數就不見了）。
- 缺必要的鍵、或 `FORMAT` 比腳本認得的新：印一行原因到 stderr、非 0 結束，不猜。
- **迴圈那種服務不能 `exec`。** 啟動腳本在 `SERVICE=loop` 時自己當監督者：記住子行程的 PID、收到 TERM 時
  轉給它並等它結束、每次重試前確認設定檔還在（被刪了就結束）。`uninstall` 停迴圈時認的是監督者的 PID，
  不用「指令列裡有這個路徑」去殺（那會殺到 `uninstall` 自己和 `carrier`）。
- 不在裝置上寫會長大的檔案（現有規則 **No log file on a device**）。

### 認出正在跑的是哪個安裝

`exec` 之後行程列上只剩 client 的指令，啟動腳本的路徑不見了。現在靠指令列裡的 known_hosts 路徑認，但有幾種
情況指令列裡沒有代號（gateway 沒給主機金鑰時是 `/dev/null`、dbclient 沒有這個選項、沒指定金鑰的安裝）。規則：

- 主要證據是**服務管理器記的 PID**（systemd `MainPID`、launchd、procd）或**迴圈監督者的子行程**。
- OpenSSH 一律帶 `UserKnownHostsFile=<目錄>/telepy-<id>.known_hosts`（不檢查主機金鑰時也用這個檔，不用
  `/dev/null`），內建 client 一律帶 `--known-hosts` 同一個檔，當第二個證據。
- 拆舊的時候，要保留的新安裝以 PID 為準。

## 寫檔案的程式只有一份

第 1 版讓 Rust 與加入腳本各寫一次設定檔，只用測試比鍵名。審閱指出這擋不住預設值與語意走樣，所以改成：

| 元件 | 責任 |
|---|---|
| `templates/telepy_launcher.sh` | 唯一組指令的地方（服務、`carrier`、`show`、迴圈） |
| `templates/telepy_install_lib.sh`（新） | **唯一**寫設定檔、寫服務檔、啟動與復原服務的程式。加入腳本與遠端重裝的腳本都把它整份帶過去，傳值進去 |
| `join_install.sh` | 探測這台機器、註冊、決定值，然後呼叫上面那份 |
| Rust `device_install` | 盤點、讀舊格式、驗證、決定遷移的值、交接、復原。不再產生服務檔與參數（`render.rs` 的 `service_file`、`args.rs` 的參數組裝移除） |
| `remove_tunnel.sh` | 依證據判斷歸屬，處理共用的東西與需要權限的清理 |
| Rust `device_install/conf.rs`（新，純函式） | 鍵的清單（名稱、哪一組、必要、可重複、可回報）與 `parse`。測試確認三支 shell 用到的鍵都在清單上 |

加入時的連線測試（`probe_gateway`）也用啟動腳本組的指令，測的和之後跑的才是同一條。

## 檢查（survey）、刪除、載體更新

- **證據鏈：** 服務檔（或 cron 的那一行）→ 它執行的 `telepy-<x>.sh` → 旁邊的 `telepy-<x>.install`。判斷規則
  照舊，值從設定檔讀。目錄從啟動腳本的路徑得到，所以非預設目錄也找得到；只有 cron、目前沒在連線的迴圈也要
  從 crontab 找到。
- **survey 回報設定檔** 用有邊界的格式（哪個檔、幾行、每行一筆），只回報允許清單上的鍵。內容被截斷或超過
  上限時，這次 survey 不能拿來遷移。
- **比對設定檔與正在跑的：** 兩邊各讀成規格再逐欄比，不在 Rust 重寫「設定檔 → 指令」。Linux 上讀
  `/proc/<pid>/cmdline` 保留參數的邊界（現在把參數攤平成空白，`ProxyCommand=ssh -W %h:%p …` 會讀錯）。
- **刪除通道仍然用 `remove_tunnel.sh`**（只有它會依證據判斷、保留別台伺服器的東西）。`uninstall` 是給擁有者
  在裝置上自己用的，擁有者在 2026-12-17 確認要有。測試確認兩者對「安裝自己的檔案」刪得一樣；金鑰只有
  `remove_tunnel.sh` 在確定沒人用時才刪。
- **載體更新（`device_install/carrier.rs`）** 現在靠 `-ws.sh` 找載體，新格式沒有這個檔，要改成從設定檔的
  `CARRIER` 找，否則每日更新會回報「沒有載體」。

## 不變的規則

- **Telepy 不從遠端改寫一個正在用的設定檔。** 伺服器要改任何值，一律換新代號：新檔寫在旁邊 → 新服務連上來
  當備援 → 交接 → 拆舊的；交接前失敗就刪掉新的，舊的沒動過。
- **擁有者在裝置上重新跑加入指令** 是就地重裝：金鑰相同時沿用同一個代號，新設定檔先寫在旁邊再改名蓋上去，
  然後重啟。重新探測到的值以這次為準；舊檔第 2 組裡手加的東西帶到新檔，並在摘要列出。（金鑰換了的話後端會
  當成另一條通道，這是現有行為。）
- 手改是擁有者的自由與風險：第 1 組下次重裝會被蓋掉，第 2 組保留。

## 遷移

- 合併之後新加入的裝置直接是新格式；改名、切換連線方式產生的也是。
- **舊裝置用一個獨立的動作「更新檔案」**，不是借用「切換連線方式」。現有的兩個動作都不適用：改名沿用同一個
  代號；切換會重選路線並拿掉原本的 ProxyJump / ProxyCommand。新動作 = 新代號、**路線完全照舊**。
- **值從一次查證過的 survey 決定**，由伺服器送過去；有兩樣只在裝置上搬：第 3 組（伺服器不知道）與
  `HTTP_PROXY`（可能有帳密）。設定檔與正在跑的不一致時聽正在跑的；有欄位讀不出來或兩邊衝突而無法判斷時，
  擋下來並說是哪一欄。
- **連線方式照裝置上的證據：** 內建 client 看參數（只有 `--server` = `ssh`、只有 `--ws` = `websocket`、
  兩者都有 = `auto`）；OpenSSH 看包裝腳本實際的 `exec` 那一行有沒有 `--tcp`（不能搜整個檔，註解裡也有
  這個字）；沒有載體 = `ssh`。現在的 `carrier()` 只認最早的 `telepy-ws-<n>.sh`，要一併認
  `telepy-<id>-ws.sh`。
- **載體不能變差：** 原本是自動、而新載體下載不到也沒有 python 時，沿用裝置上現有的載體；連這個都做不到就
  停下來，不降成只走 SSH port。
- **已經開著的工作階段：** 交接之後，新的登入走新連線；交接前就開著的終端機、檔案傳輸還在舊連線上，舊服務
  一拆就會斷。這跟現在的改名、切換一樣。按鈕旁邊會說明，有人正在用時列出來讓人決定現在換還是晚點換。
- 權限、擋下原因的顯示、CLI 與 MCP 的對應動作，都比照現有的切換（擁有者 / ADMIN，token 要
  `tunnels:manage`）。需要裝置在線上。檢視多一個欄位說明是哪種格式，列表也帶。

## 先修的兩個現有問題

審閱時在現有程式裡查到兩個問題，跟新格式無關，現在就存在，而遷移會踩到。各自先修、各自一個 PR：

1. **「是不是連往別台伺服器」只比 gateway port。** 兩台 Telepy 都用預設 port、同一台裝置同一把金鑰加入兩台
   時，在其中一台刪除通道，會把另一台的服務也停掉，共用的金鑰也不受保護。內建 client 只走網頁 port 的也判斷
   不出來。要加上可核對的伺服器身分（gateway 主機 / 別名、網頁網址、主機金鑰），證據不足時保留並回報。
   （`remove_tunnel.sh` 的 `foreign` / `dial_ports`、`tunnel_service::Context`。）
2. **交接時不驗證備援是不是這次新裝的。** gateway 只確認是同一條通道。裝置上若有舊的重複安裝剛好在這時重連，
   它會被當成備援、交接成功，接著新服務和舊服務都被拆掉。要先以現行代號檢查有沒有多出來的一份，並讓交接能
   證明備援來自這次的新安裝。（`gateway::register_forward`、`device_install::replace` 的 `auto_promoted`、
   `plan/survey.rs` 的 `mark_extras`。）

## 第 3 個 PR 做了什麼、沒做什麼

這份文件上面寫的是設計；實際落地時有幾處跟它不同，以這一節為準：

- **認出正在跑的是哪個安裝**：沒有改用服務管理器記的 PID。現在靠指令列裡的安裝代號（這個安裝自己的
  known_hosts 路徑，以及登入名稱 `telepy-<代號>`），三種 client 的指令列都有其中之一。迴圈用自己的 pid 檔，
  而且會確認那個 pid 真的是這個安裝的迴圈（斷電後留下的 pid 檔，號碼可能已經是別的行程的）。
- **survey 沒有回報設定檔的內容**：只回報它在哪、是不是新格式（`note layout`）。重裝時這台機器自己的設定仍然從
  正在跑的指令讀（跟以前一樣），設定檔裡只在裝置上的東西（代理、安裝紀錄）由安裝腳本就地帶到新檔。所以
  「設定檔與正在跑的不一致時標出來」還沒做；`/proc` 的參數邊界也還是攤平的。
- **代理的密碼**：設定檔與舊包裝腳本裡的不經過伺服器。但內建 client 把代理放在指令列參數裡，所以回報行程時
  先遮掉帳密，新設定需要的值由安裝腳本在裝置上從正在跑的指令讀。
- **加入時的連線測試**還是加入腳本自己組指令，沒有改用啟動腳本的。
- **切成自動時下載不到新載體**：沿用裝置上現有的；兩者都沒有才裝只走 SSH port 的，並回報 `no_carrier`。
- 沒有 `su` 的機器上，root 不能替另一個帳號裝迴圈服務（會在動任何東西之前說明原因並停下來）。
- 「更新檔案」的動作與 dbclient 是第 4 個 PR。在那之前，舊格式的安裝由改名、切換連線方式或在裝置上重新跑
  加入指令換成新格式。

## 第 4 個 PR 做了什麼、沒做什麼

- **「更新檔案」**：`POST /api/reverse/server/{id}/device-install/update`，畫面在「裝置上的安裝」多一列（盤點到較早的
  格式、而且沒有該先改名或拿掉的東西時才出現），對話框沿用改名的兩條線與七個步驟。新代號、路線完全照舊、不動
  「怎麼連」的紀錄；已經是新格式的在動任何東西之前就回 `already_settings`。
- **dbclient**：讀得懂它的指令（`-K`、`-J`、目的地），所以可以更新與改名；切換連線方式仍然不從網頁提供（切換用的
  路線不是為它做的；要換就在裝置上重新加入）。共用 known_hosts 裡那幾行不搬也不刪，只把「是哪幾行」的紀錄帶到新設定檔，刪除通道時才拿掉。
- **CLI 與 MCP 沒有做**：兩邊本來就沒有裝置安裝的指令（改名、切換也只在畫面上），這次沒有為了更新另開一組。
- 「設定檔與正在跑的不一致時標出來」仍然沒做（survey 還是不回報設定檔內容）。

## 驗證

- 啟動腳本：真的 shell 上配假的 client，三種 client × 三種連線方式比對 `show`；dash、BusyBox ash、
  macOS `/bin/sh`。迴圈：TERM 之後沒有殘留行程、設定檔刪掉後不再重試。以 root 執行別人的檔案會被拒絕。
- `tests/device_install.rs`：舊格式 → 新格式期間新的登入不中斷；帶 ProxyJump 的照舊；帶 HTTPS proxy 的
  proxy 還在而且沒出現在回報裡；非預設目錄的留在原目錄；交接前失敗時舊的沒動；`uninstall` 與遠端刪除對
  安裝自己的檔案結果相同；同一把金鑰給兩台用時金鑰留著；`~/.ssh/config` 有 `Include *.conf` 時 ssh 照常。
- `tests/join_script.rs`：新加入的安裝寫出的鍵與清單一致；加入後再更新一次，兩份設定檔除代號、時間、
  路徑外相同。
- 實機：OpenWrt 23.05 rootfs（procd + 內建 client）、一台 systemd、一台 macOS launchd，各做
  「舊格式加入 → 更新檔案 → 重開機後自己連回來 → 刪除通道後沒有殘留」與「新格式加入 → 切換連線方式」。
- 文件：`docs/device-connections-names.md` 三種語言；`.claude/rules/` 的 device-install 各檔補上新規則。

## 順序

四個 PR，前兩個各自獨立、現在就有價值：

1. 跨伺服器的歸屬判斷（上面的問題 1）。
2. 交接驗證備援的身分（上面的問題 2）。
3. 新格式：啟動腳本、共用的安裝程式、鍵的清單；新加入、改名、切換都寫新格式；survey / 刪除 / 載體更新
   認得新格式；迴圈的權限修正。
4. 「更新檔案」這個動作：後端、畫面、CLI、MCP、三語文件。

等分支 `fix/no-log-file-on-device` 合併後再開始第 3 個（它改同一批檔案）。

## 留給實作決定

- 鍵的確切名稱與順序；`CARRIER` 一個鍵還是兩個；啟動腳本的錯誤訊息文字。
- survey 回報設定檔的確切格式與大小上限。
- 「備援來自這次新安裝」用什麼證明（例如新安裝帶一個一次性的記號）。
- 畫面上說明與按鈕的位置與文案（照現有切換對話框的樣式）。

## 擁有者決定的（2026-12-17）

- 設計核准；順序照上面四個 PR。
- **dbclient 的舊安裝要能從伺服器更新**（放在第 4 個 PR）：補 dbclient 指令的讀取，以及它在共用 known_hosts
  裡那幾行的交接。MIPS 的路由器沒有預編的內建 client，這種安裝不少；透過通道本身連進去重跑加入指令會把自己
  的連線切掉，所以不能只靠重新加入。

## 我替擁有者做的決定（可以改）

- 設定檔是服務實際讀的來源；檔名沿用 `.install`。
- 手改的值：Telepy 管的重裝時覆寫，機器自己的保留。
- 卸載腳本與載體包裝腳本併進啟動腳本。卸載指令從 `sh telepy-<id>-uninstall.sh` 變成
  `sh telepy-<id>.sh uninstall`。
- 刪除通道繼續走 `remove_tunnel.sh`。
- 在裝置上重新跑加入指令是就地重裝，不走換代號流程。
- 遷移時的連線方式與設定聽裝置上正在跑的，不聽資料庫，也不聽還沒生效的手改。
- 已經開著的工作階段在遷移時的行為跟現在的切換一樣（會斷），只是事先講清楚。
- 兩個現有問題先各自修，不塞進新格式的 PR。
