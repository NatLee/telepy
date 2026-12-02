# 我只是想連到裝置後面那台印表機

## ——`telepy vpn` 在三個作業系統上的踩雷實錄

> 從「每個埠都開著」到「按了 Ctrl+C 它說 VPN down 然後就不走了」：
> 一個不在裝置上裝任何東西的 VPN，以及它在 macOS、Linux、Windows 上各自欠下的債。

---

## 序章：需求只有一句話

`telepy ssh` 能進裝置、`telepy forward` 能轉一個埠。然後就有人問：裝置後面那整個 `192.168.1.0/24`，能不能讓我的筆電直接用位址連？瀏覽器、資料庫工具、印表機的網頁，全部。

這叫 VPN。這種東西大家都知道怎麼做：裝置上跑一個 WireGuard，或者至少跑個 sshuttle 的 Python。但 Telepy 有一條不能退的原則：**裝置上不裝、不複製、不執行任何東西**。路由器上的 Dropbear 沒有 Python，客戶的伺服器不想多一個常駐程式。

所以手上只有一樣東西：裝置的 sshd 本來就會做的 `direct-tcpip`，也就是 `ssh -D` 那條 SOCKS5。

結論是：VPN 的另一端不存在，所以兩端都要在這台電腦上演完。

---

## 骨架：三個系統共用的那一半

```mermaid
flowchart LR
  A[任何程式<br/>curl / 瀏覽器 / psql] -->|封包| T[虛擬網卡<br/>utun / tun0 / Wintun]
  T --> S[使用者空間 TCP/IP 堆疊<br/>ipstack]
  S -->|每條 TCP 一個 SOCKS5 請求| D[本機 ssh -D<br/>127.0.0.1]
  D -->|經 Telepy 閘道的通道| R[裝置的 sshd<br/>direct-tcpip]
  R --> L[裝置後面的主機]
```

- **虛擬網卡** `198.18.0.1/30`（198.18.0.0/15 是 RFC 2544 的測試網段，誰家的區網都不會用它）。對端 `198.18.0.2` 同時是 DNS 位址。
- **使用者空間堆疊**（ipstack）把網卡收到的 TCP 連線「接起來」，每一條變成一個 SOCKS5 請求，交給本機的 `ssh -D`，再由裝置的 sshd 去連目的地。
- **名稱**：`--dns-domain` 底下的名字，這裡自己發一個假位址（`198.18.128.0/17`，三萬多個），連到假位址時用**名稱**交給 SOCKS5，由裝置的 sshd 照它自己的方式解析。
- **UDP 53** 改成 DNS over TCP 送過去（DNS 伺服器本來就得接受 TCP）。其他 UDP 和 ping 回一個 ICMP「禁止」，讓程式馬上知道，不要乾等。要 UDP 就加 `--carrier`，借用裝置上本來就有的 Telepy carrier。
- **特權那一半**（開網卡、加路由）是 `telepy _vpn`；登入、ssh、輸出都在沒有特權的 `telepy vpn` 這邊。兩半之間怎麼接，每個系統都不一樣，後面講。

這一半是共用的。坑卻是共用的比較多。

---

## 第一章：共用的坑

### 雷 #1：每個埠都開著

第一版在 container lab 裡量，`curl` 一個沒開的埠：連上了，然後等十秒。等伺服器先開口的程式（SSH、SMTP、MySQL）直接等到自己逾時。

原因：使用者空間堆疊看到 SYN 就回 SYN+ACK，那時裝置連都還沒去連。對程式來說，全世界的每個埠都很熱情。

修法是**先連再接**：網卡讀取端把新連線的 SYN 先扣住，經裝置真的連上了才放給堆疊回 SYN+ACK；連不上就回 RST。連線期間程式自己重送的 SYN 丟掉；`ssh -D` 正在重連時什麼都不回，讓程式之後重送的 SYN 再進來。

> 一個 VPN 最基本的誠實：沒開的門要說沒開。

### 雷 #2：閒置一分鐘就斷

開一個 SSH 去裝置後面的主機，去倒杯水，回來連線沒了。資料庫工具也一樣。

