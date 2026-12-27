# 連入方式：從裝置到閘道

<p align="center"><a href="./device-connections-gateway.md">English</a> | <b>繁體中文</b> | <a href="./device-connections-gateway.ja.md">日本語</a></p>

這一頁是[後端怎麼連到裝置](./device-connections.zh-TW.md)的一部分，講裝置有哪幾種方式連進來：SSH 埠、把 SSH 包在 WebSocket 裡走網頁埠、在兩者之間自動選、內建的 SSH client、自備載體，以及前面有 L4 代理的情況。後端接著怎麼認出通道與機器，見[金鑰、機器身分與共用連線](./device-connections-identity.zh-TW.md)。

## 裝置怎麼連到閘道

![你的電腦怎麼連到 Telepy，以及裝置怎麼連進來](images/zh-TW/transport-info.png)

裝置可以走 SSH 埠，可以把 SSH 包在 WebSocket 裡走網頁埠，也可以先試 SSH 埠、不通再改走網頁埠。不管從哪裡進來，裡面都是同一條 SSH，金鑰與規則也都一樣。

### SSH 埠

這是預設的方式。裝置連到 `REVERSE_SERVER_SSH_PORT`（24242；容器內是 2222）。

裝置連的名稱是 `SSH_SERVER_DOMAIN`，也可以在網站設定 →「伺服器」的「SSH 主機」設定。留空就跟網頁同一個名稱。

### 替 SSH 另取一個名稱

![為什麼 SSH 可能需要另一個名稱](images/zh-TW/ssh-host.png)

網頁的名稱放在只轉網頁埠的代理後面時（Cloudflare 的橘色雲朵、其他 CDN、HTTP 負載平衡器），那個名稱就連不到 SSH 埠。這時要替 SSH 另外設一個直接通到伺服器的名稱。

- known_hosts 的別名（`telepy-<網域>-<port>`）仍然用網頁的網域，所以換 SSH 主機不會讓 Telepy 看起來像另一台伺服器。
- 已經裝好的裝置，繼續連當初設定的名稱。
- 設定頁會解析兩個名稱，也認得出 Cloudflare 的位址，但認不出其他代理。`doctor` 的 `ssh_host` 檢查也一樣。

SSH 的名稱不該開得到網頁。`PUBLIC_URL` 有設、而且 SSH 主機是另一個名稱時：

- 用 SSH 名稱進來的登入一律回 421（`ssh_host`），前端換成一頁說明，指回正式的網址；
- 設定頁不讓你存入你正在使用的名稱，免得把自己鎖在外面。

這擋的是走錯網址和設定失誤，擋不住偽造的 `Host` header；要擋那個，得把 origin 鎖成只有代理連得到。

### 網頁埠（WebSocket）

給只放行網頁埠的網路用：公司內網、飯店、4G 路由器。

裝置的 ssh 會加上 `ProxyCommand ~/.ssh/telepy-<安裝代號>-ws.sh`。這個小小的包裝腳本會執行**載體**：一支把 ssh 的位元組包成 WebSocket 二進位 frame、送到網頁埠的程式。

裡面是同一條 SSH session：同一把主機金鑰、同樣的金鑰登入與 forward 規則。沒有多信任任何東西，也沒有另外的認證訊息，因為認證是在裡面那條 SSH 做的。

每台新裝置都是這樣：精靈和一行指令加入一律裝自動的方式，沒有東西要選。裝了哪一種，會以 `carrier` 事實顯示在通道頁面的「裝置連到 Telepy」分頁：`binary <target>`、`python3` 或 `none`。

#### 裝置拿到哪一種載體

1. **預編的 `telepy-carrier`**（優先）：Rust 寫的靜態執行檔，每次 release 都會為 x86_64、aarch64、armv7、armv6 的 Linux，以及 macOS、Windows 各編一份。
2. **`python3` 加 `telepy-ws.py`**（只用標準函式庫，從 `GET /api/join/telepy-ws.py` 下載）：給沒有預編執行檔的 CPU，例如 MIPS 路由器。

加入腳本的 `--carrier binary|python` 可以指定其中一種。

執行檔怎麼送到裝置上：

