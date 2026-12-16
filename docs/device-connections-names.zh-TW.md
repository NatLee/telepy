# Telepy 在裝置上留下什麼

<p align="center"><a href="./device-connections-names.md">English</a> | <b>繁體中文</b> | <a href="./device-connections-names.ja.md">日本語</a></p>

這一頁是[後端怎麼連到裝置](./device-connections.zh-TW.md)的一部分，講 Telepy 裝到裝置上的東西叫什麼名字：安裝代號、盤點裝了什麼、改名不離線、同一台機器上有多人與多台伺服器，以及多出來的一份。

## 裝置上的名稱

### 為什麼要改名稱

以前裝到裝置上的東西，有些帶著人或伺服器的名字：

- 一支手寫遷移腳本裝的 `telepy-natlee.service`、`info.natlee.telepy` 和 `telepy_natlee_known_hosts`；
- 一行指令加入的 unit 說明裡寫著通道名稱；
- 所有通道共用的 `telepy-tunnel.service`，同一台機器上的兩條通道會互相覆蓋；
- `~/.ssh/telepy_known_hosts`，第二台伺服器加入時會把第一台的主機金鑰蓋掉。

別人的機器上出現 `telepy-natlee`，等於告訴他這台伺服器是誰在管。而且 Telepy 不知道當初裝了什麼，刪除時只能用猜的。

### 安裝代號

每條通道在第一次需要時，從 `[a-hj-km-np-z2-9]` 抽一個 8 個字元的隨機代號。它全站唯一，跟著通道一起刪除。裝置上的每個名稱都從它來：

| 東西 | 名稱 |
|---|---|
| systemd unit（system、`--user`，或 autossh 服務） | `telepy-<id>.service` |
| launchd 工作 | `com.telepy.tunnel.<id>` |
| 背景迴圈 | `~/.ssh/telepy-<id>.sh` |
| 主機金鑰 | `telepy-<id>.known_hosts` |
| 解除安裝腳本 | `telepy-<id>-uninstall.sh` |
| 網頁埠載體 | `telepy-<id>-ws.*` |
| Docker 容器 | `telepy-<id>` |

unit 的說明只寫 `Telepy reverse tunnel <id>`。

- 代號裡沒有使用者、網域或通道名稱，所以通道改名不必動到裝置。在通道頁搜尋代號，就找得到那條通道。
- 用隨機而不用雜湊：沒有紀錄的話本來就算不回原名，而且雜湊會跟著 `SECRET_KEY` 一起變。
- `telepy-` 前綴留著，讓裝置的管理員看得出這是什麼。一個看不出來歷、一直往外連 SSH 的服務，看起來實在很像惡意程式，這可不是你想留給別人家管理員的第一印象。
- ssh 指令本身仍會寫出它連的伺服器（`telepy@<網域>`、`HostKeyAlias`），因為連線本身需要。

### 盤點裝了什麼

刪除時用的移除腳本，也有盤點模式。它什麼都不改，只回報找到的東西：unit 和 plist 的路徑、背景迴圈、正在跑的 ssh 程序與它們的擁有者、crontab 行、容器、金鑰和 known_hosts 檔。

結果會存起來，並在這些時候更新：

- 一行指令加入驗證成功之後；
- 每天的裝置檢查，在從沒盤點過、或上次盤點超過 7 天時；
- 在通道頁面「裝置連到 Telepy」分頁的「裝置上的安裝」按「重新檢查」時。

Windows 的腳本只會移除，盤點還沒做，只回報平台。

盤點會處理這些情況：

