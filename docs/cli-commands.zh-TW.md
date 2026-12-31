# `telepy` 日常指令

<p align="center"><a href="./cli-commands.md">English</a> | <b>繁體中文</b> | <a href="./cli-commands.ja.md">日本語</a></p>

這一頁介紹常用的 `telepy` 指令，是 [CLI 指南](cli.zh-TW.md)的一部分，安裝與登入在那一頁；VPN 與腳本化瀏覽器在[裝置的網路](cli-vpn.zh-TW.md)，各個指令需要的 scope 在[指令速查](cli-reference.zh-TW.md)。

## 日常指令

![CLI 怎麼連到你的裝置](images/zh-TW/cli-flow.png)

目標就是一條通道，也可以加上裝置帳號：`box` 用這條通道的預設帳號，`box@pi` 用 `pi`（寫成 `pi@box` 也行）。`telepy <指令> --help` 會列出該指令的所有選項，最後附上它的範例；`telepy examples` 會照主題列出全部範例（打字就能搜尋）：按 Enter 翻開一個範例的那一頁，看這類指令走哪條路、指令每一段是什麼、執行起來的樣子；← → 換同一個主題的上一個／下一個，Esc 回清單，再按 Enter 把它印出來。也可以給主題（`telepy examples forward`）、指令（`telepy examples lan wake`）或隨便幾個字（`telepy examples copy folder`）。在終端機裡，範例會直接填上你自己的裝置名稱。

不確定指令叫什麼？直接打 `telepy`，後面什麼都不加。在終端機裡它會照 `telepy --help` 的分組列出所有指令；打字可以搜尋指令的名稱與用途，Enter 選定。有子指令的（`lan`、`config`、`keys`）會再問一層，在那一層按 Esc 是回上一層。選到的指令就照你親手打的那樣執行：它列得出來的裝置、主機或編號，缺了就接著問；需要清單上沒有的東西的指令（`exec` 要一個指令），則顯示它的說明與範例。在最上層按 Esc 會離開清單，印出單獨打 `telepy` 一直以來印的那份純文字指令清單；Ctrl+C 則直接離開。`telepy --help` 永遠是純文字，說明就該能往上捲、複製、接管線。

忘了裝置叫什麼名字？`telepy ssh`、`sftp`、`status`、`vpn`、`proxy`、`forward`、`run`、`keys check`、`share add`（還有 `edit`、`rm`），以及 `telepy lan` 底下的指令（`lan add` 除外）都可以不填通道，直接從清單裡選：

```
$ telepy ssh

  Choose a device for ssh                      2 of 13 devices

  › rpi

  ❯ natlee-rpi5  ● online     8 ms  home
    rpi-garage   ○ offline  3d ago  home

  ↑↓ move    Enter connect    Esc cancel
```

↑ ↓ 移動，← → 翻頁，打字會依名稱或標籤篩選，Enter 選定，Esc 或 Ctrl+C 取消（結束碼 130）。打出名稱的開頭時，剩下的部分會用淡色接在後面，按 Tab 就補上（像 shell 一樣，先補到幾個名稱共同的地方）。清單會像 `less` 那樣用整個視窗，選完原本的畫面就回來。通道有好幾個帳號又沒有預設時，接著再選帳號。選完會印出完整的指令（`→ telepy ssh natlee-rpi5@pi`），下次可以直接照打（`--` 後面的部分只寫成 `…`，免得裡面有密碼）。離線的裝置排在最後，只有 `status` 選得了。只有一條通道時，`status` 與 `vpn` 就用它，不問是哪一條。

選完不會背著你就開始。`vpn`、`forward`、`proxy`、`lan scan` 與 `recordings play` 會先讓你看它打算怎麼做：每一項設定、預設是什麼、還能改成什麼，以及那在指令上怎麼寫。

```
  telepy vpn › nas

❯ What goes through  ‹ everything --all ›                            default
                       Websites see the device's address. The network
                       you are on and the connection to Telepy stay as
                       they are.
                       or the networks behind it --lan-only
                          another <network>

  Telepy's carrier   ‹ used if the device has it ›                   default
                       A small Telepy program there, so ping and UDP
                       work too. It runs only while the VPN does.
                       or not used --no-carrier

  Only try it        ‹ no ›                                          default
                       It starts, and runs until you press Ctrl+C. …
                       or yes --check

  Will run: telepy vpn nas@pi
  More options: telepy vpn --help

  ↑↓ move    ←→ change    Enter start    Esc back
```

Enter 照畫面上的開始，← → 更改反白的那一項，Esc 回去重選。改了什麼都會寫進印出來的指令，下次直接照打就能跳過這一頁。已經寫了是哪一台的指令不會看到它（`forward` 是寫了裝置與要連到哪裡）。容器裡也不必有人按 Enter：token 只看得到一條通道時，`telepy vpn` 直接開始；用通道 token 的 `telepy proxy` 也是。指令上已經寫了的不會再列一次。比較少用的選項留在 `--help`。

有人能回答時才會出現清單。接到管線、加了 `--plain` 或 `--json`、或設了 `CI` 時，沒填通道就照舊處理：`status`、`vpn` 與 `run` 只看得到一條時直接用它，`proxy` 印出你能用的通道，其他情況都是錯誤。其他沒人記得住的東西也是同樣的選法：`telepy lan wake`（還有 `show`、`check`、`os`、`watch`、`edit`、`rm`）的主機、`telepy forward` 要連到的 port、`telepy run` 的 snippet、`telepy sessions end` 的 session、`telepy recordings play` 的錄影、`telepy browse close`／`text`／`shot` 的瀏覽器、`telepy share add`／`edit`／`rm` 的人或群組，以及 `telepy admin users approve`／`decline` 的註冊。一次缺兩樣的指令（`telepy lan wake`、`telepy forward`、`telepy run`、`telepy share add`）會一樣一樣問，最後才印一次完整的指令。`telepy config install` 與 `telepy config remove` 則列出通道讓你勾（見下面的**你的 `~/.ssh/config`**）。`exec` 和 `cp` 一律不問：手一快就在選錯的裝置上跑了其中一個，那可不叫方便。

### 找出你的通道

```sh
telepy ls                                  # NAME  HEALTH  LATENCY  ACCOUNTS  LABELS  GROUP  SEEN
telepy ls --label env=prod --online --json
telepy ls --group "Lab"
telepy status box                          # 健康狀態、對外 IP 與內網位址、上線時間、裝置資訊與警告
```

### 加入裝置

```sh
telepy join                                # 加入這台電腦：先問過你，需要時才用 sudo
telepy join --no-sudo --name lab-pi        # 裝成這個帳號的服務，名稱自己取
telepy join --print                        # 要貼到裝置上的一次性指令，單獨印在標準輸出
telepy join --print --no-sudo              # 裝成使用者服務、不是系統服務；容器用 --docker / --compose，Windows 電腦用 --windows，路由器用 --openwrt
telepy join --print --name lab-pi --wait   # 接著等到 Telepy 經新的通道登入成功
telepy join status <id>                    # waiting、registered、connected、verified 或 failed
telepy join wait <id>                      # 再跟一次，例如按過 Ctrl+C 之後
telepy join cancel <id>                    # 只在還沒人用過時
telepy rejoin box --print                  # 在 box 的裝置上用它自己的金鑰重新裝好通道
telepy rejoin box --now                    # 讓 Telepy 透過 box 自己的通道，在 box 上執行
telepy rejoin box --here                   # 一樣的事，在 box 本機做
telepy rm box                              # 永久刪除 box：先列出會一起消失的東西，再請你輸入名稱
```

