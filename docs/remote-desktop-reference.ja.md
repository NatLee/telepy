# リモートデスクトップ：トラブルシューティングとリファレンス

<p align="center"><a href="./remote-desktop-reference.md">English</a> | <a href="./remote-desktop-reference.zh-TW.md">繁體中文</a> | <b>日本語</b></p>

リモートデスクトップがつながらない・うまく動かないときの対処、管理者向けのサイト設定と guacd、内部のしくみと API です。機能の使い方は[リモートデスクトップ](remote-desktop.ja.md)、[接続中の操作](remote-desktop-using.ja.md)、[ブラウザーで RustDesk](remote-desktop-rustdesk.ja.md)にあります。

## トラブルシューティング

### 接続ボタンを押してすぐ失敗する

Telepy は画面が出る前にデスクトップまでの経路を開くので、たいていの問題は「接続」を押した瞬間にわかります。

| ページの表示 | 対処 |
|---|---|
| デバイスがオフラインです | Telepy へのトンネルがつながっていません。まずデバイスを戻してください。 |
| デバイスがアカウントでの Telepy の鍵を拒否しました | そのアカウントの `authorized_keys` に Telepy のサービス鍵を追加します。 |
| デバイスの SSH サーバーがポート転送を許可していません | `sshd_config` で `AllowTcpForwarding yes` を設定し、sshd を再起動します。 |
| デバイスが異なる SSH ホスト鍵を提示しました | 信頼する前に、トンネルのページの「鍵と識別」で確認します。 |
| デバイスからアドレスに接続できませんでした | RDP / VNC サーバーが起動していて、そのポートで待ち受けているか確認します。 |
| リモートデスクトップの枠がすべて使用中です | サイトの上限に達しています。少し待ってからやり直します。 |
| このサーバーではリモートデスクトップが無効です | 管理者がオフにしています。 |
| Telepy のデスクトップエンジン（guacd）が動いていません | 管理者に起動を依頼します。 |
| デスクトップがログインを拒否しました | ユーザー、パスワード、ドメインを確認します。 |
| ……は接続を受けたあと、リモートデスクトップのサーバーとしての応答をせずに閉じました | そのポートには RDP を話すものがありません。RDP サーバーを起動します（Linux は xrdp、Windows は「設定 → システム → リモート デスクトップ」。Home エディションにはありません）。 |
| ……は SSH サーバー／Web サーバーで、リモートデスクトップのサーバーではありません | ポート番号の誤りです。RDP は通常 3389 です。 |
| リモートデスクトップのサーバーは Telepy の確認に応答しましたが、サインイン中に接続が切れました | RDP サーバーではあります。アカウント、パスワード、そして要求されたセキュリティ（NLA、TLS）が許可されているか確認します。 |

**guacd が始まる前に、Telepy は RDP のポートを自分で確認します。** guacd は RDP サーバーがきちんと応答しないと、いつも「Server refused connection (wrong security type?)」と言います。ポートに何もない、すぐ切られる、別のサービス、どれも同じ文なので、セキュリティの種類が原因であることはまれです。Telepy はまずトンネル越しに RDP の最初のメッセージを送ってどのケースかを示し、RDP サーバーなら要求されたセキュリティ（NLA、TLS）をログの行に記録します。

**WSL のデバイス：** デバイスが Windows の中の WSL なら、接続先は WSL の中の `127.0.0.1` です。そこで応答するのは WSL で動く RDP サーバーだけで、WSL のミラーモードのネットワークでは、有効になっていれば Windows 本体のリモートデスクトップにもつながります。Windows のデスクトップを使うには、Windows の LAN アドレスを LAN ホストとして追加してそこに接続し、WSL の中のデスクトップなら WSL で xrdp を別のポート（例：3390）で動かします。デバイス情報に WSL のカーネルが見えると、ページがそう案内します。

### 画面や文字が小さすぎる