ipstack 的 TCP 預設閒置逾時是 60 秒。調成一週。SSH 放一小時也沒事。

### 雷 #3：Apple 的 sshd 不接受名稱

`--dns-domain` 的設計是把名稱交給裝置的 sshd 去解析。對 OpenSSH、Dropbear 都沒問題。對 Mac 裝置：sshd 被要求連一個名稱時，不是回「失敗」，是**把整條 SSH 連線斷掉**。整個 VPN 跟著重連。

所以 Mac 裝置配 `--dns-domain` 要搭 `--dns-server`（問那個網路自己的 DNS）或 `--carrier`（carrier 解析完用位址連）。文件裡有寫，第一次遇到時 CLI 也會說。

### 雷 #4：永遠不要碰預設路由

`--all`（全部流量走裝置）最直覺的做法是換掉預設路由。問題是這台電腦當掉、被 kill、斷電，預設路由就停在一張已經不存在的網卡上，使用者會得到一台連不上網、而且不知道為什麼的電腦。

做法是兩條 `/1`：`0.0.0.0/1` 加 `128.0.0.0/1`。比預設路由更具體，所以會贏；網卡消失時跟著消失，所以當掉也不會留下一台斷網的電腦。直接連著的區網比 `/1` 更具體，留在本地。預設路由一根指頭都沒動過。

### 雷 #5：VPN 把自己的連線導進自己

`--all` 之後，往 Telepy 伺服器的那條 SSH（VPN 本身就騎在上面）也被導進了 VPN。蛇吃尾巴。

修法：伺服器的每個位址加一條 `/32` 走原本的預設閘道，在 VPN 路由**之前**加。伺服器的主機名稱除了 API host，還有生成的 ssh config 裡直接撥號的 `HostName`；但裝置那一段的 `HostName` 其實是通道別名，不是 DNS 名稱，有 `ProxyJump` 或 `ssh … -W` ProxyCommand 的段落要跳過（這是在真的通道上跑 `--check` 才發現的）。伺服器在 CDN 後面時位址會換，所以每 30 秒重查一次。

### 雷 #6：IPv6 從旁邊溜出去

只導 IPv4 的話，有 IPv6 的電腦連雙協定網站時，瀏覽器會很開心地走 IPv6，用自己的位址出去。`--all` 的意義就沒了。

不能只是「不管 IPv6」，要**拒絕**：網卡另外拿 `fd00:7e1e::1/64`，加 `::/1` 和 `8000::/1`，TCP 回 RST、其他回 ICMPv6 unreachable（ICMPv6 本身、多播、RST 不回，免得跟自己吵起來）。雙協定的網站 3 ms 內就退回 IPv4。

### 雷 #7：Telepy 伺服器那台電腦上跑 `--all`

使用者在託管 prod 的 Mac mini 上跑 `telepy vpn hd-dev --all`，`curl` 逾時，而且其他所有裝置的通道一起卡住。

原因：這台電腦在**服務別人**。每台裝置的反向通道都是連進來的連線，伺服器的回覆要回到那些裝置的公網位址，而 `/1` 路由把這些回覆全部吸進 VPN。VPN 自己騎的那條通道也是其中之一。

第一個版本是在伺服器主機上拒絕 `--all`。後來改成通用規則：**連進這台電腦的人，回覆照原路回去**。找出「誰連進來過」有三種方式，每找到一個就加一條 `/32` 走預設路由：

1. 啟動前讀 socket 表（macOS `netstat -anp tcp`、Linux `ss -Htan`），在聽的埠上已經連著的遠端位址，排除自己區網的（區網的人絕不能被導去閘道）。
2. 從網卡讀到 **SYN+ACK**：只有被連的一方會送 SYN+ACK，而堆疊扮演的是遠端，本機程式只會對它送 SYN。所以網卡上出現 SYN+ACK，就是本機在回覆一個連進來的人。
3. 堆疊不認得的 flow，來源埠是在聽的埠（清單每 5 秒重讀）。

那個封包丟掉，讓 TCP 自己重送走對的路，所以新來的人第一次連線多等約一秒。對方最後一條連線關掉十分鐘後拿掉路由，最多 1024 條（公開的埠每個人都會來掃）。