在要加入的電腦上執行 `telepy join`。它會先說要做什麼、問過你才動手（`--yes` 跳過這個問題），跑的是跟網頁一行指令同一支腳本，等到 Telepy 經新的通道登入成功才以 0 結束。用你自己的帳號執行，不要加 sudo：通道要裝成系統服務時它會自己要求 sudo，`--no-sudo` 則裝成你這個帳號的服務。在 Windows 上，管理員會先被要求權限，通道跟著電腦啟動；一般帳號則在登入時啟動。如果腳本中途停下來，或你在電腦開始登記之前按了 Ctrl+C、關掉終端機，這次加入就會取消。在 Linux 和 macOS 上，開始登記之後才關掉終端機，安裝還是會做完；在 Windows 上，請等它做完再關視窗。

它只會新增。你在這台電腦上的帳號已經有通道時，`telepy join` 什麼都不動，並說出是哪一條：要重新安裝那一條，請用 `telepy rejoin <tunnel> --here`，或在任何地方用 `--now`。

`telepy join --print` 是給別台裝置用的。它印出來的，就是網頁上 **通道 → 建立通道 → 一行指令** 給你的那一行，它在裝置上做什麼請看[一行指令加入裝置](device-join.zh-TW.md)。它只能用一次，30 分鐘後失效。標準輸出只有那一行指令，所以 `telepy join --print | pbcopy` 複製到的就是它；id、什麼時候失效、要不要 sudo 都印在標準錯誤。`--json` 只印 `id`、`expires_at`、`level`、`transport`、`tunnel` 和 `command`。指令裡帶著一次性的密碼，用掉之前別讓它進到紀錄裡。`--via ssh` 或 `--via web` 讓裝置只走 Telepy 的其中一個連接埠，預設是 `auto`。

`--wait` 和 `telepy join wait` 在 Telepy 經通道登入成功時以 0 結束，加入失敗或過期時以 1 結束。按 Ctrl+C 只是不等了，指令照樣能用。Telepy 伺服器重開不會讓加入指令失效。如果還沒到期 Telepy 就不認得它了（被取消，或是把加入指令只放在記憶體裡的舊版伺服器重開過），等待會說它看不出結果，不會說成失敗；如果是重新加入，還會說那條通道現在的狀況。

`telepy rejoin <tunnel>` 給通道壞掉的裝置用。它的指令只認那條通道的金鑰：不會多出一條通道，也不會換金鑰。Telepy 上次看到這條通道是以使用者服務在跑時，指令就不帶 sudo，並且會說一聲。只有通道的擁有者能重新加入。

在終端機裡，記不得的可以不寫。`telepy rejoin` 會列出你的通道讓你選（不是你的那幾條是灰的，並寫著原因），再問要怎麼做：`--print`、`--now` 還是 `--here`。排第一的是 `--print`，它不會動到裝置。現在做不了的做法（裝置離線時的 `--now`）也是灰的。選完之後，`--now` 與 `--here` 在重啟通道前會再問一次，而且要打 `y` 才做：這裡只按 Enter 是「不」，所以不小心連按兩下也不會動到任何東西。`telepy rm` 會列出你能刪的通道；選了不算確認，還是要把名稱打一次。加了 `--yes` 就不列清單：不然選一下、按一次 Enter 就把通道刪掉了。最後會印出完整的指令（`→ telepy rejoin box --now`）；在腳本裡什麼都不問。

`telepy rejoin <tunnel> --here` 在你眼前這台電腦上做，而它必須就是那條通道的裝置。它跟 `telepy join` 一樣會先問。在 SSH 連線裡它會拒絕，因為你的 shell 可能正是經過那條通道進來的，會在半路被切斷：那時請用 `--now`。

`telepy rejoin <tunnel> --now` 讓 Telepy 自己在裝置上執行重新加入，走的就是它要換掉的那條通道。支援 Linux 與 OpenWrt 裝置，以及通道跟著電腦啟動的 Windows 電腦（登入時才啟動的那種，只能在那個登入裡重新安裝）。系統服務 Telepy 會用 root 登入，使用者服務則用跑那個服務的帳號登入，而這個帳號必須是通道的登入帳號之一。token 放在私用檔案裡交給裝置，絕不會出現在指令列上。執行時通道會重新啟動，新服務要用這次重新加入的標記登入才算數。只執行一次，不會重試。失敗時，CLI 會印出裝置上的最後幾行訊息，以及 `telepy rejoin <tunnel> --print` 這條回頭路。除了 `tunnels:join`，還需要 `ssh:exec`。

加入指令要 `tunnels:join` 這個 scope。瀏覽器登入會要求它，但同意頁預設不勾：執行 `telepy login` 時自己勾起來，或改用有 `tunnels:join`（或 `tunnels:manage`）的 API token。沒有的話，`telepy join` 會告訴你用哪個指令拿到它。

### 分享通道

```sh
telepy share ls                                 # 你管理的通道，誰能用
telepy share ls box --members                   # 只看一條，連群組裡有誰也列出來
telepy share ls --who alice                     # alice 能用哪些通道
telepy share add                                # 從清單選通道和人，其餘的在同一頁上設定
telepy share add box alice --account pi         # alice 可以用 pi 登入 box，直到你移除
telepy share add box group:ops --permission edit --account pi --for 8h   # 分享給整個群組，只有這一班
telepy share edit box alice --permission admin  # 只改你寫的，其他照舊
telepy share edit box alice --until never
telepy share rm box alice                       # 不再分享
```

對方用的是自己的 Telepy 帳號和自己的 SSH 金鑰，你不用傳任何東西過去。你要決定的有三樣：

- **權限**（`--permission`）：`view`（檢視）看得到通道和它在不在線；`edit`（編輯）還能改通道的設定；`admin`（管理）是裝置上的每一個帳號，之後才加的也算，另外還能分享和刪除這條通道。預設是 `view`。
- **可登入帳號**（`--account`，一個寫一次；或 `--no-accounts`）：裝置上的哪些帳號。這一樣沒有預設值，因為怎麼猜都不安全。不必說的只有兩種：`admin`，它就是全部；還有一個帳號都還沒登記的通道，那時候誰都還登入不了，只看權限（`view` 看得到通道，`edit` 還能改它的設定）。
- **存取期限**（`--for 8h`；`--until 2026-12-31` 是到那天結束；`--until 2026-12-31T18:00`；或 `--until never`）：不寫就一直有效，直到你移除。

期限到了，或是你移除之後，對方經由 Telepy 的連線會中斷，Telepy 為對方放到裝置上的金鑰也會拿掉。它只拿掉自己放的：有人手動加進去的金鑰會留著。

在終端機裡，記不得的可以不寫。通道和人各從一份清單裡選，其餘的都在這一頁：

```
  telepy share add › nas › grace（grace@example.com）

    權限        ‹ 檢視 ›                                                 預設
                  看得到通道和連線狀態，不能改設定。
                  或 編輯 --permission edit · 管理 --permission admin

  ❯ 可登入帳號    pi                                             --account pi
                  只有勾選的帳號能登入；都沒勾就只看得到通道。

    存取期限    ‹ 直到你移除 ›                                           預設
                  或 1 小時後 --for 1h · 8 小時後 --for 8h · 1 天後 --for 1d
                     7 天後 --for 7d · 30 天後 --for 30d
                     其他值 --until <date>

  結果：grace 可以用 pi 登入 nas，直到你移除它
  會執行：telepy share add nas grace --account pi
  更多選項：telepy share add --help

  ↑↓ 移動    Space 選    Enter 分享    Esc 取消
```

