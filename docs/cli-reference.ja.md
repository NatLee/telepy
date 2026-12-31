# `telepy` コマンド一覧とトラブルシューティング

<p align="center"><a href="./cli-reference.md">English</a> | <a href="./cli-reference.zh-TW.md">繁體中文</a> | <b>日本語</b></p>

`telepy` のコマンドとそれぞれに必要なスコープ、終了コード、環境変数、うまくいかないときの対処、リリースのビルド方法をまとめたページです。インストールとサインインは [CLI ガイド](cli.ja.md)に、使用例は[普段使うコマンド](cli-commands.ja.md)と[デバイスのネットワーク](cli-vpn.ja.md)にあります。

## コマンド一覧

どのコマンドも `--server <url>` と `--token tpt_…`（または `TELEPY_URL` と `TELEPY_TOKEN`）を受け付け、その実行で使うサーバーと認証情報を選べます。色は `--color auto|always|never` で選べます。

ターミナルでは、「どれか」だけが足りないコマンドは失敗せず、一覧を出して選ばせます。`ssh`、`sftp`、`status`、`vpn`、`proxy`、`forward`、`run`、`keys check`、`lan` の各コマンド（`lan add` を除く）のトンネル、`lan check`／`wake`／`os`／`watch`／`show`／`edit`／`rm` のホスト、`forward` の接続先のポート、`run` のスニペット、`sessions end` のセッション、`recordings play` の録画、`browse close`／`text`／`shot` のブラウザー、`admin users approve`／`decline` の登録申請、`config install`／`config remove` のトンネル、`share add`／`edit`／`rm` のトンネルと相手、`share approve`／`decline` の申請、`share group edit`／`rm` のグループです。選んだあと、`vpn`、`forward`、`proxy`、`lan scan`、`recordings play` は設定と既定値を見せてから始まります（Enter で開始、← → で変更）。パイプや `--plain`、`--json`、CI では何も聞きません。何も付けない `telepy` も同じようにコマンドを一覧にして選ばせます（Esc でこれまでどおりプレーンテキストの一覧を表示、Ctrl+C はそのまま終了）。`telepy --help` は常にプレーンテキストです。

<details>
<summary>すべてのコマンド、その働きと必要なスコープ</summary>

最後の列に何が書いてあっても、一覧からトンネルを探すとき（名前を書く場合も、メニューから選ぶ場合も）は `tunnels:read` も必要です。