- 「縮小のみ」ではなく「ウィンドウに合わせる」を使います。
- 「HiDPI」がオンで、相手が xrdp や VNC なら、オフにします。これらのサーバーはインターフェースを大きくしません。
- 固定サイズの RDP は枠に合わせて縮小されます。「ウィンドウに合わせる」に切り替えます。

### 日本語や中国語が入力できない

「キーボード → テキストを送信…」を試してください。Linux の RustDesk の場合は、RustDesk がロケール（`LANG`）を設定した状態で動いているか確認します。C ロケールではマルチバイトの文字を受け付けず、ログに `Invalid multi-byte sequence encountered` と出ます。これはデバイス側の環境の問題で、Telepy からは直せません。

### RustDesk につながらない

- **ポート 21118 が応答しない**：RustDesk が閉じているか、「直接 IP アクセスを有効化する」がオフです。
- **パスワードが拒否される**：固定パスワードを使い、パスワード設定が「ワンタイムパスワードを使用する」になっていないか確認します。
- **表示する画面がない、または画面が真っ黒**：デスクトップセッションに誰もログインしていないか、（Mac で）「画面収録」や「アクセシビリティ」の権限がありません。
- **エンジンが起動しない**：ブラウザーが WebCodecs に対応している必要があります（最新の Chrome、Edge、Safari）。