**結果**那一行說的就是最後會變成怎樣，按 Enter 就是答應這件事，不會再問一次。只有它不再是真的、或你沒能看到全部的時候例外：頁面開著時有人改了分享設定，或視窗太小、放不下整個結果。那時會列出現在是怎樣、之後會怎樣，再問你。`telepy share edit` 打開的是同一頁，一開始就填好對方現在有的。

**什麼時候會先問。** 只影響你指名的那個人，就直接做。還會影響別人的時候（例如對方用自己的群組分享出去的那些人，或對方建立、會因此失效的通道 token），會先列出來再問你，只按 Enter 等於「不要」。你設的期限反而讓對方有更多時也一樣：你分享給 `bob` 的那一份結束之後，換 `bob` 所在的群組接手，而那個群組給的比不改還多。`edit` 和 `rm` 加上 `--keep-token <名稱>` 可以留下那個 token，之後算你的。在腳本裡，同一份清單會印到標準錯誤，什麼都不做，結束碼是 2，直到你加上 `--yes`。如果從列出清單到你回答之間有人改了分享設定，讓那份清單不再成立，也什麼都不做，改列出新的清單。

**還能從群組進來。** 如果 `bob` 也在 `group:night-shift` 裡，而那個群組也能用 `box`，那麼取消你分享給 `bob` 的那一份，並不會把 `bob` 擋在外面：之後照群組給的，甚至可能更多。`telepy share rm` 會說清楚，告訴你怎麼做才真的進不來（是你自己的群組就用 `telepy share group edit night-shift --remove bob`），然後問你。腳本在這種時候要寫 `--back-to-group`，只寫 `--yes` 不夠：以為已經把人擋掉的腳本，錯起來最貴。

**要求先確認身分（step-up）的通道。** 要給任何人更多存取，只能在網頁上做，那裡才能請你確認身分；指令會印出網址。把存取收回來，在哪裡都行。

**管理員關掉了你的「分享通道」。** 給出去的還是收得回來：把分享改小、取消分享、把人從你的群組拿掉都可以。只是不能再讓任何人得到更多，而且在你按 Enter 之前，畫面上就會說。