lab 裡第一次重現不出來：OrbStack 自己的轉送會把來源改成 bridge gateway，失敗就被藏起來了。最後在 lab 裡放了一台**不做 NAT 的路由器 container** 才看到。

> 任何全流量的設計都要先問一句：這台電腦上還有誰在接別人打進來的電話？

### 雷 #8：Ctrl+C 之後它說 VPN down，然後就不走了

v2.24.0 發出去之後，使用者在 Mac 上 `--all`，按 Ctrl+C：路由還原了，印了「VPN down.」，然後程序就停在那裡，永遠。

lab 測過很多次「Ctrl+C 後路由乾淨」，每次都過。因為 lab 很安靜，按下去的那一刻沒有任何 TCP 連線開著。真的開 `--all` 的電腦則永遠有。

在 lab 裡加上壓力（每輪 40 條連線、留一條不關）才重現，8 次裡 5 次卡住。用 gdb 看：**ipstack 的 `IpStackTcpStream` 被 drop 時會同步等它自己的背景 task**（`block_in_place` + `Handle::block_on`），而一個在 runtime 關閉時才被 drop 的 stream，會等一個再也不會被排程的 task。

順便抓到的第二隻：`tokio::signal::ctrl_c()` 寫在 `select!` 的分支裡，每一輪都重新建立，Ctrl+C 跟封包同時到時，那次按鍵就不見了。

修法：

- 每條連線的 task 放進 `JoinSet`，迴圈結束後在 runtime 還活著時 abort 並等完（最多 3 秒）。
- runtime 用 `shutdown_timeout(2 s)` 關，不再直接 drop。
- 訊號在迴圈前註冊一次，餵進 channel。
- 重查 bypass 主機的 DNS 不握著還原需要的那把鎖（網路已經斷了，resolver 會等很久）。
- sudo 那條路上，`telepy vpn` 也關掉引擎的標準輸入（`--stop-stdin`）：一個不需要訊號的停止方式。

> 教訓：任何會帶流量的東西，「停止」的測試要在流量還在跑、而且有連線開著的時候做。安靜的 lab 只會證明安靜的時候沒問題。

### 雷 #9：瀏覽器的 QUIC 讓終端機變成跑馬燈

`--all` 底下瀏覽器每個網站都先試 QUIC（UDP 443），每個都換來一行「UDP 不會經過裝置」。改成全部目的地共用，一分鐘一行。

### 雷 #10：Linux 的 splice 把 ping 吃掉一半

`--carrier` 的橋接（本機 127.0.0.1 ↔ 第二條 SSH 的 stdin/stdout）一開始用 `std::io::copy`。Linux 上它會用 `splice`，而 socket 到 pipe 的 splice 會把每個 frame 留到下一個 frame 來才送。結果是一個 ping 要等下一個 ping 才到裝置。改成最樸素的 read / write 迴圈。

---

## 第二章：macOS 與 Linux 怎麼做

兩個 Unix 長得很像，差在名字。

| | macOS | Linux |
|---|---|---|
| 網卡 | `utunN`（系統配號） | `tun0` 之類 |
| 加網段路由 | `route -q -n add -net <net> -interface utunN` | `ip route replace <net> dev tun0` |
| IPv6 拒絕 | `route … add -inet6 -net ::/1 -interface utunN` | `ip -6 route replace ::/1 dev tun0` |
| 讀預設路由 | `route -n get default`（`gateway:`、`interface:`） | `ip -4 route show default`（第一行 = metric 最小） |
| bypass 主機 | `route -q -n add -host <ip> <gw>`；點對點的預設路由（`gateway: link#24`）改用 `-interface` | `ip route replace <ip>/32 via <gw> dev <if>`；`ppp0` 這種沒 gateway 的就只給 `dev` |
| `--dns-domain` | 每個網域一個 `/etc/resolver/<網域>`，`nameserver 198.18.0.2` | `resolvectl dns tun0 198.18.0.2` + `resolvectl domain tun0 ~corp.lan` |
| 讀 socket 表 | `netstat -anp tcp` | `ss -Htan` |
| 管理員權限 | sudo（密碼）、Touch ID、或服務 | sudo（密碼）、或服務 |
| 服務 | LaunchDaemon `info.natlee.telepy.vpn` | `telepy-vpn.service`（沒有 systemd 就拒絕） |
| 服務的程式放哪 | `/Library/PrivilegedHelperTools/telepy-vpn` | `/usr/local/lib/telepy-vpn` |

