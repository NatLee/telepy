# 遠端桌面：疑難排解與參考資料

<p align="center"><a href="./remote-desktop-reference.md">English</a> | <b>繁體中文</b> | <a href="./remote-desktop-reference.ja.md">日本語</a></p>

遠端桌面連不上或不對勁時怎麼辦、給管理員的網站設定與 guacd，以及底下怎麼運作與 API。操作方式請看[遠端桌面](remote-desktop.zh-TW.md)、[連線中的操作](remote-desktop-using.zh-TW.md)與[在瀏覽器裡用 RustDesk](remote-desktop-rustdesk.zh-TW.md)。

## 疑難排解

### 一按連線就失敗

Telepy 會在畫面出來之前先把通往桌面的路打通，所以大部分問題在你按下「連線」的那一刻就會出現：

| 頁面上寫 | 怎麼辦 |
|---|---|
| 裝置離線 | 它到 Telepy 的通道沒連上，先讓裝置回來。 |
| 裝置不接受 Telepy 用某帳號登入的金鑰 | 把 Telepy 的服務金鑰加到那個帳號的 `authorized_keys`。 |
| 裝置的 SSH 伺服器不允許轉發 | 在它的 `sshd_config` 設 `AllowTcpForwarding yes`，再重新啟動 sshd。 |
| 裝置出示了不同的 SSH 主機金鑰 | 先到通道頁面的「金鑰與身分」核對，確認後再信任。 |
| 裝置連不到某個位址 | 確認 RDP / VNC 伺服器有在執行，而且在那個埠上等待連線。 |
| 遠端桌面的名額都在使用中 | 網站的上限滿了，稍等一下再試。 |
| 這台伺服器關閉了遠端桌面 | 管理員把它關了。 |
| Telepy 的桌面引擎（guacd）沒有在執行 | 請管理員把它啟動。 |
| 桌面拒絕了登入 | 確認使用者、密碼和網域。 |
| ……接了連線又直接關掉，沒有像遠端桌面伺服器那樣回應 | 那個埠上沒有會講 RDP 的程式。請啟動 RDP 伺服器（Linux 用 xrdp；Windows 在「設定 → 系統 → 遠端桌面」開啟，家用版沒有這項）。 |
| ……是 SSH 伺服器／網頁伺服器，不是遠端桌面伺服器 | 埠號錯了：RDP 通常是 3389。 |
| 遠端桌面伺服器有回應 Telepy 的檢查，但在登入的時候斷了 | 它確實是 RDP 伺服器；請檢查帳號、密碼，以及它允許的安全層（NLA、TLS）。 |

**guacd 開始之前，Telepy 會先自己檢查 RDP 的埠。** 只要沒有 RDP 伺服器正常回應，guacd 都會說「Server refused connection (wrong security type?)」：埠上沒東西、接了就斷、是別的服務，全是同一句，所以問題很少真的出在安全類型。Telepy 會先經通道送出 RDP 的第一個訊息，說清楚是哪一種情況；是 RDP 伺服器的話，就把它要求的安全層（NLA、TLS）記在日誌那一行。

**WSL 裝置：** 如果裝置是 Windows 裡的 WSL，連的是 WSL 裡的 `127.0.0.1`。那裡只有 WSL 裡跑的 RDP 伺服器會回應；用 WSL 的 mirrored 網路時，也可能連到 Windows 本機的遠端桌面（要先開啟）。要用 Windows 的桌面，請把 Windows 的區網位址加成區網主機、連那個位址；要用 WSL 裡的桌面，就在 WSL 裡跑 xrdp，用另一個埠（例如 3390）。頁面從裝置資訊看到 WSL 核心時，會直接提醒你。

### 畫面或字太小

- 用「符合視窗」，不要用「只縮小不放大」。
- 開了「HiDPI」而遠端是 xrdp 或 VNC 的話，把它關掉：這些伺服器不會把介面放大。
- 固定大小的 RDP 會被縮進框裡，改成「跟著視窗」。

### 中文或日文打不進去