`telepy share ls` 只要 `tunnels:read`，其他的還要 `tunnels:share`。`telepy login` 不會要求它：第一次執行 `telepy share add` 時會請你重新登入來要，在同意頁自己勾**分享通道**。[用代碼登入](cli.zh-TW.md#用代碼登入)的拿不到它，請用瀏覽器登入，或用 [API token](cli-tokens.zh-TW.md#用-token-分享通道)。從這裡做的每一次改動也都會通知你，所以不是你做的，也不會沒人發現。

### 回覆存取申請

已經能用你某條通道的人，可以在網頁上申請更多：另一個帳號，或更高的權限，用一段時間。網頁會通知你，要回覆在這裡就行：

```sh
telepy share requests                           # 還在等你回答的，先來的在前面
telepy share requests box                       # 只看一條通道
telepy share approve                            # 從清單選一個申請，頁面上只問一件事：給多久
telepy share approve 12                         # 先說對方會多了什麼、到什麼時候，再問你
telepy share approve 12 --for 8h                # 比申請的長或短都可以，15m 到 7d
telepy share decline 13                         # 對方現在有的不變
```

```
  12  carol 想用 root 登入 office-pi，3 天  3 小時前
      「on call this weekend」
  13  erin 想要 office-pi 的編輯權限，1 天  5 分鐘前
      沒有寫原因
  核准用 `telepy share approve 12`，婉拒用 `telepy share decline 12`
```

引號裡是對方自己寫的，Telepy 只負責轉達，不替內容背書。

光看編號看不出來答應的是什麼，所以 `approve 12` 會先講清楚再問；腳本用 `--yes` 回答。核准的東西時間到就自己結束，你分享給對方的還在。婉拒不會再問：對方在網頁上看得到結果，也可以再申請。如果另一位管理的人先回答了，或對方自己撤回了，會告訴你是誰，什麼都不會變。

`telepy share ls` 也看得到每條通道有幾個申請在等。要求先確認身分的通道，只有網頁能核准，跟其他「給得更多」的事一樣；婉拒在哪裡都行。

### 你自己的群組

老是分享給同一批人的話，把他們放進一個群組，分享給群組就好：

```sh
telepy share group add ops carol dave           # 建一個，這時還沒分享任何東西給它
telepy share add box group:ops --account pi     # 現在裡面每個人都能用 box
telepy share group ls                           # 你的群組：裡面有誰、分享了哪些通道
telepy share group edit                         # 選一個群組，再勾裡面有誰
telepy share group edit ops --add erin --remove dave
telepy share group edit ops --name on-call      # 改名，分享照舊
telepy share group rm on-call                   # 刪掉群組，通道都還在
```

加進群組的人，會拿到分享給它的每一條通道；離開的人，從它那裡得到的都會收回。是哪幾條通道，指令上看不出來，所以先列給你看再問：

```
ops 會有這些改變：
- 加入 erin
    office-pi：沒有存取權 → 檢視，pi
- 拿掉 dave
    office-pi：檢視，pi → 沒有存取權
要套用嗎？ [y/N]
```

沒有任何通道分享給它的群組，沒什麼好列的，直接改。腳本要加 `--yes`。有一個名字找不到，就一個人都不加、也不拿掉：只改了一半的名單，通常要到星期五晚上才會有人發現。

這裡管的是你自己建立的群組。管理員維護的，和別人建立、你在裡面的，都不歸你改。只限某幾條通道的登入完全不能動群組，因為群組可能連到其他通道。

### SSH、scp 與 sftp

```sh
telepy ssh box                             # 用這條通道的預設帳號
telepy ssh box@pi -- uname -a              # <通道>@<帳號>（寫成 pi@box 也行）
telepy ssh box -N -L 8080:localhost:80     # 轉發一個連接埠、不開 shell（見「連接埠轉發」）
telepy ssh box -i ~/.ssh/id_work           # 兩段連線都用指定的金鑰
telepy ssh box --ssh-opt "-o ServerAliveInterval=30"   # 其他任何 ssh 選項（可重複；scp / sftp 也適用）
telepy ssh box/nas                         # 在 box 後面的一台機器上開 shell：寫 `telepy lan ls` 裡的標籤或位址
telepy ssh box/                            # 從清單裡選一台
telepy ssh box@pi/admin@192.168.1.20:2222 --ssh-opt "-i ~/.ssh/nas_key"   # 裝置的帳號、登入帳號、port，還有只給那台機器用的金鑰
telepy scp ./build.tar.gz box@pi:/tmp/
telepy scp -r box@pi:/var/log/app ./logs
telepy sftp box@pi
telepy rsync -az ./site box@pi:~/   # rsync 的選項照常寫；telepy 自己的（--identity、--ssh-opt、--via）放前面
```

這些指令執行的是你系統上的 OpenSSH，用**你的個人 SSH 金鑰**登入，經過 Telepy 的閘道和通道連到裝置。走的路就是網頁上 **SSH 設定**對話框幫你設好的那一條。

`telepy rsync` 把同一個 ssh 當成 `-e` 交給你系統上的 rsync，所以裝置上也要裝 rsync。rsync 自己的 `-i`（`--itemize-changes`）照舊，所以這裡的金鑰選項寫成 `--identity`；你自己給的 `-e` 會被拒絕，因為那樣就繞過 Telepy 了。

`~/.ssh/telepy/` 裡會寫入兩個檔案（可以用 `TELEPY_SSH_DIR` 換資料夾）：

- `<alias>-<代號>.conf`：產生出來的設定檔，裡面的 ProxyCommand 指回這個檔案本身。代號代表這一種連法：伺服器、通道、帳號、金鑰、`--via`，還有是哪一個 telepy；
- `known_hosts-<server>-<通道編號>`：釘選好的主機金鑰：Telepy 閘道的，和那台裝置的。

所以同時連好幾台、或 VPN 斷線重連，都不會蓋掉彼此的檔案。接著用 `-F` 啟動 OpenSSH。你自己的 `~/.ssh/config` 完全不會被碰到。

在終端機裡開 shell 時，畫面上會先留一行 `… 正在以 pi 連到 box`，那是 ssh 在登入：先登入 Telepy，再登入裝置，兩次完整的 SSH 握手，所以裝置離得越遠，等得越久。跑指令、`-N`、`--plain` 或接到管線時不印這一行。第一次連一台裝置會多等一下，因為 telepy 要先問出你說的是哪一條；之後它記得上次連到哪裡，要問的事一次問完。

**進去打字的連線會多留五分鐘。** 離開 `telepy ssh box` 之後，已登入的那條連線會在背景等著；五分鐘內再執行 `telepy ssh box`，就直接用它，不必再登入兩次。畫面上那一行會寫 `（沿用 2 分鐘前的登入）`。一條連線同時只給一個視窗用：第一個視窗還開著時，連到同一台裝置的第二個視窗會自己登入一條，其中一條斷了，另一個視窗不受影響。留著的連線結束之前，Telepy 的連線清單上都看得到。telepy 每次還是要先問過 Telepy 才讓你連進去；失去權限，或在 Telepy 按**結束**，留著的連線都會跟其他連線一樣被切斷。登出也會收掉它們；還開著的視窗可以用到你關掉為止。

這段時間裡你在裝置上的群組變了（例如剛把自己加進 `docker`），telepy 會發現，自己重新登入。其他只有重新登入才會生效的東西，用 `telepy ssh box --new`。`TELEPY_SSH_KEEP` 設定留幾分鐘，`0` 是不留。只有進去打字的才留：帶指令的、轉發連接埠的、加了 `--ssh-opt` 的、要你再驗證一次的通道，都照原本的方式連，`--no-check` 和用相對路徑指定的金鑰（`-i ./key`）也是；Windows 上也一樣。金鑰要碰一下才能用的話，不會在背景另外登入一條。

### 用 telepy scp 複製檔案

在終端機上，`telepy scp` 會為整次複製顯示一個進度，不是一個檔案一行：

```
⠙ scp  project  ━━━━━━━━━━━━━─────────────   51%  44.6 MB / 87.3 MB · 34.3 MB/s · 剩 1.2 秒
  34 / 128 個檔案 · src/assets/note-042.md
```

不管有幾個檔案，最後只留下一行：

```
✓ scp  project → box:~/project（128 個檔案，87.3 MB，花了 2.6 秒）
```

- **登入的還是你系統上的 ssh**，所以密碼、金鑰密碼、主機指紋都照舊問你；登入之後的複製才由 telepy 來做。
- **檔案全部到了，才會換掉原本的。** 在那之前，它是目的地旁邊的 `.telepy-….part`。按 Ctrl+C、網路斷掉、把視窗關掉，原本的檔案都還是原本的樣子；傳到一半的會刪掉，telepy 也會說有幾個檔案已經複製好。（連線斷了就沒辦法收拾裝置那一側，這時它會告訴你那裡留下了什麼。）有的檔案只能直接寫進去，例如資料夾不能放新檔案、或檔案是別人的；這種檔案要是沒寫完，telepy 會明講。
- **一個檔案有問題，不會拖累其他的。** 沒複製成功的會連同原因列出來，結束碼是 1。

沒有人在看進度、或畫不出進度的時候，照舊由你系統上的 `scp` 複製：輸出接到管線或檔案、加了 `--plain`、終端機不吃游標控制碼或不是 UTF-8、用了只有 `scp` 才有的選項（`--ssh-opt -p`、`--ssh-opt "-l 800"`）。裝置沒有 SFTP 時改用 `scp` 的舊協定，telepy 會先說一聲。

### 用 telepy rsync 同步

`telepy rsync` 的複製還是由你系統上的 rsync 來做；在終端機上，telepy 把 rsync 回報的數字畫成跟 `telepy scp` 一樣的進度：

```
⠼ rsync  site  ━━━━━━━━━━━━━━━━━━━─────────────────   54%  46.5 MB · 29.0 MB/s · 剩 1.3 秒
  已檢查 116 / 130 個，複製了 114 個 · site/assets/page-072.png
```

```
✓ rsync  ./site → box:~/（128 個檔案，85.1 MB，花了 2.9 秒）
```

要是兩邊本來就一樣，這一行會說沒有東西需要複製。

- **百分比算的是什麼。** 已經複製的大小，佔全部的多少。如果發現大部分檔案都沒變，就改算檢查過幾個檔案：只有三個檔案要傳的同步，寫「40 GB 的 0%」沒什麼幫助。macOS 內建的 rsync 和 3.1 之前的 rsync 只會回報一個個檔案，所以那時的百分比是用檔案數算的。
- **Ctrl+C 直接交給 rsync**，它會照往常自己收拾。同一個指令再執行一次，就接著做。結束碼一律是 rsync 的。
- **想看 rsync 自己的輸出，跟它要就好。** 加了 `--progress`、`-P`、`--info`、`-n` 或 `-q`，輸出接到管線或檔案，或用 `--plain`，看到的就是 rsync 原原本本印出來的。`-v` 照樣列出檔名，寫在進度上方。

### 用 telepy sftp 瀏覽檔案

在終端機上，`telepy sftp` 會打開裝置上的提示字元。登入一次，接下來做的事都走同一條連線：

```
$ telepy sftp box@pi
… 正在以 pi 連到 box
已連到 box，帳號 pi。`help` 列出指令，`exit` 離開。
box:~> ls
app/   logs/   site/   backup.tar.gz   notes.md
box:~> cd site
box:~/site> get -r assets
✓ sftp  assets → ./assets（128 個檔案，87.3 MB，花了 2.8 秒）
box:~/site> put new.css
✓ sftp  new.css → box:~/site/new.css（4 KB）
box:~/site> exit
```

- **指令就是 sftp 的那些**：`ls`、`cd`、`get`、`put`、`rm`、`rename`、`mkdir`、`chmod` 等等，萬用字元與平常的選項都能用（`-r` 複製資料夾，`-p` 保留時間與權限）。`l` 開頭的（`lcd`、`lls`、`lpwd`、`lmkdir`）管的是你的電腦，`!` 則在你的電腦上執行任何指令。`help` 列出全部，`help ls` 細說一個。跟所有的 sftp 一樣，`rm` 不會再跟你確認一次；它連第一次都不問。
- **複製用的是 `telepy scp` 那一套**：同樣的進度，檔案全部到了才換掉原本的。按 Ctrl+C 只停下那次複製，接著就回到提示字元，打錯一個 `get` 不必重新登入。資料夾裡的連結跟所有的 sftp 一樣不會複製，結果裡會說有幾個；`telepy scp -r` 則會跟著連結走。
- **Tab 會補完**指令，以及兩邊的檔案名稱。↑ ↓ 叫回之前打過的指令；離開之後什麼都不留。

指令是從管線或檔案來的、加了 `--plain`、終端機不吃游標控制碼或不是 UTF-8 時，照舊執行你系統上的 `sftp`。它還有幾個這裡沒有的指令（`reget`、`reput`、`copy`、`lumask`、`progress`、`version`），要用就打 `telepy sftp --plain box@pi`。

### 你的 SSH 金鑰

`ssh`、`scp`、`sftp`、`forward` 需要一把 Telepy 認得、而且裝置那個帳號也收的個人 SSH 金鑰。啟動 OpenSSH 之前，telepy 會先問 Telepy：這台電腦送出的金鑰（預設的金鑰檔、`-i`、ssh-agent 裡的）在每一關會怎樣。被擋的話，它會說是哪一關、怎麼修，不會只丟給你一句 OpenSSH 的 `Permission denied (publickey)`，再附贈一句 `Connection closed by UNKNOWN port 65535`。在終端機裡，它還會問你要不要當場修好：

- **Telepy 不認得你的金鑰**：打開網頁的金鑰頁並先填好這把金鑰，你在網頁上確認，telepy 等它出現。這台電腦還沒有金鑰的話，會先用 `ssh-keygen` 做一把。沒有別的東西擋著的話，它只問一次，問的是整條路：你在網頁按下去之後，它就把金鑰放上裝置的那個帳號並連進去，回到終端機時不會有第二個問題在等。（要求 step-up 的通道還是要你在網頁確認一次，那一頁會自己打開。）
- **金鑰不在裝置上**：telepy 把它放上這台裝置的金鑰清單，只放到這個帳號，然後等 Telepy 裝好。說不用的話，還是會讓 ssh 試一次：裝置也可能從那個帳號的 `authorized_keys` 以外的地方認得金鑰，那裡 Telepy 看不到。同一把金鑰、同一個帳號、同一台裝置，之後不會再問。
- **這條通道要求 step-up**：打開通道頁請你確認身分，telepy 等你確認。

同樣的檢查和修法也可以單獨使用：

```sh
telepy keys                                # 你在 Telepy 的金鑰，以及這台電腦有哪幾把
telepy keys add                            # 加入這台電腦的金鑰（在瀏覽器裡確認）
telepy keys add ~/.ssh/id_work.pub --device box@pi   # 指定一把，順便放上 box 的 pi 帳號
telepy keys check box@pi                   # 一關一關看：ssh 會被哪裡擋下
telepy keys check box@pi --yes             # ……並把你的金鑰放上 box 的 pi 帳號清單
```

```text
✓ this computer    offers 1 key: ~/.ssh/id_ed25519
✓ Telepy           knows your key "laptop"
✓ box              online
✗ pi@box           your key isn't in authorized_keys
```

裝置離線也沒關係：`telepy keys add --device` 和 `telepy keys check --yes` 照樣把金鑰放上它的清單，等裝置回來，Telepy 就自己裝好，不用再跑一次。

**為什麼加金鑰要走瀏覽器**：金鑰在加它的那個登入結束後還是有效，所以 token 和 CLI 登入可以讀你的金鑰、把你已經加過的放上裝置，但不能新增。新增留在網頁上按一下，旁邊就是 telepy 印出來的指紋可以對照。把金鑰放上裝置需要 `ssh:exec` 這個 scope，瀏覽器登入預設就有：能以那個帳號執行指令的人，本來就能自己把金鑰加進去。

沒有終端機時，telepy 只會說明。會被 Telepy 自己擋下的情況（不認得的金鑰、還沒確認是你、裝置離線），它在 OpenSSH 之前就停下。裝置收不收你的金鑰由裝置決定，所以在裝置上找不到金鑰時，telepy 會說一聲，然後讓 ssh 試試看。`--no-check` 或 `TELEPY_NO_KEY_CHECK=1` 可以跳過檢查，例如 Telepy 看不到的硬體金鑰。

### 網頁連接埠還是 SSH 連接埠

`telepy ssh`、`scp`、`sftp`、`rsync`、`forward`、`vpn`，以及 `telepy config install` 寫的區塊，都先走 Telepy 的 **SSH 連接埠**，連不上才改走**網頁連接埠**。沒有東西要選，也沒有問題要回答：在家就是一般的 ssh，到了只放行 HTTPS 的網路，同一條 SSH 就包進 WebSocket（`/ws/gateway/`）走。那一段的 ProxyCommand 就是 `telepy` 自己，不需要 python3。

不管走哪邊，裡面的 SSH 都一樣：你的金鑰、釘選的主機金鑰、裝置自己的 sshd。改走網頁連接埠時，stderr 會留一行說明原因。接下來 30 分鐘會先試網頁連接埠，不必每次都等 SSH 連接埠逾時（大約 6 秒），之後再輪回 SSH 連接埠先試。已經走在網頁連接埠上的連線，不會因為 SSH 連接埠恢復就被切斷，編輯器存檔存到一半不會斷線。

`telepy doctor` 會列出裝的是哪一種，以及現在實際走哪個連接埠：

```text
✓ telepy ssh      on its SSH port, and through its web port when that
                  doesn't answer (carried by telepy)
✓ ssh config      on its SSH port, and through its web port when that
                  doesn't answer (carried by telepy) (~/.ssh/telepy.conf)
✓ right now       the SSH port telepy.example.com:24242 (the web port only
                  when it doesn't answer)
```

走網頁連接埠時，SSH 那一段每 30 秒送一次 keepalive，所以前面的代理（CDN、負載平衡器）不會把閒置的連線切掉。

走網頁連接埠時（還有對 HTTP 代理送 CONNECT 時），`telepy` 帶的是一般桌面 Chrome 的 User-Agent，只看這個標頭的代理會把它當瀏覽器放行。要換成別的字串，就設 `TELEPY_USER_AGENT`；`%20` 這類寫法會先解開。TLS 握手仍是 `telepy` 自己的，會比對指紋的服務還是看得出來。

想固定只走一個連接埠（你知道哪個網路只通哪一個，或想刻意試另一個）：

```sh
telepy ssh box --via ssh                   # 只走 Telepy 的 SSH 連接埠
telepy ssh box --via web                   # 只走網頁連接埠
```

`TELEPY_SSH_VIA` 對每個指令都有一樣的效果。指定了一個連接埠，連不上時 telepy 就說明原因並結束，不會去試另一個。走 SSH 連接埠時，Telepy 記到的可能是擋在前面那層的位址（OrbStack 或 Docker 的連接埠轉發、NAT），不是你的；想讓登入紀錄記到你真正的位址，就用 `--via web`。

舊版在改走 SSH 連接埠之前會先問你（`--fallback`、`telepy config fallback`）。這個問題已經拿掉了：旗標還收，但不做任何事；舊版寫的區塊照樣能用，也不會再問。

### 你的 `~/.ssh/config`

想把裝置放進你自己的 ssh 設定：

```sh
telepy config install box nas              # 這兩台；放在 ~/.ssh/telepy.d/，整個檔由 telepy 產生
telepy config install --all                # 你能用的每一條通道，之後新增的也會由 config update 補上
telepy config update                       # 讓檔案跟上 Telepy：新增、改名、刪除的通道，變動的帳號與金鑰
telepy config update --check               # 只回報；有東西要改時結束碼是 1（登入腳本、排程）
telepy config remove nas                   # 從 ssh 設定拿掉一台（通道還在）；之後 update 也不會放回來
telepy config install --all --file ~/.ssh/config   # 只寫進一個檔，跟以前一樣（update 不管它）
```

在終端機裡，`config install` 或 `config remove` 不填通道的話，telepy 會把通道列出來讓你勾：空白鍵勾一條，Ctrl+A 把符合你打的字的全部勾起來，Enter 就照勾的那些去做。什麼都沒勾時 Enter 不做事：反白的那一列不會被當成答案。`install` 列的是你能用的通道，已經裝過的排在最後、勾不了；`remove` 列的是檔裡有的通道，後面附上它的主機名稱。做完會印出完整的指令（`→ telepy config remove nas cam`）。接到管線、加了 `--plain` 或在 CI 裡就什麼都不問，不填通道照舊是錯誤。

你登入的每台伺服器在 `~/.ssh/telepy.d/` 裡都有自己的檔，`~/.ssh/config` 最上面則加一行 `Include telepy.d/*.conf`，只加一次。ssh 採用第一個讀到的值，所以你寫在後面的 `Host *` 預設值，蓋不過 Telepy 的主機金鑰釘選和 keepalive。檔案開頭幾行記著這是誰的、裝了什麼，telepy 每次都整份重寫，所以改了名的通道就是換個名字，刪掉的就不見了。主機只在三件事都成立時才會被拿掉：這個檔是你在這台伺服器上裝的、沒人改過、你的登入沒有限定通道。有限定的話，telepy 分不出通道是被刪了還是你看不到，所以乾脆不替你管這個檔。手動改過會被發現、原樣留著（在終端機裡會問要不要換掉，你的版本會留一份備份）；自己的設定請寫在 `~/.ssh/config`。主機金鑰存在 `~/.ssh/telepy_known_hosts`，ssh 第一次連線時記下的金鑰也會留著。改動或刪掉的每個檔都會先備份到 telepy 設定資料夾裡的 `backups`（`~/.config/telepy/backups`），放在那裡是因為任何 `Include` 都讀不到它。`telepy doctor` 會告訴你這個檔是不是落後 Telepy 的通道清單。

網頁的 SSH 設定對話框或舊版 telepy 裝的主機在 `~/.ssh/telepy.conf`。`install` 或 `update` 在那裡找到這台伺服器的主機時會問你：換成新檔、全部刪掉，或是留著。留著的那些名字不會再寫進新檔，因為 ssh 會把兩個同名的主機一行一行拼在一起，結果誰都不像。沒有終端機就什麼都不問、什麼都不搬；腳本裡加 `--take-over` 就會換掉。和網頁對話框一樣，它不會去動屬於另一台 Telepy 伺服器的同名裝置。想讓兩邊並存，就替這台伺服器的名稱加前綴：網頁的 SSH 設定對話框裡，裝置名稱旁邊的**加前綴**。

telepy 寫進去的主機名稱，從此就是你電腦上的一個字。其中有哪個在電腦上還有別的意思時（ssh 會把它讀成 IP 位址、它是 `localhost`、或伺服器的管理員把它列為另有所指的名稱），`install` 與 `update` 會在 stderr 說出來，加 `--print`、`--check` 時也會；`update --json` 則把它列在 `also` 底下。出路是替這台伺服器設名稱前綴（在網頁的 SSH 設定對話框設定），之後 `telepy config update` 會寫入新名稱，並把舊名稱從它的檔案裡拿掉。詳見[通道名稱](device-connections-identity.zh-TW.md)。

你自己的主機如果經過 telepy 這次拿掉的名稱，telepy 不會動它；從網頁「網路拓撲」頁貼的區網主機就是，它有一行 `ProxyJump <裝置>`。`install`、`update` 與 `remove` 會在 stderr 把它們一一說出來，加 `--print`、`--check` 時也會；`update --json` 則列在 `left_jumping`（`host` 與 `through`）。telepy 讀的是 `ProxyJump` 那一行，以及最單純的 `ProxyCommand ssh -W %h:%p <名稱>`；其他寫法的 `ProxyCommand` 是一段 shell 指令，不會去讀。把那台主機改成現有的名稱就好。裝置後面的區網主機其實不需要這一段：`telepy ssh <tunnel>/<host>`。

`config tidy` 則是幫你簡化現有的設定檔：

```sh
telepy config tidy                         # 簡化 ~/.ssh/config：列出改了什麼與 diff，問過才寫入，並留下 config.bak
telepy config tidy --check                 # 只回報；還能更精簡或有值得一看的行，就以 1 結束（給 dotfiles 的 CI 用）
```

它不需要登入，也絕不會把檔案傳到任何地方。規則和網頁上的 **SSH config 編輯器**一樣（同一套引擎，靠共用的測試案例確保一致）：

- 好幾台主機共用的行只寫一次，放在它們後面的 `Host a b c` 區塊裡。自己設了不同值的主機會保留自己的值。
- `Host web1` 底下的 `HostName web1.example.com` 會變成 `HostName %h.example.com`。
- ssh 永遠讀不到的重複行會被刪掉。

改完之後，檔案裡的每個名稱都會重新解析一次，結果必須和之前一模一樣。不會有東西被搬過 `Match` 或 `Include`，Telepy 自己的區塊也會保留標記。它還會列出永遠不會生效的行，以及 ssh 不認得的選項。

`--wildcards` 允許在檔案裡沒有其他名稱會對到時改寫成 `Host web-*`。`--yes` 不問直接寫入（一樣會先備份）。`--file <path>` 用來簡化別的檔案。

### VS Code 與 VSCodium

在編輯器裡做遠端開發，底下就是一般的 ssh。VS Code 的 **Remote - SSH** 和 VSCodium 的 **Open Remote - SSH**（在 Open VSX 上）都會讀 `~/.ssh/config`、列出裡面每個 `Host`，所以跑過 `config install` 之後，裝置就已經在清單裡了。選一台，編輯器會像對待任何一台機器一樣，在裝置上裝好它的 server；中間隔著 Telepy 這件事，它完全不必知道。

```sh
telepy config install --all                # 先走 SSH 連接埠，連不上才走網頁連接埠（不需要 python3）
telepy config install --all --via web      # 只走網頁連接埠
telepy config install --all --via ssh      # 只走 SSH 連接埠
```

預設很適合在不同網路之間跑來跑去的筆電：在家就跟一般 ssh 一樣走 SSH 連接埠，到了只放行 HTTPS 的網路就不問、直接改走網頁連接埠，並在編輯器的 log 留一行說明原因。編輯器從來不必回答任何問題，這點很重要，因為它根本沒有終端機可以讓你回答。

連 Telepy 的那個區塊執行的是 `telepy _carrier`，跟 `telepy ssh` 用同一個載體。PATH 上找得到的就是這個 telepy 時，只寫 `telepy` 這個名字，同一份設定檔就能在好幾台電腦上共用。通道有增減時，`telepy config update` 會把整個檔更新到最新，連 Telepy 的那個區塊也一起。

裝置那邊要跑得動編輯器的 server：glibc 的 Linux（x64、arm64、armhf）、macOS 或 Windows。OpenWrt 這類 musl 系統的路由器通常不行，不過 `telepy ssh` 和網頁終端機在那裡照樣能用。裝置連不到外網時，可以讓電腦先下載 server 再傳過去（VS Code 的 `remote.SSH.localServerDownload`）。

### 執行指令

```sh
telepy exec box -- systemctl is-active nginx
telepy exec --label env=prod -- uptime     # 每條帶這個標籤的通道，平行執行，每行加上「名稱 | 」前綴
telepy exec --group Lab -u root --timeout 300 -- apt-get -y upgrade   # 你的某個通道群組、指定一個帳號、逾時 ≤ 600 秒
telepy exec box nas --json -- df -h /
telepy exec box --wait-approval -- sudo reboot   # 指令規則把它攔下等核准時，繼續等下去
```

`exec` 會透過 Telepy 替每條通道開一個短暫的連線、執行指令、再把它關掉（`POST /api/ai/sessions`，接著 `POST /api/ai/sessions/{id}/exec`）。這些連線和 MCP agent 的待遇一樣：同樣的清理機制、指令規則與稽核。沒有指定的話，逾時是 60 秒。按 Ctrl+C 也會把這些連線關掉，以 130 結束；已經開始的指令可能還是會在裝置上跑完。每個人同時能開的這種連線有上限（網站設定的 **AI Sessions per User**，預設 3），所以目標比上限多時，多出來的會排隊等：指令還是每一台都會跑，只是一次幾台。你其他程式開著的連線（MCP agent、另一個 `exec`）也算在內；名額被它們佔滿時，這些目標會失敗，訊息裡會寫出上限。

這些指令會出現在 **AI 活動**頁面，顯示的是 token 的名稱；如果是瀏覽器登入，則顯示 CLI 的 app 名稱。

### 複製檔案

```sh
telepy cp box@pi:/var/log/syslog ./syslog
telepy cp ./config.yml box@pi:/etc/app/
telepy cp box/admin@nas:/srv/backup/db.tgz .   # 裝置後面的機器
```

`cp` 透過 Telepy 的 API 走 SFTP 複製，需要 `ssh:files` scope。要碰裝置後面的機器，就在斜線後面寫它：`<tunnel>[@account]/[login@]<host>:<path>`，主機用 `lan ls` 列出的標籤、位址或 id 都可以。由裝置的 sshd 開出這一跳，Telepy 用自己的金鑰登入那台；要改用密碼就設定 `TELEPY_LAN_PASSWORD`（只用這一次，不會存起來）。兩台機器都不用裝任何東西。`scp` 則是 OpenSSH 的做法，需要你的個人 SSH 金鑰。

裝置那一邊寫的是資料夾，或是指向資料夾的連結（Mac 上的 `/tmp` 就是）時，檔案會用原本的檔名放進去。

下載直接寫進磁碟（裝置上的資料夾會變成一個 zip），先寫進旁邊的暫存檔，全部到了才換成正式的檔名。網路斷了或你按了 Ctrl+C，原本的檔案都還在。（那個資料夾不讓你新增檔案，或檔案是別人的時，就直接寫進去。）上傳每 8 MiB 送一段，所以就算 Telepy 前面的代理限制了請求大小（Cloudflare 是 100 MB），大檔案也傳得過去，哪一段斷了就重送那一段。按 Ctrl+C 會把裝置上沒傳完的檔案刪掉。

在終端機上，複製時會顯示進度，前面寫著 `cp`。資料夾是邊打包邊送過來的，誰也不知道最後的 zip 有多大；所以百分比看的是 Telepy 讀完了資料夾的多少，旁邊的大小則是已經收到多少。

### 連線、錄影與片段

```sh
telepy sessions                            # 你的通道上的即時連線
telepy sessions end 42
telepy recordings ls --tunnel box
telepy recordings play 17 --speed 2        # 照錄影的節奏播放，停頓最長 2 秒（--idle-limit 0 保留每一段停頓）
telepy snippets ls --tunnel box
telepy run "restart service" box --var svc=nginx   # -y 跳過「先確認」的確認
```

結束一條連線不等於撤銷權限：對方還是可以重新連上。

### 區網主機

```sh
telepy lan ls box                          # Telepy 知道的、在這台裝置背後的區網主機
telepy lan map box                         # 把裝置的網段畫成位址地圖（# 主機、G 閘道、D 裝置、x 沒看到、. 空著）
telepy lan add box 192.168.1.20 --label nas --user pi --port 22
telepy lan rm box nas                      # 用 id、位址或標籤指定
telepy lan scan box                        # 掃描它的網路（network:scan），等完成，列出並多 WHAT、NOTE 兩欄
telepy lan show box 192.168.1.20           # 每個 port 看到什麼：網頁標題、伺服器、憑證、banner
telepy lan check box 192.168.1.20          # 現在只再探那一台（network:scan）
telepy lan schedule box --every 6h         # 裝置在線時用你的身分定時重掃（1h、6h、12h、1d、1w；off 停掉）
telepy lan watch box 192.168.1.20          # 掃描發現它不見、回來或 port 變了就告訴你
telepy lan wake box 192.168.1.20           # 從裝置送網路喚醒封包（ssh:exec；需要掃描讀到的 MAC）
telepy lan os box 192.168.1.20             # 它跑什麼系統：ping 的 TTL、SSH 問候、SMB 名稱，裝置能的話再加 nmap -O（network:scan）
telepy lan edit box nas --labels rack-2,prod --note "top shelf"   # 標籤與備註（tunnels:manage）
```

列出與 `show` 只需要 `tunnels:read`；`scan` 需要 `network:scan`。新增和移除需要 `tunnels:manage`，而這個 scope 只有 API token 拿得到。

**在其中一台開 shell**：`telepy ssh <tunnel>/<host>` 用系統的 ssh 經過裝置，連到它後面的一台機器。主機寫 `telepy lan ls` 裡的標籤或位址；登入帳號與 port 可以寫出來（`box/admin@nas:2222`），沒寫就用那台主機存的，再沒有就是 ssh 自己預設的登入帳號與 port 22。在終端機裡打 `telepy ssh box/` 會列出主機讓你選；在終端機裡，`lan ls` 與 `lan scan` 看到哪台開著 SSH 時，最後也會附一行可以直接複製的指令。登入那台機器是你自己的事，用你自己的金鑰或 ssh 問的密碼：Telepy 的金鑰留在伺服器上，所以這跟網頁終端機與 `telepy cp box/nas:…` 的登入方式不一樣。`-i` 是連到 Telepy 與裝置那幾段用的金鑰；只給那台機器用的金鑰寫在 `--ssh-opt "-i ~/.ssh/nas_key"`，整個 `--ssh-opt` 都是給最後那一段的，`-L`、`-R`、`-D` 也是；它加得了選項，改不了連線要去哪裡。你的 ssh agent 裡的金鑰會照 ssh 平常的做法拿去試那台機器。`telepy ssh` 在兩次 shell 之間留著的那條連線，這裡用不到。它的主機金鑰照 Telepy 伺服器與通道分開記在 `~/.ssh/telepy/lan/`，不進 `~/.ssh/known_hosts`：家裡與公司的 192.168.1.20 是兩台機器。telepy 不認得的名稱是錯誤，不會拿去查 DNS：請寫位址，或用 `telepy lan add` 給那台主機一個標籤。裝置的 sshd 要允許轉送（`AllowTcpForwarding`）；裝置是 Mac 時，主機要寫成位址。

掃描預設會對每個開著的網頁 port 送一個 `GET /`（HTTPS 的還會看它的憑證），才分得出路由器、NAS 還是 Proxmox；那些機器的紀錄裡會看到一筆從裝置來的普通瀏覽器請求（桌面版 Chrome；管理員可以在網站設定 → 裝置與網路換成別的 User-Agent）。其他 port 只聽、不送。`--no-identify` 就不送那個 GET。

掃描也會列出裝置本機在聽的服務（一列，位址是 `localhost`：只回應裝置自己 localhost 的服務也從那裡打得開，沒先說話的 port 一樣只送一個 `GET /`）、標出裝置的預設閘道，並跟前一次掃描比較。`lan scan` 最後一行會像 `Since the previous scan: 1 new (192.168.1.40); 1 not seen (192.168.1.33); ports changed on 1 (192.168.1.20 +443 -80).`，表格的 NOTE 欄寫 `this device`、`gateway`、`new`、`+443 -80` 或 `not seen`。只比這次掃過的網段裡的機器，port 也只比這次有探的，所以 `--ports` 給得比較少，不會算成「關了」。`lan ls` 開頭會寫上次掃描的時間、網段與閘道。

**定時重掃**（`lan schedule`，或網頁掃描視窗裡的「定時重掃」）用設定的人的身分、在裝置在線時跑同一個掃描；那個人失去 owner / ADMIN 時會自己停掉。整個網段的掃描之後，清單裡沒有的位址會告訴 owner 與 ADMIN 被分享者（一個網路的第一次掃描不算）。**注意**一台主機（`lan watch`，網頁上的鈴鐺）後，掃描或 `lan check` 發現它不見、回來，或 port 開了、關了就會告訴你。兩種都有站內通知、桌面通知、推播與 webhook 事件 `lan.new_hosts` / `lan.watched_host`，照你的通知偏好。只掃一個位址時（像 `lan check`）每個 port 都會試，不只最小的那個。

**喚醒機器**：網路喚醒封包只在裝置自己的網路裡傳得到，所以 `lan wake`（或網頁主機面板的「喚醒」）由裝置送出：依序試 `wakeonlan`、`etherwake` / `ether-wake`（也用 `sudo -n` 試）與 `python3`，Windows 裝置用 PowerShell，廣播到那台主機的網段，UDP 9。那台機器要開啟 Wake-on-LAN，Telepy 也要知道它的 MAC 位址（機器開著時掃描一次，會從裝置的鄰居表讀到）。看得到這條通道、而且在那裡有能用帳號的人都能喚醒它的機器；每次喚醒都記在通道的日誌裡。**標籤與備註**（`lan edit`，或主機面板的「細節」分頁）由你自己寫，掃描不會動，網頁的搜尋也找得到（`label:rack-2`，或備註裡的任何一個字）。

### 連接埠轉發

```sh
telepy forward box 192.168.1.20:8080 --open   # 區網的網頁：把 port 轉到 localhost，再打開你的瀏覽器
telepy forward box@pi nas --open              # 用 `telepy lan ls` 裡的標籤指定主機；用它第一個網頁 port
telepy forward box localhost:3000 -l 13000    # 裝置自己的 3000 port，開在 localhost:13000
telepy ssh box -N -L 8080:localhost:80 -L 15432:localhost:5432   # 一次轉好幾個
telepy ssh box -N -D 1080                     # SOCKS 代理：每個網址都照裝置看到的連
telepy ssh box -N -R 9000:localhost:3000      # 反方向：裝置的 localhost:9000 連到你的 3000
```

| 你想要 | 用 | 連線方向 |
| --- | --- | --- |
| 裝置或它後面那台機器的一個連接埠 | `telepy forward` | 你的電腦 → 裝置 → 主機 |
| 好幾個連接埠，或同時要一個 shell | `telepy ssh -L`（`-N` = 不開 shell） | 你的電腦 → 裝置 → 主機 |
| 每個網址都照裝置看到的連 | `telepy ssh -D`，再設定瀏覽器的 SOCKS 代理 | 你的電腦 → 裝置 → 任何地方 |
| 讓裝置呼叫你電腦上的東西 | `telepy ssh -R` | 裝置 → 你的電腦 |

`-L`、`-R`、`-D` 的寫法跟 ssh 一樣，Telepy 只負責經通道的那段路。用 `-L`、`-D` 和 `forward` 時，連到目標主機的是裝置，所以只有裝置需要連得到它。`-R` 預設只開在裝置的 localhost，除非它的 sshd 允許更多（`GatewayPorts`）。`telepy examples forward` 在終端機印出這些範例，網頁的「指令速查」會用你自己的連接埠組好指令。

`forward` 寫好跟 `telepy ssh` 一樣的 ssh config，經裝置跑 `ssh -N -L 127.0.0.1:<本機>:<主機>:<port>`，等本機 port 接得通就印出網址，然後一直轉到按 Ctrl+C。本機 port 用同一個號碼（1024 以下加 10000），被佔用就往後找空的；`--local` 可以自己指定。它只聽 127.0.0.1，只有這台電腦能用。需要 `tunnels:read` 與你的個人 SSH 金鑰，跟 `telepy ssh` 一樣。在網頁上，網路拓撲頁則是用 Telepy 的遠端瀏覽器開同樣的網頁。

### 網頁上的指令頁

上面這些在網頁的**指令**頁也都有，而且已經填好你自己的通道和帳號，複製下來就能跑。全部在同一頁：左邊的清單一個功能一列（埠轉發、VPN、檔案、多台裝置…），右邊一次只顯示一件事。每一項都能用 telepy CLI 跑；系統內建的 ssh 也做得到的，右邊有個綠色的 `ssh` 標記（任務會連旗標一起標，例如 `ssh -L`）。上面的「用什麼跑」選了 ssh 的方式時，只有 telepy 做得到的那幾項會變淡，改標 `>_` 圖示。

![指令頁：左邊是功能清單，右邊是一個範例——指令、每一段是什麼、跑出來長什麼樣](images/zh-TW/sheet-topic.png)

- **填空任務**（埠轉發、VPN（全部流量或一個網段）、跳到另一台機器、複製檔案）排在各自功能的最前面：把空格填一填，指令就跟著變。滑鼠移到指令的任一段，就會說明那一段在做什麼，它用到的空格也會亮起來；反過來，正在改的那一格也會點亮指令裡對應的那一段。指令底下是「跑起來長這樣」，用的是你填的數字。成功時不會印任何東西的指令（`ssh -N`）會直接講明。

![指令頁的一個任務：指令一段一段解說，以及跑起來的樣子](images/zh-TW/sheet-task.png)

- **範例**就是 CLI 自己的那一份，一個範例一張卡片。最上面是指令，每一段有自己顏色的底線，下面一行用幾個字說每一段是什麼；接著是跑出來的樣子。輸出是實際跑出來的，裡面的名稱是示意的。沒有東西可印的指令（在裝置上開 shell、要到瀏覽器裡完成的登入、要先取得管理員權限的 VPN）會說明接下來會發生什麼。
- **搜尋**（`/`）會找遍每個任務和範例，中文、English、日本語都可以。
- **telepy CLI：安裝與說明**是清單最上面一組，CLI 本身的說明也在這一頁：安裝與登入（三步，附這台電腦的安裝指令）、所有指令、疑難排解。你的帳號還沒有從 telepy 登入過的時候，需要 telepy 的卡片上方會提醒你，並附一顆按鈕直接打開安裝步驟。舊的 CLI 頁連結會轉到這裡。
- **telepy 還是 ssh？** 把功能重疊的工具放在一起比：連到埠與網路的 `forward`、`ssh`、`proxy`、`vpn`，搬檔案的 `cp`、`scp`、`rsync`、`sftp`，執行指令的 `ssh`、`exec`、`run`。看得出每個做得到什麼、需要什麼、誰包含誰。

![連到埠與網路：forward、ssh、proxy、vpn 各自做得到的事](images/zh-TW/sheet-tools.png)

同一份範例輸出在終端機也看得到：`telepy examples everyday --output`。