幾個值得多講一句的：

- **兩半怎麼接**：sudo 那條路是 `sudo -- telepy _vpn … --stop-stdin`，sudo 自己在終端機上問密碼，標準輸入是一條 pipe，`telepy vpn` 關掉它就是叫引擎停。SIGTERM 也照送（sudo 1.9.16 會轉過去），30 秒後強制。
- **Touch ID**：其實還是 sudo，只是在 `/etc/pam.d/sudo_local`（macOS 14 以後）加一行做了記號（`added by telepy vpn`）的 `pam_tid`。這會替**整台 Mac 的 sudo** 開啟指紋，所以選項裡直接寫明。換回密碼時只拿掉我們那一行。
- **沒有指紋就別推薦指紋**：一開始 Touch ID 一律排第一，使用者在沒有 Touch ID 鍵盤的 Mac mini 上看到它被推薦。現在用 `bioutil -c` 看有沒有登記的指紋，有才列出並當預設。
- **systemd-resolved 以外的 Linux**：`--dns-domain` 靠 `resolvectl`，沒有它的發行版就沒有分網域 DNS。這是已知的邊界，不是 bug。

---

## 第三章：Windows 怎麼做

Windows 的版本一開始是「在 Windows 上說這裡沒有 vpn，以及有什麼可以用」。後來還是做了，然後付了學費。

### 網卡：Wintun，不是我們的

網卡由 WireGuard 專案的 **Wintun 0.14.1** 建立，`wintun.dll` 放在 `telepy.exe` 旁邊。

- **不編進去、不 commit**。release workflow 下載官方 zip（zip 的 hash 釘死），取出 `bin/amd64/wintun.dll` 和授權檔，DLL 的 SHA-256 跟程式裡的 `wintun::SHA256` 不一樣就整個 build 失敗。
- CLI **每次載入前**也核對同一個 hash。載入它的是一個有系統管理員權限的程序，旁邊的檔案被換掉就拒絕，絕不默默換回去。
- Wintun 的授權只允許「跟著透過 `wintun.h` 使用它的軟體一起散布」，所以只放進 Windows 的 zip，`NOTICE` 有記。
- 從舊版 `telepy update` 上來的人沒有這個 DLL（舊的 updater 只換 exe）：`wintun::ensure` 從同一版**簽過章**的 Telepy 發行檔裡拿。之後 `telepy update` 也會把它放好。

### 雷 #11：只導一個網段，結果全部流量都被搶走

Linux、macOS 上，建網卡時給一個對端位址是很正常的事。tun-rs 在 Windows 上會把這個對端位址當成**預設閘道**，順手加一條 `0.0.0.0/0`。一個只想導 `192.168.1.0/24` 的 VPN，就這樣接管了整台電腦。

修法：Windows 上不給對端。`198.18.0.2` 本來就在這張網卡的 `/30` 裡，on-link 直接到得了。

### 雷 #12：每跑一次就多一個「網路 2、網路 3、網路 4…」

Windows 每看到一張新網卡就建一個網路設定檔。每次執行 VPN 都是新網卡，設定檔就一直長。

網卡用固定名稱 `telepy` 加固定 GUID，Windows 就認得它是同一張。代價是一次只能開一個 VPN，反正服務那邊本來也只允許一個。

### 雷 #13：網卡剛生出來，netsh 不認識它

指令用**介面索引**（`dev.if_index()`）指名網卡，不用名稱。路由用 `netsh interface ipv4|ipv6 add route prefix=… interface=<idx> store=active`：只放在記憶體，絕不 persistent，網卡消失就一起消失。

