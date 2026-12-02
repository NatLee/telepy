# `telepy vpn` 這一個月

## 從一個不在裝置上裝東西的 VPN，到它在 macOS、Linux、Windows 上各自的樣子

2026 年 11 月 8 日到 12 月 1 日，`telepy vpn` 從第一個 commit 走到三個系統都能用、可以全流量、也能在 Telepy 伺服器本機上跑。

這篇照時間順序記下每一步為什麼變成現在這樣。中間踩到的坑，大多是上一步自己挖的。

---

## 一開始的限制

`telepy ssh` 進得了裝置，`telepy forward` 轉得了一個埠。接下來被問的是：裝置後面整個 `192.168.1.0/24`，能不能讓這台筆電直接用位址連？瀏覽器、資料庫工具，都照平常那樣用。

一般的答案是在裝置上跑 WireGuard，或至少讓 sshuttle 在裝置上跑一段 Python。這兩個在 Telepy 都不行。裝置那邊的原則一直是不裝、不複製、不執行任何東西：路由器上的 Dropbear 沒有 Python，客戶的伺服器也不想多一個常駐程式。

能用的只有裝置的 sshd 本來就會做的事，也就是 `ssh -D` 的 SOCKS5，一條一條的 `direct-tcpip`。所以 VPN 的兩端都得在這台電腦上，一個人分飾兩角：

```
程式 ──封包──▶ 虛擬網卡 ──▶ 使用者空間 TCP/IP 堆疊 (ipstack)
                                   │ 每條 TCP 一個 SOCKS5 請求
                                   ▼
                         本機 ssh -D ──Telepy 通道──▶ 裝置的 sshd ──▶ 後面的主機
```

虛擬網卡拿 `198.18.0.1/30`。198.18.0.0/15 是 RFC 2544 留給測試的網段，不會撞到誰家的區網；對端 `198.18.0.2` 順便兼任 DNS。

開網卡、加路由要 root，所以程式拆成兩半：登入、ssh、輸出留在一般權限的 `telepy vpn`，特權的部分是 `sudo telepy _vpn`。

第一版只做 macOS 和 Linux，還貼心地留了一個「這台有 sshuttle、裝置有 python3，就交給它」的引擎。這份貼心只活了一天。它要在裝置上跑 Python，正好違反那條原則；而且為了決定要不要用它，還得先去裝置上看一眼 python3 在不在。

同一個 commit 也改了 `--dns-domain`，不再去讀裝置的 `/etc/resolv.conf`。現在的做法是：網域底下的名字由這邊先發一個假位址（`198.18.128.0/17`），連到假位址時用名稱交給 SOCKS5，讓裝置的 sshd 照它自己的方式解析。

從那之後，裝置的紀錄裡只看得到一次帶轉送的 SSH 登入，乾淨得像什麼都沒發生過。

---

## 同一天，lab 量出三件事

第一版能動。但在 container lab 裡實際量了一下，有三個地方不對。

### 每個埠都是開的

連一個沒開的埠，`curl` 會先連上，然後等十秒。要等伺服器先開口的程式，例如 SSH、MySQL，就一路等到自己逾時。

原因是使用者空間的堆疊一看到 SYN 就回 SYN+ACK，那時裝置根本還沒去連。整個網段的每台機器都熱情地說「請進」，進去之後才發現裡面沒人。

修法是把順序反過來：讀網卡的那一端先扣住新連線的 SYN，經裝置真的連上了，才交給堆疊回 SYN+ACK；連不上就回 RST，程式馬上看到「連線被拒」。

等待期間程式自己重送的 SYN 直接丟掉。`ssh -D` 正在重連時則什麼都不回，讓程式之後再送一次。

### 閒置一分鐘就斷

開一個 SSH 到裝置後面的主機，去倒杯水，回來連線已經沒了。

ipstack 的 TCP 閒置逾時預設是 60 秒，改成一週。現在可以泡一壺茶了。

### DNS 過不去

