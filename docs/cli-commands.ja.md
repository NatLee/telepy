# 普段使う `telepy` コマンド

<p align="center"><a href="./cli-commands.md">English</a> | <a href="./cli-commands.zh-TW.md">繁體中文</a> | <b>日本語</b></p>

`telepy` で普段行う操作です。このページは [CLI ガイド](cli.ja.md)の一部で、インストールとサインインはそちらにあります。VPN とスクリプト用ブラウザーは[デバイスのネットワーク](cli-vpn.ja.md)に、コマンドごとに必要なスコープは[コマンド一覧](cli-reference.ja.md)にあります。

## 普段使うコマンド

![CLI がデバイスに届く経路](images/ja/cli-flow.png)

ターゲットはトンネルで、デバイスのアカウントを付けることもできます。`box` ならトンネルのデフォルトのアカウント、`box@pi` なら `pi` を使います（`pi@box` でも可）。`telepy <コマンド> --help` で、そのコマンドのすべてのオプションと、最後にその例を表示できます。`telepy examples` はすべての例をトピックごとの一覧で表示します（文字を打つと検索）。Enter で例のページを開くと、そのコマンドがたどる経路、コマンドの各部分の意味、実行結果が見られます。← → で同じトピックの前後の例へ、Esc で一覧へ戻り、もう一度 Enter でその例を表示して終了します。トピック（`telepy examples forward`）、コマンド（`telepy examples lan wake`）、好きな単語（`telepy examples copy folder`）も指定できます。ターミナルでは自分のデバイス名が入った状態で表示されます。

コマンドの名前がわからないときは、何も付けずに `telepy` とだけ打ってください。ターミナルでは `telepy --help` と同じグループ分けでコマンドが一覧になり、文字を打つと名前と説明から検索でき、Enter で選べます。サブコマンドのあるもの（`lan`、`config`、`keys`）はもう一段階聞き、そこでの Esc は一つ前に戻ります。選んだコマンドは自分で打ったのと同じように実行されます。一覧にできるデバイス、ホスト、番号が足りなければ続けて尋ねられ、それ以上のものが要るコマンド（`login` はサーバーのアドレス、`exec` はコマンド）や決して尋ねないコマンド（`rm`、`rejoin`）はヘルプと例を表示します。一番上で Esc を押すと一覧を抜け、`telepy` だけを打ったときにこれまで表示されていたプレーンテキストのコマンド一覧が表示されます。Ctrl+C はそのまま終了します。`telepy --help` は常にプレーンテキストです。ヘルプはスクロールして読み返せて、コピーもパイプもできるべきだからです。

デバイスの名前を忘れたら、`telepy ssh`、`sftp`、`status`、`vpn`、`proxy`、`forward`、`run`、`keys check`、そして `telepy lan` のコマンド（`lan add` を除く）ではトンネルを省略して、一覧から選べます。

```
$ telepy ssh

  Choose a device for ssh                      2 of 13 devices

  › rpi

  ❯ natlee-rpi5  ● online     8 ms  home
    rpi-garage   ○ offline  3d ago  home

  ↑↓ move    Enter connect    Esc cancel
```

↑ ↓ で移動、← → でページ送り、文字を打つと名前とラベルで絞り込み、Enter で決定、Esc か Ctrl+C で取り消し（終了コード 130）です。名前の先頭を打つと残りが薄い色で続きに表示され、Tab で補完できます（シェルと同じで、まず共通する部分まで）。一覧は `less` のようにウィンドウ全体を使い、終わると元の画面に戻ります。アカウントが複数あってデフォルトがないトンネルでは、続けてアカウントを選びます。選んだあとに完全なコマンド（`→ telepy ssh natlee-rpi5@pi`）が表示されるので、次からはそのまま打てます（`--` より後ろは、パスワードが入っているかもしれないので `…` と表示します）。オフラインのデバイスは最後に並び、選べるのは `status` だけです。トンネルが 1 本だけなら、`status` と `vpn` はどれかを尋ねずにそれを使います。

選んだとたんに勝手に始まることはありません。`vpn`、`forward`、`proxy`、`lan scan`、`recordings play` は、まずこれからどう動くかを見せます。設定ごとに、既定は何か、ほかに何が選べるか、コマンドではどう書くかが並びます。