- **登入帳號讀不到的檔案**：以 root 跑的 unit 常把金鑰放在 `/root/.ssh`，像 `ubuntu` 這樣的帳號讀不到。登入帳號有 `sudo -n` 時，金鑰、unit 和迴圈腳本改用 `sudo -n cat` / `test -f` / `ssh-keygen -y -P ''` 讀（只讀不寫，同一個檔案只問一次）。
- **沒寫金鑰的服務**：指令沒寫金鑰檔、明確連到這台閘道的連接埠、又有 `-R` 時，就拿執行它的帳號的預設金鑰（`~/.ssh/id_ed25519`、`id_ecdsa`、`id_rsa`…）來比對。執行帳號依序是：程序的擁有者、unit 的 `User=`、plist 的 `UserName`、沒寫的系統層 unit 算 root，其他情況則是登入帳號。預設金鑰是那個人自己的檔案，所以刪除時絕不會刪。
- **launchd 的 plist**：plist 把每個參數放在各自的 `<string>`，所以比對前會先接成一行，不然 `-p` 和 `-i` 都讀不到。
- **OpenWrt**：procd 的 init 腳本（`/etc/init.d/*`，有 `/etc/rc.common` 才看）和 `/etc/rc.local` 裡的行，照同樣的規則辨認。刪除時，init 腳本先 disable，再由停止腳本 stop 並刪掉；rc.local 只拿掉那一行。
- **Dropbear 的指令長度限制**：OpenWrt 路由器常用 Dropbear，它不收超過 9000 字元的 exec 指令，而這支腳本有 25 KB。超過 6000 字元的腳本會分段送（`printf >> <暫存檔>`），最後一個 exec 執行它並刪掉。任何 sshd 都收得下，也在 BusyBox ash（Alpine）上跑過。

### 不碰別台伺服器的東西

同一把金鑰可能同時服務兩台 Telepy 伺服器，以前光看金鑰比對，曾經把另一台伺服器的 unit 一起拆掉。所以 Telepy 會這樣判斷一個檔案、命令列或容器連的是哪台伺服器：

1. **連接埠。** 它寫了連接埠（`-p N`、`'-p' 'N'`、`Port=N`、`SSH_REMOTE_PORT=N`、`--server host:N`），而且沒有一個是這台閘道的 `REVERSE_SERVER_SSH_PORT`：是別台的。
2. **它釘選的主機金鑰**，在連接埠是這台閘道的、或沒寫連接埠時才看。兩台 Telepy 可能用同一個連接埠（都用預設值），甚至同一個名稱，但主機金鑰一定不同。它釘選的每一把金鑰都讀得到，而且沒有一把是這台閘道的，就是別台的。金鑰的來源有：它指定的 known_hosts 檔（`UserKnownHostsFile`、內建 client 的 `--known-hosts`；有 `HostKeyAlias` 時只看那個別名的行）、內建 client 的 `--host-key`、下載的連線腳本自己帶的那幾行、容器掛載的 known_hosts，以及 Dropbear 的 dbclient 在帳號自己的 `known_hosts` 裡替那台主機記的那一行。

兩種情況都會保留（`kept other-server`）：刪除、盤點、改名都會跳過它，它用的金鑰也會留著；那台伺服器只剩一行 crontab 或 `/etc/rc.local` 時也一樣。

主機金鑰只會在連接埠的判斷之上多擋一層。好幾台伺服器共用的 known_hosts 檔，不會讓別台的服務看起來像這台的。讀不準的東西不算證據，這時照舊只看連接埠：路徑裡有 Telepy 不會展開的符號、登入帳號讀不到的檔案、憑證授權（certificate authority）的行。只有主機名稱不同也不算證據，因為裝置可能用位址或舊名稱連到同一台伺服器。

有一個後果：閘道的主機金鑰換過之後，還釘著舊金鑰的殘留會被當成別台的，保留並回報，不會被移除。

### 改名不離線

不是 Telepy 取的名稱（手寫或遷移腳本建立的，例如 `telepy-natlee.service`）會被標成「待改名」，通道清單上也會出現「服務名稱待改」的標記。按「在裝置上改名」就會換成私人的名稱。

麻煩的是，改名的指令本身就是經這條通道送過去的。先停舊的服務，等於自己拔掉自己正在用的網路線。所以要先讓新的服務接上，再拆舊的：