問裝置後面某台 DNS 伺服器的 UDP 查詢過不去，因為 SSH 只帶 TCP。

好在 DNS 伺服器本來就得接受 TCP，所以送往 53 埠的查詢一律改成 DNS over TCP 送過去。

其他 UDP 和 ping 還是過不去，但至少不要讓程式乾等：回一個 ICMP「administratively prohibited」，ping 會直接印出 Packet filtered。

### 附帶發現：Mac 的 sshd 有脾氣

要 Mac 裝置的 sshd 連一個名稱時，它不是回失敗，而是把整條 SSH 連線甩上門，整個 VPN 只好重連。

所以 Mac 裝置配 `--dns-domain` 時，要嘛加 `--dns-server` 改問那個網路自己的 DNS，要嘛直接用位址。

### 當晚補上 `--carrier`

為了讓 ping 和 UDP 也過得去，當天晚上補了 `--carrier`。

用「自動」或「網頁 port」方式加進來的裝置，帳號的 `~/.ssh` 裡本來就有 Telepy carrier。`telepy vpn` 可以多開一條 SSH，請那個 carrier 跑 `vpn-agent`。它只透過那條連線的輸入輸出工作，不寫檔案、不需要 root，連線一斷它就跟著結束，所以仍然不算在裝置上裝東西。

這裡又踩到一個小坑。本機橋接那條連線時用了 `std::io::copy`，Linux 上它會改用 `splice`，而 socket 到 pipe 的 splice 會把每個 frame 留到下一個 frame 來才送。結果一個 ping 要等下一個 ping 來接它，才肯出門。

最後改回最樸素的 read / write 迴圈。

---

## 11 月 24 日：全部流量都走裝置

下一個需求是 `--all`：讓網站看到的是裝置的位址。

### 不碰預設路由

最直覺的做法是換掉預設路由。但這台電腦只要當掉、被 kill 或斷電，預設路由就停在一張已經不存在的網卡上，留下一台連不上網、又看不出原因的電腦。

所以預設路由完全不碰，改加兩條：`0.0.0.0/1` 和 `128.0.0.0/1`。它們比預設路由具體，所以會贏；網卡消失時它們也跟著消失。直接連著的區網比 `/1` 更具體，留在本地。

### VPN 先把自己導進去了

有了 `/1` 之後，第一個被導進 VPN 的就是 VPN 自己。往 Telepy 伺服器的那條 SSH 也在這兩條路由裡，蛇咬到了自己的尾巴。

所以加 VPN 路由之前，先替伺服器的每個位址加一條走原本預設閘道的 `/32`。

要放過的除了 API host，還有生成的 ssh config 裡直接撥號的 `HostName`。只是裝置那一段的 `HostName` 其實是通道別名，不是 DNS 名稱，帶 `ProxyJump` 或 `ssh … -W` 的段落要跳過。這是在真的通道上跑 `--check` 才發現的。

伺服器在 CDN 後面時位址會變，所以每 30 秒重查一次。

### IPv6 從後門出去

只導 IPv4 的話，有 IPv6 的電腦連雙協定網站時，瀏覽器會很樂意走 IPv6，用自己的位址出門，`--all` 就白做了。

所以網卡另外拿一個 `fd00:7e1e::1/64`，加上 `::/1` 和 `8000::/1`：TCP 一律回 RST，其他回 ICMPv6 unreachable。ICMPv6 本身、多播和 RST 不回，免得跟自己吵起來。

雙協定的網站大約 3 ms 就退回 IPv4。後門關得很快。

### 先試再開

同一天也加了 `--check`。它不需要 root：把要導哪些、略過哪些、哪些走原路印出來，再真的開 `ssh -D` 經裝置去連幾台主機。

開 VPN 之前，可以先確認會不會通。

---

## 那台 Mac mini

`--all` 發出去當天，就在託管 prod 的那台 Mac mini 上跑了 `telepy vpn hd-dev --all`。

`curl` 逾時。其他每一台裝置的通道，也一起卡住。

