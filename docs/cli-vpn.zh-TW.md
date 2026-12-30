# 裝置的網路：`telepy vpn` 與 `telepy browse`

<p align="center"><a href="./cli-vpn.md">English</a> | <b>繁體中文</b> | <a href="./cli-vpn.ja.md">日本語</a></p>

從你的電腦連到裝置後面的網路：用 `telepy vpn` 連整個網段，或用 `telepy browse` 開一個在裝置網路上的瀏覽器。安裝與登入在 [CLI 指南](cli.zh-TW.md)，目標怎麼寫在[日常指令](cli-commands.zh-TW.md)的開頭。

## 整個網段（VPN）

```sh
telepy vpn box                                         # 全部流量都經過裝置：網站看到的是它的位址
telepy vpn box 192.168.1.0/24                          # 那個網段上的每台機器，直接用它自己的位址連
telepy vpn box --lan-only                              # 只有 Telepy 知道的裝置網段（跟你自己重疊的會略過）
telepy vpn box 192.168.1.0/24 --dns-domain corp.lan    # corp.lan 底下的名稱也通，由裝置去找
telepy vpn box 192.168.1.0/24 --dns-domain corp.lan --dns-server 192.168.1.1   # …或改問那個網路的 DNS 伺服器
telepy vpn box 192.168.1.0/24 --no-carrier             # 只帶 TCP 與 DNS，裝置上什麼都不跑
telepy vpn box --check --probe 192.168.1.20:22         # 先試試看，不需要管理員權限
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

指令裡沒給網段時，全部流量都經過裝置，包含上網，跟多數 VPN 一樣。`telepy vpn` 啟動時會說明；`--all` 是同一件事的明寫。這對你的電腦有什麼影響，見下面的**全部流量都經過裝置**。（v3.1.0 以前的預設是現在的 `--lan-only`。靠舊預設運作的腳本，要加上這個選項或把網段寫出來。）

**只要某些網段。** 直接寫出來（`telepy vpn box 192.168.1.0/24`），或用 `--lan-only`，只走 Telepy 從裝置學到的網段。`--lan-only` 會略過這台電腦自己也在的網段（把自己的區網導走會斷線）；真的要導就自己指定。它只涵蓋裝置自己網卡所在的網段。雲端網路裡的裝置常常能經路由器連到別的子網：要連那些，就不用 `--lan-only`，改成寫出你要的每個網段，或讓全部流量都走裝置。網段裡含有 Telepy 伺服器本身也沒關係：伺服器的位址會走原本的路，VPN 不會把自己的連線導進自己。其他流量（包含網際網路）照舊從這台電腦出去，所以「查我的 IP」的網站看到的還是原本的位址；VPN 起來時 `telepy vpn` 會說這件事。

**全部流量都經過裝置（預設，`--all`）。** 你從裝置出去：網站看到的是裝置的位址，只放行那個位址的服務連得上，裝置連得到的每個子網也都通，不只是它網卡所在的那一段。這台電腦的流量全部用裝置的網路，所以速度以它的上傳頻寬為上限。

- 加兩條路由（`0.0.0.0/1` 與 `128.0.0.0/1`）指向 VPN。預設路由完全不動，所以就算當掉，這台電腦也不會沒有預設路由；按 Ctrl+C 會全部還原。
- 到 Telepy 伺服器的連線走原本的路（每個位址一條主機路由，每 30 秒重查一次），因為 VPN 自己的連線就是連到它。
- 這台電腦直接接著的網段照舊走本機：印表機和路由器都還在。
- 執行期間 IPv6 會被拒絕。不這樣做的話，有 IPv6 的電腦連雙協定的網站時會繞過 VPN，用自己的位址出去。程式會立刻改用 IPv4。這台電腦關掉了 IPv6 時（容器裡很常見）沒有東西要拒絕，VPN 照樣啟動。這台電腦有在用 IPv6、卻收不進 VPN 時，VPN 不會啟動，並且說明原因：不然支援 IPv6 的網站會看到這台電腦自己的位址。加上 `--keep-ipv6` 可以照樣啟動，IPv6 留在你自己的網路。Telepy 伺服器只能經 IPv6 連到時也不會啟動：VPN 自己到伺服器的連線會跟著被拒絕。加上 `--keep-ipv6` 或 `--lan-only` 就能啟動。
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

- **ping**：只要那個帳號不用 root 就能 ping（Linux 看 `net.ipv4.ping_group_range`，macOS 與 Windows 一律可以）；
- **各種 UDP**（NTP、SNMP、syslog、走 UDP 的區網 DNS…），從裝置的位址送出；
- **`--dns-domain` 的名稱由裝置查**，裝置是 Mac 也行。
- **TCP 連線也走在同一條連線裡**（裝置上的 carrier 要是 v2.38.0 或更新的）。每條連線不再各佔你電腦上 `ssh` 的一個位置，也不佔裝置 SSH 伺服器的，所以兩邊的上限都不算（Windows 上 ssh 的 256 個檔案也是）。VPN 一放掉某條連線，裝置那頭就馬上關，就算遠端一直不關也一樣。連不上的連線會說原因：被拒絕、裝置到不了那裡，或沒有回應。用上這個功能時，`telepy vpn` 會說「TCP connections … go through it」；carrier 比較舊的話，TCP 照舊走 ssh 的轉送。裝置的 sshd 限制了轉送（關掉 `AllowTcpForwarding`，或設了 `PermitOpen`）時，TCP 會留在 sshd 的轉送上，讓那些規則照樣算數，並說明一句；`telepy vpn` 啟動時會請裝置連一個沒人用的 port 來判斷。

這不會替裝置安裝任何東西：裝置上沒有 carrier、只有某些裝置安裝時用的 python3 小幫手，或 carrier 比 v2.18.0 舊時，`telepy vpn` 會說明，然後照常只帶 TCP 與 DNS。裝置的服務重新設定一次（通道頁的「裝置連到 Telepy」分頁）就會換上新版 carrier。在這台電腦上，引擎經 127.0.0.1 的一個本機 port 接到那條連線，這個 port 只認一組一次性的通行碼，存在只有你讀得到的檔案裡。

## 裝置網路上的瀏覽器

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