```
  telepy vpn › nas

❯ What goes through  ‹ the networks behind it ›                      default
                       192.168.1.0/24. Everything else, websites too,
                       stays on your own network.
                       or everything --all · another <network>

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

Enter で画面のとおりに開始、← → で反転している設定を切り替え、Esc で戻って選び直せます。変えた内容は表示されるコマンドに入るので、次からはそれを打てばこのページは出ません。デバイスを書いたコマンド（`forward` ではデバイスと接続先）では出ません。コンテナーでも誰かが Enter を押す必要はありません。使えるトンネルが 1 本だけのトークンなら `telepy vpn` はすぐに始まり、トンネルトークンの `telepy proxy` も同じです。コマンドにすでに書いた設定は並びません。あまり使わないオプションは `--help` にあります。

一覧が出るのは、答える人がいるときだけです。パイプにつないだとき、`--plain` や `--json` を付けたとき、`CI` が設定されているときは、トンネルの省略はこれまでどおりの扱いです。`status`、`vpn`、`run` は 1 本しかなければそれを使い、`proxy` は使えるトンネルを表示し、それ以外はエラーです。誰も覚えていないほかのものも同じように選べます。`telepy lan wake`（と `show`、`check`、`os`、`watch`、`edit`、`rm`）のホスト、`telepy forward` の接続先のポート、`telepy run` のスニペット、`telepy sessions end` のセッション、`telepy recordings play` の録画、`telepy browse close`／`text`／`shot` のブラウザー、`telepy admin users approve`／`decline` の登録申請です。二つ足りないコマンド（`telepy lan wake`、`telepy forward`、`telepy run`）は一つずつ尋ね、完全なコマンドは最後に一度だけ表示します。`telepy config install` と `telepy config remove` はトンネルを一覧にし、チェックして選べます（下の**自分の `~/.ssh/config`** を参照）。`exec`、`cp`、`rejoin` は決して尋ねません。急いで選んだデバイスで `exec`、`cp`、`rejoin` が走るのは、便利とは言いません。

### トンネルを探す

```sh
telepy ls                                  # NAME  HEALTH  LATENCY  ACCOUNTS  LABELS  GROUP  SEEN
telepy ls --label env=prod --online --json
telepy ls --group "Lab"
telepy status box                          # ヘルス、グローバル IP と LAN のアドレス、稼働時間、デバイス情報と警告
```

### デバイスを追加する

```sh
telepy join                                # このコンピューターを追加。先に確認し、必要なときだけ sudo を使う
telepy join --no-sudo --name lab-pi        # このアカウントのサービスとして、好きな名前で
telepy join --print                        # デバイスに貼り付ける 1 回限りのコマンド。標準出力にはこれだけ
telepy join --print --no-sudo              # システムサービスではなくユーザーサービスに。コンテナには --docker / --compose、Windows PC には --windows、ルーターには --openwrt
telepy join --print --name lab-pi --wait   # 続けて、Telepy が新しいトンネル経由でログインできるまで待つ
telepy join status <id>                    # waiting、registered、connected、verified、failed のどれか
telepy join wait <id>                      # もう一度追う（Ctrl+C のあとなど）
telepy join cancel <id>                    # まだ誰も使っていないあいだだけ
telepy rejoin box --print                  # box のデバイスで、そのトンネル自身の鍵でトンネルを設定し直す
telepy rejoin box --now                    # box 自身のトンネルを通して、Telepy に box 上で実行させる
telepy rejoin box --here                   # 同じことを box 自身で行う
telepy rm box                              # box を完全に削除：一緒に消えるものを表示し、名前の入力を求める
```

追加したいコンピューターで `telepy join` を実行します。何をするかを示し、確認してから始めます（`--yes` で確認を省けます）。実行するのは Web の 1 行のコマンドと同じスクリプトで、Telepy が新しいトンネル経由でログインできたら 0 で終了します。sudo は付けず、自分のアカウントで実行してください。トンネルをシステムサービスにするときは自分で sudo を求め、`--no-sudo` ならこのアカウントのサービスになります。Windows では、管理者には許可を求めたうえで、トンネルはコンピューターと一緒に始まります。標準アカウントではサインイン時に始まります。スクリプトが途中で止まったとき、または登録が始まる前に Ctrl+C を押したりターミナルを閉じたりしたときは、追加は取り消されます。Linux と macOS では、登録が始まった後にターミナルを閉じてもインストールは最後まで行われます。Windows では、終わるまでウィンドウを開いたままにしてください。

できるのは追加だけです。このコンピューターのあなたのアカウントにすでにトンネルがあるときは、何も変えずに、それがどれかを示します。設定し直すには `telepy rejoin <tunnel> --here`、離れた場所からなら `--now` を使ってください。

`telepy join --print` は別のデバイス用です。表示されるのは、Web の **トンネル → トンネルを作成 → 1 行のコマンド** で出てくるのと同じコマンドです。デバイスで何をするかは[1 行のコマンドでデバイスを追加](device-join.ja.md)を見てください。使えるのは 1 回だけで、30 分で期限が切れます。標準出力に出るのはコマンドだけなので、`telepy join --print | pbcopy` でその行だけをコピーできます。ID、期限、sudo が要るかどうかは標準エラーに出ます。`--json` が出すのは `id`、`expires_at`、`level`、`transport`、`tunnel`、`command` だけです。コマンドには 1 回限りの秘密が入っているので、使い終わるまではログに残さないでください。`--via ssh` か `--via web` で、デバイスが使う Telepy のポートを 1 つに絞れます。既定は `auto` です。

`--wait` と `telepy join wait` は、Telepy がトンネル経由でログインできたら 0、追加が失敗したか期限が切れたら 1 で終了します。Ctrl+C は待つのをやめるだけで、コマンドはそのまま使えます。追加用のコマンドは Telepy サーバーを再起動しても有効なままです。期限前に Telepy がそのコマンドを認識しなくなった場合（取り消された、または追加用のコマンドをメモリーにだけ置いていた古いサーバーが再起動した）、待っている側は失敗とは言わずに結果が分からないと伝えます。再追加なら、そのトンネルのいまの状態も表示します。

`telepy rejoin <tunnel>` はトンネルが壊れたデバイス用です。そのコマンドはそのトンネルの鍵しか受け付けません。トンネルが増えることも、鍵が変わることもありません。Telepy が最後に見たときトンネルがユーザーサービスとして動いていたなら、コマンドは sudo なしになり、そのことも表示されます。再追加できるのはトンネルの所有者だけです。

ターミナルでは、覚えていないものは省略できます。`telepy rejoin` はトンネルの一覧を出して選ばせ（自分のものでないトンネルは灰色で、理由が書かれています）、続いて方法を尋ねます。`--print`、`--now`、`--here` のどれかです。先頭は `--print` で、これはデバイスに何も変更を加えません。今は使えない方法（デバイスがオフラインのときの `--now`）も灰色になります。選んだあと、`--now` と `--here` はトンネルを再起動する前にもう一度確認し、`y` と入力したときだけ進みます。ここでは Enter だけだと「いいえ」になるので、うっかり 2 回押しても何も変わりません。`telepy rm` は削除できるトンネルの一覧を出します。選んだだけでは確認になりません。名前の入力は変わらず必要です。`--yes` を付けると一覧は出ません。出すと、選んで Enter を 1 回押すだけでトンネルが消えてしまうからです。最後に完全なコマンド（`→ telepy rejoin box --now`）が表示されます。スクリプトでは何も尋ねません。

`telepy rejoin <tunnel> --here` は、いま目の前にあるコンピューターで行います。それがそのトンネルのデバイスでなければなりません。`telepy join` と同じように先に確認します。SSH 接続の中では拒否します。いま使っているシェルがそのトンネルを通っていて、途中で切れるかもしれないからです。その場合は `--now` を使ってください。

`telepy rejoin <tunnel> --now` は、Telepy 自身がデバイス上で追加し直しを実行します。通るのは、これから置き換えるトンネルそのものです。Linux と OpenWrt のデバイス、およびトンネルがコンピューターと一緒に始まる Windows PC に対応します（サインイン時に始まるものは、そのセッションの中でしか設定し直せません）。システムサービスなら root で、ユーザーサービスならそのサービスを動かすアカウントでログインし、そのアカウントはトンネルのログインアカウントのひとつである必要があります。トークンは専用のファイルでデバイスに渡し、コマンドラインには出しません。実行中にトンネルは再起動し、新しいサービスは今回の追加し直しのタグでログインしたときだけ数えられます。実行は 1 回だけで、再試行はしません。失敗したときは、デバイスの最後の数行と、戻り方として `telepy rejoin <tunnel> --print` を表示します。`tunnels:join` に加えて `ssh:exec` が必要です。

追加用のコマンドには `tunnels:join` スコープが要ります。ブラウザーでのサインインはこれも求めますが、承認ページでは最初はチェックが外れています。`telepy login` のときにチェックするか、`tunnels:join`（または `tunnels:manage`）付きの API トークンを使ってください。足りないときは、`telepy join` が取り直すためのコマンドを表示します。

### SSH、scp、sftp

```sh
telepy ssh box                             # トンネルのデフォルトのアカウント
telepy ssh box@pi -- uname -a              # <トンネル>@<アカウント>（pi@box でも可）
telepy ssh box -N -L 8080:localhost:80     # シェルなしでポートを転送する（ポートフォワーディングを参照）
telepy ssh box -i ~/.ssh/id_work           # 両方のホップで特定の鍵を使う
telepy ssh box --ssh-opt "-o ServerAliveInterval=30"   # その他の ssh オプション（繰り返し可。scp / sftp でも使える）
telepy scp ./build.tar.gz box@pi:/tmp/
telepy scp -r box@pi:/var/log/app ./logs
telepy sftp box@pi
telepy rsync -az ./site box@pi:~/   # rsync のオプションはいつもどおり。telepy のもの（--identity、--ssh-opt、--via）は先に
```

これらはシステムの OpenSSH を実行し、**あなた自身の個人用 SSH 鍵**で、Telepy のゲートウェイとトンネルを通ってログインします。Web の **SSH 設定**ダイアログが用意するのと同じ経路です。

`telepy rsync` は同じ ssh を `-e` としてシステムの rsync に渡すので、デバイス側にも rsync が必要です。rsync 自身の `-i`（`--itemize-changes`）はそのまま使えるよう、ここでの鍵のオプションは `--identity` です。自分で `-e` を渡すと Telepy を迂回してしまうので拒否します。

`~/.ssh/telepy/` に 2 つのファイルを書き込みます（フォルダーは `TELEPY_SSH_DIR` で移せます）。

- `<alias>-<タグ>.conf`：生成された設定。ProxyCommand がこのファイル自身を指しています。タグは接続のしかた（サーバー、トンネル、アカウント、鍵、`--via`、どの telepy か）を表します。
- `known_hosts-<server>-<トンネル番号>`：固定されたホスト鍵。Telepy ゲートウェイのものと、そのデバイスのものです。

そのため、同時にいくつもつないでも、VPN がつなぎ直しても、互いのファイルを上書きしません。そのうえで OpenSSH を `-F` 付きで起動します。あなた自身の `~/.ssh/config` には一切触れません。

ターミナルでシェルを開くときは、ssh がログインしている間 `… box に pi で接続中` という行が出ます。まず Telepy、それからデバイスと、SSH のハンドシェイクを丸ごと 2 回行うので、デバイスが遠いほど時間がかかります。コマンドの実行、`-N`、`--plain`、パイプのときは出ません。初めてのデバイスは、どれのことかを telepy が先に調べるぶん少し長くかかります。次からは前回の接続先を覚えていて、必要なことをまとめて問い合わせます。

**シェルの接続は 5 分間残ります。** `telepy ssh box` を抜けても、ログイン済みの接続はバックグラウンドで待機します。5 分以内にもう一度 `telepy ssh box` を実行すると、2 回ログインし直す代わりにその接続を使います。画面の行には `（2 分前のログインを利用）` と出ます。1 本の接続を同時に使うウィンドウは 1 つだけです。最初のウィンドウを開いたまま同じデバイスに 2 つ目を開くと、別にログインするので、片方が切れてももう片方はそのまま使えます。残っている接続は、終わるまで Telepy のセッション一覧に表示されます。telepy は毎回、接続する前に Telepy に問い合わせます。アクセス権の喪失や Telepy での**終了**は、残っている接続もほかの接続と同じように切ります。サインアウトでも終了しますが、開いたままのウィンドウは閉じるまで使えます。

その間にデバイス上の所属グループが変わった場合（たとえば自分を `docker` に追加した直後）は、telepy が気づいて自動でログインし直します。それ以外で、ログインし直さないと反映されないものには `telepy ssh box --new` を使います。`TELEPY_SSH_KEEP` で残す分数を指定でき、`0` で無効になります。残るのはシェルだけです。コマンド付き、ポート転送、`--ssh-opt` 付き、本人確認を求めるトンネルはこれまでどおり接続します。`--no-check` や、今いるフォルダーからの相対パスで指定した鍵（`-i ./key`）も同じで、Windows でも同じです。タッチが必要な鍵の場合、バックグラウンドで新しい接続は開きません。

### telepy scp でコピーする

ターミナルでは、`telepy scp` はファイルごとに 1 行ずつではなく、コピー全体の進み具合を 1 つにまとめて表示します。

```
⠼ scp  project  ━━━━━━━━━━━━━─────────────   51%  44.6 MB / 87.3 MB · 27.2 MB/s · 残り 1.6 秒
  ファイル 61 / 128 件 · src/assets/photo-059.png
