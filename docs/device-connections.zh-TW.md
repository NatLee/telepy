# 後端怎麼連到裝置

<p align="center"><a href="./device-connections.md">English</a> | <b>繁體中文</b> | <a href="./device-connections.ja.md">日本語</a></p>

這是使用說明裡最技術的一篇。它跟著一條連線，從 Telepy 後端一路走到裝置的 sshd：裝置有哪幾種方式連進來、後端怎麼確定連到的是對的機器、連線怎麼共用、用到哪些連接埠，以及在裝置上留下了什麼。

寫給想搞懂內部怎麼運作、或想查出哪裡壞掉的管理員。如果你是帶著問題來的，通常是下面這幾節：

- 網頁的名稱放在 Cloudflare 或其他網頁代理後面，裝置連不到 SSH：[替 SSH 另取一個名稱](./device-connections-gateway.zh-TW.md#替-ssh-另取一個名稱)。
- 每台裝置看起來都是從負載平衡器的位址連進來：[前面有 L4 代理：PROXY protocol](./device-connections-gateway.zh-TW.md#前面有-l4-代理proxy-protocol)。
- 裝置的主機金鑰變了，或看到 `device_claimed`：[釘選裝置的主機金鑰](./device-connections-identity.zh-TW.md#釘選裝置的主機金鑰)與[一台機器一個主人](./device-connections-identity.zh-TW.md#一台機器一個主人)。
- 裝置上的服務被標成「待改名」或「多出來的」：[裝置上的名稱](./device-connections-names.zh-TW.md#裝置上的名稱)。

這份說明分成四頁。這一頁留下全貌、連接埠、還沒做的與測試，其餘的移到：

- [連入方式：從裝置到閘道](./device-connections-gateway.zh-TW.md)：SSH 埠、網頁埠、自動、內建的 SSH client、自備載體、PROXY protocol。
- [金鑰、機器身分與共用連線](./device-connections-identity.zh-TW.md)：用金鑰認通道、釘選主機金鑰、一台機器一個主人、服務金鑰、共用連線。
- [Telepy 在裝置上留下什麼](./device-connections-names.zh-TW.md)：安裝代號、盤點、改名不離線、多出來的一份。

## 全貌

![終端機連線的路徑：瀏覽器、Telepy、裝置的 sshd](images/zh-TW/terminal-flow.png)

裝置這端就是一般的 OpenSSH。裝置用自己的通道金鑰執行 `ssh / autossh -NR '*:0:localhost:22' telepy@<server> -p 24242`。

- 現在的腳本一律要求 `-R 0`，由閘道依金鑰認出是哪條通道、自己決定號碼（見[用金鑰認通道](./device-connections-identity.zh-TW.md#用金鑰認通道)）。
- 腳本用 `StrictHostKeyChecking=yes` 和 `HostKeyAlias=telepy-<host>-<port>` 釘住閘道的主機金鑰。以前寫著連接埠號碼的舊腳本照樣能用。
- 只能從網頁埠出去的網路，同一條 SSH 改包在 WebSocket 裡走（見[網頁埠](./device-connections-gateway.zh-TW.md#網頁埠websocket)）。

伺服器這端接住連線的是閘道（gateway），也就是內建在後端程序裡的 SSH 伺服器。（以前是另外一個 OpenSSH 容器。）

```
裝置
  sshd :22
     ▲
     │ 用通道金鑰跑 ssh -NR；通道裡的每條 channel 都接到 localhost:22
     ▼
Telepy 後端（單一程序）
  閘道 :2222（對外 24242）
     │ forward 表：reverse_port → 這台裝置的連線（不綁任何本機連接埠）
     │
     ├─ 連線池：每台裝置、每個 OS 帳號一條 SSH 連線
     │    ├ 網頁終端機：每個分頁一條 PTY channel
     │    ├ 檔案管理 / SFTP：共用一條 sftp channel（exec 備援：每個指令一條）
     │    ├ 遠端瀏覽器：內建 SOCKS5，每個 CONNECT 一條 direct-tcpip
     │    └ 區網主機那一跳：一條 direct-tcpip（最後一跳仍是 OpenSSH）
     ├─ AI session、區網掃描：各自一條連線（channel 一樣在後端裡開）
     └─ 筆電：ssh -W <通道名稱>:22 telepy@server（使用者金鑰）→ 一條 channel
```

不管功能走哪條路，最後都是**對裝置 sshd 的一次 SSH 登入**。後端用這條通道自己的服務金鑰登入（見[每條通道一把服務金鑰](./device-connections-identity.zh-TW.md#每條通道一把服務金鑰)），筆電用使用者自己的金鑰。

| 功能 | 怎麼到裝置 |
|---|---|
| 裝置 → 伺服器 | `ssh -NR`（`-R 0`）連到後端內建的閘道；也可以包在 `/ws/gateway/` 的 WebSocket 裡 |
| 網頁終端機 | 共用連線上的一條 PTY channel。同一台裝置、同一個帳號的分頁與檔案管理，共用**一次** SSH 登入 |
| 檔案管理 / SFTP | SFTP REST 和所有檔案管理，共用那條連線上的**一條** sftp channel。裝置沒有 sftp 子系統時，檔案管理改用 exec channel 跑 `ls -la` |
| 遠端瀏覽器 | 後端自己的 SOCKS5 代理（只做 CONNECT），每個 CONNECT 是共用連線上的一條 direct-tcpip |
| 區網主機終端機 | 共用連線上的一條 direct-tcpip，經一次性的本機入口交給 OpenSSH。最後一跳是 OpenSSH，所以可以問密碼 |
| 裝置金鑰清單 | 向同一個連線池借連線，用 SFTP 讀寫 `~/.ssh/authorized_keys` |
| 筆電 | 經閘道的 `ProxyCommand ssh -W` |

改用 Rust 後端之前，這些全都要經過那個 OpenSSH 容器，每個檔案操作都自己啟動一次 `ssh` 或 `scp`，每次兩跳 SSH。

## 連接埠：用在哪、會不會用完？

| 連接埠 | 用途 | 數量 | 會不會用完 |
|---|---|---|---|
| 24242、8787 | 對外：裝置的通道與網頁（走網頁埠的裝置也用 8787） | 固定 | 不會 |
| `reverse_port` | 每條通道一個**號碼**，閘道把裝置的 forward 記在它底下。**不綁任何本機連接埠** | 每條通道 1 個 | 號碼空間大約夠 64,500 條通道 |
| SOCKS 連接埠 | 每個遠端瀏覽器 session 一個，由瀏覽器容器連進來，而且只收它的位址。Chromium 的 SOCKS 不支援帳密，所以沒辦法共用 | 受 session 上限限制 | 不會 |
| 區網主機的一次性入口 | 每開一個區網主機終端機，`127.0.0.1:<臨時連接埠>` 就等一條連線（30 秒沒人來就關） | 開著的區網終端機數 | 不會 |
| 遠端桌面的回連埠 | 每個 RDP / VNC session 一個一次性的 listener（隨機連接埠，只接受 guacd 的位址）。guacd 連進來後就接到裝置的 direct-tcpip，listener 隨即關掉 | 開著的桌面 session 數 | 不會 |

後端連裝置完全不經過 loopback TCP，所以沒有臨時連接埠會用完，也不會堆一堆 TIME_WAIT。`reverse_port` 只是個號碼，不會跟容器裡任何東西衝突；發號碼時只要跳過已經發出去的就好。

## 還沒做的

- **AI session 和區網掃描仍然各自開一條連線。** 一個 AI session 同時最多跑 4 條 channel（指令和互動 shell 共用），再加上 SFTP；只算成一個 session 的話，連線池會低估它對裝置 MaxSessions 的用量。它本來就在後端裡開 channel、不占連接埠，共用連線只能省一次握手，所以還沒搬過去。
- **`reverse_port` 的上限。** 通道已經用金鑰辨認，裝置在 `-R` 要哪個號碼都無所謂，筆電也用 `ssh -W <通道名稱>:22`。不過 `reverse_port` 仍是每條通道一個 16 位元的內部號碼，超過大約 6 萬條通道時，得改成更大的整數。那只是型別和分配器的改動，裝置和筆電都不用改。這種煩惱，我們很樂意有。

## 測試

<details>
<summary>端對端測試涵蓋了什麼（給貢獻者）</summary>

這裡的每條 SSH 路徑，都在 `tests/common/lab.rs` 的 SSH lab 上做端對端測試：真的閘道、sshd 機器，以及真的 OpenSSH client。新的 SSH 路徑也一樣建在它上面。

- `tests/terminal_e2e.rs`：
  - PTY 與回顯（含多位元組字元）、resize 以 window-change 送到裝置、二進位的 pong。
  - 五個獨立的分頁，關掉一個其餘照常。
  - 分頁共用一次登入；MaxSessions 為 2 時，第三個分頁也開得起來。
  - 裝置斷線時分頁被關掉、重連後再開；離線時直接回 4005。
  - 區網主機那一跳；檔案管理的 SFTP 與 exec 備援共用連線。
- `tests/socks_e2e.rs`：
  - 真正的 SOCKS5 CONNECT 經裝置連到它區網裡的服務，包括同時好幾條，以及連不到的目標。
  - stop 之後代理埠會關閉；離線時回 `device_offline`。
  - 假的 macOS 裝置，對名稱的 direct-tcpip 會斷線，模擬 Apple 的當機：用名稱 CONNECT 一樣通，同一條連線上的終端機分頁也還活著。
- `tests/device_pool.rs`：
  - 連線與 sftp channel 的共用，從裝置 sshd 的登入次數與 sftp 啟動次數來數。
  - MaxSessions 小於 8 時會開第二條連線；租約不占名額。
  - 壞掉的共用 sftp 會被換掉，沒人用的會被關掉；檔案管理會自己換一條。
  - sftp 子系統被拒時，裝置上不會留下 channel。
  - 裝置重連、閒置回收，以及使用中的連線不會被回收。
- `tests/ssh_topology.rs`：同一台裝置上的多個使用者與 OS 帳號、多跳路徑，以及沒有允許帳號的分享對象。
- `tests/gateway_ws.rs`：裝置經 `/ws/gateway/` 連線，用真的 `telepy-ws.py` 當 ProxyCommand。
- `tests/proxy_protocol.rs`：L4 代理送來的 PROXY header（lab 用 `Lab::start_with(|config| …)` 設定代理位址）。
- `tests/key_identified.rs`、`tests/tunnel_delete.rs`：用金鑰認通道，以及刪除時在裝置上找到什麼。
- `tests/host_keys.rs`：主機金鑰釘選。
- `tests/laptop_device_host_key.rs`：筆電這一端，含冒牌的 sshd，以及跟舊設定的對照。
- `tests/machine_identity.rs`：把通道指到別人的機器、兩種繞過規則的方法、自己的第二條通道、刪除後釋出。
- `tests/join_api.rs`：註冊時的拒絕、同一台機器的提醒、立刻釘選。
- `tests/rest_api.rs`：裝置金鑰去重複。
- `tests/tunnel_service_keys.rs`：新裝置只信任通道金鑰、舊裝置的遷移、等同一台機器上的每條通道、刪除時移除。
- `tests/device_install.rs`：真的 `/bin/sh` 裝置，用真的重連迴圈當舊服務，`<home>/bin` 裡放假的 `crontab` / `ssh`。
  - 改名過程中 forward 一次都沒有釋放；新服務連不上時會自動復原。
  - 已刪除通道留下的迴圈會被認成多出來的一份，透過帳本查出來源，拿掉時通道不會斷線。
  - 計畫與命名的程式碼另有單元測試。

</details>