### 這次是回覆出不去

這台電腦就是 Telepy 伺服器。每台裝置的反向通道都是連進來的連線，伺服器的回覆要回到那些裝置的公網位址，而 `/1` 把這些回覆全吸進了 VPN，連 VPN 自己騎著的那條也是。

前一節放過的是「往伺服器去」的流量；這次卡住的，是「伺服器往外回」的流量。

當天先擋下來：認出這台就是伺服器主機（本機 SSH 埠回應的 host key，正是 config 裡釘的那把），在這裡拒絕 `--all`。

但伺服器只是特例。任何同時在服務別人的電腦都會遇到同樣的事。一週後改成通用規則：連進這台電腦的人，回覆照原路回去。

### 怎麼知道誰連進來過

啟動前先讀一次 socket 表（macOS 用 `netstat -anp tcp`，Linux 用 `ss -Htan`）。在聽的埠上已經連著的遠端位址，各給一條走預設路由的 `/32`。自己區網的除外，區網的人絕對不能被導去閘道。

啟動之後新來的人，要從網卡上認出來。這裡用到一個性質：只有被連的一方會送 SYN+ACK，而堆疊扮演的是遠端，本機程式只會對它送 SYN。所以網卡上一出現 SYN+ACK，就代表本機正在回覆一個連進來的人。

堆疊不認得、來源埠又是在聽的埠的 flow，也算進去。

那個封包直接丟掉，讓 TCP 自己重送時走對的路。代價是新來的人第一次連線多等大約一秒。

對方最後一條連線關掉十分鐘後拿掉路由，最多 1024 條。公開的埠每個人都會來掃，不設上限的話，路由表會變成訪客簽到簿。

### lab 一開始很配合地沒壞

在 lab 裡一開始重現不出來。OrbStack 的轉送會把來源改成 bridge gateway，失敗剛好被藏起來。最後在 lab 裡放了一台不做 NAT 的路由器 container，才終於看到它壞掉。

11 月 30 日同一台 Mac mini 再跑一次：utun8 起來，「4 computers connected to this one keep their own path」，`curl ifconfig.me` 是 hd-dev 的位址，其他通道都還在線上。

---

## 12 月 1 日：Windows

在這之前，Windows 上的 `telepy vpn` 只會禮貌地說這裡沒有這個指令，以及可以改用什麼。12 月 1 日決定真的做。

引擎可以共用，但 macOS 和 Linux 上理所當然的東西，到了 Windows 幾乎都要換一種做法。

### 先看兩個 Unix

兩個 Unix 之間的差別，大多只是名字不同：

| | macOS | Linux |
|---|---|---|
| 網卡 | `utunN` | `tun0` 之類 |
| 加路由 | `route -q -n add -net <net> -interface utunN` | `ip route replace <net> dev tun0` |
| 讀預設路由 | `route -n get default` | `ip -4 route show default` |
| 放過一台主機 | `route -q -n add -host <ip> <gw>`，點對點的預設路由改用 `-interface` | `ip route replace <ip>/32 via <gw> dev <if>`，`ppp0` 這類只給 `dev` |
| `--dns-domain` | 每個網域一個 `/etc/resolver/<網域>` | `resolvectl dns` + `resolvectl domain tun0 ~<網域>` |
| socket 表 | `netstat -anp tcp` | `ss -Htan` |

Windows 不在這張表上，因為它幾乎每一格都要重寫。

### 網卡是借來的

Windows 沒有核心內建的 TUN。網卡由 WireGuard 專案的 Wintun 0.14.1 建立，`wintun.dll` 放在 `telepy.exe` 旁邊。

它不是 Telepy 的東西，所以不編進程式，也不進 repo。release workflow 下載官方 zip（zip 的 hash 釘死），取出 amd64 的 DLL 和授權檔；DLL 的 SHA-256 跟程式裡寫死的值不一樣，build 就失敗。