但網卡剛建好的那一瞬間，netsh 會說找不到這個介面。所以加路由要重試，最多 3 秒（`run_cmd_settled`）。刪 bypass 路由時 netsh 又一定要介面，所以拿預設路由的那張。

### 雷 #14：輸出跟著系統語言走

`route print`、netsh 的輸出都會翻譯。使用者的 Windows 是中文。

- **預設路由**改用 PowerShell 的 `Get-NetRoute` + `Get-NetIPInterface`，自己印成 `metric nexthop ifindex`，不解析人看的表格。
- **socket 表**用 `netstat -an`，但狀態欄那個「LISTENING」會變成「接聽中」。改看遠端位址：**遠端是 `…:0` 的就是在聽**。單元測試用的是真的中文 `netstat` 輸出。
- netsh 的錯誤訊息印在 stdout，不是 stderr。這個就只能記住了。

### 雷 #15：新網卡一出生就開始大喊

Windows 在新網卡上會立刻發 mDNS、LLMNR、SSDP、NetBIOS、IGMP，每一個都換來一個拒絕和一行說明。實機跑的時候 Steam 也加入，對 `198.18.0.0:27036`（這張網卡那一段的網路位址）廣播找同好。

現在所有系統上的多播和廣播（含網卡自己那段的網路與廣播位址）都安靜丟掉。

### 其他 Windows 版的對應

- **`--dns-domain`** = NRPT 規則（`Add-DnsClientNrptRule -Namespace '.corp.lan' -NameServers '198.18.0.2' -Comment 'telepy vpn'`），結束時與加之前都清掉，所以上次被砍掉留下的不會疊上去。
- **同網段的 DNS 伺服器**從 `Get-DnsClientServerAddress` 拿。
- **停止** = Ctrl+C、Ctrl+Break、或直接關視窗（`tokio::signal::windows`）。引擎先呼叫 `vpn_stop_now`，免得 `keep_socks` 看到 Ctrl+C 一起殺掉的 ssh 又熱心地把它重連回來。

### 沒有 sudo 的世界

Windows 沒有 sudo，管理員權限只有兩條路：

**Windows 的提示（UAC）**：`telepy vpn` 在 127.0.0.1 開一個埠，寫一個 32 bytes 的 token 檔，用 PowerShell `Start-Process -Verb RunAs -WindowStyle Hidden` 以系統管理員身分跑 `telepy _vpn … --control <addr> --control-token <file>`（exit 1223 = 使用者按了「否」）。60 秒內送對 token 的那條連線才收。之後兩半之間就是一條 loopback TCP：特權那半送文字行過來，`\x01` 開頭的是錯誤；`telepy vpn` 關掉寫入端或自己消失，就是叫它停。

**服務**：Windows 服務 `TelepyVpn`，以 LocalSystem 執行。這條路三個系統共用同一個核心，所以放到下一章。

已經是系統管理員的終端機就在同一個程序裡跑，什麼都不問。

---

## 第四章：常駐的服務（三個系統共用，但每個都要小心）

一個以 root / SYSTEM 常駐的程式，做錯一點就是送別人一個提權漏洞。使用者接受它的條件是：telepy 自己能拿掉、`telepy doctor` 會檢查、跟著 `telepy update` 更新、被砍掉不會再要第二次權限。另外幾條是安全上自己加的：