音声については [オンにしたのに聞こえない？](remote-desktop-using.ja.md#オンにしたのに聞こえない) を見てください。

### 接続が切れた理由は？

セッションが閉じると、ページに理由が表示されます。その裏にあるコードは次のとおりです。

| コード | RDP / VNC | RustDesk |
|---|---|---|
| 4404 | セッションかチケットが無効、または期限切れ | チケットが無効、または期限切れ |
| 4403 | 権限がなくなった（トンネルかデバイスのアカウント） | 権限またはログインガードによる拒否 |
| 4011 | guacd に届かない、またはハンドシェイクの失敗 | — |
| 4013 | guacd が切断した、または壊れたデータを送ってきた | デバイスが接続を閉じた |
| 4014 | サーバーが終了：アイドル、または停止 | サーバーが停止。ファイルの接続は、画面の終了、ファイル転送の無効化、新しい接続への置き換えでも終わる |
| 4400 | ブラウザーが読めないものを送った | プロトコルエラー |
| 4009 | 「ライブセッション」から終了された（理由に誰かが入る）、または権限を失った（`Telepy (access changed)`）。理由はコードで始まる | 同じ。ただし理由にコードは付かない |
| 4010 | 開いたブラウザーのサインインがサインアウトされた（理由：コードに続けて user / admin / logout / reuse / disabled） | 同じ。ただし理由にコードは付かない |
| 4020 | VNC：サーバーはユーザーとパスワードでサインインするが、ユーザーが入力されていない | — |
| 4021 | VNC：サーバーが RSA-AES しか提供しておらず、Telepy では使えない | — |
| 4022 | VNC：サーバーがユーザーまたはパスワードを拒否した | — |

guacd 自身のエラー、たとえば 0x0203 / 0x0301（RDP のログイン拒否）は、ページ上で翻訳され、止まった区間が示されます。

## 管理者向け

### サイト設定

サイト設定 → リモートデスクトップ：

| 設定 | 既定 | 内容 |
|---|---|---|
| リモートデスクトップを許可（`desktop_enabled`） | オン | オフにすると新しいセッションを開けません。開いているものには影響しません。 |
| 同時デスクトップ数の上限（`desktop_max_sessions`） | 4 | サイト全体で、RDP / VNC と RustDesk の合計。開始中の接続も数えます。0 = 無制限。 |
| デスクトップのアイドルタイムアウト（`desktop_session_idle_timeout`） | 900 秒 | キーボード、マウス、クリップボードの入力がこの時間なければ切断します。0 = 切断しない。RDP / VNC のみ。 |
| デスクトップのクリップボードの上限（`desktop_clipboard`） | both | 許可できる最大の方向：`both` / `to_remote` / `off`。各自はこの範囲で選びます。リモートブラウザもこの上限に従います。 |
| 最大解像度（`desktop_max_resolution`） | 2560 | 長辺のピクセル数（640〜16384）。超える要求は縦横比を保って縮小します。接続時も接続中も同じです。 |
| RustDesk のファイル転送（`desktop_file_transfer`） | オン | オフにすると「ファイル」パネルを隠し、中継がファイル転送のログインを拒否し、開いているファイルの接続を閉じます。 |

### guacd の運用

`docker-compose.yml` は `guacamole/guacd:1.6.0` を `guacd` サービスとして動かします。このサービスは内部ネットワーク（`telepy-desktop-${PROJECT_NAME}`）にだけつながっていて、そのネットワークを共有しているのは backend だけです。関係する環境変数は 2 つです。

- `GUACD_ADDR`：backend が guacd を探す場所（既定 `guacd:4822`）。
- `DESKTOP_CALLBACK_HOST`：guacd が backend に接続し直すときに使う名前（compose では `backend`。未設定ならコンテナーの `HOSTNAME`）。

## 内部のしくみ

RDP / VNC のセッションを、ふつうの言葉で説明するとこうなります。

1. ブラウザーが Telepy に開始を頼みます。Telepy は権限を確認し、すぐにデバイスを経由してデスクトップまでの経路を開きます。「デバイスがオフライン」や「そのポートで応答がない」がすぐにわかるのはこのためです。ブラウザーは 60 秒有効の使い捨てチケットを受け取ります。
2. ブラウザーがチケットを使って WebSocket を開きます。Telepy はもう一度確認し、サーバー上で guacd を通してデスクトップにログインし（パスワードがブラウザーに戻ることはありません）、guacd を手順 1 の経路につなぎます。
3. 画面がブラウザーへ流れ、キー、マウス、クリップボードが逆向きに流れます。ブラウザーが送れるのは入力だけで、guacd に独自の命令を送ることはできません。

guacd は backend からしか届かない内部ネットワークにいて、デバイスへ自分から接続することはありません。セッションごとに backend 上の使い捨てのポートへ接続し直し、backend がそれを、デバイスの既存の SSH 接続上のチャネルへつなぎます。デバイスでは sshd が `127.0.0.1:<port>`（デバイス自身のデスクトップ）か、ネットワーク上のコンピューターのアドレスへ接続します。`ssh -J` や LAN スキャンと同じしくみです。

ブラウザーで接続する RustDesk は少し違います。RustDesk のエンジン（RustDesk の Web クライアントをコミュニティが TypeScript に移植したもの、AGPL-3.0、Telepy に同梱）は、ID サーバーとリレーに話しかけているつもりでいます。実際にはどちらも Telepy 上の同じ WebSocket で、Telepy がリレー側をデバイスの直接 IP アクセスのポートへ渡します。Telepy 自身は RustDesk のサーバーを一切動かしていません。

ここから先は、API を使う人とコントリビューター向けの参考資料です。

<details>
<summary>アーキテクチャ図（RDP / VNC）</summary>

```
ブラウザー（guacamole-common-js）
  │ wss /ws/desktop/<session>/?ticket=…&width=&height=&dpi=   サブプロトコル guacamole。チケットは 60 秒、1 回限り
  ▼
backend（デスクトップの WebSocket）
  │  ブラウザー → guacd：key / mouse / touch / size / sync / nop / disconnect / clipboard / blob / end / ack だけ通す
  │  guacd → ブラウザー：そのまま中継（長さは両側に合わせて再エンコード：guacd はコードポイント、ブラウザーは UTF-16 単位で数える）
  │  TCP guacd:4822：Guacamole のハンドシェイクは backend で完結し、認証情報はブラウザーに戻らない
  ▼
guacd コンテナー（backend とだけ共有する内部ネットワーク）
  │  backend 上のこのセッション専用のランデブーポートへ接続し直す（guacd のアドレスだけ受け付け、1 本で閉じる）
  ▼
backend のブリッジ
  │  双方向にコピー ⇄ デバイスの共有 SSH 接続上の direct-tcpip チャネル（セッション枠は使わない）
  ▼
デバイスの sshd ──► 127.0.0.1:<port>（デバイス自身のデスクトップ）または <LAN のアドレス>:<port>（ネットワーク上のコンピューター）
```

ハンドシェイクのあと、backend はまず `0.,<uuid>;` を送り（guacamole-common-js はこれを受け取って初めてトンネルを開いたと見なします）、続けてハンドシェイク中にすでに読み込んだ命令を送ります（guacd は `ready` と最初の画面更新を同じパケットに入れることがよくあります）。

</details>

<details>
<summary>API リファレンス</summary>

**RDP / VNC**

- `POST /api/reverse/server/{id}/desktop/start`、本文は `{protocol, username?, port?, lan_host_id?, login?, password?, domain?, credential_id?, quality?, clipboard?, audio?, resize?}`。
  - 確認すること：リモートデスクトップが有効、トンネルに VIEW 権限、機密トンネルのステップアップ、`username` が使えるデバイスのアカウントであること（省略時は既定のもの）、LAN ホストがこのトンネルのものであること、サイトの上限。
  - エラー：502 `device_offline` / `device_auth` / `host_key_changed` / `forwarding_disabled` / `target_unreachable` / `device_unreachable`、503 `desktop_disabled` / `desktop_busy`。保存したログインが別の接続先のものなら `credential_id` のフィールドエラー、`audio` が真偽値でなければフィールドエラー。
  - 戻り値は `{session_id, ws_path, ticket, expires_in, protocol, clipboard, clipboard_limit, quality, audio, resize, max_resolution, target, username}`。`clipboard` と `audio` は実際に有効な値です（VNC の `audio` は常に `false`）。
  - `clipboard` を省略すると個人設定が使われ、サイトの上限がかかります。`credential_id` は `login` / `password` / `domain` の代わりになります。
  - `quality`：`auto` / `speed` / `sharp`。`resize: false` は固定サイズ、VNC で `resize: true` はウィンドウに合わせるようサーバーに頼みます。
- `/ws/desktop/<session>/?ticket=…&width=&height=&dpi=`：WebSocket、サブプロトコルは `guacamole`。guacamole-common-js は理由しか読まないので、クローズコードは理由にも入れています。
- `POST /api/reverse/server/desktop/{sid}/stop`：セッションを終了（4014）。
- `GET /api/reverse/server/{id}/desktop/screens?username=`：デバイスの画面。関門は start と同じ。戻り値は `{os, source, screens: [{name, x, y, width, height, primary}], username}`。わからなくてもエラーにはなりません（`screens: []`）。
- `GET /api/reverse/server/{id}/desktop/probe?port=&username=&lan_host_id=`：デバイスからそのポートが応答するか確認します。関門も経路も start と同じで、つながったらすぐ閉じます。`desktop_enabled` は見ません。

**RustDesk**

- `POST /api/reverse/server/{id}/rustdesk/start`、本文は `{username?, port?, lan_host_id?, credential_id?, clipboard?}`。関門はデスクトップの start と同じで、サイトの上限は RDP / VNC と RustDesk を合わせて数えます。戻り値は `{session_id, ws_path: "/ws/rustdesk/{sid}/", ticket, expires_in, target, username, clipboard, clipboard_limit, file_transfer}`、`credential_id` を送ったときは `password` も付きます。
- `/ws/rustdesk/{sid}/?ticket=`：エンジンが（2 回）接続する WebSocket。
- `POST /api/reverse/server/rustdesk/{sid}/stop`：セッションを終了（4014）。
- `POST /api/reverse/server/rustdesk/{sid}/files`：接続済みの画面セッションの下にファイルの接続を開きます。409 `not_connected`、503 `file_transfer_disabled` / `desktop_disabled`、502 は start と同じ。

**保存したログイン**

- `GET /api/credentials`（`tunnel_id` / `lan_host_id` / `protocol` で絞り込み可）、`POST`、`PATCH /api/credentials/{id}`、`DELETE`。本人だけが使えます。
- フィールド：`protocol`（`rdp` / `vnc` / `rustdesk`。`ssh` はターミナル用）、`tunnel_id`、任意の `lan_host_id` / `port`、`label`、`login`（RustDesk では空）、`domain`、そしてパスワード。レスポンスには `has_password`（`ssh` では `has_key` も）だけが入り、パスワードは返しません。

**個人の設定**（`/api/user/settings`）

- `desktop_clipboard`：`both` / `to_remote` / `off`。レスポンスには読み取り専用の `desktop_clipboard_limit`（サイトの上限）も入ります。
- `desktop_display`：1 つの JSON オブジェクト `{scale, percent, resolution, width, height, hidpi, vnc_resize, quality, audio}`。`scale` は `fit` / `shrink` / `actual` / `custom`。未知のフィールドや範囲外の値はフィールドエラー、`percent` は 25〜400 に丸められ、空は未選択を表します。サインイン時はアカウントの値が優先され、アカウントにまだ値がなければこのブラウザーでの以前の選択をアップロードします。

</details>

<details>
<summary>guacd に何を頼んでいるか</summary>

| 選択 | guacd に送るもの |
|---|---|
| 画質「自動」 | RDP は従来どおり（なめらかなフォント）、VNC は追加パラメーターなし |
| 画質「速度優先」 | RDP は `color-depth 16`、フォントのスムージングなし。VNC は `color-depth 16`、`compress-level 6`、`quality-level 5` |
| 画質「鮮明さ優先」 | RDP は `color-depth 24`、`force-lossless`。VNC は `color-depth 24`、`quality-level 9`、`force-lossless` |
| ウィンドウに合わせる（RDP） | `resize-method display-update`。ブラウザーの `size` は枠が 400 ms 止まってから送る |
| 固定サイズ（RDP） | resize method なし。中継がブラウザーの `size` を捨てる |
| HiDPI | devicePixelRatio（≤ 2）倍のピクセルと `dpi` |
| VNC のサイズ変更オフ | `disable-display-resize`（ないと guacd 1.6 は接続時に SetDesktopSize を送る） |
| クリップボード | `disable-copy` / `disable-paste` |
| 音声オン（RDP） | ハンドシェイクの `audio` 命令で `audio/L8` と `audio/L16` を提示 |
| 音声オフ（RDP） | `disable-audio=true`。rdpsnd は読み込まれない |

要求するサイズは、接続時も接続中も、長辺がサイトの上限に収まるよう縮小されます。guacd の音声ストリーム（`audio` / `blob` / `end`）はそのまま中継し、ブラウザーは `ack` を返せます。ブラウザーからの `audio`（マイク）は捨てます。

</details>

<details>
<summary>ストリームの統計の送り方</summary>

中継は毎秒、独自の命令を 2 つブラウザーへ送ります。guacamole-common-js は知らない opcode を無視し、ページは Guacamole のクライアントに渡す前にこれを取り出します。

| 命令 | 内容 |
|---|---|
| `telepy-ping <n>` | ブラウザーはすぐ `telepy-pong <n>` を返します。中継はそれでネットワーク往復を計算し、guacd へは転送しません。 |
| `telepy-stats <json>` | `{ms, frame_ms, net_ms, tunnel_ms, frames, merged, down, up, behind, audio}` |

- `frame_ms`：guacd は各フレームの終わりに `sync <ts>` を送り、ブラウザーはそのフレームを描き終えてから同じ `sync` を返します。新しいサンプルが 3 秒なければ null。
- `net_ms`：ping / pong。描画は含みません。
- `tunnel_ms`：monitor が 15 秒ごとに測るデバイスの sshd との往復。
- `frames` は毎秒のフレーム数、`merged` は 1 回の `sync` でまとめたフレーム数（guacd 1.6 の 2 番目の引数。1 を超えたらブラウザーが追いついていない）、`behind` は送ったがまだ返ってこないフレーム、`down` / `up` はこの 1 秒のバイト数。
- `audio`：guacd の音声ストリームのバイト数。一度も開いていなければ null。

</details>

<details>
<summary>画面の検出と推定のしかた</summary>

デバイスの SSH 接続で問い合わせます。

- まず `uname -s`。Darwin なら `system_profiler SPDisplaysDataType -json`（サイズだけで位置はなし）。
- ほかの POSIX 系は `xrandr --listmonitors`（`$DISPLAY`、`:0`、`:1` の順に試す）。
- `uname` がなければ PowerShell の `[System.Windows.Forms.Screen]::AllScreens`。

配置：位置のある画面は (0,0) を起点にずらし、合計が画像と同じ形で大きさだけ違う場合（Windows の表示スケール）は拡大縮小します。サイズしかない場合（macOS）は画像から並びを推し量ります。幅の合計が画像の幅なら横並び、高さの合計が画像の高さなら縦積みで、背の低い画面が上下どちらに寄っているかは画像の黒い部分で判断します。

推定は、デバイスから役に立つ答えが得られないとき（ネットワーク上の別のコンピューター、検出の失敗、すべてを覆う 1 画面だけを報告する Xvfb など）に使います。モニターの縦横比はいくつかに限られる（16:9、16:10、MacBook ≈ 1.545、3:2、4:3、5:4、21:9）ので、次のように考えます。

- 幅を、それらの比率で高さのそろった 2〜4 画面に分けます（縦積みなら高さを分けます）。誤差は 0.5 % 以内です。いちばんぴったりのもの、次に比率がそろったもの、次に画面が少ないものを優先し、並び順はすべて試します。
- 画像より背の低い画面は、黒い帯から高さを測ります。9 列の標本すべてで一致し、幅と合わせて一般的な比率になるときだけ採用するので、黒い壁紙にはだまされません。
- 高さのそろった分け方が見つからないとき（MacBook の 1728×1117 と 2560×1440 の組み合わせなど）は、「高さのそろった 1 画面と、背の低い 1 画面」を試します。
- 画像全体が一般的な比率 1 つに当てはまる場合（21:9 を含む）は 1 画面とし、3840×1080 は 16:9 が 2 つとして扱います。

選択はこのブラウザーの localStorage の `telepy.desktopScreen.<tunnel>.<lanHost|device>` に、カスタム範囲は `telepy.desktopArea.<…>` に保存されます。

</details>

<details>
<summary>RustDesk の中継とログインガード</summary>

エンジンは `/ws/rustdesk/{sid}/` に 2 回接続します。ID サーバーとリレーサーバーの両方がこの URL に設定されているからです。最初のバイナリメッセージで役割が決まります。

- `punch_hole_request` は ID サーバーの役割です。backend は同じ URL を示す `relay_response` を返し、あとは待ちます。追加の punch が来ても同じように返します。
- `request_relay` はリレーの役割です。start のときに開いたチャネルを引き継ぎ、以後は WebSocket の各メッセージを RustDesk の TCP のフレーミング（1〜4 バイトの長さプレフィックス）と相互に変換します。1 フレーム最大 16 MiB です。

**ログインガード**は中継が解析する唯一のもので、それもブラウザーからデバイスへのメッセージの外側だけを見ます。

- `login_request` は、画面のセッションではリモート操作、ファイルのセッションではファイル転送でなければなりません。それ以外（ポート転送、カメラ、ターミナル、種類の取り違え）は 4403 で閉じ、ログの終了の行に `refused: …` と書かれます。
- 中身のある `public_key`（暗号化の要求）は拒否します。Telepy の代役の ID サーバーはデバイスの鍵を渡さないので、これを求めるのは改造されたクライアントだけです。しかも暗号化されると、中継には何としてログインしたかが見えなくなります。経路全体はどのみち TLS と SSH の中にあります。
- 画面のセッションでの `file_action` / `file_response` は拒否します（エンジンはファイル転送の接続でしか使いません）。
- ログイン前に 32 を超えるメッセージが来たら拒否します。

そのため、ファイル転送をオフにすると、ボタンがなくなるだけでなくサーバー側で止まります。

その他：RustDesk のパスワードにはエンジンが答え、backend は通りません。例外は保存したパスワードで、その start のレスポンスでだけ返します（TLS 経由、記録なし）。音声オフは、ログイン前に RustDesk の `disable-audio` オプションを送るので、デバイスは音声サービスを起動しません。ツールバーでの切り替えはエンジンのオプション切り替えを使います。クリップボードのオフは相手の `disable-clipboard`、貼り付けのみはリモートからのクリップボードのイベントを捨てます。ログの行は `rustdesk_open` / `rustdesk_close` です。

この設計を選んだときの実測（1280×800、動きの多い画面）：中継経由のエンジンは 28 fps / 約 645 KB/s、guacd の VNC は 4〜5 fps / 0.5〜1.3 MB/s でした。メモは [`rustdesk-spike.md`](engineering/rustdesk-spike.md) にあります。

</details>

<details>
<summary>RustDesk のファイルパネルのしくみ</summary>

- RustDesk は、ログインでファイル転送を求める別の接続でファイルを運びます。パネルは画面セッションの下に子セッションを求めます。接続先とアカウントは同じで、チケットと SSH のチャネルは専用です。サイトの上限には数えず、「ライブセッション」にも出ず、webhook も送りません。1 つの画面につき最大 2 本で、もう 1 本開くと最も古いものが閉じます（再読み込みのときは一瞬重なります）。画面が終わると一緒に終わります。
- 1 つの RustDesk エンジンの中では、映像を受け取れるのはいちばん上のセッションだけなので、そこでファイルのセッションを開くと画面が止まってしまいました。そこでパネルは、同じページの非表示の iframe にエンジンをもう 1 つ読み込み、そのファイル API（`read_remote_dir`、`send_files`、`select_files` + `send_local_files`、`confirm_override_file`、`cancel_job`）を操作します。
- ファイルを選ぶダイアログはあなたのクリックの中で開く必要があります。保存ダイアログはページ側で開いてそのハンドルを iframe に渡し、アップロードはページ自身のファイル入力やドロップから受け取ります。
- フォルダーの .zip（タブの中で client-zip で作成、MIT、ストリーミング + ZIP64）：パネルはまずフォルダーを再帰的に一覧し、次に `ReadEmptyDirs` で空のフォルダーを尋ねます。このメッセージは、返事はエンジンが理解できるのに送ることはできないので、パネルが自分で組み立ててエンジンの WebSocket に送ります（古い RustDesk は返事をせず、4 秒たったら空フォルダーなしと見なします）。エンジンのフォルダーのダウンロードは代役のフォルダーハンドルに書き込み、各ファイルが順に zip へ流し込まれます。エンジンは 0 バイトのファイルのハンドルを開かないので、空のファイルとフォルダーは一覧をもとにあとから加えます。
- フォルダーの削除：隠しファイルも含めて再帰的に一覧し、ファイルを 1 つずつ消してから、空になったフォルダーを消します（RustDesk は空のツリーしか消さないため）。
- 名前の変更：デバイスは新しい名前を元の親フォルダーにつなげるので、`../` や絶対パスを入れると移動になります。
- 各操作は、デバイスからその処理の完了またはエラーの返事を待ちます。
- 監査：ファイルの接続は暗号化されていない（ガードがそうさせています）ので、中継はブラウザーの要求とデバイスの返事を読んで、`rustdesk_file_delete` / `rustdesk_file_rename` の行を書きます。フォルダーの削除は 1 行にまとめ（「deleted folder /x (12 files)」、失敗時は件数と最初のエラーを追加）、単体のファイルと名前の変更はデバイスが答えたあとにそれぞれ 1 行、セッション終了時に返事のなかったものも書き出します。

</details>

<details>
<summary>コントリビューター向けメモ</summary>

- **表示がいまの形になった理由**：本物の guacd 1.6 と xrdp、x11vnc、Xvnc で測りました。見直す前は、次のような状態でした。
  - 画面の枠は `100dvh − 15rem` で、スクロールして見える位置にも来ませんでした（いまは `100dvh − 8.5rem`）。
  - 「ウィンドウに合わせる」は 1:1 が上限で、小さい VNC の画面は大きくなりませんでした。
  - 「鮮明さ優先」は HiDPI も要求していたため、Retina では x11vnc の 1024×768 が 512×384 で描かれ、xrdp の文字は半分の大きさになりました。
  - 最大解像度は幅と高さを別々に切り詰めていて（3080×1916 → 2560×1916、形が崩れる）、接続中の `size` は上限を素通りしていました。
  - ズームのボタンはタッチ端末にしかありませんでした。
- **音声の自動再生**：guacamole-common-js も RustDesk のエンジンも、ユーザー操作のない WebSocket のメッセージの中で AudioContext を作るので、ブラウザーはそれを suspended のままにします（Safari は必ず）。「接続」のクリックで（最初の await より前に）共有の context を 1 つ作って resume し、guacd のプレーヤーはそれを AudioContext の供給元として使い、RustDesk のエンジンもビューアーが表示されている間は同じものを受け取ります。本物の音（xrdp + pulseaudio-module-xrdp 経由の 440 Hz と、Linux 版 RustDesk 1.5）で、Chromium と WebKit の両方を確認しました。
- **RustDesk の確認の落とし穴**：エンジンは「安全でない接続」のメッセージボックスを同期的に発火し、そのあとで返事を待つ側を記録します。そのためイベントハンドラーの中で同期的に答えると失われ、接続が止まり、デバイスが 30 秒後に閉じ、統計は「0 B to the device」になります。ビューアーは次の tick で答えます。
- **RustDesk の解像度（いずれ）**：Web 版エンジンの `change_resolution` は実装されていません（`setByName change_resolution not implemented (phase 2)`）。`Misc.change_resolution` を自前で組み立てて `ReadEmptyDirs` と同じように送れば、RustDesk もウィンドウに追従できます（RustDesk の Windows / Linux X11 側は解像度の変更に対応しています）。
- **「接続方法の比較」ダイアログ**の比較表はフロントエンドにあります。[接続方法の選び方](remote-desktop.ja.md#接続方法の選び方)に書いた事実が変わったら、そちらも更新してください。
- **選ばなかった道**：Telepy 自身が RustDesk の ID / リレーサーバーになるモード（トンネル不要）が #201–#208 で作られ、#212 で取り除かれました。残ったのは、ほかのすべての機能が通るトンネル経由の経路だけです。調査メモは [`rustdesk-id-server.md`](engineering/rustdesk-id-server.md)。データ移行 `2026-10-26-drop-rustdesk-server-devices` で、そのモードが保存していたログインと 2 つのテーブルを削除しました。
- **テスト**：`tests/desktop_api.rs`（偽の guacd：ハンドシェイク、音声、クリップボード、解像度、権限喪失）、`tests/rustdesk_api.rs`（偽の RustDesk デバイス、ログインガード、ファイルとその監査）、`tests/credentials_api.rs`。本物の RustDesk / guacd を使ったブラウザーでのエンドツーエンドの確認は手作業で、リポジトリには入っていません。

</details>