- 裝置從你自己的伺服器 `GET /api/join/carrier/<target>` 下載，並用伺服器在 `…/sha256` 公布的 sha256 核對。
- 伺服器是從 release 拿到它的：先用 `SHA256SUMS` 核對 release 的壓縮檔（只接受帶有 Telepy 發行金鑰有效簽章 `SHA256SUMS.sig` 的那一份），再把執行檔解出來。它公布的 sha256 是解出來那個檔案的，所以在 `SHA256SUMS` 裡找不到。
- 某個平台第一次有裝置來要時，伺服器才去 release 頁抓，並快取在 `CARRIER_DIR`（`<DATA_DIR>/carriers`）。`telepy-server fetch-carriers` 可以先全部抓好。
- 網站設定「自動更新裝置載體」打開時（預設開），伺服器每天看一次 release 頁，在背景把較舊的換掉，並通知每位管理員與全站 webhook（`carriers.updated` / `carriers.update_failed`）。
- 在「伺服器狀態 → 相依服務 → 裝置載體」看得到每個平台的版本，也能手動更新。
- 「把新的載體送到裝置上」打開時（也是預設開），已經有載體的裝置也會拿到新版：裝置在線上時，伺服器每天一次經它目前的連線送過去（不需要 SFTP，裝置也不必連得到網頁 port），核對 sha256、試跑一次，最後才改名換上。正在跑的那份照常運作，下次重新連線才用新的。只動 Telepy 裝的那個檔，絕不換成舊版，看不出版本的檔案也不碰；python3 版內容不同時，換回伺服器上的那份。Windows 不准覆蓋正在跑的程式，所以先把跑著的那份改名移開，等它的連線結束後由啟動腳本刪掉。通道頁的**裝置連到 Telepy** 分頁會顯示裝置上的載體、最近一次的結果，以及**檢查更新**按鈕。

裝置有設 HTTP CONNECT 代理時，兩種載體都會走它（`HTTPS_PROXY` 或 `--proxy`，`NO_PROXY` 照樣有效）。加入腳本會把執行當下環境裡的代理寫進包裝腳本，因為服務沒有自己的環境變數。

#### 閘道看到什麼

- 來源 IP 取自 `X-Forwarded-For`。哪幾段算代理，由網站設定 →「伺服器」的「信任的代理層數」（或 `TRUSTED_PROXY_HOPS`）決定；預設的 `auto` 會把右邊的內部位址都當成代理。Traefik 本身只保留 `TRUSTED_PROXY_IPS`（`.env`）列出的代理帶來的這個標頭；其他來源帶來的會被換成 Traefik 實際看到的位址，所以用戶端沒辦法自己填。
- 連接埠記成 0。連線資訊、`accepted` 事件，以及通道清單的 `endpoint.transport` 都記為 `websocket`。
- 連線上限（`GATEWAY_MAX_CONNECTIONS`）是兩個入口合起來算。
- 還沒登入的連線另外有自己的額度，同樣是兩個入口合起來算：同一個來源位址同時最多 64 條，所有來源加起來最多 1,024 條（IPv6 的一段 /64 算一個來源）。超過總數的一半之後，gateway 會隨機丟掉新的連線，越滿丟得越多，做法跟 sshd 的 `MaxStartups` 一樣；裝置重試幾次仍然進得來。連上來卻什麼都不送的連線，20 秒後關掉。裝置一旦登入就不算在這裡，所以一群人敲這個 port，擠不掉已經連著的裝置，也擋不住它們重新連線。這類嘗試在紀錄頁每個位址每分鐘只列前幾筆，其餘的用一行帶過。

#### 筆電走網頁埠

筆電也這樣連，而且沒有東西要選。網頁上的每一個安裝指令（SSH 設定對話框、命令頁的設定步驟）都會先把這台電腦用的預編 `telepy-carrier` 存成 `~/.ssh/telepy-carrier`（Windows 上是 `%LOCALAPPDATA%\telepy\telepy-carrier.exe`，並把這個資料夾加進 PATH：Windows 的 ssh 在 ProxyCommand 裡不認 `~` 也不認 `%d`，所以手動貼上的區塊只寫 `telepy-carrier`，一行指令則寫完整路徑），確認跑得起來，才寫設定；伺服器區塊的 ProxyCommand 帶 `--tcp` 執行它，所以先試 SSH 埠，連不上才走網頁 port。不需要 python3。載體下載不到的話，指令不會動到設定檔。telepy CLI 的 `config install` 寫的是同一件事，只是載體換成 `telepy` 自己。

