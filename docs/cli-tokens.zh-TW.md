# 個人 API token、腳本與呼叫紀錄

<p align="center"><a href="./cli-tokens.md">English</a> | <b>繁體中文</b> | <a href="./cli-tokens.ja.md">日本語</a></p>

這一頁介紹個人 API token 與通道 token 怎麼運作，腳本、CI 與其他用戶端怎麼使用 token，以及怎麼查看呼叫紀錄。安裝與登入在 [CLI 指南](cli.zh-TW.md)；指令本身在[日常指令](cli-commands.zh-TW.md)與[指令速查](cli-reference.zh-TW.md)。

## Token 與 scope

### 四種存取方式，四把鑰匙

![四種進入方式：撤銷其中一條，其他照常](images/zh-TW/ways-in.gif)

```
 這個瀏覽器 ─────────────────── 網頁登入工作階段 ────────────────────────┐
                                                                         │
 腳本 / CI ──────────────────── API token（範圍 · 通道 · 到期日） ───────┤
                                                                         │
 你電腦上的 telepy ──────────── CLI 登入（OAuth，每台電腦一個） ─────────├──▶ Telepy ──── 經由通道的 SSH ───▶ 你的裝置
                                                                         │
 一個 MCP app ───────────────── OAuth 授權（你核准過這個 app） ──────────┘

 撤銷 API token：
 腳本 / CI ─────────────✂── （立即被拒絕；它開著的 exec 連線會關閉）
 這個瀏覽器、CLI 登入、MCP app ── 照常運作
```

即時版的圖在 API 頁面的**四種存取方式**按鈕後面。上面的「如果我…」開關會讓你看到：撤銷 token、登出某台電腦的 CLI、中斷一個 app、或登出網頁，都只會切斷自己那一條路。每個 token 也有自己的版本，在**你的 token → 怎麼運作**。

### token 能做與不能做的事