CLI 每次載入前也再核對一次。載入它的是一個有系統管理員權限的程序，旁邊的檔案被換掉就拒絕。

Wintun 的授權只允許跟著使用它的軟體一起散布，所以只放進 Windows 的 zip。從舊版 `telepy update` 上來的人沒有這個 DLL（舊的 updater 只換 exe），這時就從同一版簽過章的發行檔裡拿。

### 只導一個網段，卻接管了全部

第一次在 Windows 上跑，只導一個網段的 VPN，卻把整台電腦的流量都接了過去。

原因是 tun-rs 在 Windows 上會把建網卡時給的對端位址當成預設閘道，順手加一條 `0.0.0.0/0`。在 Unix 上給對端位址再正常不過，到了這裡就變成 bug。

拿掉就好。`198.18.0.2` 本來就在這張網卡的 `/30` 裡，不給對端也到得了。

### 網路 2、網路 3、網路 4

每跑一次，網路設定裡就多一個「網路 2」「網路 3」。照這個速度，一個月後就能數到三位數。

Windows 每看到一張新網卡就建一個設定檔，所以網卡改用固定名稱 `telepy` 和固定 GUID，讓 Windows 認得是同一張。代價是一次只能開一個 VPN。

### netsh 和它的時差

路由用 `netsh interface ipv4 add route … interface=<索引> store=active`，只放在記憶體，網卡消失就一起消失。指名網卡用介面索引，不用名稱。

網卡剛建好的那一瞬間，netsh 會說找不到這個介面。它需要一點時間認識新同事，所以加路由要重試，最多 3 秒。

### 輸出是中文的

讀預設路由和 socket 表時，碰到的是語言問題。這台 Windows 是中文的：`route print` 和 netsh 的輸出都翻譯過，netstat 的 `LISTENING` 變成了「接聽中」。

預設路由改用 PowerShell 的 `Get-NetRoute` 和 `Get-NetIPInterface`，自己印成固定格式。socket 表不看狀態欄，改看遠端位址：遠端是 `…:0` 的，就是在聽。單元測試直接用真的中文 `netstat` 輸出。

netsh 還把錯誤印在 stdout。這只能記住。

`--dns-domain` 在這裡對應 NRPT 規則。結束時清掉，加之前也先清一次，上次被砍掉留下的才不會疊上去。

### 新網卡很吵

實機跑起來之後，終端機開始一行一行印「UDP 不會經過裝置」。

新網卡一出現，Windows 就在上面發 mDNS、LLMNR、SSDP、NetBIOS 和 IGMP，每一個都換到一個拒絕和一行說明。然後 Steam 也來了，對 `198.18.0.0:27036` 廣播，想在一張測試用網卡上找人一起玩。

現在三個系統上的多播和廣播都直接安靜丟掉。Steam 只好自己玩。

---

## 沒有 sudo 的系統

在 Windows 上開網卡要系統管理員，而 Windows 沒有 sudo。最早的版本只能請使用者另外開一個系統管理員的終端機，用起來很彆扭。

### Windows 的提示

`telepy vpn` 先在 127.0.0.1 開一個埠，寫一個 32 bytes 的 token 檔，再用 PowerShell `Start-Process -Verb RunAs -WindowStyle Hidden` 以系統管理員身分啟動 `telepy _vpn`，帶上那個埠和 token 檔的位置。

60 秒內送對 token 的連線才收。

之後兩半之間就靠這條 loopback TCP：特權那半把要印的文字一行一行送過來；`telepy vpn` 關掉寫入端或自己消失，就代表該停了。

### 常駐服務，三個系統一起做

另一條路是常駐服務，裝一次之後就不再問。既然 Windows 要做，就一起做到三個系統：Windows 服務、macOS 的 LaunchDaemon、Linux 的 systemd。

第一次執行時讓使用者選：

| 系統 | 選項 |
|---|---|
| macOS | Touch ID、密碼、服務 |
| Linux | 密碼、服務 |
| Windows | 提示、服務 |