1. **排計畫**：重新盤點，根據正在跑的 ssh（它的 `-i`、`-p`、`-R` 目標、`user@host`、ProxyCommand）和找到的舊服務排出計畫。用跟原本一樣的方式：systemd 的 system unit 還是 system unit，沿用原本的 `User=`；`--user` unit、LaunchAgent 和迴圈，由現在跑它的那個帳號來跑；系統層需要 root 或 `sudo -n`。金鑰、伺服器、連接埠和轉發目標都不變，known_hosts 改寫成這台閘道的主機金鑰。擋住計畫的原因（Windows、需要 root、看不懂的指令、相對路徑的金鑰…）會在網頁上說明。
2. **準備交接**：在這段時間內，同一條通道的第二條連線不會被拒絕，但只限新服務開的那一條。新服務用 `telepy-<安裝代號>` 登入閘道（以前裝的東西照舊用 `telepy` 登入），只有帶著這次交接那個安裝代號的連線才算。它的 forward 記成備援，並回報成功，讓新 ssh 的 `ExitOnForwardFailure` 不會讓它退出。forward 仍留在舊連線上（事件 `standby_forward`）。裝置上別的東西（例如同一把金鑰的舊服務）剛好在這時重連，會照平常被拒絕。以前它會被當成新服務，結果新舊兩個服務都被拆掉。
3. **安裝**：經舊連線執行。檔案先寫在舊檔旁邊再改名，然後啟動新服務。
4. **等待**：等備援出現（預設 45 秒），再經由它登入一次。
5. **切換**：forward 移到新連線（事件 `handover`）。舊連線還活著，但已經不帶這條通道。它留著當退路：新連線如果在舊服務被停掉之前斷了，forward 會回到舊連線上，通道不會沒有人帶。從這裡到改名結束，這條通道的 port 只接受帶著新安裝代號的連線，新服務重連的空檔裡，裝置上別的東西插不進來。
6. **拆掉舊的**：經**新**連線執行，用的是跟刪除一樣的搜尋，只是跳過所有用代號取名的東西，金鑰也留著。舊的 unit、plist、迴圈、crontab 行、舊的 known_hosts（沒有別人在用的話）和舊的解除安裝腳本都會拿掉；停止腳本照舊在背景執行。
7. **確認**：舊連線已經斷了，forward 還在新連線上，而且 13 秒內沒有冒出別的連線（有的話，代表還有東西在重啟舊服務）。最後再盤點一次（事件 `service_renamed`）。

第 2 到第 5 步任何一步失敗，Telepy 就經舊連線把剛裝的拆掉，取消交接。舊服務完全沒被動過，通道一直在線上。如果舊連線剛好在途中自己斷了，備援會自動接手，所以那樣也不會離線。

唯一的代價：舊連線關掉時，這台裝置上開著的網頁終端機和檔案管理會重連一次，因為它們的 channel 在舊的 TCP 連線上。

有兩種名稱不需要這麼做：

- **Telepy 以前自己的名稱**（一行指令加入的 `telepy-tunnel-<n>.service` / `com.telepy.tunnel.<n>` / `telepy-tunnel-<n>.sh`、autossh 的 `telepy-tunnel.service`、容器 `telepy-tunnel`）不帶人名，刪除時也認得。它們顯示為「Telepy 先前的名稱」，要不要改隨你（「還是改名」）。
- **`/etc/rc.local` 裡的一行**，Telepy 不會自己替換（改名會回 `unsupported`）。請手動改，或重跑一次一行指令加入，它會用私人名稱重新安裝。至於 OpenWrt 的 init 腳本，則跟其他服務一樣可以改名。

### 同一台機器上有多人、多台伺服器