- **token 就是你本人**：你的通道、你在通道上能用的帳號、管理員替你設的功能開關、指令規則，全都照樣適用。它永遠不會拿到比你更多的權限。
- **它不能背著你管理帳號**：它不能登入網頁、不能再建立 token，也不能新增 passkey。它可以改你的密碼和兩步驟登入（`telepy password`、`telepy mfa`），但每一次都要在同一個請求裡附上網頁也會要的證明：目前的密碼、一組代碼，或設定第一個第二因素時的帳號密碼。它只能呼叫白名單上的 REST 路由，每條各需要一個 scope。**token 能呼叫什麼**分頁就是用同一份清單產生的（`GET /api/auth/tokens/routes`），所以不可能和伺服器說的不一樣。
- **它不能管理別人的帳號**：管理員的帳號指令（`telepy admin users`）拒絕所有 token，管理員自己的也一樣：只收 `telepy login` 的瀏覽器登入，而且每個變更都要代碼（[管理員：在終端機裡管理帳號](cli.zh-TW.md#管理員在終端機裡管理帳號)）。
- **它不能新增 SSH 金鑰**：它可以讀你的金鑰清單，也能把你已經加過的金鑰放上裝置（要 `ssh:exec`），但新增金鑰要在網頁上做：`telepy keys add` 會幫你打開。
- **需要 step-up 的通道會拒絕它**：要求你先確認身分的通道一律拒絕 token，和 MCP agent 一樣。有 `tunnels:share` 的 token 還是可以拿掉別人在這種通道上的存取；要給任何人更多則會回 403 `step_up_refused`，並附上可以自己去做的那一頁的連結。
- **什麼時候到期由你選**：可以選天數、日期，或**不會到期**。不會到期的 token 會一直有效到有人撤銷為止，所以建立時要先確認這件事，清單上會一直標著，連續 90 天沒用過時 Telepy 會提醒你一次（不會替你撤銷）。管理員在站台設定裡有兩個相關設定：「個人 API token 可以不到期」（預設開啟；關掉後新的個人 token 一定要有到期日），以及「API token 效期（天）」（設了之後新的 token 都必須在這個天數內到期，不論前一個開關，都不能再選**不會到期**）。已經建立的 token 不受影響。撤銷則是立即生效。
- **管理員可以關掉它**：管理員可以對所有人、某個角色或單一個人關閉 **API token** 功能（**管理 → 使用者與權限 → 功能權限**），那個人的 token 就會失效。管理員替你關掉的其他功能（網頁終端機、檔案管理員……）一樣會拒絕你的 token，回應 403 `feature_disabled`。關掉的是**分享通道**的話，有 `tunnels:share` 的 token 還是可以收回你給出去的。
- **帳號被停用時它會暫停**：管理員停用你的帳號時，你的 token 和 CLI 登入是暫停，不是撤銷。帳號停用期間一律被拒，重新啟用後就恢復可用。

### Scope

| Scope | 在哪裡發生 | 讓 token 可以 | CLI 指令 |
| --- | --- | --- | --- |
| `tunnels:read` | 在 Telepy；`ssh` 前的檢查，由 Telepy 自己去看裝置上的一個金鑰檔 | 列出通道、狀態、上線時間、帳號、產生的 ssh 設定檔、即時連線 | `ls`、`status`、`ssh`、`scp`、`sftp`、`config install`、`config update`、`sessions`、`lan ls`、`share ls` |
| `ssh:exec` | 在裝置上開 shell | 開 exec 連線並執行指令（指令規則照樣適用）、讀取錄影與片段 | `exec`、`run`、`recordings`、`snippets` |
| `ssh:files` | 在裝置上走 SFTP | 所有 SFTP 操作 | `cp` |
| `network:scan` | 從裝置連到它的區網 | 區網掃描（MCP 的 `lan_scan`、掃描用的 REST 路由） | — |
| `browser:use` | 瀏覽器在 Telepy，經裝置上網 | 經由裝置使用腳本化瀏覽器：MCP 的瀏覽器工具與 `/api/browser/sessions*` | `browse` |
| `proxy:use` | 從裝置往外連，不開 shell | 從裝置開出去的連線，到它到得了的任何 `host:port`（`/ws/proxy/`、代理位址） | `proxy`、`vpn` |
| `tunnels:join` | 只在 Telepy | 產生、查詢、取消一次性的加入與重新加入指令（在機器上執行它，那台機器就加入你的帳號）。瀏覽器登入只有在同意頁上自己勾了才有 | `join`、`rejoin` |
| `tunnels:share` | 只在 Telepy | 看和改誰能使用你擁有或管理的通道：分享給人和群組、回覆存取申請、改你自己的群組。不包含在其他任何 scope 裡：登入或 token 都要自己勾才有，畫面會先請你確認 | `share add`、`share edit`、`share rm`、`share requests`、`share approve`、`share decline`、`share group` |
| `tunnels:delete` | 在 Telepy，清理時也在裝置上 | 永久刪除你擁有或管理的通道，以及刪除前的檢查。不包含在其他任何 scope 裡：登入或 token 都要自己勾才有，畫面會先請你確認 | `rm` |
| `tunnels:manage` | 只在 Telepy | 建立 / 修改通道、標籤、區網主機、結束連線，也包含 `tunnels:join` 能做的事，但不包含分享和刪除通道（僅限 token） | `sessions end`、`lan add` / `rm` |

除了 `tunnels:read`、`tunnels:join`、`tunnels:share` 和 `tunnels:manage`，用其他 scope 時，token 都會以通道的某個帳號登入裝置，而會在裝置上開 shell 的只有 `ssh:exec`。網頁上每個授權的地方，名稱旁邊都標著它的代號。

`tunnels:read` 也涵蓋裝置背後的區網主機（`telepy lan ls`、`GET /api/reverse/lan/topology`）。

`ssh`、`scp`、`sftp` 只需要 `tunnels:read`。Telepy 把 ssh 設定檔交給你，接下來由你系統上的 OpenSSH 用你的個人 SSH 金鑰經過閘道登入。連線前的檢查（跟 `telepy keys check` 一樣）需要時，會由 Telepy 自己去看裝置上那個帳號的金鑰檔；token 拿到的是答案，不是那個檔案。Telepy 之前放上去、這次卻找不到的金鑰，會放回去。

### 用 token 分享通道

`tunnels:share` 讓 token 決定還有誰進得來，所以要單獨給：自己勾，再確認一次。其他 scope 都不包含它，`tunnels:manage` 也一樣。伺服器剛有這個 scope 的時候，已經有 `tunnels:manage` 的 token 自動補上了，因為它們本來就能分享；之後新建的不會有。

- **它能做什麼**：你擁有或管理的通道，跟「誰能用」有關的都行：分享給人和群組、修改或取消分享、回覆存取申請、改你自己建立的群組。只限某幾條通道的 token 不能改你的群組，因為群組可能連到別的通道。你分享的對象正在用的帳號，要改名也需要它。
- **誰能用它**：用瀏覽器的 `telepy login` 和你的個人 token。[用代碼登入](cli.zh-TW.md#用代碼登入)拿不到它。在瀏覽器核准的 MCP app 就算有這個 scope，也打不到這些路由：它們有[自己的工具](mcp.zh-TW.md#分享通道tunnelsshare)，能做的比較少。你把個人 token 交給它的 app 就打得到，因為那把 token 可以。
- **撤銷 token 不會收回它分享出去的**：它放進來的人會一直在，要一個一個取消分享。
- **會通知你**：用你的帳號、但不是在網頁上改的分享，每改一次都會通知你是哪個 token 或登入、給了誰什麼。如果你有排程每晚都在改，到**偏好設定 → 通知**關掉「在網頁以外改了分享」就好。

想在動手之前先知道會怎樣，加上 `dry_run=true`。什麼都不會寫入，只回答會影響到誰，你沒點名的人也列在內：

```sh
url="https://telepy.example.com/tunnels/unshare/$TUNNEL_ID/$USER_ID"
curl -X DELETE -H "Authorization: Bearer $TELEPY_TOKEN" "$url?dry_run=true"
# {"dry_run": true, "seen": "9f2c41d07a5be836", "changes": [{"person": …, "before": …, "after": …}], "tokens": [], "refused": null}
curl -X DELETE -H "Authorization: Bearer $TELEPY_TOKEN" "$url?seen=9f2c41d07a5be836"
```

把 `seen` 帶回去的意思是「就照你剛才給我看的做」：現在再問一次，清單要是會不一樣，就回 409 `share_changed` 和新的清單，而且什麼都不做。不帶就直接改。從名單開始做的腳本，可以帶 `GET /tunnels/shared-users/$TUNNEL_ID` 回答裡的 `state`，用來代替 `seen`，或兩個一起帶。它代表這條通道的整份分享：讀過之後只要有任何地方改了，就算跟這次的改動無關，也是同一個 409。這個改動本來就做不了的話，`refused` 會寫原因。

`PATCH /tunnels/share/$TUNNEL_ID/$USER_ID` 可以一次改完一份分享：`permission_type`、`allowed_target_username_ids`、`expires_at`。沒給的欄位維持原樣。

### 通道 token

個人 token 就是你本人。拿它給建置伺服器或夜間排程用並不合適：它看得到你能用的每一條通道，而且你的帳號停用那天它也跟著失效。**通道 token** 改成屬於一條通道。（舊版叫它機器 token，API 的路徑也還是這樣寫：`…/machine-tokens`。）

在通道的頁面建立：**存取 → 通道 token → 新增通道 token**。只有通道的擁有者，以及對它有 Admin 權限的人可以建立。

- **一條通道**：它只看得到、也只連得到那一條。分享、群組、角色都跟它無關。
- **一個帳號**：建立時選定裝置上的帳號，之後不能用別的帳號登入。那個帳號如果後來從通道移除，這把 token 就完全登不進去。
- **一定看得到自己的通道**：每把通道 token 都有 `tunnels:read`，沒有它其他事都做不了。
- **不能管理**：它拿不到 `tunnels:manage`、`tunnels:join`、`tunnels:share` 和 `tunnels:delete`，不能換金鑰、分享、刪除、再發 token，也不能產生加入指令。`browser:use`、`proxy:use` 可以勾，但它們會走出這台裝置，勾的時候對話框會提醒。勾了 `proxy:use` 還可以只准它連到一份目的地清單，見[讓裝置只通往一個服務](proxy.zh-TW.md#讓裝置只通往一個服務)。
- **不能掃網路**：掃描要通道的擁有者或 Admin，token 永遠不是，所以它拿不到 `network:scan`。有 `ssh:exec` 的話，它還是能在裝置上自己跑掃描工具，指令規則照樣適用。
- **不能接 MCP**：`/mcp` 不收通道 token。MCP app 要由一個人登入、透過 OAuth 核准（見 [mcp.zh-TW.md](mcp.zh-TW.md)）；無人值守的系統用 `telepy` 或 REST API。
- **不是誰的帳號**：建立它的人離職或被停用，它照樣能用。通道刪除時它會被撤銷；管得了通道的人隨時可以撤銷它。
- **需要 step-up 的通道不發**：沒有人坐在前面的系統沒有第二因素。
- **誰建的，只在一個時候有差**：擁有者建的，不受擁有者帳號影響。有 Admin 權限的分享對象建的，在那個人失去 Admin、離開分享或被停用時失效；拿掉 Admin 的人可以勾選要留下哪些，之後由擁有者負責。
- **到期**的規則和個人 token 一樣，另有自己的站台開關：「通道 token 可以不到期」（預設開啟）。
- **管理員**用「通道 token」這個功能權限決定誰能建立。對所有人關掉時，通道 token 全部停用。

外部系統用的是同一個 `telepy`：

```bash
export TELEPY_URL=https://telepy.example.com
export TELEPY_TOKEN=tpt_…
telepy whoami                      # tunnel token of <通道>、logs in as <帳號>
telepy exec -- uptime              # 可以省略通道名稱：它只看得到自己那一條
telepy cp ./release.tar.gz :/tmp/  # :路徑 = 它的通道
telepy vpn 10.0.5.0/24             # 要有 proxy:use
```

通道 token 只看得到自己的通道，所以 `exec`、`status`、`run`、`proxy`、`vpn` 都可以省略通道名稱，`cp` 用 `:路徑` 即可（只能用一條通道的人也一樣）。

`telepy ssh`、`scp`、`sftp`、`rsync`、`forward` 走的是 SSH，需要個人的 SSH 金鑰，而通道 token 沒有。這些指令會直接說明，並指到 `exec`、`cp`、`proxy`、`vpn`。`telepy vpn` 可以用：它會自動改走 Telepy 的裝置代理（見[整個網段（VPN）](cli-vpn.zh-TW.md#整個網段vpn)的**不用 SSH 金鑰**），所以要給 token `proxy:use`。

通道 token 做的每件事都有紀錄：建立與撤銷在通道的日誌，每個請求在它那一列的**呼叫**，指令與檔案在 **AI 活動**。

要一次看全部，請開 **API** 頁：「**通道 token**」分頁列出你擁有或擔任 Admin 的每一條通道上的通道 token，「**活動**」分頁則把它們的呼叫和你自己的列在一起（在「**Token 或登入**」選一把，就只看它的呼叫）。

## 腳本、CI 與其他用戶端

### 在 CI 裡

先在 API 頁面建立一把 token（**你的 token → 新增 token**），勾選這個工作需要的 scope。然後設定兩個環境變數，就不必登入：

```sh
export TELEPY_URL=https://telepy.example.com
export TELEPY_TOKEN=tpt_…
telepy exec --label env=prod -- uptime
```

也可以在每個指令上改用 `--server` 和 `--token`。runner 上不會存任何東西；設了 `CI` 時，CLI 也不會去檢查更新。

token 放在檔案裡的話（例如 Docker 或 Kubernetes 的 secret），用 `--token-file /run/secrets/telepy` 或 `TELEPY_TOKEN_FILE` 讀進來，結尾有換行也沒關係。要存在某台機器上、又不想留在 shell 歷史裡，就從管線送進去：`telepy login https://telepy.example.com --with-token - < token.txt`。token 在七天內到期時，每次執行都會在 stderr 說一次（stdout 維持腳本要的格式），CI 紀錄會在它失效之前先提醒你。

### 用 curl

```sh
curl -H "Authorization: Bearer $TELEPY_TOKEN" https://telepy.example.com/api/reverse/server/dashboard
```

**token 能呼叫什麼**分頁替每個端點都準備了一段 `curl`，基底網址已經填好，機密則寫成 `$TELEPY_TOKEN`。先 export 一次就好：頁面不會再顯示真正的機密。路徑變數也是 shell 變數（`$TUNNEL_ID`、`$ID`、`$HOST_ID`）。

### 在 MCP 用戶端裡

```json
{ "mcpServers": { "telepy": { "url": "https://telepy.example.com/mcp", "headers": { "Authorization": "Bearer tpt_…" } } } }
```

在 `/mcp` 上，token 的用法和 OAuth app 的 token 一樣：同樣的工具、scope 與通道限制。前提是你的 **API token** 和 **MCP app** 兩個功能都是開著的。工具清單請看 [mcp.zh-TW.md](mcp.zh-TW.md)。

## 呼叫紀錄

用個人 API token 或 CLI 的瀏覽器登入發出的每一個 REST 請求都會記下來，讀取也算在內。用個人 token 發出的每一次 MCP 工具呼叫也會記；MCP app 的工具呼叫則本來就在 AI 活動紀錄裡。

被拒絕的請求一樣會記下：`token_route`、`token_scope`，以及碰到 token 清單之外的通道時回應的 `404`。

每一筆包含時間、誰、哪個 token 或 app、方法與**路由範本**（絕不含查詢字串；只是先問的請求會標上 `?dry_run=true`）、通道、狀態、耗時和 IP。MCP 的筆數寫成 `MCP <tool>`，狀態是 200；工具回傳錯誤時是 400，並附上錯誤訊息的開頭。

### 在網頁上

- **API → 活動**依日期列出你自己的呼叫。可以依 token 或 CLI 登入篩選（兩者的**呼叫紀錄**按鈕都會跳到這裡），也能依狀態（OK / 4xx / 5xx）、方法篩選或直接搜尋。
- **你的 token** 會顯示每個 token 最近 24 小時與 7 天的呼叫數、錯誤數和總數。舊的紀錄過期之後，總數（`call_count`）仍會繼續累計。
- 管理員可以在管理區的**全站活動 → API 活動**看到所有人的呼叫，並依人篩選。「管理使用者」對話框裡也有連結。

腳本也能讀同一份清單：`GET /api/auth/tokens/calls?scope=mine|all&token_id=&grant_id=&user_id=&username=&status=&method=&limit=&before=`。

### 在終端機裡

```sh
telepy api tokens                          # 你的 token：scope、到期日、最後使用、24 小時 / 7 天的呼叫數、錯誤
telepy api activity                        # 你的 token 與 CLI 登入最近 50 筆呼叫
telepy api activity --api-token ci --status 4xx --since 2h
telepy api activity --method DELETE --limit 200 --json
telepy api activity --follow               # 像 tail -f：每 2 秒印出新的呼叫，Ctrl+C 停止
telepy api activity --all --user bob       # 管理員：所有人的，或某一個人的
```

`telepy api activity` 會由新到舊印出清單：以你本地時區顯示的時間、token 或 app、方法、路由、通道、狀態、耗時和 IP。可用的篩選：

- `--api-token <name|id|prefix>`：只看某個 token 的呼叫。全域的 `--token` 已經拿去當登入的覆寫選項了，所以這個篩選換了名字。
- `--status ok|4xx|5xx|error` 與 `--method GET…|MCP`。
- `--since 30m|2h|7d|<RFC 3339>`。
- `--limit N`：預設 50，最多 1000。更舊的頁面會用 `before` 往前抓。
- `--all` / `--user <name|id>`：管理員檢視。其他人會看到「Only admins can see other people's API activity」。
- `--follow`：先由舊到新印出最近的呼叫，之後每來一筆新的就印一筆（每 2 秒一次；加上 `--json` 則每行一個物件）。它自己輪詢紀錄的請求不會列進去，免得一直盯著自己看。

`telepy api tokens` 會列出你的 token，附上同樣的每個 token 摘要。token 和 CLI 的瀏覽器登入不需要額外的 scope，就能讀這兩個端點（`GET /api/auth/tokens`、`GET /api/auth/tokens/calls`）。建立和撤銷 token 仍然只能在網頁上做。

### 還會記下什麼、保留多久

- 用 token 做的寫入操作（分享、標籤、區網主機、結束連線……）也會在該通道的**日誌**留下一筆 `token_call`。`dry_run` 沒有寫入，所以不會留。
- 紀錄是在背景批次寫入的。佇列滿了就丟棄並計數，請求絕不會因此卡住。
- 每個呼叫各有自己的一列與時間，不會合併。紀錄保留 90 天，使用者被刪除時一併移除。
- 每把 token 或每個登入保留最近 20,000 筆（站台設定），所以很忙的那一把（例如每秒輪詢的通道 token）只會擠掉自己的舊紀錄，擠不掉別人的。先清掉它最舊的成功讀取，失敗與變更留得最久。
- 數量不靠這些明細：活動清單上方的「**呼叫量**」與每把 token 的摘要讀的是每小時的統計（保留 400 天）。選一個期間（24 小時到 90 天），就能看呼叫與失敗隨時間的變化，以及最常呼叫的路由。
- 管理員在**站台設定 → 註冊與金鑰**設定三個上限：每把 token 的筆數、全站筆數、每小時統計的天數。某把 token 到達自己的上限時，只會清掉它自己最舊的紀錄，活動頁會寫出它的明細回溯到什麼時候。如果是全站到達上限，最舊的紀錄不分是誰的都會被清掉，「**所有 API 活動**」會提醒管理員調高。
- 呼叫紀錄沒有做雜湊鏈：量太大，而且只刪某個人的紀錄會把鏈弄斷。**日誌**裡的 `token_call` 事件則有雜湊鏈。