`telepy ssh / scp / sftp` 不用這支小程式：它們的 ProxyCommand 就是 `telepy` 自己，做法一樣，先走 SSH 埠，連不上才改走網頁埠（見[網頁連接埠還是 SSH 連接埠](./cli-commands.zh-TW.md#網頁連接埠還是-ssh-連接埠)）。

### 自動：先試 SSH 埠

`transport: auto` 是精靈與一行指令加入的預設。

- 載體會拿到 `--tcp <SSH 主機>:<port>`。每次連線都先直接連 SSH 埠，看到閘道的 `SSH-` banner 才算數。
- 連不上（防火牆擋住，或網頁名稱在只轉網頁埠的代理後面），就改走 WebSocket。
- WebSocket 走通後會記住 30 分鐘（暫存目錄裡的一個小檔案），之後又會先試 SSH 埠。
- 走 WebSocket 時，連線的頭 10 分鐘左右還會再試 SSH 埠（第 10 秒、30 秒、70 秒……共六次）。一通，載體就結束這條連線、忘掉 WebSocket，服務幾秒後改從 SSH 埠連回來。原因是伺服器剛重啟時，SSH 埠可能比網頁埠晚幾秒才開（容器前面的 port 轉發比容器之間的網路慢），剛好在這個空檔重連的裝置，不然會一路留在比較慢的那條路上，直到下次斷線。試完這六次就不再試，用到一半的連線不會被切掉。
- 走了哪條路會寫到 stderr，也就是服務的 log 裡。
- 完全沒有載體的裝置（它的 CPU 沒有預編執行檔，也沒有 python3）只走 SSH 埠，加入時會說明。

一行指令加入用的是 `--auto`，註冊時回報實際裝了什麼（`facts.transport`、`facts.carrier`），Telepy 把它存成這條通道的連入方式（`way_in`）。

### 幫已經裝好的裝置換方式

裝置會一直用它裝好時的方式連進來。每台裝置都改成自動之前裝的，可能還只走其中一個連接埠；通道的擁有者和 Admin 在通道頁面（在列表點通道名稱）的 **裝置連到 Telepy** 分頁改。其他到那裡的路：通道「⋯」選單裡的 **裝置連線**，或通道列表上 SSH / SSH over WSS 標籤彈出的視窗。裝置要在線上。

這個分頁會顯示設定的方式、現在實際怎麼連，以及照實際狀況點亮的兩條路示意圖：設成自動、但這時正走網頁埠的裝置，SSH 那條會畫成被擋。看得到通道的人都看得到這部分；只有擁有者和 Admin 會看到下面的按鈕與「裝置上的安裝」。

- 只走一個連接埠的裝置會看到 **改成自動**。網頁上沒辦法換回只走一個連接埠；安裝腳本的 `--via-ssh` / `--via-web` 是給手動執行的人用的。
- 已經是自動的裝置會看到 **重新安裝**：新服務會連伺服器現在的 SSH 主機、用現在的小幫手。改過 SSH 主機之後，或想換上新版載體時很好用。
- 一樣是先接上新的再拆舊的。新服務用新的安裝代號裝在舊的旁邊，Telepy 經它登入成功後才接手，然後才拆掉舊服務和它的小幫手檔案。
- 新服務連不上的話，Telepy 會把它拿掉，一切照舊。所以試試看不會出事，頂多多花一點時間。
- **怎麼連的？** 會打開兩條路的示意圖，兩個「如果」開關分別擋掉 SSH 埠或網頁埠，圖上會顯示裝置最後走哪條。通道列表上的 SSH / SSH over WSS 標籤也能打開同一個對話框。
- 只要 Telepy 看得懂跑通道的服務就能換：systemd、launchd、重連迴圈、OpenWrt 的 procd，以及 Windows 上一行指令裝的、開機就啟動的工作排程。Windows 上要登入才啟動的安裝（在一般視窗加入的）和 `/etc/rc.local` 裡手寫的那一行只會列出來，不會被換：前者換上的新服務得在那個人自己的登入裡啟動，Telepy 碰不到，請在電腦上重新執行一行指令（在系統管理員開的視窗執行會改成開機就啟動，之後就能換）。

### 內建的 SSH client

有些裝置沒有 OpenSSH client（原廠 OpenWrt 只有 Dropbear 的 dbclient），或根本沒有 SSH client。這時由同一支 `telepy-carrier` 自己跑整條通道；Telepy 沒有替這顆 CPU 編 carrier 時，就由 dbclient 跑。裝置沒有 OpenSSH client 時，一行指令加入會選它（`--client builtin`）：

```
telepy-carrier tunnel --identity <key> --known-hosts <file> --server <SSH host>:<port> [--ws <url>] --forward 0:<sshd>
```

- 它自己跟閘道講 SSH：釘住主機金鑰、用金鑰登入、`tcpip-forward` 0。
- 閘道開過來的每條 channel，它都接到裝置的 sshd。
- 它有自己的 30 秒 keepalive；連線一斷就結束，交給服務管理器重新啟動。
- 連入方式（SSH 埠、網頁埠或自動）與 CONNECT 代理都跟上面一樣。服務直接執行 `~/.ssh/telepy-<安裝代號>-ws.bin`。

細節與限制見 [device-join](device-join.zh-TW.md#一之二內建的-ssh-clienttelepy-carrier-tunnel)。

### 自備載體

Telepy 的載體只是小幫手，不是必要條件。任何能把 ssh 的 stdin / stdout 接成一條到閘道的 TCP 連線的程式，都能當裝置的 `ProxyCommand`。

遇到連網頁埠都過不去的網路（依 SNI 過濾、TCP 被限速），通用的通道工具如 [wstunnel](https://github.com/erebe/wstunnel) 不必改 Telepy 就能補上：

1. 在後端的網路上多跑一個 `wstunnel server` 容器，加上 `--restrict-to backend:2222`（再用 `--restrict-http-upgrade-path-prefix` 設一條暗號路徑）。
2. 在 Traefik 把一條路徑導給它。
3. 裝置端寫 `ProxyCommand wstunnel client -L stdio://backend:2222 wss://<host>/<path>`。

裡面仍然是 Telepy 的 SSH：同一組金鑰、同樣的主機金鑰釘選與 forward 規則。

會失去的：

- 閘道看到的對端是 wstunnel 容器，裝置的公網位址只能等每天的探測補上，會晚一點。
- 連入方式的標示會是 SSH，而不是 SSH over WSS。
- 「裝置連到 Telepy」分頁不認得你手動裝的服務。

必須做對的：

- wstunnel server 預設全部放行。沒加 `--restrict-to`，就等於開了一個通往 compose 內網的中繼，guacd 和遠端瀏覽器的 session 管理程式都摸得到。
- Telepy 不內建、也不管理它。wstunnel 的協定在大版本之間會變，所以每台裝置上的 client 得跟著容器一起升級。

### 前面有 L4 代理：PROXY protocol

閘道前面有 L4 代理時（nginx stream、HAProxy `mode tcp`、雲端的 NLB），每條連線看起來都是從代理來的。

把代理列進網站設定 →「伺服器」的「SSH 閘道的 PROXY protocol 來源」，或 `.env` 的 `GATEWAY_PROXY_PROTOCOL_FROM`：

- 填 IP 或 CIDR，用逗號或空白分隔。留空就是關閉。
- `.env` 有設的話以 `.env` 為準，頁面上的欄位會鎖住。
- 之後代理送來的 v1 / v2 header 裡的來源，會在所有地方取代原本的對端：事件、endpoint、誰在使用這條通道、IP 變更告警。

閘道怎麼處理：

- **可有可無、自動判斷**：閘道先偷看第一個 byte。SSH 一定以 `S` 開頭，PROXY header 則是 `P` 或 `\r`。5 秒內什麼都沒收到，就當成在等 banner 的直連客戶端。
- **一個 byte 都不多讀**：讀到 header 結尾就停，後面的 SSH 完全不碰，所以設錯也不會把直連的裝置擋在外面。
- v1 `UNKNOWN` 和 v2 `LOCAL` 沿用原本的對端。header 格式錯，或 5 秒內沒送完，就拒絕並記一筆 `refused_proxy` 事件。只連上就斷的（健康檢查）不記。
- **沒列出的來源，從不讀 header**：否則任何人都能自稱任何 IP，IP 變更告警就沒有意義了。

裝置端的腳本不用改。