- 不同的 Telepy 帳號，不能把通道指到同一台機器（見[一台機器一個主人](./device-connections-identity.zh-TW.md#一台機器一個主人)）。
- 不同的 OS 帳號，或連到不同伺服器時，以前會撞到共用的名稱：`telepy-tunnel.service`、容器 `telepy-tunnel`、`/etc/ssh/telepy_known_hosts`、`~/.ssh/telepy_known_hosts`，以及用通道編號取名的 `telepy-tunnel-<n>`（兩台伺服器的資料庫是複製來的話，編號會一樣）。現在這些全都改用安裝代號命名了。
- 同一個 OS 帳號用**同一把金鑰**連兩台伺服器時：刪除時，只要還有連到另一台伺服器的東西（unit、腳本、正在跑的 ssh）在用 `~/.ssh/telepy_tunnel_*`，它就會留著（`kept key … another server`）。一行指令加入的迴圈只停自己的 ssh，靠的是它的 known_hosts 檔，而不是金鑰。
- 盤點會把連到別台伺服器的東西回報成 `kept other-server "<file or ssh> (port N)"`，共用的金鑰回報成 `note key-shared <path>`。「裝置連到 Telepy」分頁的「這台裝置連到哪裡」圖，就照這些一台伺服器畫一列。

> [!NOTE]
> 如果把整份資料庫複製去跑第二台伺服器，安裝代號也會一起複製，兩台在同一台裝置上裝的東西就會同名。

### 刪除時的清理

- 刪除時認得新名稱的 unit、launchd 標籤、迴圈、解除安裝腳本、載體檔案和 `telepy-<id>.known_hosts`。
- known_hosts 檔只在沒有任何 unit、plist、迴圈、`~/.ssh/config` 或 CLI 設定還在用時才刪。裝置常常也是某人的筆電，`~/.ssh/telepy_known_hosts` 可能是那台筆電 ssh config 的。
- 一行指令加入重跑時，如果看到同一條通道用舊名稱裝的東西（`telepy-tunnel-<id>`），會先停掉、拿掉，再裝新的，兩個不會搶同一條通道。

### 多出來的一份

光看名字，分不出「人取的名字」和「另一個安裝代號」：`telepy-natlee` 長得也像代號。這件事真的在一台路由器上發生過。盤點把一支 init 腳本標成要改名，但它其實是一條已刪除的通道留下的；而重新加入時，新金鑰被寫進了**同一個**金鑰檔。所以那份遺留的服務用的正是新通道的金鑰，一重開機，兩個都會起來搶這條通道。

所以 Telepy 會問三個問題，只有最後一個跟名字有關：

1. **是不是這條通道的？** 用這條通道的金鑰，而且連到這台閘道。
2. **正在跑的是哪一個？** 盤點看到的 ssh 全都是用安裝代號取名的那個（命令列帶著 `telepy-<id>.known_hosts`）時，這條通道的其他服務或容器，不管叫什麼，都是**多出來的**。它不算要改名，改名會回 `extra`。
3. **名字看不看得出是誰？** 只有用安裝代號取的名字才是私人的。通道刪除時，它的代號、名稱和擁有者會記進一本帳本，新的代號絕不會跟它們重複。名稱裡的 `telepy-<x>` 或 `com.telepy.tunnel.<x>`，要跟帳本對得上，才會標成那條已刪除通道留下的；通道名稱只顯示給同一位擁有者。Telepy 以前的標準名稱，則是一份固定的清單。

在「裝置連到 Telepy」分頁按「拿掉多出來的」（或呼叫 `POST …/device-install/tidy`）不需要交接，因為多出來的那份不是正連著的那個：

1. 重新盤點。必須真的有多出來的一份、裝置不是 Windows，系統層的那份還需要 root 登入。
2. 經**現在的**連線，跑跟改名時一樣的清理：跳過所有用代號取名的東西，金鑰留著。init 腳本先 disable，再由停止腳本 stop 並刪掉；known_hosts 檔只有那份用的才會一起刪。
3. 觀察 13 秒：連線一直在、forward 沒有移動，也沒有冒出別的連線。
4. 再盤點一次確認（事件 `service_extra_removed`）。

移除腳本也會掃 `~/.ssh/telepy-*.sh`。用這條通道的金鑰連這台伺服器的迴圈，即使沒在跑，也算這條通道的，所以已刪除的通道留下、沒在跑的迴圈也找得到。