```

ファイルがいくつあっても、最後に残るのは 1 行です。

```
✓ scp  project → box:~/project（ファイル 128 件、87.3 MB、3.3 秒）
```

- **ログインするのはこれまでどおりシステムの ssh です。** パスワード、鍵のパスフレーズ、ホスト鍵の確認はいつもと同じように尋ねられます。telepy が受け持つのは、その後のコピーです。
- **すべて届いてから、元のファイルを置き換えます。** それまでは、コピー先の隣に `.telepy-….part` として置かれます。Ctrl+C を押しても、ネットワークが切れても、ウィンドウを閉じても、元のファイルは元のままです。途中のものは削除され、何件コピーできたかを telepy が伝えます。（接続が切れるとデバイス側は片付けられないので、そこに何が残ったかを伝えます。）フォルダーに新しいファイルを置けない、ファイルが他人のものである、といった理由で直接書き込むしかないファイルが不完全になったときは、そのことも伝えます。
- **1 つのファイルの問題で、残りは止まりません。** コピーできなかったものは理由と一緒に一覧で表示され、終了コードは 1 です。

進み具合を見る人がいないとき、または表示できないときは、これまでどおりシステムの `scp` がコピーします。パイプやファイルに出力するとき、`--plain` を付けたとき、カーソル制御に対応していないターミナルや UTF-8 ではないターミナルのとき、`scp` にしかないオプション（`--ssh-opt -p`、`--ssh-opt "-l 800"`）を使ったときです。SFTP のないデバイスには `scp` の古いプロトコルを使い、その場合は telepy が知らせます。

### telepy rsync で同期する

`telepy rsync` でも、コピーするのはシステムの rsync です。ターミナルでは、rsync が報告する数字を telepy が `telepy scp` と同じ形の進み具合として表示します。

```
⠴ rsync  site  ━━━━━━━━━━━━━━━━━━━─────────────────   54%  46.5 MB · 28.8 MB/s · 残り 1.3 秒
  116 / 130 件を確認、114 件をコピー · site/assets/page-072.png