- **跑自己那份程式**，放在只有管理員改得了的資料夾（`%ProgramFiles%\Telepy`、`/Library/PrivilegedHelperTools/telepy-vpn`、`/usr/local/lib/telepy-vpn`）。絕不跑使用者家目錄裡那個 telepy，不然那個帳號的任何程式都能把它換掉，然後變成 root。
- **只換成簽過章、而且比較新的版本**：呼叫方遞上 `SHA256SUMS`、簽章和壓縮檔，服務用**編譯在自己裡面**的發行金鑰驗（不看 `TELEPY_RELEASE_KEYS`），跑新程式的 `--version`，不比自己新就拒絕。要降版請重新 `install`，也就是重新給一次權限。換完以非零狀態結束，讓系統把它叫起來（Windows 先把執行中的 exe 改名移開）。
- **只有安裝的帳號能用**：隨機 32 bytes 金鑰加一個埠（20000–29999），一份在帳號的設定資料夾（0600），一份在服務旁邊（0600 root；Windows 用 `icacls` 依 SID 只留 SYSTEM 與 Administrators，**先設權限再寫內容**）。兩邊用 HMAC-SHA256 對兩個 nonce 證明自己有金鑰，服務先證明，金鑰本身從不上線。
- **請求要過濾**：一行 JSON `{proto, argv}`，只收認得的 flag；`--socks` / `--agent` 只能是 loopback；不收 `--agent-token`（那是一個檔案路徑，服務會用 root 身分替你讀它），token 改成直接帶 `--agent-token-hex`；不收 `--control`。
- **被砍了**：Windows 的失敗動作（1 / 5 / 30 秒，連非當掉的結束也算）、launchd `KeepAlive`、systemd `Restart=always`。路由跟網卡一起走了，啟動時清掉 `old-*` / `new-*` 殘檔，Windows 上再清一次殘留的 NRPT 規則。

---

## 一張對照表

| | macOS | Linux | Windows |
|---|---|---|---|
| 網卡 | utun（核心內建） | /dev/net/tun | Wintun（`wintun.dll`，hash 核對） |
| 對端位址 | 有 | 有 | **沒有**（會變成預設閘道） |
| 路由工具 | `route` | `ip route` | `netsh … store=active`（重試 3 秒） |
| 讀預設路由 | `route -n get default` | `ip -4 route show default` | PowerShell `Get-NetRoute` |
| 讀 socket 表 | `netstat -anp tcp` | `ss -Htan` | `netstat -an`，遠端 `:0` = 在聽 |
| 分網域 DNS | `/etc/resolver/` | `resolvectl` | NRPT |
| 權限（第一次問） | Touch ID（有指紋時）／密碼／服務 | 密碼／服務 | UAC 提示／服務 |
| 兩半之間 | sudo + stdin pipe | sudo + stdin pipe | loopback TCP + token |
| 服務 | LaunchDaemon | systemd | Windows 服務（LocalSystem） |
| 停止 | Ctrl+C、SIGTERM、stdin 關閉 | 同左 | Ctrl+C、Ctrl+Break、關視窗、loopback 關閉 |

---

## 還沒親眼看過的

寫在這裡，下次有人回報時先查這幾個：

- **Windows**：Ctrl+C 之後的路由表、關視窗、`--dns-domain`（NRPT）、`--carrier`、缺 DLL 時的下載、`telepy update` 放 DLL、連進來的人的例外路由、服務金鑰檔的 ACL 用肉眼確認。
- **macOS**：啟動後才從網卡學到的連入者、Ctrl+C 之後的清理（`--all` 情況下）、`--dns-domain`、`--carrier`、有感應器的 Mac 上的 Touch ID。
- **全部**：服務跟著一個**真的**簽章發行版更新（要等第一個帶服務的版本之後的那一版才測得到）、十分鐘移除與 1024 上限在真實流量下的表現、30 秒的 bypass 重查。
- 沒有 userland proxy 的 Docker 主機：轉發出去的 container 回覆不是在聽的 socket，只有 SYN+ACK 規則抓得到，VPN 啟動前就連著的會漏。

---

## 尾聲

回頭看，這些坑大多不在「怎麼把封包送過去」，而在「封包送過去以外的所有事情」：沒開的埠要說沒開、回覆要找得到回家的路、停下來要真的停、Windows 要用中文跟它講話。

最貴的三課：

1. **安靜的 lab 只會證明安靜的時候沒問題。** 停止、清理、逾時，要在有流量、有連線開著的時候測。
2. **全流量之前，先數一數這台電腦在服務誰。** 尤其當這台電腦就是 Telepy 伺服器本身。
3. **別相信人看的輸出。** 會翻譯的表格、印在 stdout 的錯誤、偷偷變成預設閘道的對端位址；能拿結構化資料就拿，拿不到就用真機的輸出寫測試。

至於那台印表機，它現在連得到了。卡紙的問題 VPN 幫不上忙。