| コマンド | 働き | スコープ |
| --- | --- | --- |
| `telepy login [url]` | ブラウザーでサインイン（`url` を省略すると、ターミナルではサーバーのアドレスを尋ねます）。SSH 越しならコードでサインイン（[コードでサインイン](cli.ja.md#コードでサインイン)：`--device` / `--no-device`）。`--token` / `--with-token` でトークンを使ってサインイン、`--scope` と `--no-browser` は[サインイン](cli.ja.md#サインイン)を参照 | — |
| `telepy logout` | サインイン情報を忘れる。ブラウザーでのサインインはサーバー側でも失効 | — |
| `telepy whoami` | 誰として、どのトークンまたはアプリで、スコープ、トンネル、有効期限 | — |
| `telepy password` | Telepy のパスワードを変更。`--keep-sign-ins` を付けない限り、アカウントにサインインしているブラウザーはすべてサインアウト | — |
| `telepy mfa` | 2 段階認証：設定の確認（`--json`）、`totp add`（`--no-qr`、`--save-codes`）、`totp remove`、`recovery-codes`（`--save-codes`）、`passkey add`（ブラウザーで） | — |
| `telepy admin users` | 管理者向け：アカウント一覧（`--pending`：承認待ちの申請、`--json`）、`create <名前>`（`--email`、`--admin`、`--role`、`--group`、`--google`、`--temporary-password`、`--expires`）、`reset-password <名前>`（`--temporary`、`--keep-sign-ins`）、`approve <名前>`、`decline <名前>`（`--reason`）。`telepy login` のみ、変更のたびにコードが必要 | — |
| `telepy ls` | トンネルとヘルス、遅延、アカウント、ラベル、グループ（`?` は今回読み取れなかったもの。`--json` では `null`）。`--label`、`--group`、`--online`、`--json` | `tunnels:read` |
| `telepy status [<tunnel>]` | 1 つのトンネル：ヘルス、グローバル IP と LAN のアドレス、稼働時間、デバイス情報と警告。読み取れなかったアカウントは、ここでも `?` / `null` | `tunnels:read` |
| `telepy ssh [<target>]` | デバイスに SSH（`<tunnel>/<host>` ならその後ろにあるマシンに）。`-N`、`-L`、`-R`、`-D`、`-i`、`--ssh-opt`、`--via`、`--new`（残っている接続を使わずログインし直す）、`--` のあとにコマンド | `tunnels:read` + 自分の SSH 鍵 |
| `telepy scp [-r] <from>… <to>` | ファイルとフォルダーをコピー（ターミナルでは全体の進み具合を表示）。リモート側は `<tunnel>[@account]:<path>` | `tunnels:read` + 自分の SSH 鍵 |
| `telepy sftp [<target>]` | プロンプトでデバイスのファイルを見る：`ls`、`cd`、`get`、`put`、`rm` など sftp のコマンド。ターミナルではコピーごとに全体の進み具合を表示 | `tunnels:read` + 自分の SSH 鍵 |
| `telepy rsync [rsync のオプション…] <from>… <to>` | 同じ ssh で rsync 同期。ターミナルでは全体の進み具合を 1 つにまとめて表示。`--identity`、`--ssh-opt`、`--via` は rsync のオプションより前に | `tunnels:read` + 自分の SSH 鍵 |
| `telepy forward <target> <host>[:port]` | デバイスの向こうのポートをこのコンピューターに転送（`ssh -L`）。`--open`、`--local`、`--https` | `tunnels:read` + 自分の SSH 鍵 |
| `telepy vpn-service [status\|install\|remove]` | 任意のサービス。入れておくと `telepy vpn` の開始時に毎回管理者権限を取る必要がありません。`status`（既定）は何が入っていて何を使っているかを表示します | なし |
| `telepy config vpn-admin [ask\|touchid\|password\|service]` | このコンピューターで `telepy vpn` が管理者権限をどう取るかを表示・選択します（`ask` = 次回もう一度聞く。`touchid` は macOS のみ） | なし |
| `telepy vpn [<target>] [<network>…]` | Ctrl+C まですべての通信をデバイス経由にします。ネットワークを書けばそこだけになります（`--lan-only` = デバイス自身のネットワーク）（TCP と DNS、`--dns-domain` の名前、`--dns-server` で DNS を指定可。デバイスに carrier があれば ping と UDP も）。`--no-carrier` ならデバイスでは何も実行しません。切れたら自動でつなぎ直します。管理者権限が必要で、選んだ方法で取得します | `tunnels:read` + あなたの SSH 鍵 |
| `telepy config install` | デバイスを `~/.ssh/telepy.d/` の専用ファイルに入れ、`~/.ssh/config` の先頭から読み込む。トンネル名（1 アカウントだけなら `box@root`）か `--all`（どちらもなければ、ターミナルでは一覧からチェックして選ぶ）、`--print`、`--file`、ポートを一つに固定する `--via ssh` か `--via web`、`--take-over` | `tunnels:read` |
| `telepy config update` | そのファイルを Telepy に合わせて最新にする。`--check`、`--json`、`--take-over` | `tunnels:read` |
| `telepy config remove`（または `rm`） | そのファイルからトンネルを外す。トンネルを省略すると、ターミナルでは一覧からチェックして選ぶ。`--all` でファイルごと削除 | — |
| `telepy config tidy` | ssh の設定を簡略化。`--check`、`--wildcards`、`--yes`、`--file`。サインイン不要 | — |
| `telepy exec <targets> -- <command>` | 1 台以上のデバイスでコマンドを実行。`--label`、`--group`、`-u`、`--timeout`（デフォルト 60、最大 600）、`--wait-approval`、`--json` | `ssh:exec` |
| `telepy cp <from> <to>` | SFTP でデバイス（またはその奥のマシン：`<tunnel>/[login@]<host>:<path>`）とファイルをやり取り | `ssh:files` |
| `telepy sessions`（または `sessions ls`） | 自分のトンネルのライブセッション。ノート PC の ssh は、Telepy のどちらのポートから入ったかを `VIA` 列で示す | `tunnels:read` |
| `telepy sessions end <id>` | ライブセッションを 1 つ終了 | `tunnels:manage` |
| `telepy recordings ls` | 録画の一覧（新しい順）。`--tunnel` | `ssh:exec` |
| `telepy recordings play <id>` | このターミナルで再生。`--speed`（デフォルト 1）、`--idle-limit`（デフォルト 2 秒） | `ssh:exec` |
| `telepy snippets ls` | 自分のスニペット、サイトのスニペット、`--tunnel` を付ければそのトンネルのもの | `ssh:exec` |
| `telepy run <snippet> <target>` | ツールボックスのスニペットを実行。`--var name=value`、`-y`、`--timeout` | `ssh:exec` |
| `telepy lan ls <tunnel>` | Telepy が把握している、デバイスの背後の LAN ホスト | `tunnels:read` |
| `telepy lan map <tunnel>` | スキャンしたネットワークを /24 ごとに 16 × 16 のマップで表示：ホスト、ゲートウェイ、デバイス自身、今回見えなかったマシン、空きアドレス（Web の IP マップと同じ） | `tunnels:read` |
| `telepy lan add <tunnel> <address>` | ホストを手動で追加。`--label`、`--user`、`--port` | `tunnels:manage` |
| `telepy lan scan <tunnel>` | デバイスのネットワークをスキャンし、見つかったものを各マシンの種類とその前のスキャンからの変化付きで一覧。`--subnet`、`--ports`、`--no-identify`、`--account`、`--json` | `network:scan` |
| `telepy lan show <tunnel> <host>` | 1 台のホストが何か、各ポートで何が見えたか | `tunnels:read` |
| `telepy lan check <tunnel> <host>` | 1 台を今すぐ再確認：開いていたポートと既定のポートを、そのアドレスだけ。`--ports`、`--json` | `network:scan` |
| `telepy lan schedule <tunnel>` | 定期スキャンの表示・設定。`--every 1h\|6h\|12h\|1d\|1w\|off`、`--subnet`、`--ports`、`--no-identify`、`--account` | 表示は `tunnels:read`、設定は `network:scan` |
| `telepy lan watch <tunnel> <host>` | スキャンで消えた・戻った・ポートが変わったときに知らせる。`--off` | `tunnels:manage` |
| `telepy lan wake <tunnel> <host>` | デバイスから Wake-on-LAN パケットを送る（デバイス上の wakeonlan・etherwake・python3）。`--account` | `ssh:exec` |
| `telepy lan os <tunnel> <host>` | 1 台のホストの OS を、求めたときだけ調べる：デバイスからの ping、SSH のあいさつ、SMB の Windows ビルド（ログインなし）、デバイスに nmap と root があれば `nmap -O`。推定とすべての手がかりを表示。`--smb-port`、`--account`、`--json` | `network:scan` |
| `telepy lan edit <tunnel> <host>` | 名前・ログイン・SSH ポート・ラベル（`--labels a,b`）・メモ（`--note`）を変更。空の値で消去 | `tunnels:manage` |
| `telepy lan rm <tunnel> <host>`（または `remove`） | ID、アドレス、ラベルでホストを削除 | `tunnels:manage` |
| `telepy browse <target> [url]` | スクリプト用ブラウザーを開き、ID を表示（`browse open` と同じ） | `browser:use` |
| `telepy browse ls` / `go` / `text` / `shot` / `click` / `type` / `close` | このサインインで開いているブラウザーの一覧、または ID で 1 つを操作 | `browser:use` |
| `telepy api tokens` | 自分のトークンと呼び出しの集計 | — |
| `telepy api activity` | トークンと CLI のサインインによる呼び出し（[呼び出しログ](cli-tokens.ja.md#呼び出しログ)を参照） | — |
| `telepy keys` | Telepy にある自分の SSH 鍵と、このコンピューターにあるのはどれか。`--json` | — |
| `telepy keys add [file]` | このコンピューターの鍵を追加：鍵を入力済みのキーのページが開くので、そこで確認。`--name`、`--device <target>`（オフラインのデバイスでも可） | —（`--device` は `tunnels:read`、`ssh:exec`） |
| `telepy keys check <target>` | `telepy ssh` が入れるかを段階ごとに確認。`--yes` でそのアカウント向けにデバイスのリストへ鍵を載せる。`--json` | `tunnels:read`（`--yes` は `ssh:exec`） |
| `telepy join` | 実行したコンピューターを追加。先に確認し（`--yes` で省略）、必要なときだけ sudo を使う。`--name`、`--via auto\|ssh\|web`、`--no-sudo`。追加だけを行い、このアカウントのトンネルがすでにあれば触れない | `tunnels:join` |
| `telepy join --print` | デバイスを追加する 1 回限りのコマンドを作り、標準出力にそれだけを出力。`--name`、`--via auto\|ssh\|web`、`--no-sudo`、`--docker`、`--compose`、`--windows`、`--openwrt` のいずれか、`--wait`、`--json` | `tunnels:join` |
| `telepy join status <id>` / `wait <id>` / `cancel <id>` | 追加用のコマンドの進み具合、デバイスが入るまで待つ、まだ使われていないものを取り消す。`status --json` | `tunnels:join` |
| `telepy rejoin <tunnel> --here` | 同じことをこのコンピューターで行う。そのトンネルのデバイスであること。先に確認し（`--yes` で省略）、SSH 接続の中では拒否 | `tunnels:join` |
| `telepy rejoin <tunnel> --now` | Telepy がトンネル経由でデバイス上で追加し直しを実行（所有者のみ、Linux、OpenWrt、Windows）。再試行なし | `tunnels:join`、`ssh:exec` |
| `telepy rejoin <tunnel> --print` | そのトンネルを、そのトンネル自身の鍵でデバイスに設定し直すコマンド（所有者のみ）。`--no-sudo`、`--docker`、`--compose`、`--windows`、`--openwrt` のいずれか、`--wait`、`--json` | `tunnels:join` |
| `telepy rm <tunnel>` | トンネルを完全に削除します。一緒に消えるものを表示し、トンネル名の入力を求めます。デバイスが接続中ならデバイスも片付け、確認が途中で途切れたときはもう一度たずねます。各ステップは終わるたびに表示されます。Ctrl+C は待つのをやめるだけで、削除は最後まで続きます。`--yes`、`--keep-device`、`--revoke-apps`、`--json` | `tunnels:delete` |
| `telepy share` | 管理しているトンネルを 1 本 1 行で表示：使える人と、返事を待っているアクセス申請の数。`--json` | `tunnels:read` |
| `telepy share ls [<tunnel>]` | 同じ一覧、または 1 本だけ：人とグループごとの権限、ログインできるアカウント、期限。`--who <ユーザー>` でその人が使えるトンネル、`--members` でグループのメンバーを表示、`--json`。アカウント、期限、グループには `tunnels:share` も必要です。読み取れなかったものは `?`、`--json` では `null` です（`allowed_target_usernames` が `null` なら `expires_at` も分かりません） | `tunnels:read` |
| `telepy share add <tunnel> <相手>` | トンネルを人、または `group:<名前>` と書いたグループと共有します。`--permission view\|edit\|admin`（既定は `view`）、`--account <アカウント>`（繰り返し可）または `--no-accounts`、`--for 8h` または `--until <日付\|never>`、`--yes`、`--json`。ターミナルでは、書かなかったものを 1 ページの設定で確認します | `tunnels:read`、`tunnels:share` |
| `telepy share edit <tunnel> <相手>` | 相手にできることを変えます。オプションは同じで、書かなかったものはそのままです。`--keep-token <名前>` で、止まるはずの相手のトンネルトークンを残します | `tunnels:read`、`tunnels:share` |
| `telepy share rm <tunnel> <相手>`（または `remove`） | 相手との共有をやめます。一緒に変わるものを先に示します。`--keep-token <名前>`、`--back-to-group`（グループ経由でまだ入れるとき）、`--yes`、`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share requests [<tunnel>]` | 返事を待っているアクセス申請を古い順に表示：誰が、何を、どのくらいの期間、なぜ。`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share approve <番号>` | 申請を承認します。何がいつまで使えるようになるかを先に示します。`--for 8h` で申請と違う長さにできます（`15m` から `7d`）。`--yes`、`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share decline <番号>` | 却下します。相手がいま使えるものは変わらず、また申請もできます。`--yes`、`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share group`（または `group ls`） | 自分で作ったグループ：メンバーと、共有しているトンネル。`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share group add <名前> [<人>…]` | グループを作ります。これだけでは何も共有されません。`--yes`、`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share group edit <グループ>` | `--add <人>` と `--remove <人>`（繰り返し可）、または `--name <名前>` で名前を変更。誰がどのトンネルで何を得て何を失うかを先に示します。どれも書かなければ、ターミナルでは全員の一覧が出てチェックで選べます。`--yes`、`--json` | `tunnels:read`、`tunnels:share` |
| `telepy share group rm <グループ>`（または `remove`） | グループを削除します。誰が何を失うかを先に示します。トンネルは残ります。`--yes`、`--json` | `tunnels:read`、`tunnels:share` |
| `telepy doctor` | サーバー、サインイン、スコープ、有効期限、手元の ssh ツール、バージョンを確認。`--json` | — |
| `telepy language [en\|zh-TW\|ja\|auto]` | telepy が話す言語。省くとメニューから選べます（パイプではいまの言語のコード）。`auto` はこのコンピューターに合わせます。サインイン不要 | — |
| `telepy update` | telepy を更新。`--check`、`--to <version>` | — |
| `telepy uninstall` | このコンピューターから telepy CLI を削除。置いたものを先に一覧にします。トンネルは残ります（削除は `telepy rm`）。`--dry-run`、`--yes`、`--purge`（ssh ホストも） | — |
| `telepy completions [shell]` | bash、zsh、fish、powershell、elvish の Tab 補完スクリプトを出力。シェルを省くと、どのファイルにどの行を追加するかを表示 | — |
| `telepy examples [topic\|command\|words]` | トピック（`forward`、`network`…）、コマンド（`lan wake`）、好きな単語（`copy folder`）で例を探します。省くとトピックごとの一覧から 1 つずつページで見られます（パイプではトピックの一覧）。ターミナルでは `<tunnel>` などが自分の名前に置き換わります（最後に `telepy ls` で見えたもの）。パイプではそのままです。`--output` を付けると各例の出力例も表示します。サインイン不要 | — |

</details>

### 終了コード

- 1 つのターゲットに対する `exec` と `run` は、リモートコマンドの終了コードで終了します。タイムアウトして強制終了された場合は 124、Telepy が拒否したか実行できなかった場合は 255 です。
- ターゲットが複数あるときは、どれかが失敗すると `exec` は 1 で終了します。
- `ssh`・`scp`・`sftp` は OpenSSH の終了コードで終了します。鍵の確認で OpenSSH の前に止まった場合は 1 です（理由が表示されます）。
- `keys check` は、ssh が今入れると Telepy が確認できれば 0、何かが妨げていれば 1 で終了します。`keys add --device` は、デバイスがオフラインでも、鍵がそのリストに載っていてほかに妨げがなければ 0 です。デバイスに鍵を置く必要があり、サインインにその権限がない（`ssh:exec` なし）場合、スクリプトは待たずに 4 で終わります。ターミナルでは、自分で置けるページを telepy が開いて待ちます。
- `telepy scp` が自分でコピーするとき（ターミナル上）は、コピーできなかったものがあれば 1、接続が切れたら 255、Ctrl+C で止めたら 130 で終了します。
- `telepy sftp` が自分のプロンプトを使うとき（ターミナル上）は、中のコマンドの成否にかかわらず、離れれば 0、ログインできなかったか接続が切れたら 255 で終了します。
- `rsync` は、telepy の進み具合を表示してもしなくても、rsync 自身の終了コードで終了します（Ctrl+C で止めたら 20）。
- Telepy がサインインを受け付けない場合（HTTP 401：トークンの期限切れ、取り消し、誤り）は 3 で終了します。CI で「トークンを替える」を区別できます。
- 受け付けたが許可されない場合（HTTP 403：スコープ、機能、権限が足りない）は 4 で終了します。
- `vpn` は Ctrl+C で止めると 0、ライブセッションページで誰か（自分を含む）が終了を押したときは **5**、権限の取り消しや機能の無効化で接続が閉じられたときは 4 で終了します。5 はほかの意味では使わないので、VPN を見張っているプログラムは「止めるよう求められた」と「故障」を区別できます。systemd ユニットで `Restart=on-failure` を使うなら `RestartPreventExitStatus=4 5` を足し、シェルのループはこの 2 つで止めてください。止まるのは、終了が確かに自分の接続のものだったときだけです。つまり、自分の接続が切れたのと同じ瞬間に起き、終了されたセッションの長さが自分の接続とちょうど同じ場合です。それ以外はネットワークの切断として、これまでどおりつなぎ直します。
- `exec`・`run`・`cp` を Ctrl+C で止めると、サーバー側で開いていたものを閉じてから、そのシグナルで終了します（シェルからは 130 に見えます）。もう一度押すと、すぐに終了します。`nohup` で動かしていれば、端末を閉じても最後まで続きます。
- デバイスやアカウントの一覧（`ssh`・`sftp`・`status`・`vpn`）を Esc か Ctrl+C で取り消すと 130 で終了します。
- `share add`／`edit`／`rm`／`approve` と `share group edit`／`rm` は、先に言っておくべきことがあって何もしなかったとき 2 で終了します。スクリプトでは、一覧のとおりに行うことへの同意として `--yes`、グループ経由でまだ入れるなら `--back-to-group` が必要です。何が変わるかは標準エラーに出ます。「いいえ」と答えると 1、一覧を Esc で閉じると 130 です。
- `join --wait` と `join wait` は、Telepy がトンネル経由でログインできたら 0、追加が失敗したか、期限が切れたか、Telepy がそのコマンドをもう知らないときは 1 で終了します。Ctrl+C では 130 で終了し、コマンドはそのまま使えます。`--print` なしの `join`、および `--print` も `--now` もない `rejoin` は 2 で終了します。`rejoin --now` は確認できたら 0、失敗したか、拒否された（オフライン、プラットフォーム、ログインの条件）か、結果が分からないときは 1 で終了します。
- Telepy からのその他のエラーは 1 で終了し、サーバーのメッセージを表示します。

## 環境変数

| 変数 | 働き |
| --- | --- |
| `TELEPY_URL` | Telepy サーバー。`--server` と同じ |
| `TELEPY_TOKEN` | API トークン（個人用またはトンネル）。`--token` と同じで、CI 向け |
| `TELEPY_TOKEN_FILE` | API トークンを入れたファイル。`--token-file` と同じ |
| `TELEPY_CONFIG_DIR` | 設定ディレクトリー（デフォルトは `$XDG_CONFIG_HOME/telepy` か `~/.config/telepy`、Windows では `%APPDATA%\telepy`） |
| `TELEPY_NO_KEYRING=1` | サインイン情報をシステムのキーリングではなく `credentials.json` に保存 |
| `TELEPY_SSH_DIR` | `ssh` / `scp` / `sftp` が設定と known_hosts を書き込む場所（デフォルト `~/.ssh/telepy`） |
| `TELEPY_SSH_VIA` | `auto`（標準：まず SSH ポート、だめなら Web ポート）、`ssh`、`web`。`--via` と同じ |
| `TELEPY_SSH_KEEP` | シェルのログイン済み接続を次の `telepy ssh` のために残す分数（標準 5、`0` = 残さない） |
| `TELEPY_NO_UPDATE_CHECK=1` | 1 日 1 回の新しいリリースの確認をしない |
| `TELEPY_NO_KEY_CHECK=1` | `ssh` / `scp` / `sftp` / `forward` の前に鍵を確認しない。`--no-check` と同じ |
| `TELEPY_RELEASES_URL` | リリースページのミラー。更新の確認と `telepy update` で使う |
| `TELEPY_RELEASE_KEYS` | 内蔵の鍵の代わりに信頼するリリース公開鍵（署名し直すミラー向け） |
| `TELEPY_NO_MASCOT=1` | `login` と `doctor` の横に Tapi を表示しない |
| `TELEPY_LANG` | この 1 回だけ `en`・`zh-TW`・`ja` を使う。保存した選択より優先し、文字を表示できないかもしれないターミナルでも使う |
| `TELEPY_PLAIN=1` | ターミナルでも、スクリプトが読む安定した形式で出力する（`--plain` と同じ） |
| `NO_COLOR` | 色を付けない。Tapi も同じ（`--color` が優先） |
| `CLICOLOR=0` | これも色を付けない |
| `CLICOLOR_FORCE=1` | パイプやファイルにも色を付ける（`--color always` と同じ） |
| `FORCE_HYPERLINK=1` / `0` | telepy が知らないターミナルでも URL をクリックできるリンクにする／使わない |
| `CI` | 設定されていれば、更新を確認しない |
| `TELEPY_VERSION` | ビルド時に使用：バイナリーに刻印するバージョン |

## トラブルシューティング

まずは `telepy doctor` を実行してください。

```sh
telepy doctor                              # サーバー、サインイン、スコープ、有効期限、ssh / scp / sftp
```

これで、サーバー、サインイン、そのスコープと有効期限、手元の `ssh` / `scp` / `sftp`、ポートの設定、新しい telepy が出ているかどうかを確認します。

- **macOS がバイナリーを開かせてくれない**：ブラウザーでダウンロードするとこうなります。`xattr -d com.apple.quarantine telepy` を一度実行してください。
- **`ssh`・`scp`・`sftp` が起動しない**：PATH 上にシステムの OpenSSH クライアントが必要です。
- **「cannot reach …」**：同じ行に理由が出ます。その名前がない、そこで何も待ち受けていない、時間内に返事がない、証明書が信頼できない、そのポートは https ではない、のどれかです。次の行には確認することが出ます。サインインしているサーバーについては、`telepy doctor` も同じ理由を示します。
- **「something in front of Telepy answered with a web page」**：答えたのはプロキシか別のサイトで、Telepy ではありません。かっこの中はそのページのタイトルです。502・503・504 なら、たいてい Telepy が再起動中なので、少し待ってからもう一度試してください。続くようならプロキシを確認してください。
- **401**：断られたのがどのサインインか（`TELEPY_TOKEN` のトークン、保存したトークン、ブラウザーでのサインイン）と、替え方を telepy が示します。
- **`Permission denied (publickey)`**：`telepy keys check <tunnel>[@account]` を実行すると、鍵がどの段階で断られているか（Telepy が知らない、期限切れ、デバイスのそのアカウントにない、ステップアップが必要…）が分かり、`--yes` で直せるものは直します。デバイスの今の鍵ファイルを見に行くので、デバイス側で手作業で追加・削除した鍵もすぐに反映されます。削除されたのが Telepy の入れた鍵なら、入れ直します。はっきりしないとき（見られない、またはデバイスに鍵ファイルが二つ以上ある）は理由を示し、何も入れ直しません。見に行って失敗したあと、次に見に行くのは早くて 10 秒後です。`telepy ssh` も最初に同じ確認をします。Web ではトンネルの **SSH 設定**ダイアログ（「鍵でログインできるか確認する」）で、Telepy の記録上あなたの鍵がどのアカウントに入っているかを確認できますが、その鍵がこのコンピューターにあるかどうかまでは分かりません。
- **ssh が「connection is not using a post-quantum key exchange algorithm」と警告する**：OpenSSH 10.1 以降は、最後につながった SSH サーバーに耐量子鍵交換がないと、このような 3 行を表示します。Telepy では、これはデバイス自身の SSH サーバーのことで、Telepy のことではありません。Telepy の SSH ポートは耐量子鍵交換に対応していて、警告が指しているのは最後の区間、つまりあなたのコンピューターからデバイスの sshd までです。デバイスの OpenSSH を 9.0 以上にすれば出なくなります（`KexAlgorithms` でこの種のアルゴリズムを外していないかも確認してください）。`telepy vpn` はこの 3 行を、同じ内容の 1 行に置き換えます。これは警告であってエラーではありません。接続はそのまま使え、暗号化もこれまでどおりです。
- **`telepy vpn` が「DNS server … can't be asked through the device」と言う**：コンピューターがその DNS サーバーへ送った問い合わせが VPN に入り、デバイスはそこから答えをもらえませんでした。行の後半が、そのあとどうなるかを示します。そのサーバーは自分のネットワークに残る（もともと自分側のものだった）、デバイス自身が名前を引く、または打つ手がなく、そのサーバーに尋ねた名前は解決できない、のどれかです。最後の場合は、デバイスから届く DNS サーバーを設定するか、デバイスに Telepy の carrier を入れて（「自動」の方法でサービスを設定し直す）、DNS を UDP のままデバイスから送ってください。
- **Telepy のどちらのポートにも届かない**：telepy はそれぞれが何を返したかを示します。HTTPS しか通らないネットワークでも Web ポートには届くので、両方だめならたいていはサーバー自体が止まっているか、ここから届きません。`telepy doctor` がサーバーを確認します。`--via ssh` や `--via web` を付けていれば、そのポートしか試しません。
- **403 `token_scope`**：このコマンドに必要なスコープがトークンにありません（[スコープ](cli-tokens.ja.md#スコープ)を参照）。そのスコープを持つトークンを作るか、`--scope` を付けてサインインし直してください。
- **403 `token_route`**：そのエンドポイントはトークンにはまったく開かれていません。アカウント、2 段階認証、トークン自体の管理は Web でしかできません。
- **Web では見えるトンネルで 404 になる**：そのトークンは別のトンネルに限定されています。
- **403 `feature_disabled`**：管理者がその機能をあなたに対してオフにしています。トークンにも Web と同じ答えが返ります。
- **トンネルがトークンや `browse` を拒否する**：本人確認（ステップアップ）を求めるトンネルです。トークンやスクリプト用ブラウザーは本人確認ができないので、そのトンネルは Web から使ってください。
- **アカウントを無効にされてから何もかも拒否される**：トークンと CLI のサインインは、失効ではなく一時停止しています。管理者がアカウントを有効に戻せば、また使えます。
- **`exec` がコマンドルールで止まる**：ルールがコマンドを承認待ちにしています。`--wait-approval` を付けると待ち続けます（最大 10 分）。
- **`telepy update` がバイナリーを置き換えられない**：管理者しか変更できないフォルダー（`/usr/local/bin`）では、最後の手順で sudo を通します。そのため、パスワードを尋ねる端末と、sudo を使えるアカウントが必要です。スクリプトでは `sudo telepy update` を使ってください。ダウンロードし終えてから `can't write to /usr/local/bin` と出る場合は、まだパスワードを尋ねられない古い telepy です。一度だけ `sudo telepy update` で更新してください。`cargo install` や Homebrew でインストールした場合は、そちらで更新してください。
- **「Only admins can see other people's API activity.」と出る**：`--all` / `--user` を外せば、自分の分を見られます。

## メンテナー向け：リリースのビルド

<details>
<summary>GitHub リリースが CLI をビルドし、署名して添付するまで</summary>

GitHub リリースを公開すると（`gh release create v3.0.0 …`）、`.github/workflows/release-cli.yml` が動きます。

1. そのタグから 5 つのターゲットをビルドします。`TELEPY_VERSION` には、先頭の `v` を除いたタグが入ります。
2. 各ビルドにスモークテストを行います。`telepy --version` と `telepy-carrier --version` がそのバージョンを表示しなければなりません。一緒にビルドする 32 ビット ARM ルーター用の `telepy-carrier` は、QEMU で動かして確かめます。Intel Mac 用のビルドだけは動かしません。
3. ファイルの来歴を証明し、それぞれの `.sha256` と一緒にリリースへ添付します。
4. サーバーの 3 つのイメージを amd64 と arm64 でビルドし、先頭の `v` を除いたバージョンで `ghcr.io/natlee/telepy-server`、`-frontend`、`-kasm-browser` に push します（[サーバーのインストール](./install.ja.md) が使うのはこれです）。インストーラー `install.sh` と、それがダウンロードする `telepy-server.tar.gz` も添付します。
5. これらすべてを含み、`RELEASE_SIGNING_KEY` secret（OpenSSH の ed25519 秘密鍵）で署名した `SHA256SUMS` を加えます。この secret がなければ、release ジョブは失敗します。

Actions タブから workflow を手動で実行することもできます。タグを指定すると、既存のそのリリースにファイルを（再）添付します。指定しなければ試験ビルドとなり、ファイルはその実行の artifacts に残るだけです。

ビルドは今の手順で行うので、`v2.24.0` より前のタグはこの方法ではビルドできません。手順に必要なもの（`telepy-carrier`、または Windows 用の Wintun）がないためです。`v2.8.0` 以降のすべての Telepy リリースには、そこからビルドした CLI が含まれ、CLI 専用のタグはありません。

</details>