```

```
✓ rsync  ./site → box:~/（ファイル 128 件、85.1 MB、2.9 秒）
```

最初から同じ内容だったときは、この行に「コピーが必要なものはありませんでした」と出ます。

- **パーセントが数えるもの。** 全体のサイズのうち、コピーした分です。ほとんどのファイルが変わっていないとわかると、確認したファイルの数に切り替わります。送るファイルが 3 つだけの同期で「40 GB の 0%」と出ても、あまり役に立たないからです。macOS 付属の rsync と 3.1 より前の rsync は 1 ファイルずつしか報告しないので、そのときはファイルの数で数えます。
- **Ctrl+C はそのまま rsync に届き**、いつもどおり rsync が後片付けをします。同じコマンドをもう一度実行すれば続きから始まります。終了コードは常に rsync のものです。
- **rsync 自身の出力を見たいときは、そう頼むだけです。** `--progress`、`-P`、`--info`、`-n`、`-q` を付けたとき、パイプやファイルに出力するとき、`--plain` を付けたときは、rsync の出力がそのまま出ます。`-v` を付けるとこれまでどおりファイル名が並び、その下に進み具合が出ます。

### telepy sftp でファイルを見る

ターミナルでは、`telepy sftp` はデバイス上のプロンプトを開きます。ログインは一度だけで、その後の操作はすべて同じ接続を使います。

```
$ telepy sftp box@pi
… box に pi で接続中
box に pi として接続しました。`help` でコマンド一覧、`exit` で終了します。
box:~> ls
app/   logs/   site/   backup.tar.gz   notes.md
box:~> cd site
box:~/site> get -r assets
✓ sftp  assets → ./assets（ファイル 128 件、87.3 MB、2.9 秒）
box:~/site> put new.css
✓ sftp  new.css → box:~/site/new.css（4 KB）
box:~/site> exit
```

- **コマンドは sftp のものです。** `ls`、`cd`、`get`、`put`、`rm`、`rename`、`mkdir`、`chmod` などで、ワイルドカードといつものオプションも使えます（`-r` でフォルダー、`-p` で日時と権限を保持）。`l` で始まるもの（`lcd`、`lls`、`lpwd`、`lmkdir`）は手元のコンピューター側で動き、`!` は手元で好きなコマンドを実行します。`help` で一覧、`help ls` で個別の説明が出ます。どの sftp でもそうですが、`rm` は二度も確認しません。一度もしません。
- **コピーは `telepy scp` と同じ仕組みです。** 進み具合の表示も同じで、すべて届いてから元のファイルを置き換えます。Ctrl+C はそのコピーだけを止めてプロンプトに戻るので、`get` を打ち間違えてもログインし直す必要はありません。フォルダーの中のリンクは、ほかの sftp と同じくコピーされず、結果に件数が出ます。`telepy scp -r` ならリンクをたどります。
- **Tab で補完できます。** コマンドと、両側のファイル名が対象です。↑ ↓ で前に打ったコマンドを呼び出せます。終了すれば何も残りません。

コマンドがパイプやファイルから来るとき、`--plain` を付けたとき、カーソル制御に対応していないターミナルや UTF-8 ではないターミナルのときは、これまでどおりシステムの `sftp` が動きます。このプロンプトにないコマンド（`reget`、`reput`、`copy`、`lumask`、`progress`、`version`）も、`telepy sftp --plain box@pi` なら使えます。

### 自分の SSH 鍵

`ssh`・`scp`・`sftp`・`forward` には、Telepy が知っていて、デバイスのそのアカウントも受け入れる個人用 SSH 鍵が必要です。OpenSSH を起動する前に、telepy はこのコンピューターが差し出す鍵（既定の鍵ファイル、`-i`、ssh-agent の鍵）が各段階でどうなるかを Telepy に尋ねます。何かに阻まれていれば、どの段階で、どう直せばよいかを伝えます。OpenSSH の `Permission denied (publickey)` と、おまけの `Connection closed by UNKNOWN port 65535` だけを残すことはありません。ターミナルでは、その場で直すかどうかも尋ねます。

- **Telepy がその鍵を知らない**：Web のキーのページが鍵を入力済みの状態で開くので、そこで確認します。telepy は鍵が現れるまで待ちます。このコンピューターに鍵がまだなければ、先に `ssh-keygen` で作ります。ほかに妨げるものがなければ、尋ねるのは最初の一度だけで、入るまでの全体についてです。Web で確認したあとは、そのアカウント向けにデバイスへ鍵を載せて接続するところまで進むので、ターミナルに戻っても二つ目の質問は待っていません。（ステップアップを求めるトンネルでは Web での確認がもう一度必要で、そのページは自動で開きます。）
- **鍵がデバイスにない**：telepy がそのアカウント向けにだけデバイスのキーリストへ載せ、Telepy がインストールし終えるまで待ちます。
- **トンネルがステップアップを求めている**：トンネルのページが開いて本人確認を求めます。telepy は確認を待ちます。

同じ確認と修正は単独でも使えます。

```sh
telepy keys                                # Telepy にある自分の鍵と、このコンピューターにあるのはどれか
telepy keys add                            # このコンピューターの鍵を追加（ブラウザーで確認）
telepy keys add ~/.ssh/id_work.pub --device box@pi   # 特定の鍵を追加し、box の pi にも載せる
telepy keys check box@pi                   # 段階ごとに：ssh がどこで断られるか
telepy keys check box@pi --yes             # …そして鍵を box の pi 向けリストに載せる
```

```text
✓ this computer    offers 1 key: ~/.ssh/id_ed25519
✓ Telepy           knows your key "laptop"
✓ box              online
✗ pi@box           your key isn't in authorized_keys
```

**鍵の追加がブラウザー経由の理由**：鍵は、追加したときのサインインが終わっても使え続けます。そのためトークンや CLI のサインインは、鍵を読むことと、追加済みの鍵をデバイスに載せることはできても、新しい鍵は追加できません。追加は Web でのワンクリックのままにしてあり、そのすぐ横で telepy が表示した指紋と照らし合わせられます。鍵をデバイスに載せるには `ssh:exec` スコープが必要で、ブラウザーでのサインインには最初から含まれています。そのアカウントでコマンドを実行できる人なら、どのみち自分で鍵を追加できるからです。

ターミナルがない場合、telepy は説明するだけです。確実に断られるときは OpenSSH の前で止まり、確かでないとき（デバイスに手作業で追加した鍵、読めない鍵ファイル）はそのまま接続します。`--no-check` または `TELEPY_NO_KEY_CHECK=1` で確認を省けます。Telepy から見えないハードウェアトークンなどに使います。

### Web ポートか SSH ポートか

`telepy ssh`、`scp`、`sftp`、`rsync`、`forward`、`vpn`、そして `telepy config install` が書くブロックは、まず Telepy の **SSH ポート**を試し、応答がなければ **Web ポート**を使います。選ぶものも、答える質問もありません。自宅では普通の ssh で、HTTPS しか通らないネットワークでは同じ SSH が WebSocket（`/ws/gateway/`）に載ります。その区間の ProxyCommand は `telepy` 自身なので、python3 は要りません。

どちらを通っても中の SSH は同じです。自分の鍵、固定したホスト鍵、デバイス自身の sshd。Web ポートを使ったときは、そのことと理由を stderr に 1 行書きます。その後の 30 分間は Web ポートを先に試すので、接続のたびに SSH ポートのタイムアウト（約 6 秒）を待たずに済み、それが過ぎるとまた SSH ポートが先になります。すでに Web ポートを通っている接続は、SSH ポートが戻っても切りません。エディターが保存の途中で切れることはありません。

何が設定されていて、いまどちらのポートを使っているかは `telepy doctor` で分かります：

```text
✓ telepy ssh      on its SSH port, and through its web port when that
                  doesn't answer (carried by telepy)