Touch ID 其實還是 sudo，只是在 `/etc/pam.d/sudo_local` 加一行有記號的 `pam_tid`。這會讓整台 Mac 的 sudo 都改用指紋，所以選項裡直接寫明。

一開始 Touch ID 一律排第一，後來它在一台沒有 Touch ID 鍵盤的 Mac mini 上也被推薦，請使用者把手指按在不存在的感應器上。現在先用 `bioutil -c` 確認有登記指紋，才把它列出來。

### root 常駐的規矩

一個以 root 或 SYSTEM 常駐的程式，做錯一點就是送別人一個提權漏洞，所以服務的規矩比別的地方多。

它跑自己那一份程式，放在只有管理員改得了的資料夾，不跑使用者家目錄裡那個 telepy。不然那個帳號底下的任何程式都能把它換掉，然後順理成章變成 root。

要更新時，呼叫方交出發行檔和簽章，服務用編譯在自己裡面的金鑰驗證，而且只接受比自己新的版本。

只有安裝它的帳號能用它。兩邊各存一份隨機金鑰，用 HMAC 對兩個 nonce 互相證明，金鑰本身從不在線路上傳。

送進來的參數也要過濾。例如不收 `--agent-token`：那是一個檔案路徑，服務會用 root 的身分替你去讀它，這種服務沒人該提供。

被砍掉時由系統重新叫起來。路由則早就跟著網卡一起走了。

---

## 發版之後：Ctrl+C

v2.24.0 發出去之後，回報很短：Mac 上 `--all`，按 Ctrl+C，路由還原了，也印了「VPN down.」，然後程序就停在那裡，不走。

它說了再見，人卻還站在門口。

### 安靜的 lab

lab 裡「Ctrl+C 之後路由乾淨」測過很多次，每次都通過。差別在 lab 很安靜，按下去的那一刻沒有任何 TCP 連線開著；真的開著 `--all` 的電腦，一定有。

在 lab 裡加上每輪 40 條連線、並留一條不關，8 次裡就有 5 次卡住。

### gdb 看到的

ipstack 的 TCP stream 被 drop 時，會同步等它自己的背景 task。一個到 runtime 關閉時才被 drop 的 stream，會一直等一個不會再被排程的 task。

修法是讓每條連線的 task 都放進 `JoinSet`，迴圈結束後趁 runtime 還活著，把它們 abort 並等完，最多 3 秒。runtime 本身則用有時限的 `shutdown_timeout` 關閉。

### 順便找到的第二隻

`tokio::signal::ctrl_c()` 寫在 `select!` 的分支裡，每一輪都重新建立。如果 Ctrl+C 剛好跟一個封包同時到，那次按鍵就會遺失。改成在迴圈前註冊一次。

sudo 那條路上，`telepy vpn` 也會關掉引擎的標準輸入，給它一個不靠訊號的停止方式。

v2.24.1 修好，在同一台 Mac mini 上確認過。

---

## 還沒親眼看過的

- **Windows**：Ctrl+C 之後的路由表、直接關視窗、NRPT、`--carrier`、缺 DLL 時的下載。
- **macOS**：啟動後才從網卡認出的連入者、`--dns-domain`、有感應器的 Touch ID。
- **三個系統**：服務跟著一個真正簽章的發行版更新。要等第一個帶服務的版本之後的下一版才測得到。
- **沒有 userland proxy 的 Docker 主機**：轉發出去的 container 回覆不是在聽的 socket，只有 SYN+ACK 的規則抓得到，VPN 啟動前就已經連著的會漏掉。

---

## 回頭看

真正把封包送過去的部分，第一天就能動。後面的時間幾乎都花在別的事情上：沒開的埠要說沒開、回覆要找得到回家的路、在中文的 Windows 上讀懂指令輸出、按下 Ctrl+C 之後要真的結束。

這些都不在 lab 的預設情境裡。它們是在一台兼任伺服器的 Mac mini、和一台裝了 Steam 的中文 Windows 上才出現的。