試試「鍵盤 → 送出文字…」。如果是 Linux 上的 RustDesk，確認 RustDesk 執行時有設定語系（`LANG`）：在 C 語系下它會拒收多位元組文字，日誌裡會出現 `Invalid multi-byte sequence encountered`。這是裝置那邊的環境問題，Telepy 這頭修不了。

### RustDesk 連不上

- **21118 埠沒有回應**：RustDesk 沒開，或「啟用 IP 直接存取」沒打開。
- **密碼被拒絕**：用固定密碼，並確認密碼設定不是「使用一次性密碼」。
- **沒有畫面可以顯示，或畫面全黑**：沒有人登入桌面工作階段，或（Mac 上）沒給「螢幕錄製」/「輔助使用」權限。
- **引擎起不來**：瀏覽器需要 WebCodecs（新版的 Chrome、Edge 或 Safari）。

聲音的問題請看[開了聲音卻聽不到？](remote-desktop-using.zh-TW.md#開了聲音卻聽不到)。

### 連線為什麼斷了？

連線結束時，頁面會告訴你原因。下面是背後的代碼：

| 代碼 | RDP / VNC | RustDesk |
|---|---|---|
| 4404 | 連線或它的票證無效或過期 | 票證無效或過期 |
| 4403 | 你已經沒有權限（通道或裝置帳號） | 被權限或登入守門擋下 |
| 4011 | 連不上 guacd，或握手失敗 | — |
| 4013 | guacd 斷線，或送來壞掉的資料 | 裝置關掉了連線 |
| 4014 | 伺服器結束：閒置或被停止 | 被伺服器停止；檔案連線另外會因為畫面結束、檔案傳輸被關、或被新的一條取代而結束 |
| 4400 | 瀏覽器送了看不懂的東西 | 協定錯誤 |
| 4009 | 從「即時連線」被結束（原因會寫是誰），或失去權限（`Telepy (access changed)`）。原因的開頭是代碼 | 同左，但原因裡沒有代碼 |
| 4010 | 開它的那個瀏覽器登入被登出（原因：代碼，後面接 user / admin / logout / reuse / disabled） | 同左，但原因裡沒有代碼 |
| 4020 | VNC：伺服器要用使用者和密碼登入，但沒有填使用者 | — |
| 4021 | VNC：伺服器只提供 RSA-AES，Telepy 用不了 | — |
| 4022 | VNC：伺服器拒絕了使用者或密碼 | — |

guacd 自己的錯誤，例如 0x0203 / 0x0301（RDP 登入被拒），頁面會翻譯出來，並標出卡在哪一段。

## 給管理員

### 網站設定

網站設定 → 遠端桌面：

| 設定 | 預設 | 作用 |
|---|---|---|
| 允許遠端桌面（`desktop_enabled`） | 開 | 關掉就不能開新的連線，已開著的不受影響。 |
| 同時桌面數上限（`desktop_max_sessions`） | 4 | 整個網站合計，RDP / VNC 和 RustDesk 一起算，正在開的也算。0 = 不限。 |
| 桌面閒置逾時（`desktop_session_idle_timeout`） | 900 秒 | 多久沒有鍵盤、滑鼠或剪貼簿輸入就斷線。0 = 不斷。只管 RDP / VNC。 |
| 桌面剪貼簿上限（`desktop_clipboard`） | both | 最多能開到哪個方向：`both` / `to_remote` / `off`。每個人在這個範圍內自己選。遠端瀏覽器也照這個上限。 |
| 解析度上限（`desktop_max_resolution`） | 2560 | 長邊的像素數（640–16384）。超過就等比縮小，連線時和連線中都一樣。 |
| RustDesk 檔案傳輸（`desktop_file_transfer`） | 開 | 關掉會隱藏「檔案」面板、讓中繼拒絕檔案傳輸的登入，並關掉開著的檔案連線。 |

### 執行 guacd

`docker-compose.yml` 用 `guacamole/guacd:1.6.0` 跑 `guacd` 服務，它只在一個內部網路（`telepy-desktop-${PROJECT_NAME}`）上，而那個網路只有 backend 跟它共用。相關的環境變數有兩個：

- `GUACD_ADDR`：backend 去哪裡找 guacd（預設 `guacd:4822`）。
- `DESKTOP_CALLBACK_HOST`：guacd 連回 backend 時用的名字（compose 裡是 `backend`；沒設就用容器的 `HOSTNAME`）。

## 底下怎麼運作

用白話講，一次 RDP / VNC 連線是這樣走的：

1. 瀏覽器請 Telepy 開始。Telepy 檢查你的權限，然後馬上經由裝置把通往桌面的路打通，所以「裝置離線」或「那個埠沒人回應」會立刻出現。瀏覽器拿到一張一次性的票證，60 秒內有效。
2. 瀏覽器拿票證開 WebSocket。Telepy 再檢查一次，在伺服器上透過 guacd 登入桌面（密碼不會再傳回瀏覽器），再把 guacd 接到第 1 步打通的那條路。
3. 畫面往瀏覽器流，鍵盤、滑鼠和剪貼簿往回流。瀏覽器只能送輸入，不能自己對 guacd 下其他指令。

guacd 在一個只有 backend 進得去的內部網路上，它也從來不直接連裝置。每次連線，guacd 會連回 backend 上一個只用一次的埠，backend 再把它接進裝置現有 SSH 連線上的一條通道。到了裝置那邊，sshd 會連 `127.0.0.1:<port>`（裝置自己的桌面），或區網電腦的位址，跟 `ssh -J` 和區網掃描用的是同一套機制。

在瀏覽器裡連 RustDesk 則不太一樣。RustDesk 的引擎（社群把 RustDesk 網頁版用 TypeScript 移植過來的版本，AGPL-3.0，隨 Telepy 一起提供）以為自己在跟 ID 伺服器和中繼伺服器說話，其實兩條都接到 Telepy 上的同一個 WebSocket，Telepy 再把中繼那一半交給裝置的 IP 直接存取埠。Telepy 自己不跑任何 RustDesk 伺服器。

這一節接下來是給 API 使用者和貢獻者的參考資料。

<details>
<summary>架構圖（RDP / VNC）</summary>

```
瀏覽器（guacamole-common-js）
  │ wss /ws/desktop/<session>/?ticket=…&width=&height=&dpi=   子協定 guacamole；票證 60 秒、只能用一次
  ▼
backend（桌面 WebSocket）
  │  瀏覽器 → guacd：只放行 key / mouse / touch / size / sync / nop / disconnect / clipboard / blob / end / ack
  │  guacd → 瀏覽器：直接轉送（長度依兩端重新編碼：guacd 數碼點，瀏覽器數 UTF-16 單位）
  │  TCP guacd:4822：Guacamole 握手在 backend 做完，帳密不會回到瀏覽器
  ▼
guacd 容器（內部網路，只跟 backend 共用）
  │  連回 backend 上這次連線專屬的 rendezvous 埠（只收 guacd 的位址、收到一條就關）
  ▼
backend 橋接
  │  雙向複製 ⇄ 裝置共用 SSH 連線上的一條 direct-tcpip 通道（不占 session 名額）
  ▼
裝置 sshd ──► 127.0.0.1:<port>（裝置自己的桌面）或 <區網位址>:<port>（區網裡的電腦）
```

握手完成後，backend 會先送 `0.,<uuid>;`（guacamole-common-js 收到這個才會把 tunnel 標成開啟），再把握手期間已經讀進來的指令送出去（guacd 常把 `ready` 和第一批畫面塞在同一個封包）。

</details>

<details>
<summary>API 參考</summary>

**RDP / VNC**

- `POST /api/reverse/server/{id}/desktop/start`，內容 `{protocol, username?, port?, lan_host_id?, login?, password?, domain?, credential_id?, quality?, clipboard?, audio?, resize?}`。
  - 檢查：遠端桌面有開、你對這條通道有 VIEW、敏感通道的 step-up、`username` 在你能用的裝置帳號裡（沒帶就用預設的）、區網主機屬於這條通道，以及網站上限。
  - 錯誤：502 `device_offline` / `device_auth` / `host_key_changed` / `forwarding_disabled` / `target_unreachable` / `device_unreachable`；503 `desktop_disabled` / `desktop_busy`；已存的登入屬於別的目標時，`credential_id` 欄位錯誤；`audio` 不是布林值時也是欄位錯誤。
  - 回傳 `{session_id, ws_path, ticket, expires_in, protocol, clipboard, clipboard_limit, quality, audio, resize, max_resolution, target, username}`。`clipboard` 和 `audio` 是實際生效的值（VNC 的 `audio` 一律是 `false`）。
  - 沒帶 `clipboard` 就用你的個人設定，再套上網站的上限。`credential_id` 會取代 `login` / `password` / `domain`。
  - `quality`：`auto` / `speed` / `sharp`。`resize: false` = 固定大小；VNC 帶 `resize: true` 則是請伺服器跟著視窗改大小。
- `/ws/desktop/<session>/?ticket=…&width=&height=&dpi=`：WebSocket，子協定 `guacamole`。關閉代碼也會放進關閉原因，因為 guacamole-common-js 只讀原因。
- `POST /api/reverse/server/desktop/{sid}/stop`：結束連線（4014）。
- `GET /api/reverse/server/{id}/desktop/screens?username=`：裝置的螢幕，關卡跟 start 一樣。回傳 `{os, source, screens: [{name, x, y, width, height, primary}], username}`；查不到不算錯誤（`screens: []`）。
- `GET /api/reverse/server/{id}/desktop/probe?port=&username=&lan_host_id=`：從裝置檢查某個埠有沒有回應。關卡和路徑都跟 start 一樣，連上就馬上關；不看 `desktop_enabled`。

**RustDesk**

- `POST /api/reverse/server/{id}/rustdesk/start`，內容 `{username?, port?, lan_host_id?, credential_id?, clipboard?}`。關卡跟桌面的 start 一樣；網站上限把 RDP / VNC 和 RustDesk 合起來算。回傳 `{session_id, ws_path: "/ws/rustdesk/{sid}/", ticket, expires_in, target, username, clipboard, clipboard_limit, file_transfer}`，帶了 `credential_id` 時另外有 `password`。
- `/ws/rustdesk/{sid}/?ticket=`：引擎連進來的 WebSocket（會連兩次）。
- `POST /api/reverse/server/rustdesk/{sid}/stop`：結束連線（4014）。
- `POST /api/reverse/server/rustdesk/{sid}/files`：在已連上的畫面連線底下開一條檔案連線。409 `not_connected`、503 `file_transfer_disabled` / `desktop_disabled`、502 同 start。

**已存的登入**

- `GET /api/credentials`（可用 `tunnel_id` / `lan_host_id` / `protocol` 篩選）、`POST`、`PATCH /api/credentials/{id}`、`DELETE`。只有本人能用。
- 欄位：`protocol`（`rdp` / `vnc` / `rustdesk`；`ssh` 那種屬於終端機）、`tunnel_id`、選填的 `lan_host_id` / `port`、`label`、`login`（RustDesk 留空）、`domain`，以及密碼。回應只有 `has_password`（`ssh` 那種另有 `has_key`），永遠不回傳密碼。

**你的偏好**（`/api/user/settings`）

- `desktop_clipboard`：`both` / `to_remote` / `off`；回應裡另有唯讀的 `desktop_clipboard_limit`（網站的上限）。
- `desktop_display`：一個 JSON 物件 `{scale, percent, resolution, width, height, hidpi, vnc_resize, quality, audio}`。`scale` 是 `fit` / `shrink` / `actual` / `custom`。不認得的欄位或超出範圍的值是欄位錯誤，`percent` 會夾在 25–400，空的代表還沒選過。登入時以帳號上的值為準；帳號還沒有的話，就拿這個瀏覽器之前的選擇上傳。

</details>

<details>
<summary>實際向 guacd 要了什麼</summary>

| 選擇 | 送給 guacd 的 |
|---|---|
| 畫質「自動」 | RDP 照舊（平滑字型）；VNC 不加參數 |
| 畫質「流暢優先」 | RDP `color-depth 16`、不平滑字型；VNC `color-depth 16`、`compress-level 6`、`quality-level 5` |
| 畫質「清晰優先」 | RDP `color-depth 24`、`force-lossless`；VNC `color-depth 24`、`quality-level 9`、`force-lossless` |
| 跟著視窗（RDP） | `resize-method display-update`；框停住 400 ms 後才送瀏覽器的 `size` |
| 固定大小（RDP） | 不帶 resize method；中繼丟掉瀏覽器的 `size` |
| HiDPI | devicePixelRatio（≤ 2）倍的像素，再加上 `dpi` |
| VNC 不跟著改大小 | `disable-display-resize`（否則 guacd 1.6 連線時就會送 SetDesktopSize） |
| 剪貼簿 | `disable-copy` / `disable-paste` |
| 聲音開（RDP） | 握手的 `audio` 指令列出 `audio/L8` 和 `audio/L16` |
| 聲音關（RDP） | `disable-audio=true`，rdpsnd 根本不會載入 |

每個要求的大小，連線時和連線中都一樣，會等比縮到長邊不超過網站上限。guacd 的音訊串流（`audio` / `blob` / `end`）原樣轉送，瀏覽器可以回 `ack`；瀏覽器送來的 `audio`（麥克風）會被丟掉。

</details>

<details>
<summary>串流統計怎麼傳</summary>

中繼每秒會給瀏覽器兩個自家的指令。guacamole-common-js 會忽略不認得的 opcode，頁面也會在交給 Guacamole client 之前先攔下來。

| 指令 | 內容 |
|---|---|
| `telepy-ping <n>` | 瀏覽器立刻回 `telepy-pong <n>`；中繼算出網路往返，絕不轉給 guacd。 |
| `telepy-stats <json>` | `{ms, frame_ms, net_ms, tunnel_ms, frames, merged, down, up, behind, audio}` |

- `frame_ms`：guacd 每一幀結尾送 `sync <ts>`，瀏覽器畫完那一幀才回同一個 `sync`。3 秒沒有新樣本就是 null。
- `net_ms`：ping / pong，不含繪製。
- `tunnel_ms`：monitor 每 15 秒量一次的裝置 sshd 往返。
- `frames` 是每秒幀數；`merged` = 一次 `sync` 併了幾幀（guacd 1.6 的第二個參數；大於 1 = 瀏覽器跟不上）；`behind` = 送出但還沒回音的幀；`down` / `up` = 這一秒的位元組數。
- `audio`：guacd 聲音串流上的位元組數；從沒開過聲音串流就是 null。

</details>

<details>
<summary>螢幕怎麼偵測、怎麼猜</summary>

透過裝置的 SSH 連線問它：

- 先跑 `uname -s`；Darwin 跑 `system_profiler SPDisplaysDataType -json`（只有大小，沒有位置）；
- 其他 POSIX 系統跑 `xrandr --listmonitors`（依序試 `$DISPLAY`、`:0`、`:1`）；
- 沒有 `uname`：跑 PowerShell `[System.Windows.Forms.Screen]::AllScreens`。

擺位置：有位置的螢幕先平移到 (0,0)；如果總和跟畫面形狀相同但大小不同（Windows 的顯示縮放），就等比縮放。只有大小沒有位置的（macOS）從整張畫面推：寬度加起來等於畫面寬就是左右並排，高度加起來等於畫面高就是上下疊，比較矮的螢幕靠上還是靠下，看畫面的黑色區域決定。

猜測用在裝置答不出有用資訊的時候（區網裡的電腦、偵測失敗、Xvfb 只回報一個涵蓋全部的螢幕）。螢幕的長寬比就那幾種（16:9、16:10、MacBook ≈ 1.545、3:2、4:3、5:4、21:9），所以：

- Telepy 把寬度切成 2–4 個等高、常見比例的螢幕（上下疊的就切高度），誤差不超過 0.5 %。先挑最貼合的，再挑比例相同的，再挑螢幕少的，每種排列順序都試。
- 比畫面矮的螢幕，用黑色帶子量出高度。這條帶子要在 9 個取樣欄位上都一致，量出來還要是常見比例才算數，所以黑色桌布騙不了它。
- 找不到等高的切法時（MacBook 1728×1117 旁邊接一台 2560×1440），就試「一個等高加一個比較矮」。
- 整張畫面本身就是一種常見比例的話（21:9 也算），就當成一個螢幕；3840×1080 算兩個 16:9。

選擇記在這個瀏覽器的 localStorage：`telepy.desktopScreen.<tunnel>.<lanHost|device>`，自訂區域在 `telepy.desktopArea.<…>`。

</details>

<details>
<summary>RustDesk 的中繼與登入守門</summary>

引擎會連 `/ws/rustdesk/{sid}/` 兩次，因為它的 ID 伺服器和中繼伺服器都設成這個網址。第一個二進位訊息決定角色：

- `punch_hole_request` = ID 伺服器的角色。backend 回一個 `relay_response`，裡面的中繼網址還是同一個，然後就等著，之後再有 punch 也照樣回。
- `request_relay` = 中繼的角色。它接手 start 時打通的那條通道，之後每個 WebSocket 訊息都在 RustDesk 的 TCP 分幀（1–4 位元組的長度前綴）之間來回轉換，每幀最多 16 MiB。

**登入守門**是中繼唯一會解析的東西，而且只看瀏覽器送給裝置的訊息最外層：

- `login_request` 在畫面連線上只能是遠端控制，在檔案連線上只能是檔案傳輸。其他的（埠轉發、相機、終端機、或種類不對）一律以 4403 關閉，日誌的結束紀錄會寫 `refused: …`。
- 帶內容的 `public_key`（也就是要求加密）會被拒絕。Telepy 代打的 ID 伺服器從不交出裝置的金鑰，所以只有被改過的 client 才會提出這種要求；而一旦加密，中繼就看不到它登入成什麼。反正整條路本來就在 TLS 和 SSH 裡。
- 畫面連線上的 `file_action` / `file_response` 會被拒絕（引擎只在檔案傳輸的連線上用它們）。
- 登入前送超過 32 個訊息會被拒絕。

所以關掉檔案傳輸是伺服器在把關，不只是少一顆按鈕。

其他細節：RustDesk 的密碼由引擎回答，不經過 backend；唯一例外是已存的密碼，只在那一次 start 的回應裡送出（走 TLS、不寫紀錄）。聲音關 = 登入前送出 RustDesk 的 `disable-audio` 選項，裝置根本不會啟動音訊服務；工具列的開關透過引擎的選項切換。剪貼簿關 = 那台的 `disable-clipboard`；只能貼進去 = 丟掉遠端送來的剪貼簿事件。日誌的紀錄是 `rustdesk_open` / `rustdesk_close`。

當初選這個設計時的實測（1280×800、畫面動很多）：經中繼的引擎跑 28 fps / 約 645 KB/s，guacd 的 VNC 是 4–5 fps / 0.5–1.3 MB/s。筆記在 [`rustdesk-spike.md`](engineering/rustdesk-spike.md)。

</details>

<details>
<summary>RustDesk 檔案面板怎麼做的</summary>

- RustDesk 用另一條登入時就說明要傳檔的連線來搬檔案。面板會在畫面連線底下要一條子連線：同一個目標和帳號，有自己的票證和 SSH 通道。它不算進網站上限，不會出現在「即時連線」，也不發 webhook。一個畫面最多兩條，再開一條就關掉最舊的（重新整理時會短暫重疊），畫面結束它就跟著結束。
- 同一個 RustDesk 引擎裡只有最上層的連線收得到影像，所以在那裡開檔案連線會讓畫面凍住。面板因此在同一個頁面的隱藏 iframe 裡另外載入一份引擎，操作它的檔案 API（`read_remote_dir`、`send_files`、`select_files` + `send_local_files`、`confirm_override_file`、`cancel_job`）。
- 選檔對話框要在你的點擊裡打開：存檔對話框在頁面上開，再把拿到的 handle 交給 iframe；上傳則用頁面自己的檔案輸入框或拖放。
- 資料夾打包成 .zip（在分頁裡用 client-zip 產生，MIT 授權，串流 + ZIP64）：面板先遞迴列出資料夾，再用 `ReadEmptyDirs` 問有哪些空資料夾。這個訊息的回覆引擎看得懂，卻送不出去，所以由面板自己編好、送到引擎的 WebSocket 上（舊版 RustDesk 不會回，4 秒後就當作沒有）。引擎的資料夾下載會寫進一個代替用的資料夾 handle，每個檔案邊寫邊串進 zip。引擎不會為 0 位元組的檔案打開 handle，所以空檔案和空資料夾是事後依清單補進去的。
- 刪資料夾：先遞迴列出（含隱藏檔），一個個刪檔案，最後刪掉清空的資料夾（RustDesk 只刪空的樹）。
- 重新命名：裝置會把新名字接在原本的上層資料夾後面，所以 `../` 或絕對路徑就等於搬移。
- 每個動作都會等裝置對自己那個工作的完成或錯誤回覆。
- 稽核：檔案連線沒有加密（守門確保了這一點），所以中繼讀得到瀏覽器的要求和裝置的回覆，會寫 `rustdesk_file_delete` / `rustdesk_file_rename` 紀錄。刪一個資料夾合成一筆（「deleted folder /x (12 files)」，失敗時附上數量和第一個錯誤）；單一檔案和重新命名在裝置回覆後各寫一筆；連線結束時還沒回覆的也會寫出來。

</details>

<details>
<summary>給貢獻者的筆記</summary>

- **顯示為什麼是現在這樣**：用真的 guacd 1.6 配 xrdp、x11vnc、Xvnc 實測過。改版之前：
  - 畫面框是 `100dvh − 15rem`，而且不會捲進視野（現在是 `100dvh − 8.5rem`）；
  - 「符合視窗」上限是 1:1，小的 VNC 畫面永遠不會放大；
  - 「清晰優先」會順便要 HiDPI，結果在 Retina 上 x11vnc 1024×768 的畫面只畫成 512×384，xrdp 的字也只剩一半大；
  - 解析度上限是寬高分開夾（3080×1916 → 2560×1916，比例走樣），連線中的 `size` 還直接繞過上限；
  - 縮放按鈕只有觸控裝置才有。
- **聲音的自動播放**：guacamole-common-js 和 RustDesk 引擎都是在 WebSocket 訊息裡建立 AudioContext，沒有使用者手勢，所以瀏覽器會讓它停在 suspended（Safari 一律如此）。按「連線」的那一下（在第一個 await 之前）會建立並 resume 一個共用的 context；guacd 的播放器把它當成自己的 AudioContext 來源，RustDesk 引擎在檢視器掛著的期間也拿到同一個。用真的聲音驗證過（440 Hz 經 xrdp + pulseaudio-module-xrdp，以及 Linux 版 RustDesk 1.5），Chromium 和 WebKit 都試了。
- **RustDesk 的確認陷阱**：引擎同步觸發「不安全連線」的訊息框，之後才記下誰在等答案，所以在事件處理裡同步回答會被吃掉：連線卡住、裝置 30 秒後關掉，統計顯示「0 B to the device」。檢視器改成在下一個 tick 回答。
- **RustDesk 解析度，之後也許可以做**：網頁引擎的 `change_resolution` 沒有實作（`setByName change_resolution not implemented (phase 2)`）。自己編一個 `Misc.change_resolution`、像 `ReadEmptyDirs` 那樣送出去，RustDesk 就能跟著視窗（它的 Windows / Linux X11 端支援改解析度）。
- **「連線方式比較」對話框**的事實表放在前端，[選哪一種連法](remote-desktop.zh-TW.md#選哪一種連法)的事實變了要記得一起改。
- **沒走的那條路**：曾經做過讓 Telepy 自己當 RustDesk 的 ID / 中繼伺服器的模式（裝置不需要通道），#201–#208 做好，#212 又拿掉，只留下其他功能都在走的通道路線。研究筆記：[`rustdesk-id-server.md`](engineering/rustdesk-id-server.md)。資料遷移 `2026-10-26-drop-rustdesk-server-devices` 刪掉了那個模式存的登入和兩張資料表。
- **測試**：`tests/desktop_api.rs`（假 guacd：握手、聲音、剪貼簿、解析度、失去權限）、`tests/rustdesk_api.rs`（假 RustDesk 裝置、登入守門、檔案和它的稽核），以及 `tests/credentials_api.rs`。對真 RustDesk / guacd 的瀏覽器端到端測試是手動跑的，沒有放進 repo。

</details>