✓ ssh config      on its SSH port, and through its web port when that
                  doesn't answer (carried by telepy) (~/.ssh/telepy.conf)
✓ right now       the SSH port telepy.example.com:24242 (the web port only
                  when it doesn't answer)
```

Web ポートでは SSH のホップが 30 秒ごとにキープアライブを送るので、手前のプロキシ（CDN、ロードバランサー）がアイドル中のセッションを閉じることはありません。

Web ポートでは（HTTP プロキシへの CONNECT でも）、`telepy` は一般的なデスクトップ版 Chrome の User-Agent を送ります。このヘッダーだけを見るプロキシは、ブラウザーと同じように通します。別の文字列を送るには `TELEPY_USER_AGENT` を設定してください。`%20` などは先にデコードされます。TLS のハンドシェイクは `telepy` 自身のままなので、フィンガープリントを見るサービスには分かります。

ポートを一つに固定するには（どちらが通るか分かっているネットワークや、わざと別のほうを試したいとき）：

```sh
telepy ssh box --via ssh                   # Telepy の SSH ポートだけ
telepy ssh box --via web                   # Web ポートだけ
```

`TELEPY_SSH_VIA` はすべてのコマンドに同じ効果があります。ポートを一つに決めると、届かないときはもう一方を試さず、理由を示して終了します。SSH ポートでは、Telepy が記録するのはあなたのアドレスではなく、手前にあるもの（OrbStack や Docker のポート転送、NAT）のアドレスかもしれません。サインイン履歴に実際のアドレスを残したいなら `--via web` を使ってください。

以前のバージョンは、SSH ポートを使う前に確認していました（`--fallback`、`telepy config fallback`）。この確認はなくなりました。フラグは受け付けますが何もしません。以前のバージョンが書いたブロックも、確認なしでそのまま動きます。

### 自分の `~/.ssh/config`

デバイスを自分の ssh 設定に入れるには次のようにします。

```sh
telepy config install box nas              # この 2 台。~/.ssh/telepy.d/ に、telepy が丸ごと書くファイルとして入る
telepy config install --all                # 使えるすべてのトンネル。新しいものも config update で入る
telepy config update                       # ファイルを最新にする：追加・名前変更・削除されたトンネル、変わったアカウントと鍵
telepy config update --check               # 報告だけ。変更があれば終了コード 1（ログインスクリプト、cron）
telepy config remove nas                   # ssh の設定から 1 台外す（トンネルは残る）。以後 update も戻さない
telepy config install --all --file ~/.ssh/config   # 1 つのファイルだけに書く、以前と同じやり方（update は触れない）
```

ターミナルで `config install` や `config remove` のトンネルを省略すると、telepy がトンネルを一覧にするので、チェックして選べます。スペースで 1 つチェック、Ctrl+A で入力した文字に合うものをすべてチェックし、Enter でチェックしたものを実行します。何もチェックしていなければ Enter は何もしません。ハイライトされた行が答えとして扱われることはありません。`install` は使えるトンネルを並べ、すでに入っているものは最後に置かれてチェックできません。`remove` はファイルにあるトンネルを、そのホスト名と一緒に並べます。終わると完全なコマンドが表示されます（`→ telepy config remove nas cam`）。パイプや `--plain`、CI では何も聞かず、トンネルの省略はこれまでどおりエラーです。

サインインしたサーバーごとに `~/.ssh/telepy.d/` に専用のファイルができ、`~/.ssh/config` の先頭には `Include telepy.d/*.conf` が一度だけ入ります。ssh は最初に読んだ値を使うので、後ろにあるあなたの `Host *` の既定値が Telepy のホスト鍵の固定や keepalive を上書きすることはありません。ファイルの冒頭には誰のもので何が入っているかが書かれ、telepy は毎回丸ごと書き直します。名前が変わったトンネルは名前が変わり、削除されたものは消えるだけです。ホストが消えるのは、そのサーバーであなたが入れたファイルで、誰も手を加えておらず、サインインがトンネルを限定していないときだけです。限定されていると、削除されたのか見えないだけなのか telepy には区別できないので、ファイル自体を扱いません。手で編集したファイルは検出してそのままにします（ターミナルでは置き換えるか確認し、あなたの版はバックアップに残します）。自分の設定は `~/.ssh/config` に書いてください。ホスト鍵は `~/.ssh/telepy_known_hosts` に保存し、ssh が初回接続で覚えた鍵もそのまま残ります。変更・削除するファイルは、先に telepy の設定フォルダーの `backups`（`~/.config/telepy/backups`）へバックアップします。そこならどの `Include` からも読まれません。ファイルが Telepy のトンネル一覧より古くなっていれば `telepy doctor` が知らせます。

Web の SSH 設定ダイアログや以前の telepy が入れたホストは `~/.ssh/telepy.conf` にあります。`install` や `update` がそこにこのサーバーのホストを見つけると、新しいファイルに置き換えるか、全部削除するか、残すかを聞きます。残したホストの名前は新しいファイルには書きません。ssh は同じ名前のホストを 1 行ずつ混ぜ合わせるので、どちらの設定でもない何かができあがるからです。ターミナルがなければ何も聞かず、何も動かしません。スクリプトからは `--take-over` で置き換えます。Web のダイアログと同様に、別の Telepy サーバーに属する同名のデバイスには手を付けません。両方を共存させるには、SSH 設定ダイアログの「このコンピューターで複数の Telepy を使っていますか？」で名前のプレフィックスを設定します。

`config tidy` は、すでにある設定を簡略化します。

```sh
telepy config tidy                         # ~/.ssh/config を簡略化：変更点と差分を表示し、確認してから書き込み、config.bak を残す
telepy config tidy --check                 # 報告のみ。もっと簡略にできるか、確認すべき行があれば 1 で終了（dotfiles の CI 向け）
```

サインインは不要で、ファイルをどこにも送信しません。Web の **SSH config エディター**と同じルールに従います（同じエンジンで、共通のテストケースによって一致が保たれています）。

- 複数のホストが共有する行は、それらの後ろに置いた `Host a b c` ブロックに 1 回だけ書かれます。独自の値を設定しているホストは、その値を保ちます。
- `Host web1` の下の `HostName web1.example.com` は `HostName %h.example.com` になります。
- ssh が読むことのない重複は削除されます。

そのあと、ファイルに挙がっているすべての名前をもう一度解決し、以前とまったく同じ結果になることを確かめます。`Match` や `Include` をまたいで移動するものはなく、Telepy 自身のブロックはマーカーを保ちます。効果のない行や、ssh が知らないオプションも一覧します。

`--wildcards` は、ファイル内の他のどの名前にも一致しない場合に `Host web-*` を許可します。`--yes` は確認なしで書き込みます（バックアップは作られます）。`--file <path>` は別のファイルを簡略化します。

### VS Code と VSCodium

エディターでのリモート開発も、中身は普通の ssh です。VS Code の **Remote - SSH** も VSCodium の **Open Remote - SSH**（Open VSX にあります）も `~/.ssh/config` を読んで、そこにある `Host` を一覧にします。`config install` を済ませておけば、デバイスはもう一覧に並んでいます。選べば、エディターはほかのマシンと同じようにデバイス上へ自分のサーバーを入れます。間に Telepy がいることを、エディターが知る必要はありません。

```sh
telepy config install --all                # まず SSH ポート、応答がなければ Web ポート（python3 は不要）
telepy config install --all --via web      # Web ポートだけ
telepy config install --all --via ssh      # SSH ポートだけ
```

既定はネットワークを渡り歩くノートパソコン向けです。自宅では普通の ssh と同じく SSH ポートを使い、HTTPS しか通らないネットワークでは確認なしに Web ポートへ切り替え、理由を 1 行エディターのログに残します。エディターが何かに答える必要はありません。そもそも答えるための端末がないので、これは大事なところです。

Telepy へつなぐブロックは `telepy _carrier` を実行し、`telepy ssh` と同じ運び役を使います。PATH 上の telepy が実行中のものと同じなら名前の `telepy` だけを書くので、一つの設定を何台ものコンピューターで使えます。トンネルが増えたり減ったりしたら、`telepy config update` が Telepy へのブロックも含めてファイルを最新にします。

デバイス側はエディターのサーバーを動かせる必要があります。glibc の Linux（x64、arm64、armhf）、macOS、Windows です。OpenWrt など musl 系のルーターはたいてい無理ですが、`telepy ssh` と Web ターミナルはそこでも使えます。インターネットに出られないデバイスには、コンピューター側でサーバーを取ってきて渡せます（VS Code の `remote.SSH.localServerDownload`）。

### コマンドを実行する

```sh
telepy exec box -- systemctl is-active nginx
telepy exec --label env=prod -- uptime     # ラベルの付いたすべてのトンネルで並列実行。各行に「名前 | 」が付く
telepy exec --group Lab -u root --timeout 300 -- apt-get -y upgrade   # 自分のトンネルグループ、1 つのアカウント、タイムアウトは 600 秒まで
telepy exec box nas --json -- df -h /
telepy exec box --wait-approval -- sudo reboot   # コマンドルールが承認待ちにしている間、待ち続ける
```

`exec` は Telepy を通してトンネルごとに短命のセッションを開き、コマンドを実行してから閉じます（`POST /api/ai/sessions`、続いて `POST /api/ai/sessions/{id}/exec`）。このセッションは MCP エージェントと同じ扱いで、後片付け、コマンドルール、監査も同じです。タイムアウトは、指定しなければ 60 秒です。Ctrl+C を押すとセッションも閉じ、130 で終了します。すでに始まったコマンドは、デバイス上で最後まで実行されることがあります。1 人が同時に持てるセッション数には上限があります（サイト設定の **AI Sessions per User**、既定は 3）。対象がそれより多いときは、残りが順番を待ちます。コマンドはすべてのデバイスで実行され、一度に動くのが数台になるだけです。自分のほかのプログラム（MCP エージェント、別の `exec`）が開いているセッションも数に入ります。それらで枠が埋まっているときは、対象は失敗し、メッセージに上限が出ます。

コマンドは **AI アクティビティ**ページに、トークンの名前（ブラウザーでのサインインなら CLI のアプリ名）で表示されます。

### ファイルをコピーする

```sh
telepy cp box@pi:/var/log/syslog ./syslog
telepy cp ./config.yml box@pi:/etc/app/
telepy cp box/admin@nas:/srv/backup/db.tgz .   # デバイスの奥のマシン
```

`cp` は Telepy の API を通して SFTP でコピーし、`ssh:files` スコープが必要です。デバイスの奥のマシンには、スラッシュの後にそのマシンを書きます：`<tunnel>[@account]/[login@]<host>:<path>`。ホストは `lan ls` に出るラベル・アドレス・id のどれでも構いません。デバイスの sshd が中継を開き、Telepy は自分の鍵でそのマシンにログインします。パスワードを使うには `TELEPY_LAN_PASSWORD` を設定します（一度だけ使い、保存しません）。どちらのマシンにも何もインストールしません。`scp` は OpenSSH を使う方法で、個人用 SSH 鍵が必要です。

デバイス側がフォルダー、またはフォルダーへのリンク（Mac の `/tmp` など）のときは、ファイルは元の名前のままその中に置かれます。

ダウンロードはそのままディスクに書き込みます（デバイス上のフォルダーは 1 つの zip になります）。まず隣の一時ファイルに書き、すべて届いてから本来の名前に変えるので、回線が切れても Ctrl+C を押しても、元のファイルは残ります（そのフォルダーにファイルを追加できないときや、ほかの人のファイルのときは、直接書き込みます）。アップロードは 8 MiB ずつ送るので、Telepy の前にあるプロキシがリクエストサイズを制限していても（Cloudflare は 100 MB）大きなファイルを送れ、途切れた部分だけ送り直します。Ctrl+C を押すと、送りかけのファイルはデバイスから削除されます。

ターミナルでは、コピー中に進み具合が表示され、先頭に `cp` と出ます。フォルダーは zip にまとめながら送られてくるので、最終的な zip の大きさは誰にもわかりません。そこで、パーセントは Telepy がフォルダーをどこまで読んだか、横のサイズは届いた分を表します。

### セッション、録画、スニペット

```sh
telepy sessions                            # 自分のトンネルのライブセッション
telepy sessions end 42
telepy recordings ls --tunnel box
telepy recordings play 17 --speed 2        # 録画のタイミングどおりに再生。間は最大 2 秒（--idle-limit 0 ですべての間を残す）
telepy snippets ls --tunnel box
telepy run "restart service" box --var svc=nginx   # -y で「先に確認」の確認を省く
```

セッションを終了しても、権限を失効させたことにはなりません。相手は再接続できます。

### LAN ホスト

```sh
telepy lan ls box                          # Telepy が把握している、デバイスの背後の LAN ホスト
telepy lan map box                         # デバイスのネットワークをアドレスのマップで表示（# ホスト、G ゲートウェイ、D デバイス、x 見えず、. 空き）
telepy lan add box 192.168.1.20 --label nas --user pi --port 22
telepy lan rm box nas                      # ID、アドレス、ラベルのどれかで指定
telepy lan scan box                        # ネットワークをスキャン（network:scan）。完了を待ち、WHAT・NOTE 列付きで一覧
telepy lan show box 192.168.1.20           # 各ポートで見えたもの：ページタイトル、サーバー、証明書、バナー
telepy lan check box 192.168.1.20          # そのマシンだけを今すぐ再確認（network:scan）
telepy lan schedule box --every 6h         # デバイスがオンラインの間、あなたとして定期スキャン（1h、6h、12h、1d、1w。off で停止）
telepy lan watch box 192.168.1.20          # スキャンで消えた・戻った・ポートが変わったときに知らせる
telepy lan wake box 192.168.1.20           # デバイスから Wake-on-LAN パケットを送る（ssh:exec。スキャンで得た MAC が必要）
telepy lan os box 192.168.1.20             # 何の OS か：ping の TTL、SSH のあいさつ、SMB の名前、デバイスにできれば nmap -O（network:scan）
telepy lan edit box nas --labels rack-2,prod --note "top shelf"   # ラベルとメモ（tunnels:manage）
```

一覧と `show` に必要なのは `tunnels:read` だけで、`scan` には `network:scan` が必要です。追加と削除には `tunnels:manage` が必要で、このスコープは API トークンしか持てません。

スキャンは既定で、開いている Web ポートごとに `GET /` を 1 回送ります（HTTPS なら証明書も見ます）。これでルーター、NAS、Proxmox などを見分けます。相手のマシンのログには、デバイスからの普通のブラウザー（デスクトップ版 Chrome）のアクセスとして 1 件残ります。User-Agent は管理者がサイト設定 → デバイスとネットワークで変えられます。ほかのポートは聞くだけです。`--no-identify` で GET を送らなくなります。

スキャンはデバイス自身が待ち受けているサービスも一覧にし（1 行、アドレスは `localhost`。デバイスの localhost でしか応答しないサービスもそこから開けます。最初に何も送ってこないポートには同じく `GET /` を 1 回だけ送ります）、デバイスのデフォルトゲートウェイに印を付け、その前のスキャンと比べます。`lan scan` の最後には `Since the previous scan: 1 new (192.168.1.40); 1 not seen (192.168.1.33); ports changed on 1 (192.168.1.20 +443 -80).` のような行が出て、表の NOTE 列には `this device`、`gateway`、`new`、`+443 -80`、`not seen` が入ります。比べるのはスキャンしたネットワーク内のマシンだけで、ポートも今回調べたものだけなので、`--ports` を減らしても「閉じた」にはなりません。`lan ls` の先頭には前回のスキャンの日時、ネットワーク、ゲートウェイが出ます。

**定期スキャン**（`lan schedule`、または Web のスキャン画面の「このスキャンを繰り返す」）は、設定した人として、デバイスがオンラインの間に同じスキャンを実行します。その人がオーナー／ADMIN でなくなると自動で止まります。ネットワーク全体のスキャンの後、一覧になかったアドレスはオーナーと ADMIN の共有先に知らせます（そのネットワークの初回スキャンでは出ません）。ホストに**注目**すると（`lan watch`、Web のベル）、スキャンや `lan check` で消えた・戻った・ポートが開いた／閉じたときに知らせます。どちらもページ内通知、デスクトップ通知、プッシュ、Webhook イベント `lan.new_hosts` / `lan.watched_host` になり、通知の設定に従います。1 つのアドレスだけをスキャンするとき（`lan check` など）は、一番小さいポートだけでなく全ポートを試します。

**マシンの起動**：Wake-on-LAN パケットはデバイス自身のネットワークの中でしか届かないので、`lan wake`（または Web のホストパネルの「起動」）はデバイスに送らせます。`wakeonlan`、`etherwake` / `ether-wake`（`sudo -n` でも）、`python3` を順に試し、Windows デバイスでは PowerShell を使って、ホストのネットワークへ UDP 9 でブロードキャストします。マシン側で Wake-on-LAN を有効にし、MAC アドレスが分かっている必要があります（マシンが動いているときにスキャンすると、デバイスの近隣テーブルから読み取ります）。トンネルを見られて、そこで使えるアカウントがある人なら誰でもそのマシンを起動でき、起動のたびにトンネルのログに残ります。**ラベルとメモ**（`lan edit`、またはホストパネルの「詳細」タブ）はあなたが書くもので、スキャンでは変わりません。Web の検索でも見つかります（`label:rack-2`、またはメモ内の語）。

### ポートフォワーディング

```sh
telepy forward box 192.168.1.20:8080 --open   # LAN の Web ページ：ポートを localhost に転送して、ブラウザーを開く
telepy forward box@pi nas --open              # `telepy lan ls` のラベルでホストを指定。最初の Web ポートを使う
telepy forward box localhost:3000 -l 13000    # デバイス自身の 3000 番を localhost:13000 に
telepy ssh box -N -L 8080:localhost:80 -L 15432:localhost:5432   # 複数のポートをまとめて
telepy ssh box -N -D 1080                     # SOCKS プロキシ：どのアドレスもデバイスから見たとおりに
telepy ssh box -N -R 9000:localhost:3000      # 逆方向：デバイスの localhost:9000 があなたの 3000 番につながる
```

| したいこと | 使うもの | 接続の向き |
| --- | --- | --- |
| デバイス、またはその向こうのマシンのポートを 1 つ | `telepy forward` | あなたのコンピューター → デバイス → ホスト |
| 複数のポート、またはシェルも一緒に | `telepy ssh -L`（`-N` = シェルなし） | あなたのコンピューター → デバイス → ホスト |
| どのアドレスもデバイスから見たとおりに | `telepy ssh -D` とブラウザーの SOCKS プロキシ | あなたのコンピューター → デバイス → どこでも |
| デバイスからあなたのコンピューター上のものを呼ぶ | `telepy ssh -R` | デバイス → あなたのコンピューター |

`-L`、`-R`、`-D` の書き方は ssh と同じで、Telepy はトンネルを通る経路を足すだけです。`-L`、`-D`、`forward` ではホストに接続するのはデバイスなので、そこに届く必要があるのはデバイスだけです。`-R` は、デバイスの sshd が許可しない限り（`GatewayPorts`）デバイスの localhost でだけ待ち受けます。`telepy examples forward` でこれらの例をターミナルに表示でき、Web の「コマンド早見表」は自分のポートでコマンドを組み立てます。

`forward` は `telepy ssh` と同じ ssh config を書き、デバイス経由で `ssh -N -L 127.0.0.1:<ローカル>:<ホスト>:<ポート>` を実行します。ローカルのポートが応答したらアドレスを表示し、Ctrl+C まで転送を続けます。ローカルのポートは同じ番号（1024 未満は 10000 を足す）で、使用中なら次の空き番号です。`--local` で指定できます。127.0.0.1 だけで待ち受けるので、使えるのはこのコンピューターだけです。`telepy ssh` と同じく `tunnels:read` と個人用 SSH 鍵が必要です。Web アプリのネットワークページでは、同じページを Telepy のリモートブラウザーで開きます。

### Web のコマンドページ

ここまでの内容は Web の**コマンド**ページにもあります。自分のトンネルとアカウントが入った状態なので、そのままコピーして実行できます。すべて 1 ページにまとまっています。左の一覧は機能ごとに 1 行（ポートフォワーディング、VPN、ファイル、複数のデバイス…）で、右側には一度に 1 つだけ表示されます。どの項目も telepy CLI で実行できます。普通の ssh でもできる項目には、右側に緑の `ssh` マークが付きます（タスクはフラグ付きで、たとえば `ssh -L`）。上の「実行に使う」で ssh の方法を選ぶと、telepy が必要な項目は薄くなり、代わりに `>_` アイコンが付きます。

![コマンドページ：左に機能の一覧、右に 1 つの例。コマンド、各部分の意味、実行結果](images/ja/sheet-topic.png)

- **穴埋めタスク**（ポートフォワーディング、VPN（すべての通信または 1 つのネットワーク）、別のマシンへの接続、ファイルのコピー）は、それぞれの機能の先頭に並びます。空欄を埋めると、コマンドがそれに合わせて変わります。コマンドの各部分にマウスを合わせるとその役割が表示され、そこで使われている空欄も光ります。逆に、編集中の空欄はコマンドの対応する部分を光らせます。その下には、入力した数字を使った「実行するとこうなります」が出ます。成功しても何も表示しないコマンド（`ssh -N`）は、そのとおりに書いてあります。

![コマンドページのタスク：部分ごとの解説と、実行したときの様子](images/ja/sheet-task.png)

- **例**は CLI 自身のもので、1 つの例が 1 枚のカードです。いちばん上にコマンドがあり、各部分に色の違う下線が付いて、その下の行がそれぞれの意味を短く示します。続いて実行結果が出ます。出力は実際に実行したもので、中の名前はサンプルです。表示するものがないコマンド（デバイス上のシェル、ブラウザーで続けるサインイン、先に管理者権限が要る VPN）は、代わりに何が起きるかを説明します。
- **検索**（`/`）は、すべてのタスクと例を日本語、English、中文のどれでも探します。
- **telepy CLI：導入と説明**は一覧の最初のグループです。CLI そのものの説明も同じページにあります。インストールとサインイン（3 ステップ、このコンピューター向けのインストールコマンド付き）、すべてのコマンド、トラブルシューティングです。あなたのアカウントでまだ telepy からサインインしていない間は、telepy が必要なカードの上にその旨が表示され、インストール手順を開くボタンが付きます。以前の CLI ページへのリンクはここに届きます。
- **telepy と ssh、どちら？** は役割の重なるツールを並べて比べます。ポートとネットワークの `forward`・`ssh`・`proxy`・`vpn`、ファイル転送の `cp`・`scp`・`rsync`・`sftp`、コマンド実行の `ssh`・`exec`・`run`。それぞれにできること、必要なもの、どれがどれを含むかが分かります。

![ポートとネットワーク：forward・ssh・proxy・vpn にできること](images/ja/sheet-tools.png)

同じ出力例はターミナルでも見られます：`telepy examples everyday --output`。
