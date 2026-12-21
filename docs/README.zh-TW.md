# Telepy 文件

<p align="center"><a href="./README.md">English</a> | <b>繁體中文</b> | <a href="./README.ja.md">日本語</a></p>

第一次來？Telepy 是什麼、怎麼安裝，請先看[專案 README](../README.zh-TW.md)。下面的文件講得更深入，每一份都有英文、繁體中文和日文版。

## 先看圖

[**圖解 Telepy**](./visual-guide.zh-TW.md) 收集了介面裡資訊按鈕背後的說明圖，加上幾段錄影。內容包括新增裝置、終端機、檔案、遠端桌面、分享、指令規則、金鑰、通知、CLI 與伺服器狀態。

## 使用 Telepy

| 文件 | 內容 |
| --- | --- |
| [安裝伺服器](./install.zh-TW.md) | 用 Docker Compose 一行指令安裝：會問什麼、做了什麼、第一次登入、在前面加 HTTPS、升級與備份 |
| [一行指令加入裝置](./device-join.zh-TW.md) | 腳本做了什麼、支援哪些裝置、會留下什麼、失敗時怎麼辦 |
| [遠端桌面](./remote-desktop.zh-TW.md) | 瀏覽器裡的 RDP、VNC 與 RustDesk：選哪一種連法、遠端電腦要準備什麼、連到 RDP 或 VNC、已存的登入 |
| [遠端桌面：連線中的操作](./remote-desktop-using.zh-TW.md) | 畫面與縮放、多螢幕只看其中一個、剪貼簿、聲音、鍵盤與輸入法、連線路徑與延遲 |
| [遠端桌面：在瀏覽器裡用 RustDesk](./remote-desktop-rustdesk.zh-TW.md) | 讓電腦上的 RustDesk 準備好、在瀏覽器裡連線、檔案，或改用 RustDesk app 經轉發的埠連線 |
| [遠端桌面：疑難排解與參考資料](./remote-desktop-reference.zh-TW.md) | 失敗時怎麼辦、網站設定與 guacd、底下怎麼運作、API |
| [遠端瀏覽器](./remote-browser.zh-TW.md) | 從裝置那頭上網的 Chromium、它的限制與疑難排解 |
| [裝置代理](./proxy.zh-TW.md) | 把通道當成網路代理，給自己的瀏覽器、工具與串接的 app 用：怎麼開啟、`telepy proxy`、app 的 API、檢查與記錄了什麼 |
| [命令列與 API token](./cli.zh-TW.md) | 安裝與登入，以及 CLI 指南其他頁面的位置 |
| [日常指令](./cli-commands.zh-TW.md) | 通道、SSH、你的 SSH 金鑰與 `~/.ssh/config`、執行指令、複製檔案、區網主機、連接埠轉發 |
| [裝置的網路](./cli-vpn.zh-TW.md) | 用 `telepy vpn` 連裝置後面的整個網段，用 `telepy browse` 開裝置網路上的腳本化瀏覽器 |
| [Token、腳本與呼叫紀錄](./cli-tokens.zh-TW.md) | token 能做什麼、scope、通道 token、CI 與 curl，以及呼叫紀錄 |
| [指令速查](./cli-reference.zh-TW.md) | 各個指令與它需要的 scope、結束碼、環境變數、疑難排解 |
| [MCP](./mcp.zh-TW.md) | 連接 MCP 用戶端、核准流程，以及 agent 能做與不能做的事 |
| [Webhook](./webhooks.zh-TW.md) | 個人與全站 webhook：事件、格式、簽章與重試 |
| [帳號與密碼](./accounts.zh-TW.md) | 建立帳號（設定連結、Google 邀請或臨時密碼）、關閉 / 開放 / 要核准的註冊、更改密碼、設定第一個密碼、替登入不了的人發重設連結或臨時密碼，以及沒有管理員登入得了時用的伺服器指令 |
| [單一登入（OIDC）](./sso.zh-TW.md) | 用 Okta、Entra ID、Google Workspace、Keycloak 等登入：設定、誰進得來、群組與角色、把通道分享給群組、身分提供者自動建立帳號（SCIM）、連結帳號 |

## 內部運作

| 文件 | 內容 |
| --- | --- |
| [後端怎麼連到裝置](./device-connections.zh-TW.md) | 從後端到裝置 sshd 的連線全貌、連接埠用在哪裡與會不會用完、還沒做的、測試 |
| [連入方式：從裝置到閘道](./device-connections-gateway.zh-TW.md) | SSH 埠、網頁埠（WebSocket）、自動方式、內建的 SSH client、自備載體、PROXY protocol |
| [金鑰、機器身分與共用連線](./device-connections-identity.zh-TW.md) | 用金鑰認通道、釘選主機金鑰、一台機器一個主人、每條通道一把服務金鑰、每台裝置與帳號共用一條連線 |
| [Telepy 在裝置上留下什麼](./device-connections-names.zh-TW.md) | 安裝代號、盤點裝了什麼、改名不離線、多出來的一份 |
| [延遲數字從哪裡來](./latency-deep-dive.zh-TW.md) | 每一段怎麼量、怎麼顯示 |
| [效能測試：Django 對 Rust](./benchmarks.zh-TW.md) | 後端改寫的實測數字 |
| [README 截圖是怎麼做的](./screenshots/README.zh-TW.md) | 每張圖背後的示範伺服器 |

## 工程筆記

有些筆記維持當初寫下的樣子，只有繁體中文，連當時想錯的地方也原封不動：

- [Rust 後端遷移計畫](./engineering/rust-migration-plan.md)
- RustDesk 研究：[第一次試做](./engineering/rustdesk-spike.md)，以及[讓 Telepy 當 ID／中繼伺服器](./engineering/rustdesk-id-server.md)
- [文章](./engineering/articles/)

讓 Dropbear 客戶端通過 russh 嚴格金鑰交換的修正（[issue #804](https://github.com/Eugeny/russh/issues/804)、[PR #805](https://github.com/Eugeny/russh/pull/805)）已在上游 russh 0.65.1 釋出，Telepy 也用上了。

版本說明在 [GitHub Releases](https://github.com/NatLee/telepy/releases)。
