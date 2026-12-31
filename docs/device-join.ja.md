# 1 行のコマンドでデバイスを追加

<p align="center"><a href="./device-join.md">English</a> | <a href="./device-join.zh-TW.md">繁體中文</a> | <b>日本語</b></p>

Linux マシン、Mac、OpenWrt ルーター、Windows PC を Telepy に追加するのは、コマンド 1 行で済みます。デバイスに貼り付けて実行すると、小さなスクリプトがデバイスにあるものを調べ、鍵とリバーストンネルを用意してサービスとして登録します。完了と見なすのは、Telepy がそのトンネル経由で実際にログインできたときだけです。

デバイスは Telepy へ外向きに接続するだけなので、ルーターで何かを開ける必要はありません。コマンドは 1 回限りで 30 分後に失効し、あなた自身のアカウントにデバイスを追加することしかできません。

![リバーストンネルの理由：Telepy なし、デバイスが外へ接続、トンネル経由で入る](images/ja/setup-story.gif)

このページでは、実行のしかた、デバイスに残るものと削除方法を説明し、そのあと特殊なケースを扱います。OpenWrt と Dropbear、使える SSH クライアントがないデバイス、SSH ポートがふさがれたネットワーク、互換モードです。すでに失敗している場合は[うまくいかないとき](#8-うまくいかないとき)へどうぞ。

Windows には専用のコマンドがあります。Windows 標準の OpenSSH で同じ手順を行う PowerShell スクリプトです。[Windows](#1c-windows) を参照してください。

## 1. 実行する

### コマンドを用意する

1. 「トンネル → トンネルを作成」を開き、既定の「1 行のコマンド」のままにします。
2. 「トンネルをどこで動かしますか？」でデバイスを選びます。Linux、macOS、OpenWrt、Windows、**Docker / Compose**、その他の Unix / NAS があり、それぞれ専用のコマンドになります。もう 1 つだけ選ぶものもあります。
   - **Linux と macOS：sudo を使うかどうか。**「sudo あり（推奨）」はシステムサービスとして登録し、ログアウトや再起動のあともトンネルを維持します。Telepy は sudo を実行したアカウントでログインします。「sudo なし」はユーザーサービスとして登録します。ログアウトすると止まることがあります。
   - **Docker：Docker か Docker Compose か。** [Docker と Docker Compose](#1d-docker-と-docker-compose) を参照してください。
   - **OpenWrt と Windows** には選ぶものがありません。OpenWrt は curl も sudo も要らない root 用のコマンド（[後述](#4-openwrt-と-dropbear)）、Windows は PowerShell 用のコマンドです（[Windows](#1c-windows)）。
3. デバイス名は省略できます。「このデバイス上の自分の SSH キー」で「自分のキーをインストール」を選ぶと、デバイスが接続した時点で Telepy があなたの個人鍵を入れるので、自分のコンピューターから ssh できます。
4. デバイスから Telepy への接続方法は選ぶ必要がありません。常に**自動**で、まず SSH ポート、ふさがれていれば Web ポートを使います。詳しくは [SSH ポートがふさがれたネットワーク](#5-ssh-ポートがふさがれたネットワーク)を参照してください。
5. 「コマンドを作成」を押し、コピーしてデバイスに貼り付けます。進行状況はページに表示されます。

デバイスを選び間違えたら、コマンドの横の「変更」で別の種類に切り替えられます。同じ追加のままで、残り時間も変わりません。

Linux と macOS のコマンドはこうなります。実際のものはページからコピーしてください。

```sh
curl -fsSL '<telepy>/api/join/install.sh' | sudo sh -s -- --token tpj_… --auto
```

「ほかの実行方法」にはあと 2 つあります。「ダウンロードして検査してから実行」は、貼り付けで文字が欠けやすいルーターやシリアルコンソール向けです。ファイルを先にダウンロードし、`sh -n` で構文を検査してから実行します。`wget` 版は curl のないマシン向けです。

先に中身を読みたい場合は「スクリプトを見る」で確認できます。スクリプトの本文そのものを端末に貼り付けて実行する使い方は対象外です。

### まず `--check` で試す

`--check` は登録の直前まですべてを行い、トークンを使いません。見つかったシェル、HTTP ツール、SSH クライアント、サービス管理を報告し、このマシンの SSH サーバーとホスト鍵を厳密なハンドシェイクで検証し、Telepy のゲートウェイに届くか（そのビルドで SSH キープアライブが正常かどうかも）確認します。ファイルは書かず、登録もしません。

ページの「コマンドを消費せずに先にテスト」にあるのがこれです。

```sh
curl -fsSL '<telepy>/api/join/install.sh' -o /tmp/telepy-join.sh && sh /tmp/telepy-join.sh --check
```

### SSH サーバーがないとき

Telepy はデバイス自身の SSH サーバー経由でログインするので、スクリプトには SSH サーバーが必要です。SSH のポートでまったく応答がないとき（接続が拒否される、または何も待ち受けていない）、スクリプトは何が足りないか、なぜ必要か、実行するコマンドを示してから尋ねます。

```text
Missing: an SSH server (nothing answers on port 22 and none is installed): OpenSSH's server, from apt
  Why: Telepy logs in to this machine through its own SSH server; it is one more service that listens for logins.
  The commands: sudo apt-get update && sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y openssh-server && sudo systemctl enable --now …
  This runs with sudo, which may ask for your password. By default it listens on port 22 on every network interface, …
Run them now? [Y/n]
```

- Enter か `y` で実行します。そのあと SSH サーバーを調べ直して先へ進みます。
- `n` なら止まり、何もインストールしません。コマンドは画面に残るので自分で実行できます。
- 尋ねる端末がないとき（自動化、または `-t` なしの `ssh host 'curl … | sh'`）は尋ねず、yes とみなすこともありません。コマンドを表示して止まります。確認なしでインストールさせるには、追加コマンドに `--yes` を付けてください。
- インストール済みで動いていないサーバーは起動するだけです。デバイスにあるのが Dropbear ならそれを使い、横に OpenSSH を勧めることはしません。別のポートで動いているサーバーには触れません。`--ssh-port` を指定してください。
- インストールは知っているパッケージ マネージャー（apt、dnf / yum、zypper、pacman、apk、opkg。OpenWrt では Dropbear）だけで行います。それ以外と Mac（リモートログイン）では、どうすればよいかを示すだけです。
- `--check` は何を提案するかを報告するだけです。

そのサーバーのために Telepy がポートを開ける必要はありません。トンネルがログインを 127.0.0.1 から届けるので、ファイアウォールでポート 22 を閉じたままにできます。

### デバイスで起きること

スクリプトは 7 つのステップを進み、それぞれで何を見つけ、なぜそれを選んだかを表示します。

1. デバイスにあるものを調べます。シェル、HTTP ツール、SSH クライアント、SSH サーバー、サービス管理です。
2. このマシンの SSH ホスト鍵を読み、厳密なハンドシェイクで検証します。
3. Telepy のゲートウェイが応答するか確かめ、ホスト鍵を固定し、キープアライブをテストします。
4. トンネル鍵を作り、1 回限りのトークンでデバイスを登録します。
5. この SSH サーバーが鍵を読む場所に、Telepy のサービス鍵を追加します。追記のみで、1 回だけです。
6. トンネルをサービスとして登録し、起動します。
7. Telepy がトンネル経由でログインするのを待ちます。

ステップ 1〜3 はトークンを使う前なので、ここで問題が出ても何も失いません。

![デバイスで 1 行のコマンドを実行し、画面が各ステップを追う様子](images/ja/join-live.gif)

ページは進み具合を追いかけます。待機中、登録済み、トンネル接続済み、Telepy がログイン、の順です。Telepy 自身に見えるのは登録・トンネル・ログインだけで、それより前のことはデバイス上に表示されます。

最後にスクリプトは 5 つの状態を個別に報告します。files installed（ファイル配置済み）、starts at boot（起動時に開始）、process running（プロセス実行中）、tunnel connected（トンネル接続済み）、login verified（ログイン確認済み）です。Done と表示するのは、Telepy が実際にログインできたときだけです。

このログインを待つのは約 2 分です。待ち時間は時計ではなくループの回数（60 × 2 秒）で数えます。起動後に NTP で時刻が合った瞬間、時計が何年分もタイムスリップするルーターでも、いつまでも待ち続けたり、すぐに諦めたりしません。

### 何を調べるか

スクリプトは何も前提にしません。bash も GNU ツールも python も curl も、完全な OpenSSH も、あるとは考えません。代わりに次のものを調べます。

- **シェル**：BusyBox の ash、bash、dash、素の sh のどれか。スクリプト自体は POSIX sh だけで書かれている（BusyBox ash で検証済み）ので、これは報告するだけです。
- **HTTP ツール**：`curl`、なければ `wget`（`--post-data` に対応しているもの）、それもなければ `uclient-fetch`。
- **SSH クライアント**：本物の OpenSSH を最優先し、なければ [Telepy の内蔵クライアント](#1b-内蔵-ssh-クライアントtelepy-carrier-tunnel)、それもなければ Dropbear の dbclient を使います。OpenWrt では、パッケージで入れた OpenSSH は内蔵クライアントに役目を譲ります（[理由](#4-openwrt-と-dropbear)）。`--client openssh|builtin|dbclient` で指定もできます。
- **SSH サーバー**：SSH ポートで誰が、どのアドレスで待ち受けていて、それが何なのか。
- **ホスト鍵**：見つかる候補をすべて集め、いま待ち受けているサーバーと 1 つずつ照合します。
- **鍵の置き場所**：その SSH サーバーが、そのアカウントのために実際に読むファイル。
- **サービス管理**：procd（OpenWrt の root）、systemd（システムまたは `--user`）、launchd、どれもなければバックグラウンドのループと `@reboot` の crontab。インストール後、サービスが動いていて自動起動も有効かをもう一度確かめます。
- **保存先**：鍵のディレクトリが tmpfs や ramfs 上にあると警告します。再起動で消える場所です（OpenWrt の `/tmp` など）。その場合は `--ssh-dir` を指定してください。
- **パッケージマネージャ**：opkg、apk、apt、dnf、yum、zypper、pacman、brew、pkg。「X がありません」を、そのマシンでそのままコピーできるコマンドで伝えるためだけに使います。スクリプト自身は何もインストールしません。

<details>
<summary>各項目の調べ方と、手っ取り早い方法をとらない理由</summary>

- **シェル**：`sh --help` の 1 行目に BusyBox とあれば ash、なければ bash、dash、sh のどれかです。スクリプトはシェルの種類で分岐しません。
- **HTTP ツール**：標準の OpenWrt には curl がなく、`wget` の実体は uclient-fetch です。`--header` がなく、ステータスコードが見えず、エラー時には本文も残りません。そのためデバイス向けのエンドポイントは `?soft=1` を受け付け（常に 200 を返し、本当のステータスは 1 行目の `STATUS=<コード>`）、登録は Content-Type を見ません。
- **SSH クライアント**：`ssh` と `dbclient` のそれぞれで `-V` を実行します。`OpenSSH_` なら OpenSSH、`Dropbear` なら dbclient です。`command -v ssh` が成功しても何の証明にもなりません。dbclient は最後の選択肢です。独自の鍵形式を使い、ゲートウェイをアカウント共有の `~/.ssh/known_hosts` に固定するためです（[OpenWrt と Dropbear](#4-openwrt-と-dropbear) を参照）。
- **OpenSSH のオプション**：トンネルで使うオプションをすべて付けて、`ssh -G` で一度解析します。未知のオプションは、接続したあとではなくその場でエラーになります。
- **dbclient のオプション**：未知の `-o` を渡されても、dbclient は `Ignoring unknown configuration option` を 1 行出すだけで、そのまま実行して exit 0 になります（2022.82 で確認）。終了コードは当てにできません。そこで `dbclient -o help` に `ExitOnForwardFailure`（Dropbear 2016.73 以降）があること、`-h` に `-K` と `-R` があることを確認します。
- **鍵ツール**：OpenSSH は `ssh-keygen`、内蔵クライアントは `ssh-keygen` が OpenSSH のものならそれ、なければ `telepy-carrier keygen`（ed25519、OpenSSH 形式、パーミッション 0600、隣に `.pub`）、dbclient は `dropbearkey` です。
- **SSH サーバー**：`/proc/net/tcp` で、そのポートを誰がどのアドレスで待ち受けているかを見ます。バナーは `nc -w 3` で読み（`SSH-2.0-dropbear_2022.82`、`OpenSSH_9.6`）、nc がなければ `ssh -v` の `remote software version` の行を使います。LAN インターフェースだけに bind した Dropbear（`option Interface 'lan'`）は 127.0.0.1 では応答しないので、ホスト鍵の確認もトンネルの宛先 `-R 0:<アドレス>:<ポート>` も、その LAN アドレスを使います。
- **ホスト鍵**：鍵ファイルがあっても、いま待ち受けているサーバーの鍵とは限らないので、候補はすべて試します。候補は順に、root の `dropbearkey -y /etc/dropbear/*_host_key`、`/etc/ssh/ssh_host_*_key.pub`、どれも一致しないときだけ `ssh-keyscan`（OpenSSH 9.8 以降は、ログインしない接続が続くとその宛先をしばらく拒否し、スキャンは一度で何回分にもなるためです。`-T` なし。ppoll の問題があるビルドでは `-T` を付けると鍵を 1 つも出力しません。[互換モード](#6-互換モード)を参照）、最後に OpenSSH が loopback 経由で `accept-new` により一度だけ覚える方法です。
- **ホスト鍵の試し方**：どの候補も、`StrictHostKeyChecking=yes` とその鍵だけを入れた known_hosts で一度ハンドシェイクし、`Permission denied` まで進んだもの（または何も求められずにログインできたもの）だけを採用します。
- **ホスト鍵（内蔵クライアント）**：`telepy-carrier tunnel --probe --host-key '<その鍵>'` で確認します。その鍵だけを信頼し、自分の鍵は送らない完全な鍵交換です。ssh-keyscan がなければ、同じプローブがまず loopback 経由で鍵を読み取ります。
- **どれも通らないとき**：メッセージは「応答はあるが鍵を読めない」のか「何も待ち受けていない」のかを区別して伝えます。openssh-server のインストールを勧めることはもうありません。
- **鍵の置き場所**：`~/.ssh` は推測にすぎません。OpenWrt + Dropbear + root は `/etc/dropbear/authorized_keys` を読みます（OpenWrt のパッチ）。`sshd -T` を読める OpenSSH では最初の `AuthorizedKeysFile` を使います（`%h` と `%u` を展開）。それ以外は `~/.ssh/authorized_keys` です。`--authorized-keys` で上書きできます。
- **サービス管理**：root で、`/sbin/procd` が動いていて、`/etc/rc.common` があれば procd です。インストール後の確認は、procd の `running` / `enabled`、`systemctl is-active` / `is-enabled`、`launchctl print`、そして `pgrep` と crontab の内容です。
- **保存先**：`--ssh-dir` があるファイルシステムを `/proc/mounts` で調べます。
- **パッケージマネージャ**：tailscale のインストールスクリプトと同じく、ディストリビューション名ではなく PATH 上にあるもので決めます。ヒントは `opkg install dropbear && /etc/init.d/dropbear start` や `apk add openssh-client openssh-keygen` のような形です。
- **タイムアウト**：`timeout` があればそれを使います。なければ（標準の OpenWrt、macOS）自前の watchdog を使い、コマンドをバックグラウンドで動かしてタイマーで kill します。watchdog 自身の出力は閉じておきます。そうしないと、外側の `$(...)` がいつまでもそれを待ってしまいます。

</details>

<details>
<summary>スクリプトの全オプション</summary>

| オプション | 内容 |
|---|---|
| `--token TOKEN` | Telepy が発行した追加用トークン。`--check` 以外では必須で、1 回限り |
| `--token-file FILE` | トークンをファイルから読みます。読んだらファイルは削除され、トークンがコマンドラインに出ることはありません |
| `--check` | 事前チェックのみ。トークンを使わない |
| `--user NAME` | Telepy がログインするアカウント。既定は sudo を実行したユーザー、なければ現在のユーザー |
| `--ssh-port PORT` | このマシンの SSH サーバーのポート。既定は自動検出、検出できなければ 22 |
| `--ssh-host ADDR` | SSH サーバーが待ち受けるアドレス。既定は自動検出 |
| `--authorized-keys PATH` | この SSH サーバーがそのアカウントの鍵を読むファイル。既定はサーバーに問い合わせて決める |
| `--client openssh\|builtin\|dbclient` | どの SSH クライアントでトンネルを張るか |
| `--service procd\|systemd\|launchd\|loop` | トンネルを動かし続ける方法。既定はマシンにあるもの |
| `--no-service` | `--service loop` と同じ |
| `--name NAME` | トンネル名。英字、数字、`.`、`_`、`-` が使える（数字だけ、IP アドレス、サーバーの一覧にある名前は不可）。既定は Telepy で付けた名前、なければホスト名 |
| `--auto` | 既定：まず SSH ポート、ふさがれていれば Web ポート |
| `--via-ssh` | SSH ポートのみ |
| `--via-web` | Web ポートのみ（SSH を WebSocket に載せる） |
| `--carrier auto\|binary\|python` | Web ポート用のヘルパー。`auto`（既定）はビルド済みの `telepy-carrier`、なければ python3 |
| `--compat-no-server-alive` | 互換モードを強制する（SSH の ServerAlive の代わりに TCP キープアライブ） |
| `--no-compat` | 互換モードへ自動で切り替えない |
| `--ssh-dir DIR` | 鍵、known_hosts、インストール記録、アンインストールスクリプトの置き場所。既定は `~/.ssh` |

</details>

## 1b. 内蔵 SSH クライアント（`telepy-carrier tunnel`）

SSH サーバーはあっても、Telepy と組める SSH クライアントがないデバイスがあります。こうしたデバイスでは、以前は `opkg install openssh-client` が必要でした。

- 標準の OpenWrt には Dropbear の dbclient しかなく、標準のビルドは 2026 年 12 月まで Telepy のゲートウェイと鍵交換を完了できませんでした（[理由](#dropbear-のクライアントと-telepy-のゲートウェイ)）。
- ServerAliveInterval を設定した途端にタイムアウトする ssh のビルドもあります（[互換モード](#6-互換モード)）。
- dbclient は OpenSSH 形式の鍵も読めません。

今はビルド済みの `telepy-carrier` が、リバーストンネルを自分で張れます。Web ポート経由で SSH を運ぶときに使う、あの小さなバイナリです。

- **使われる条件**：本物の OpenSSH クライアントがなく（OpenWrt では、パッケージで入れたものしかない場合も含みます）、Telepy にそのデバイスの CPU 向けの `telepy-carrier` があるときです。スクリプトが Telepy からダウンロードし、sha256 を検証します。`--client builtin` で明示的に指定することもできます。
- **対応プラットフォーム**：x86-64、aarch64、armv7、armv6 の Linux と macOS です。MIPS のルーター（GL-AR750S など）向けはなく、そこでは dbclient がトンネルを張ります（鍵は ed25519 なので、その `dropbearkey` が作れる必要があります）。OpenSSH クライアントが入っていればそちらを使います。

サービスが実行するコマンドは、たとえば次のようになります。

```sh
~/.ssh/telepy-<id>-ws.bin tunnel --identity ~/.ssh/telepy_tunnel_ed25519 --known-hosts ~/.ssh/telepy-<id>.known_hosts \
    --user telepy --server <SSH ホスト>:<ポート> [--ws wss://<ホスト>/ws/gateway/] --no-proxy --forward 0:127.0.0.1:22 --keepalive 30
```

すること：

- トンネル鍵でゲートウェイにログインします。鍵は OpenSSH 形式でパスフレーズなしである必要があり、デバイスに OpenSSH の ssh-keygen がなければ `telepy-carrier keygen` が作ります。
- スクリプトが書き出したファイルで、ゲートウェイのホスト鍵を確認します。中身は Telepy が `GET /api/join/gateway` で申告した鍵です。鍵が違えば接続を拒否し（終了コード 3）、何も登録されません。
- `ssh -R 0:…` と同じく `tcpip-forward` 0 を要求します。Telepy は鍵からトンネルを特定し、番号を自分で割り当てます。Telepy が開く各接続は、このマシンの SSH サーバーにつながります（`--forward 0:<アドレス>:<ポート>`。Dropbear が LAN アドレスだけで待ち受けていればそのアドレス）。
- Telepy への経路は Web ポート用ヘルパーと同じです。SSH ポート、Web ポート（`--via-web`）、またはまず SSH ポートを試し、だめなら Web ポート（`--auto`）。インストール時に `HTTPS_PROXY` が設定されていれば、その HTTP CONNECT プロキシ経由で接続します。
- 通信が 30 秒なければ SSH キープアライブを送り、3 回続けて応答がなければ諦めます。タイマーは ssh のものではなく自前なので、[互換モード](#6-互換モード)の原因である ppoll の問題の影響を受けません。プローブは 1 回だけで、互換モードは一切不要です。
- 接続が切れると 0 以外で終了し、再起動はサービス管理（procd の `respawn`、systemd の `Restart=always`、launchd の `KeepAlive`、またはループ）に任せます。SIGTERM を受けるときれいに終了します。

しないこと：シェルなし、agent や X11 の転送なし、`~/.ssh/config` は読まず、forward は 1 本だけです。パスフレーズ付きの鍵は拒否します。

見分け方：

- デバイス上では `~/.ssh/telepy-<id>-ws.bin` で、ラッパーなしでサービスが直接実行します。
- インストール記録には `CLIENT=builtin (…)`、追加時に報告される情報には `client: builtin (…)` とあり、ページでは「内蔵クライアント」と表示されます。
- デバイスの調査、サービス名の変更、接続方法の切り替え、トンネルの削除のとき、Telepy はこのコマンドラインを `ssh -R` と同じように読み取ります。鍵は `--identity`、forward は `--forward`、サーバーは `--server`（別のサーバーのポートには一切触れません）、known_hosts は `--known-hosts` から読みます。

## 1c. Windows

Windows 10 1809 以降と Windows Server 2019 以降には専用のコマンドがあります。「1 行のコマンド」で動かす場所に **Windows** を選び、コマンドをその PC の PowerShell かコマンド プロンプトに貼り付けます。

```bat
powershell -NoProfile -ExecutionPolicy Bypass -Command "[Net.ServicePointManager]::SecurityProtocol=[Net.ServicePointManager]::SecurityProtocol -bor 3072; & ([scriptblock]::Create((irm -UseBasicParsing '<telepy>/api/join/install.ps1'))) -Token tpj_…"
```

手順は Linux のスクリプトと同じで、Windows 標準の OpenSSH（`C:\Windows\System32\OpenSSH`）を使います。Telepy がトンネル経由で実際にログインできてから完了と言います。Linux のスクリプトと同じく既定は自動です：Windows 用のビルド済み `telepy-carrier`（チェックサム確認済み、ランチャーの隣に `telepy-<id>-ws.exe` として置きます）がまず SSH ポートを試し、ふさがれていれば Web ポートを使います。Web ポートのみのコマンドは Web ポートだけを、SSH ポートのみのコマンドはヘルパーを取得しません。

### 管理者かどうか

Linux の sudo と同じく、ウィンドウで決まります。

- 「管理者として実行」で開いたウィンドウ：トンネルはタスク（`\Telepy\telepy-<id>`）になり、起動時に始まってあなたとして動きます。パスワードは保存しません。
- 通常のウィンドウ：トンネルはサインイン時に始まり（`HKCU\…\Run` キーの値）、サインインしている間動きます。

Windows では管理者の鍵が特別です。Windows の sshd は全管理者の鍵を 1 つのファイル `C:\ProgramData\ssh\administrators_authorized_keys` から読み、このファイルは昇格したウィンドウでしか変更できません。そのため管理者アカウントで通常のウィンドウから実行すると、スクリプトはコマンドを使う前に Windows に許可（UAC）を求め、昇格したウィンドウで続きを行います。拒否すれば何も変わらず、コマンドも未使用のままです。

### OpenSSH Server がないとき

Windows は既定では OpenSSH Server を有効にしていません。Linux と同じく、スクリプトは何が足りないか・なぜか・実行するコマンドを示し、尋ねてから実行します。

- 未インストール：`Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0` と、続く 2 つ。
- インストール済みで動いていない：`Set-Service -Name sshd -StartupType Automatic; Start-Service -Name sshd`。

どちらも管理者が必要なので、通常のウィンドウでは Windows の許可ダイアログが出ます。尋ねる端末がなければ止まり、`-Yes` で確認を省きます。インストールするとポート 22 をネットワークに開くファイアウォール規則が追加されます。Telepy はこの規則を必要としません。`Disable-NetFirewallRule -Name OpenSSH-Server-In-TCP` で無効にできます。

### 先に試す、残るもの、削除

- `-Token …` の代わりに `-Check` を付けると、コマンドを使わずにチェックだけ行います。画面の「コマンドを使わずに先に試す」にあります。
- PC に残るもの：鍵 `~\.ssh\telepy_tunnel_ed25519`、ピン留めしたゲートウェイの鍵 `~\.ssh\telepy_known_hosts`、起動スクリプト `~\.ssh\telepy-<id>.ps1`（ssh.exe を回すループ。`telepy-<id>.log` に直前の実行のエラー）、タスクか Run の値。Telepy のサービス鍵は sshd が読む鍵ファイルに追記されます。
- Telepy でデバイスの後片付け付きでトンネルを削除すると、タスクか Run の値を消し、起動スクリプトとその ssh を止め、ファイルを消します。手動では `powershell -NoProfile -ExecutionPolicy Bypass -File ~\.ssh\telepy-<id>.ps1 -Uninstall`。Linux と同じく、続けて「このトンネルはここで削除された」と Telepy に伝え（トンネルは Telepy に残り、**デバイス側で削除済み**と表示されます）、残る 2 つ、つまりトンネルの鍵と鍵ファイルにある Telepy の行を消すかどうかを尋ねます。`-Keys` は尋ねずに両方を削除し、`-KeepKeys` は両方を残します。別の起動スクリプトや実行中の ssh がその鍵を使っている間は触れません。管理者の鍵は、管理者として開いた PowerShell でしか変更できないファイルにあります。通常のウィンドウで実行した場合は、消すべき行を表示します。
- 同じアカウントで新しいコマンドを実行すると、鍵が同じなので同じトンネルに再追加されます。

## 1d. Docker と Docker Compose

サービスではなくコンテナでトンネルを動かしたいときは、**Docker / Compose** を選び、続けて **Docker** か **Docker Compose** を選びます。スクリプトも 1 行のコマンドも同じで、準備は要りません。鍵を作り、デバイスを登録し、Telepy のログインを許可し、コンテナを起動して、Telepy が実際にログインできるまで待ちます。

```sh
curl -fsSL '<telepy>/api/join/install.sh' | sh -s -- --token tpj_… --auto --service docker
```

Docker が動いているマシンで、Telepy にログインさせたいアカウントとして実行してください。コマンドに `sudo` はありません。アカウントが Docker を直接使えないときに限り、docker のコマンドだけに使います（いまシステムサービスとして動いているトンネルを再参加させる場合は例外です。置き換えられるのは root だけなので、コマンドに `sudo` が付きます）。必要なのは、Linux の Docker か、Mac の Docker Desktop または OrbStack、そしてマシン自身の SSH サーバーです。最後のひとつは飾りではありません。コンテナは道をつなぐだけで、ログインする先はそのマシンです。

- **動くもの**は、Telepy 自身のクライアントが入った 4 MB の BusyBox コンテナです。権限はなく、何も書き込めず、見えるのは 5 つのファイル（トンネルの設定、起動スクリプト、ホスト鍵、クライアント、鍵）だけです。止まれば Docker が起動し直します。マシンの再起動後も、Docker 自身が立ち上がれば戻ってきます。
- **Telepy への行き方**はほかと同じく自動です。まず SSH のポート、塞がれていれば Web のポートを使います。
- **Compose では**、スクリプトが書く `~/.ssh/telepy-docker-compose-<id>.yml` からコンテナが作られます。止め方、起動のしかた、ログの見方はファイルの先頭にあります。

トークンを使う前に、スクリプトはコンテナの中から Telepy とこのマシンの SSH サーバーの両方に届くかを試し、そこで見えたホスト鍵を外から確かめたものと比べます。ファイアウォールがコンテナを 22 番ポートに通さないときや、Docker が実は別のマシンにあるときは、まだ何も変えていないうちに知らせます。

コマンドをもう一度実行するとコンテナが入れ替わります。Docker、Compose、通常のサービスの間もこれで行き来できます。入れ替えは全部か、何もしないかのどちらかです。新しいコンテナが起動できなければ前のものがファイルごと戻り、途中で切れた実行は次の実行がまず片付けます。クライアントを新しくするのも同じ方法です。コンテナについては、経路の切り替え、ヘルパーの更新、**デバイスで代わりに実行**を Telepy 側からは行いません。**トンネルを削除**すれば、ほかのインストールと同じようにコンテナとファイルが消えます。デバイスで `sh ~/.ssh/telepy-<id>.sh uninstall` を実行しても構いません。

使えない環境もあり、その場合は登録の前に理由を示して止まります。ユーザー名前空間（`userns-remap`）を使う Docker、`~/.ssh` のような隠しフォルダーが見えないことのある snap 版の Docker、コンテナにホームフォルダーを読ませない SELinux の設定、RSA のホスト鍵しかない SSH サーバーです。どれも Docker を使わないコマンドなら動きます。

Windows の PC では [Windows](#1c-windows) のコマンドを使ってください。

## 2. デバイスに残るもの

サービスとそのファイルには、ランダムなインストール ID（以下 `<id>`）で名前を付けます。ユーザー名、サーバー名、トンネル名は使いません。こうしておけば、あとで Telepy が何を片付ければよいか正確に分かります。

`~/.ssh`（または `--ssh-dir` で指定した場所）には次のものが置かれます。

- **トンネル鍵**：`telepy_tunnel_ed25519` とその `.pub`（OpenSSH と内蔵クライアント）、または `telepy_tunnel_dropbear` とその `.pub`（dbclient）。
- **`telepy-<id>.known_hosts`**：固定したゲートウェイのホスト鍵。dbclient はこの種のファイルを使えないので別のやり方になります。[dbclient がトンネルを張る場合](#dbclient-がトンネルを張る場合)を参照してください。
- **`telepy-<id>.install`**：設定ファイルです。サービスが読む値（サーバー、ポート、鍵、転送先、キープアライブ、Web のアドレス）がすべてここにあり、インストールの記録（インストールした人、実行アカウントとログインアカウント、シェル、クライアント、SSH サーバー、authorized_keys のパス、サービスの種類とファイル）も含みます。トークンも秘密鍵も含みません。
- **`telepy-<id>.sh`**：ランチャーです。サービスはこれを実行し、`sh telepy-<id>.sh uninstall` でインストールを削除します（[設定は 1 つのファイルに](./device-connections-names.ja.md#設定は-1-つのファイルに)を参照）。
- **内蔵クライアントまたは Web ポート用ヘルパー**：`telepy-<id>-ws.bin`（python3 の場合は `telepy-<id>-ws.py`）。ランチャーが起動し、専用のラッパーはありません。

サービスはデバイスにあるものによって変わります。

- **procd**：`/etc/init.d/telepy-<id>`。終了するたびに 10 秒後に再起動し、決して諦めません（`respawn 3600 10 0`）。出力は `logread` に入り、`HOME` を設定し、実行アカウントが root でなければそのアカウントを指定します。隣の `/lib/upgrade/keep.d/telepy-<id>` には、[ファームウェアの更新](#4-openwrt-と-dropbear)で残すファイルが並びます。
- **systemd**：`telepy-<id>.service`。システムのユニットで、sudo なしなら `--user` のユニットです。
- **launchd**：`com.telepy.tunnel.<id>`。sudo ありなら LaunchDaemon、なしなら LaunchAgent です。
- **どれもない場合**：`~/.ssh/telepy-<id>.sh` のループと、`@reboot` の crontab エントリです。

デバイスにログファイルは残しません。Telepy に届かないデバイスは 10 秒ごとに再試行し、そのたびに 1 行ずつ際限なく書けば、ルーターのストレージはそうやって埋まります。そのためループと launchd のジョブは ssh の出力を捨て、procd と systemd は `logread` とジャーナルに渡します。どちらも自分で容量を抑えます。トンネルに何が起きたか（接続、切断、拒否された接続）は Telepy のログのページにあります。

- **ループのデバイスで ssh 自身のメッセージを見たいとき**：`~/.ssh/telepy-<id>.sh` にある ssh の 1 行を自分で実行して、出力を見てください。参加時にトンネルがつながらなければ、スクリプトが同じことを 1 回行い、結果を表示します。
- **Mac の場合**：`launchctl print system/com.telepy.tunnel.<id>`（LaunchAgent は `gui/<uid>/…`）でジョブの状態と最後の終了コードが分かります。
- **古いスクリプトで参加したデバイス**は、新しいサービスに入れ替わるまで `~/.ssh/telepy-<id>.log`（Mac では `~/Library/Logs/telepy-<id>.log`）に書き続けます。デバイスでトンネルのページの追加し直すコマンド（後述）を実行するか、トンネルのページの「デバイスから Telepy へ」タブで接続方法を切り替えるか入れ直してください。後者ならトンネルは切れません。

さらに、そのアカウントの authorized_keys に 1 行加わります。Telepy のサービス鍵で、追記は 1 回だけです。

## 3. 再実行と削除

### 再実行

- **同じ鍵なら同じトンネル**：Telepy はトンネル鍵でデバイスを識別するので、同じデバイスで新しいコマンドを実行すると、既存のトンネルをそのまま使います。Telepy の以前の命名（`telepy-tunnel-<n>`）で入っていたものは、ついでに片付けます。
- **今回は別の種類のサービスになる場合**：最初は sudo なし、今回は sudo あり（またはその逆、あるいはユニットだったものがループになる）で実行すると、デバイスには別の種類のサービスが入ります。どのサービスもインストール ID で名前が付くので、新しいサービスが起動したあと、同じ ID のほかのサービスは前回の実行が残したものです。その種類のやり方で停止して削除するので、2 つがトンネルを取り合うことはありません。新しいほうを先に起動するので、起動に失敗しても古いほうには触れません。このアカウントで古いほうを削除できない場合（システムのサービスで sudo がない）はスクリプトがそう伝えます。sudo でもう一度実行すれば片付きます。
- **テストログインに失敗したあと**：ページに出た原因を直し、新しいコマンドを作って同じデバイスで実行してください。同じトンネルにつながります。
- **既存のトンネルを追加し直すとき**：「デバイスを追加」ではなく、トンネルのページの「デバイスから Telepy へ」タブにある**このトンネルをデバイスで追加し直す**（または `telepy rejoin <トンネル> --print`、`POST /api/reverse/server/{id}/rejoin`）を使います。このコマンドを作れるのはトンネルの所有者だけです。所有者のデバイス上のサービスを置き換えるからです。ADMIN として共有された人には、同じ場所に説明が出ます。このコマンドはこのトンネルの鍵しか受け付けません。別のマシンや別の鍵では Telepy が拒否し、何も変わりません。トンネルが増えることも、鍵が変わることもありません（その実行で作ったばかりの鍵は削除します）。正しいマシンでは、サービスをその場で置き換えます。トンネルもインストール ID も同じまま、ファイルは現在の形式になり、古いログは削除されます。ページは古いサービスから新しいサービスへの引き継ぎを 4 つのステップでリアルタイムに表示します。実行が拒否されたときは理由が 2 つ目のステップの下に出て、コマンドはそのまま使えます。
- **デバイス自身に CLI があるとき**：`telepy join` は確認したうえで同じスクリプトをそこで実行します。トークンはコマンドラインではなく専用のファイルで渡します。すでにあるトンネルには `telepy rejoin <トンネル> --here` を使います。`telepy join` は追加だけを行い、そのアカウントの鍵がすでにトンネルになっているときは何も変えずに拒否します（`POST /api/reverse/join` の `new_only`）。[デバイスを追加する](cli-commands.ja.md#デバイスを追加する)を見てください。
- **Telepy に実行させる**：トンネルのページで追加し直しコマンドの横にある**デバイスで代わりに実行**、`telepy rejoin <トンネル> --now`（または `POST /api/reverse/server/{id}/rejoin/run`）を使うと、Telepy がトンネル経由でデバイスにログインし、同じ追加し直しをそこで 1 回実行します。貼り付けるものはありません。トンネルがオンラインの Linux と OpenWrt のデバイス、およびトンネルがコンピューターと一緒に始まる Windows PC で使え、使えるのはトンネルの所有者だけです（トークンには `tunnels:join` と `ssh:exec` が必要です）。Telepy はサービスに必要なアカウントでログインします。システムサービス（システムの unit、OpenWrt の init スクリプト、root のループ）なら `root`、ユーザーサービス（systemd --user、ループ）ならそれを実行しているアカウントです。sudo を使う方法はないので、そのアカウントはトンネルのログインアカウントの 1 つである必要があります。スクリプトは置き換える接続から切り離して実行され、トークンはそのアカウントだけが読めるファイルに置かれ、スクリプトが読んだら削除します。Telepy は確認が終わるまで追いかけ、出力の最後の部分を残し、フォルダーを削除します。systemd が管理するマシンでは、SSH 接続と一緒に終わらないよう `systemd-run` に渡して実行します。root 以外のアカウントでは lingering を有効にしておく必要があり（`sudo loginctl enable-linger <アカウント>`）、そうしたマシンで再接続ループが運んでいるトンネルはこの方法では実行できません。デバイスの HTTP ツールが `--post-file` のない wget だけの場合は、トークンがそのコマンドラインに載ってしまうので、何もインストールしません。実行は 1 回だけで、**自分から再試行することはありません**。失敗したとき、または Telepy に結果がわからないときは、`telepy rejoin <トンネル> --print` を実行し、そのコマンドをデバイスに貼ってください。Windows では、Telepy はトンネルを動かしている管理者としてログインし、終わると自分を削除する 1 回限りのタスクがスクリプトを実行します。そもそも実行できないとき（別のシステム、root でログインできない、認識できるサービスが 1 つに定まらない）は何も送らず、理由を返します。
- **デバイス自身のターミナルで実行してください**。Telepy の Web ターミナルでは実行しないでください。置き換えるサービスがその接続を運んでいます。
- **サービスのレベルはそのままにします。** sudo で実行するとトンネルはシステムサービス（システムの unit、LaunchDaemon、init スクリプト）、sudo なしではユーザーサービス（systemd --user、LaunchAgent、ループ）になります。前回の確認でシステムサービスが見つかったときは、トンネルのページは sudo 版のコマンドだけを出します。sudo なしでは、同じ鍵でこのサーバーにつなぐシステムサービスがすでにあると置き換えられません。スクリプトは理由を表示し、何かに触れる前に止まるので、ユーザーレベルのコピーが横にできて取り合うことはありません。sudo で実行すると、このトンネルのユーザーレベルのコピーは削除され、サービスは 1 つだけになります。システムサービスをユーザーレベルに下げるには、先にトンネルのアカウントで `sh ~/.ssh/telepy-<id>.sh uninstall` を実行して削除し（システムのファイルを扱うときは自分で sudo を求めます）、sudo なしで追加し直してください。システムサービスのときトンネルのページは sudo 版を先に出します。OpenWrt ルーターには専用の行（wget、sudo なし）が出ます。ほかの、すでに root のマシンでは sudo なしの方を実行してください。

### ダウンロードや応答が途中で失われたとき

- **ダウンロードの破損**：Telepy はスクリプトの末尾に `# telepy-sha256: <hex>` を付けます。ファイルから実行すると、スクリプトが自分で照合し、欠けがあればダウンロードが壊れていると伝えます。
- **1 行目から壊れている場合**：先頭の欠け（2 行目が `in this machine as a device…` になって届いたことがあります）、Windows の改行、BOM があると、スクリプトが何か言う前に sh が 1 行目で止まります。だから「ダウンロードして検査してから実行」は先に `sh -n` を実行します。`curl | sh` は自分自身を検査できないので、何も止められません。
- **登録の応答が失われた場合**：スクリプトが登録を 2 回送ることはありません。まず `POST /api/join/status` を確認し、すでに登録済みかそれより先まで進んでいれば、`POST /api/join/config` で同じ設定をもう一度取得します（同じチケット、同じトンネル）。そうでなければ、チケットはまだ待機中なので、同じコマンドをもう一度実行するよう伝えます。
- **トークンは URL に入りません**：スクリプトはトークンを `POST` の本文で送ります（`/api/join/register`、`/api/join/status`、`/api/join/config`）。そのため、途中のプロキシ、アクセスログ、デバッグログには残りません。以前の `/api/join/<token>` のアドレスも引き続き使えます。この本文は curl にはシェル組み込みの `printf` から標準入力で渡します。wget や uclient-fetch が `--post-file` に対応していれば、スクリプト専用のフォルダーにあるファイルから送るので、コマンドラインにも出ません。`--post-file` に対応していない古い wget だけは、コマンドラインに載せる必要があります。
- **Telepy を再起動してもコマンドは消えません**：追加用のコマンドは Telepy のデータベースに保存されるので、貼り付け中のコマンドや確認待ちの追加は、更新後もそのまま続きます。追加し直しが新しいサービスを待っている間に Telepy が再起動した場合は、トンネルのその時点の接続で確認します。その接続はまだ以前のサービスかもしれません。コマンドの詳細にそのことが書かれます。
- **既存のトンネルは確認が済んでから変わります**：Telepy がすでに知っている鍵を登録すると、そのトンネルを使い続けます。そのログインアカウント、接続方法、スクリプトが見つけた環境は、Telepy がトンネル経由でログインできてから書き込まれます。このログインで、マシンが秘密鍵を持っていることが確かめられるからです。公開鍵だけでは足りません。新しいトンネルには登録の時点で書き込まれます。別のコマンドが同じトンネルを登録すると、まだ確認が済んでいない以前のコマンドはそこで終わり、あとから古い設定を書き込むことはありません。

`--check` はトークンを使わないので、何度でも試せます。

### 削除する

**デバイス側で**：トンネルを実行しているアカウントで `sh ~/.ssh/telepy-<id>.sh uninstall` を実行します（インストールの最後に正確な行が表示されます。システムサービスの場合は自分で sudo を求めます）。サービスと、インストール時に作ったファイルを止めて削除します。dbclient の場合は、インストール時に known_hosts に追加した行だけを削除し（同じデバイスの別のトンネルがまだ使う行は残します）、ほかには触れません。

インストールを消したあとも残るものが 2 つあります。端末で実行すると 1 つずつ尋ねます（既定は残す）：

- **Telepy のログイン鍵**：authorized_keys の 1 行です。この行がある限り、この Telepy サーバーはこのアカウントにログインできます。インストール時に書き込んだ行は記録してあるので、消えるのはその 1 行だけで、ほかの行は元のままです。
- **トンネル自身の鍵**：残しておけば、参加コマンドをもう一度実行したときに同じトンネルに戻ります。消したあとで参加すると、新しいトンネルになります。

`uninstall --keys` は尋ねずに両方を削除し、`uninstall --keep-keys` は両方を残します。スクリプトから実行して尋ねる端末がないときは、`--keys` を付けない限り両方とも残ります。ほかで使われているものには触れません。同じ鍵を使う別のインストール、その鍵を指しているスクリプトや crontab の行、その鍵で動いているプログラムがあれば残します。Telepy が作っていない鍵（古いインストールで使っていた自分の `id_ed25519` など）は、そもそも尋ねません。行を記録するようになる前のインストールでは、どの行か判断できないため、残したうえでその旨を表示します。

**Telepy には伝わります**：サービスを止めたあと、uninstall はトンネルの鍵で最後にもう一度ログインし、「このトンネルはここで削除された」と伝えます。Telepy はその一言で何かを削除することはありません。トンネルは一覧に残り、ただのオフラインではなく**デバイス側で削除済み**と表示され、オーナーと ADMIN の共有先に通知が届きます。削除するかどうかはオーナーが決めます。あとでデバイスが再び接続すれば（参加コマンドをもう一度実行した場合）、この表示は自動的に消えます。その時点で Telepy に届かない場合や Telepy が古いバージョンの場合は、uninstall がその旨を表示し、トンネルはオフラインとして表示されるだけです。

**Telepy 側で**：トンネルを削除します。デバイスがオンラインなら、「デバイスからトンネルサービスを削除」（既定でオン）がこのインストールを見つけて削除します。procd の init スクリプト（まず無効化してから停止・削除）、インストール記録、dbclient の known_hosts の行も含みます。デバイスの調査では、これらが `initd`、`record`、`known_hosts` として一覧に出ます。

## 4. OpenWrt と Dropbear

標準の OpenWrt はいちばん手ごわい相手で、このスクリプトの形もほとんどはここで決まりました。BusyBox の ash、curl なし、SSH のサーバーもクライアントも Dropbear、procd、再起動で消える `/tmp`。作成ページで **OpenWrt** を選び、ルーターに root でログインして（`ssh root@192.168.1.1`、または実際のアドレス）、次を貼り付けます。

```sh
wget -O- '<telepy>/api/join/install.sh' | sh -s -- --token tpj_… --auto
```

**「ステップごとに設定」はルーターでは使えません**。スクリプトに bash、curl、systemd が必要だからです。最初のステップと接続のステップにその説明があり、1 行のコマンドへ切り替えるボタンが付いています。接続のステップではトンネルがすでに作られていますが、1 行のコマンドは自分で鍵を作ります。そのためボタンは先に確認し、まだ使われていないそのトンネルを削除してから、同じ名前でやり直します。すでにデバイスで鍵を許可するステップを実行していた場合、追加された鍵の行は残ります。もう何も開けない鍵なので、消してかまいません。

それぞれのくせへの対処は次のとおりです。

- **curl も sudo もない**：コマンドは `wget`（OpenWrt では uclient-fetch）を使い、あなたはすでに root です。スクリプト自身も uclient-fetch で動きます。
- **OpenWrt 19.07 の https**：`opkg update && opkg install ca-bundle libustream-openssl` を実行するまで、`wget` は https を開けません。21.02 以降は不要です。
- **SSH クライアント**：標準の OpenWrt の `ssh` は、OpenSSH の名札を付けた Dropbear です。x86-64 と ARM のルーターでは内蔵クライアントがトンネルを張るので、追加パッケージは要りません。すでに入っているものにも触れません。内蔵クライアントのない MIPS のルーターでは、`dropbearkey` が ed25519 の鍵を作れる限り dbclient が張ります。OpenSSH クライアント（`opkg install openssh-client openssh-keygen`、25.12 では `apk add openssh-client openssh-keygen`）が入っていれば、スクリプトはそちらを使います。
- **OpenWrt 25.12 の `ssh-keygen`**：これも Dropbear で、内蔵クライアントの読めない鍵を書き出します。スクリプトはどちらのものかを確かめ、合うツールで鍵を作ります。以前の実行が残したその形式の鍵は `telepy_tunnel_dropbear` に移し（`dropbearconvert` があれば変換し）、変換できなければ新しい鍵を作ります。その鍵のトンネルを残したいときは、コマンドに `--client dbclient` を付けて実行してください。
- **SSH サーバー**：ホスト鍵は root で `dropbearkey -y` を使って読みます。Dropbear が LAN アドレスだけで待ち受けていれば、そのアドレスに接続します。
- **Telepy の鍵**：root の鍵は `/etc/dropbear/authorized_keys` にあり、サービス鍵もそこに追加します。
- **サービス**：procd の init スクリプト `/etc/init.d/telepy-<id>` で、終了するたびに 10 秒後に再起動します。ログは `logread` にあります。
- **ファームウェアの更新**：`sysupgrade` は新しいシステムを書き込み、登録されたファイルだけを戻します。そのため以前は、更新するとトンネルも古いファームウェアと一緒に消えていました。今は追加のときに自分のファイル（鍵、設定、サービス、root の `authorized_keys`）を `/lib/upgrade/keep.d/telepy-<id>` に登録するので、設定を残す更新のあと、ルーターはひとりでに Telepy へ戻ります。知っておくことは 2 つです。設定を残さない更新（`sysupgrade -n`）では、指定どおりすべて消えます。そしてパッケージは、ひとりでには戻りません。そのため、内蔵クライアントが使えるときは、パッケージで入れた OpenSSH にはトンネルを任せません。内蔵クライアントはトンネル自身のファイルで、登録の一覧にも入っています。鍵は変わらないので、同じトンネルのままです。`--client openssh` を指定したとき（追加し直すときも毎回指定します）、CPU 向けの内蔵クライアントがないとき、設定に踏み台や追加の引数を自分で書いていたときは OpenSSH のままで、更新後にパッケージを入れ直すよう追加時に知らせます。すでにそのようなパッケージで動いているトンネルは、一度[追加し直す](#3-再実行と削除)と切り替わります。ルーターにこのファイルがなければ、古い Telepy で追加したものなので、次の更新の前に一度[追加し直して](#3-再実行と削除)ください。
- **保存先**：`--ssh-dir` が tmpfs 上にあると警告します。

### Dropbear のクライアントと Telepy のゲートウェイ

Dropbear のクライアントは、鍵交換のときに「推測」の最初のパケットを送ります（既定の動作で、ビルド時に無効にできます）。推測し、厳密な鍵交換（strict kex）にも対応したビルド（標準の OpenWrt 23.05 の Dropbear 2022.82 にはバックポートされています）は、Telepy のゲートウェイがこのパケットを数え間違えて切断していました。そのため、dbclient しかなく内蔵クライアントもないルーター（実際には MIPS）ではトンネルを張れませんでした。

これはゲートウェイが使っている SSH ライブラリ、russh のバグでした。約 20 行の修正は上流の [Eugeny/russh PR #805](https://github.com/Eugeny/russh/pull/805)（issue [#804](https://github.com/Eugeny/russh/issues/804)）として取り込まれ、russh 0.65.1 でリリースされました。Telepy のゲートウェイは 2026 年 12 月から russh 0.66 を使っており、スクリプトを変えずに dbclient が使えます。

2026-12-21 の実測では、標準の OpenWrt 23.05.5 の dbclient は russh 0.64.1 のゲートウェイでは切断され、0.66.2 では検証済みまで参加できました。GL-AR750S 独自の Dropbear 2022.82 ビルドは厳密な鍵交換を持たないので、どちらでも通りました。

古い Telepy サーバーに対しては、トークンを使う前のゲートウェイ確認で今もスクリプトがこれを検出し、`the gateway closed the connection during the key exchange` で止まって、Telepy を更新するか、OpenSSH クライアントを入れて `--client openssh` で再実行するよう案内します。

<details>
<summary>厳密な鍵交換のバグの詳細</summary>

OpenWrt 23.05 は Terrapin 対策（`kex-strict-c-v00@openssh.com`）を Dropbear 2022.82 にバックポートしました。Dropbear の鍵交換リストは `kexguess2@matt.ucc.asn.au` で始まり、既定のビルドオプションでは `first_kex_packet_follows` の推測パケットを送ります。

russh 0.64.1 は外れた推測パケットを無視したあと、本物の `KEX_ECDH_INIT` をシーケンス番号 2 で受け取り、厳密な鍵交換の違反（`strict kex violated at sequence no. 2, message type: 30`）と判断して切断します。推測パケットを送り（既定の動作で、`DROPBEAR_KEX_FIRST_FOLLOWS` で無効にできます）、厳密な鍵交換も行う Dropbear のビルドはすべて影響を受けていました。新しい 2024.86 も同じです。OpenSSH クライアントは推測しないので、これまで表に出ませんでした。

RFC 4253 §7.1 は推測を認めており、OpenSSH サーバーはずっと Dropbear を受け入れてきました。修正は、推測パケットを無視したあとでシーケンス番号の検査を 1 つずらすものです。この修正を当てたゲートウェイで、Docker 上の標準 OpenWrt の dbclient 2022.82 を試し、接続、検証の順に成功しました。

</details>

### dbclient がトンネルを張る場合

次の点は、dbclient がトンネルを張るとき（ほかに良い選択肢がないとき、または `--client dbclient` で指定したとき）に関係します。

- **バージョン**：dbclient には `ExitOnForwardFailure`（Dropbear 2016.73 以降）と、`-K` および `-R` オプションが必要です。
- **キープアライブ**：dbclient は自前の `-K 30` を使い、3 回応答がなければ切断します。ppoll の問題の影響は受けず、互換モードになることもありません。
- **独自の鍵形式**：dbclient 2022.82 は OpenSSH 形式の秘密鍵を読めない（`Exited: String too long`、実測）ため、2 つのクライアントの鍵ファイルは別々です。`dropbearconvert` があれば鍵を変換し、同じトンネルを使い続けます。なければ新しい鍵は Telepy から見て新しいデバイスになり、スクリプトがそう伝えます。標準の OpenWrt には `dropbearconvert` がありません。
- **known_hosts**：dbclient には `UserKnownHostsFile` も `HostKeyAlias` もないので、ゲートウェイのホスト鍵は実行アカウントの `~/.ssh/known_hosts` に `<gateway host> <type> <key>` の形で書き込みます。鍵の後ろにコメントは付けられません。dbclient は行の残りを鍵としてデコードするため、コメントがあると一致しなくなります（実測）。
- **その行だけ**：追加した行はインストール記録の `KNOWN_HOSTS_LINE=` に残り、アンインストールスクリプトもトンネルの削除も、その行だけを消します。同じデバイスの別のトンネルがまだ使う行は残り、そのトンネルを消すときに一緒に消えます。
- **Ed25519**：スクリプトは `dropbearkey -t ed25519` でトンネルの鍵を作ります。ed25519 なしでビルドされた Dropbear（容量の小さいフラッシュ向けイメージで無効にされることがあります）では作れず、スクリプトは鍵の段階で、トークンを使う前に止まります。
- **ホスト名の衝突**：dbclient はポートではなくホスト名だけで比較します。同じホスト名に同じ種類の別の鍵がすでにある場合、スクリプトは止まって説明します。
- **パスを固定**：サービスには `/usr/bin/dbclient` そのものを書きます。標準の OpenWrt では `ssh` は dropbear を指していますが、あとから `opkg install openssh-client` すると OpenSSH に置き換わります。サービスが `ssh` を呼んでいたら、dbclient 用の引数で OpenSSH を動かすことになります（`-K 30 -I 0` が別のオプションと解釈され、`0.0.0.30` に接続しようとします）。
- **Web ポート**：dbclient は同じヘルパーのラッパーを `-J` で経由します。

## 5. SSH ポートがふさがれたネットワーク

Web のポートしか外に出られないネットワークもあれば、Web の名前が Web の通信しか通さないプロキシの後ろにある場合もあります。そんなときは、トンネルを WebSocket に載せて Telepy の Web ポートを通せます。中の SSH 接続、鍵、ホスト鍵の検証は変わりません。

- **自動**（`--auto`、どこでも既定で、Web から選べる唯一の方法）：まず SSH ポート、ふさがれていれば Web ポート。接続のたびに判断し直します。
- **片方のポートのみ**（`--via-ssh` / `--via-web`、スクリプトを手で実行する場合）：常にそのポートを使います。すべてのデバイスが自動になる前にインストールされたデバイスは、まだこの設定のことがあります。トンネルのページの「デバイスから Telepy へ」タブに「自動に切り替える」が出ます。

どちらの場合も、デバイスには小さなヘルパーが必要です。

- **ビルド済みの `telepy-carrier`**：デバイスの CPU 向けのものを Telepy からダウンロードし、sha256 を検証します。内蔵クライアントを使う場合は、クライアント自身がヘルパーを兼ねます。
- **python3**：その CPU 向けのビルド済みヘルパーがない場合に使います。
- **どちらもない場合**：「自動」ならトンネルは SSH ポートだけを使い、スクリプトがその旨を伝えます。「Web ポートのみ」ではエラーになります。

ヘルパーを自分で選ぶには `--carrier auto|binary|python` を使います。

デバイスが外に出るのに HTTP プロキシが必要なら、コマンドを実行するときに `HTTPS_PROXY`（または `https_proxy`）を設定してください。サービスには自分の環境変数がないので、スクリプトがプロキシをサービスのコマンドに書き込みます。

Web ポートでは、ヘルパーは一般的なデスクトップ版 Chrome の User-Agent を名乗ります。このヘッダーだけを見るプロキシやファイアウォールは、普通の閲覧と同じように通します。特定の文字列しか通さないプロキシなら、管理者が**サイト設定 → デバイスとネットワーク**の「デバイスのキャリアの User-Agent」に入力してください。その後に参加した、または接続方法を切り替えたデバイスがそれを使います。ただし変わるのは User-Agent だけで、TLS のハンドシェイクはヘルパー自身のままです。Cloudflare のボット検出のようにフィンガープリントを見るサービスには、Chrome でないことが分かります。その場合に必要なのは `/ws/gateway/` を通すルールで、変装の腕を上げることではありません。

これが必要かどうかは、登録前のゲートウェイ確認で分かります。テスト用のハンドシェイクが 2 回ともタイムアウトするか接続できなければ、ゲートウェイのポートへの外向き TCP がふさがれています。許可するか、`--auto` か `--via-web` を使ってください。Telepy 側で Web ポートがどう扱われるかは[デバイスの接続](device-connections-gateway.ja.md#web-ポートwebsocket)で説明しています。

## 6. 互換モード

登録（トークンを消費します）の前に、スクリプトは公開の `GET /api/join/gateway` で Telepy からゲートウェイのアドレス、ポート、アカウント、ホスト鍵を受け取り、鍵を固定してから 2 回接続します。

1. `-o ServerAliveInterval=30 -o ServerAliveCountMax=3` を付けて。
2. 付けずに。

同じゲートウェイ、同じオプションで、違いは ServerAlive だけです。どちらも鍵は送らず（`PubkeyAuthentication=no`）、完全な鍵交換が `Permission denied` で終われば成功とみなします。ゲートウェイにはイベントが残りません。

| 1 回目 | 2 回目 | スクリプトの動き |
|---|---|---|
| ok | — | 通常どおり SSH キープアライブを使う（`keepalive=ssh`） |
| タイムアウト | ok | 自前のキープアライブを持つクライアントが引き継げればそれに任せ、なければ互換モードに切り替える |
| タイムアウトまたは到達不能 | タイムアウトまたは到達不能 | 中止。ゲートウェイへの外向き TCP がふさがれている。`--auto` か `--via-web` を使う。互換モードは適用しない |
| ホスト鍵の不一致 | — | 中止。ゲートウェイのホスト鍵が Telepy の申告したものと違う |

2 行目は実在するバグ、OpenWrt #12574 です。一部のビルドでは fortify-headers の `ppoll` が 64 ビットの `time_t` を 32 ビットとして読むため、GL-AR750S のようなビッグエンディアンの ath79 ルーターでは 30 秒が 30 ナノ秒になります。まばたきする暇もなく、鍵交換どころではありません。タイムアウトを設定した瞬間に ssh がタイムアウトします。

そこでスクリプトは先に、キープアライブを自前のタイマーで持ち、このバグに触れないクライアントを探します。Telepy にその CPU 向けの内蔵クライアントがあればそれを、なければ dbclient を使います。同じゲートウェイ確認を通り、しかもデバイスが同じデバイスのままであることが条件です。

- dbclient は OpenSSH 形式の鍵を読めません。すでにその鍵を持つデバイスは、`dropbearconvert`（`opkg install dropbearconvert`）があるときだけ鍵を保てます。ないときは、Telepy が別のデバイスと見なす新しい鍵を作る代わりに互換モードのままにし、入れるべきパッケージを伝えます。
- dbclient はゲートウェイをアカウント自身の `~/.ssh/known_hosts` に固定します。そこに同じ名前の別の鍵があるときも互換モードのままです。
- 内蔵クライアントは、デバイスの OpenSSH 形式の ed25519 鍵を使います。もともと Dropbear 形式の鍵で知られているデバイスは、形式を変えずに dbclient に任せます。
- 2 つの鍵ファイルが別々の鍵を持っているとき、または鍵を読めないときは、Telepy がどちらの鍵でデバイスを識別しているか分からないため、OpenSSH の互換モードのままです。
- 切り替えるのは `--client` を指定していないときだけです。`--client openssh` なら OpenSSH のまま互換モードになります。

OpenSSH クライアントを入れ、このバグを代役で再現した標準の OpenWrt 23.05.5 で実測しました。パケットが黙って通らなくなった接続に dbclient は 93 秒で気づき、接続が戻ってから 21 秒で張り直しました。

互換モードは SSH キープアライブを無効にします（`ServerAliveInterval=0 -o TCPKeepAlive=yes`）。追加時の情報には `facts.compat = ["no_server_alive"]` と記録され、ページとトンネルのイベントにも表示されます（「互換モード：このデバイスでは SSH キープアライブが無効です」）。

- `--no-compat`：互換モードへの自動切り替えを禁止します。ほかのクライアントが引き継げないときは、スクリプトが止まって説明します。
- `--compat-no-server-alive`：互換モードを強制します。

代償は次のとおりで、デバイス上に表示され、情報とインストール記録にも残ります。

- **SSH のハートビートがない**：切断に気づけるのは TCP キープアライブだけで、カーネルの既定値は 2 時間であることが多いです。
- **プロセスが動いていても安心できない**：procd も systemd も ssh が終了したときにしか再起動しないので、プロセスがあってもトンネルが使えるとは限りません。
- **回避策であって修正ではない**：下にあるパッケージのバグはそのままです。

dbclient（自前の `-K 30`）と内蔵クライアント（プローブ 1 回、自前のタイマー）は互換モードを必要としません。

## 7. 追加後に使える機能

小さな Dropbear / BusyBox デバイスでも、Telepy の機能のほとんどはそのまま使えます。

| 機能 | Dropbear / BusyBox デバイスでは |
|---|---|
| ターミナル | 使えます（PTY シェル、ash） |
| ファイルマネージャー / SFTP | sftp-server がない場合（OpenWrt では `opkg install openssh-sftp-server`）、ファイルマネージャーは exec に切り替えます。SFTP REST API には sftp が必要です |
| デバイスの鍵リスト（共有相手の鍵のインストール） | sftp サブシステムがなければ exec で書き込みます（`cat`、一時ファイル、`mv -f`）。OpenWrt + Dropbear の root は `/etc/dropbear/authorized_keys` に書き込み、追加スクリプトと同じファイルです |
| デバイス情報、LAN スキャン | スクリプトは POSIX / BusyBox 互換です。`ip` に `-o` がなければ `ifconfig` を使い、`getent` がなければ名前解決はしません |
| サービス名の変更、接続方法の切り替え | procd で使えます（`/etc/init.d/telepy-<id>`、ワンコマンド追加と同じ形）。調査と削除にも対応しています |
| リモートデスクトップ / ブラウザー | デバイスの sshd の direct-tcpip を通ります。Dropbear は既定で許可しています |
| Windows ネイティブ | 1 行のコマンド（PowerShell。自動、Web ポート、SSH ポート）か「ステップごとに設定」 |

Telepy が代わりに回避している Dropbear の制限がもう 1 つあります。9000 バイトを超える exec コマンドを受け付けないことです。

Telepy の調査・削除スクリプトは約 25 KB あるので、長いスクリプトは最大 6000 文字ずつに分けてデバイスの一時ファイルに書き込み（`umask 077`）、`sh` で実行してから削除します。短いスクリプトは従来どおり 1 回の `sh -c` です。exec での鍵リストの書き込みも同じように分割します。

以前は Dropbear がチャネルをそのまま閉じ、Telepy には `the script stopped early (exit None)` としか見えませんでした。

## 8. うまくいかないとき

スクリプトが止まるときは、次に何をすべきかをメッセージで伝えます。中途半端に入ったサービスと謎だけを残していくより、止まって説明するほうを選ぶ性格です。よくあるものを、スクリプトが表示するとおりに引用し、起きるタイミングごとにまとめました。

### トークンを使う前

まだ何も登録されていないので、原因を直して同じコマンドをもう一度実行してください。

- `nothing was installed: there is no terminal here to ask on` または `nothing was installed (you answered no)`：SSH サーバーがありません（[SSH サーバーがないとき](#ssh-サーバーがないとき)）。表示されたコマンドを自分で実行するか、端末で追加コマンドをもう一度実行するか、`--yes`（Windows では `-Yes`）を付けてください。
- Windows：`the permission prompt was declined` または `Windows cannot ask for permission in this session`：「管理者として実行」で開いた PowerShell でコマンドを実行してください（[管理者かどうか](#管理者かどうか)）。
- `cannot reach <Telepy のアドレス>`：デバイスから Telepy の Web アドレスに届きません。wget や uclient-fetch で https を使うには CA 証明書も必要です（このマシンで入れるべきパッケージがメッセージに出ます）。時計がずれていても TLS は失敗します。
- `no SSH server answers on <アドレス>:<ポート>`：そこでは何も待ち受けていません。SSH サーバーを起動するか（このマシン用のインストールコマンドがメッセージに出ます）、`--ssh-port` / `--ssh-host` で正しいサーバーを指定してください。Mac では「システム設定 > 一般 > 共有」で「リモートログイン」をオンにします。
- `this machine's SSH server refuses new connections for a moment`：OpenSSH 9.8 以降は、ログインせずに終わる接続が同じアドレスから何度も続くと、しばらく応答しなくなります。スクリプトは応答が戻るまで待ち、そのまま続けます。90 秒待っても `still refuses` と出るときは、このマシンの別の何かが SSH サーバーへ接続し続けています。それを止めるか、時間をおいてもう一度実行してください。この時点では何も登録されていません。
- `the SSH server on … answers, but its host key could not be read`：root で実行するか、openssh-client を入れてください（ssh-keyscan のため）。root でない OpenWrt でよく起きます。
- `none of the host keys found … matched the server`：そのポートで別の SSH サーバーが待ち受けているかもしれません。`--ssh-port` / `--ssh-host` で正しいサーバーを指定してください。
- `no SSH client: no OpenSSH, no built-in client … and no dbclient`：OpenSSH クライアントを入れるか（入れ方はメッセージに出ます）、Telepy の管理者に `telepy-carrier` を用意してもらってください（`telepy-server fetch-carriers`）。
- `cannot connect to <ゲートウェイ>` または `cannot complete an SSH handshake with <ゲートウェイ>`：ゲートウェイのポートへの外向き TCP がふさがれています。許可するか、`--auto` / `--via-web` を使ってください（[SSH ポートがふさがれたネットワーク](#5-ssh-ポートがふさがれたネットワーク)）。
- `the gateway's host key does not match what Telepy announced`：ゲートウェイのアドレスで応答したのが、Telepy の説明したゲートウェイではないため、スクリプトは止まります。
- `the handshake times out as soon as ServerAliveInterval is set`：ppoll の問題があるビルドで `--no-compat` を付けて実行しました。外して再実行するか、`--compat-no-server-alive` を付けてください（[互換モード](#6-互換モード)）。
- `the gateway closed the connection during the key exchange`：おそらく Telepy サーバーが、Dropbear のクライアントを通す修正より古いバージョンです。Telepy を更新するか、OpenSSH クライアントを入れて `--client openssh` で再実行してください（[Dropbear のクライアントと Telepy のゲートウェイ](#dropbear-のクライアントと-telepy-のゲートウェイ)）。
- `… has Windows line endings (CRLF)`、`… starts with a UTF-8 byte-order mark`、`… is damaged or incomplete (checksum mismatch)`：エディターで保存し直すのではなく、`curl -o` か `wget -O` でスクリプトをダウンロードし直してください。
- `<known_hosts ファイル> already has a different … key for <gateway host>`（dbclient のみ）：その行が古ければ削除するか、OpenSSH を入れて `--client openssh` で再実行してください。

### 登録時

- `This join command is invalid or has expired.` または `This join command was already used.`：コマンドは 1 回限りで、30 分で失効します。Telepy で新しく作成してください。
- `This machine is already managed by another Telepy account`：このマシンの SSH ホスト鍵は、別のアカウントのトンネルに固定されています。そのアカウントにデバイスを共有してもらってください。このマシンが複製したものなら、ホスト鍵を作り直して（`ssh-keygen -A`）もう一度試してください。
- `this machine is already your tunnel '<名前>'`：警告だけです。同じマシンへの 2 本のトンネルは動きますが、アカウントと鍵は別々に管理されます。たいていは、既存のトンネルにこのアカウントを追加するほうがすっきりします。

### 登録後

- `the tunnel did not come up within 120 seconds`：サービスは 10 秒ごとに再試行を続け、デバイスが接続すれば Telepy に表示されます。ループまたは launchd の場合、スクリプトはトンネルのコマンドを自分でもう一度実行し、その出力を表示します。それ以外はスクリプトが表示した `Logs:` の行（`logread -e telepy-<id>` または `journalctl -u telepy-<id> -f`）でログを確認してください。あわせて、ゲートウェイのポートへの外向き TCP が許可されているか確かめてください。
- `login verified` が `NO: …`（ページでは、トンネルは接続したがテストログインに失敗）：表示された原因を直し、同じデバイスで新しいコマンドを実行してください。同じトンネルを使います。
- `the tunnel is up, but Telepy has not finished checking the login`：スクリプトが表示したリンクから、Telepy でそのデバイスを確認してください。
- `the tunnel stops when <ユーザー> logs out`：sudo なしで入れたユーザーサービスです。`sudo loginctl enable-linger <ユーザー>` を実行するか、sudo を付けて再実行してください。Mac で sudo なしの場合も、LaunchAgent はログイン中しか動きません。
- `started in the background, but it will NOT come back after a reboot`：サービス管理がなく、crontab にも失敗しました。再起動後に自分で起動し直すか、crontab を直してから再実行してください。
- `<ディレクトリ> is on tmpfs: everything written there is lost at reboot`：再起動後も残るディレクトリを `--ssh-dir` で指定してください。

## 9. 既知の制限

- **Windows**：今のところローカル アカウントのみです。ドメインや Entra のアカウントは説明を出して止まります（「ステップごとに設定」を使ってください）。通常のウィンドウで SSH 経由で実行した追加では、トンネルはその SSH ログインが終わるまでしか続かず、PC にサインインしたときに再び始まります。起動時のタスクは、起動してトンネルを張るところまで検証済みで、実際の再起動後はまだです。デバイス上のインストール表示は Windows でもトンネルを動かしているものを一覧しますが、そこで名前の変更や整理はしません。接続方法の切り替えは起動時に始まるタスクに限られます（サインイン時に始まるインストールは対象外）。デバイス上のヘルパー（`telepy-<id>-ws.exe`）は、ほかのシステムと同じように更新されます。
- **dbclient の known_hosts**：ホスト名だけで比較するため、1 つのホスト名に同じ種類の鍵を 2 つ持てません。`UserKnownHostsFile` も `HostKeyAlias` もありません。`dropbearconvert` がない場合（標準の OpenWrt にはありません）、クライアントを切り替えるときに鍵を変換できません。
- **互換モード**：回避策であって修正ではありません。SSH のハートビートが無効なので、切断の検知が遅れます。
- **root でない OpenWrt**：`/etc/dropbear/*_host_key` を読めず、`/etc/ssh/*.pub` も ssh-keyscan もなければ、ホスト鍵の取得元がありません。スクリプトは止まって説明します。
- **`/etc/rc.local`**：そこに手書きされたトンネルの行は、自動では名前変更も切り替えもされません。
- **Web ポート用ヘルパーがない場合**：ARM ルーター（aarch64、armv7、armv6）にはビルド済みの `telepy-carrier` があります。それ以外の CPU（MIPS）で python3 もないルーターにはヘルパーがないため、トンネルのページの「デバイスから Telepy へ」タブで「自動」を選ぶと SSH ポートだけを使う新しいサービスを入れ、その旨を表示します（`no_carrier`）。
- **複数のアドレス**：スクリプトは SSH サーバーの bind アドレスをトンネルの宛先にします。loopback 以外の複数のアドレスに bind している場合は、最初のものを使います。

## 10. テストした環境

実プラットフォームでの結果です（2026-10-30 時点、内蔵クライアントは 2026-11-01）。

- **標準の OpenWrt 23.05.5**（x86-64、Docker 上）：追加パッケージなしで内蔵クライアントを使って追加・検証に成功し、OpenSSH クライアントを入れた状態でも試しました。コンテナを再起動すると、procd がトンネルを自動で復帰させました。
- **GL.iNet GL-AR750S**（OpenWrt 22.03.4、MIPS、OpenSSH クライアント、Dropbear サーバー）：`--check` が通り、ppoll の問題を実機で再現しました。互換モードで最後まで追加して検証に成功し、その後きれいにアンインストールできました。
- **GL.iNet GL-MT3000**（aarch64、OpenSSH クライアント、Dropbear 2024.86）：`--check` が通り、キープアライブは通常どおりでした。事前チェックのみで、追加はしていません。
- **Alpine 3.20**（ash、Dropbear サーバー、OpenSSH クライアント、procd なし）：バックグラウンドのループと crond の `@reboot` として追加し、検証に成功しました。アンインストールでプロセスと crontab の行が消えました。
- **Windows Server 2025**（GitHub の windows-2025 ランナー、Windows PowerShell 5.1、OpenSSH for Windows 9.5）、2026-12-21：標準アカウントが SSH 経由で追加（Run の値。隣の別のスタートアップ項目は残る）。OpenSSH Server を停止・無効にした状態で、管理者の追加は端末なしで止まり、`n` で止まり、`y` でサーバーを起動して起動時のタスクと `administrators_authorized_keys` で追加。最初の 2 回のあともコマンドは未使用のまま。トンネルを削除するとタスク、起動スクリプト、その ssh と `telepy-carrier` が消えました。Web ポートのみの追加は SSH ポートに触れずに `telepy-carrier` 経由で接続しました。
- **SSH サーバーのない Debian 13**（Docker）、2026-12-21：配信されたスクリプトは端末なしでも `n` でも止まり、何もインストールせずコマンドも未使用のまま。`y` では OpenSSH をインストールして起動し、追加は検証まで通りました。
- **dbclient だけの標準 OpenWrt 23.05.5**（Docker）、2026-12-21：`--client dbclient` での参加が、russh 0.66.2 のゲートウェイで検証済みまで進みました（SSH ポートが先で、Web ポートのヘルパーが二つ目の道）。同じ dbclient は、russh 0.64.1 のゲートウェイでは鍵交換の途中で切断されました。
- **標準の OpenWrt 23.05.5 と 25.12.0 での 1 行のコマンド**（x86-64、Docker）、2026-12-22：事前に何も入れず、そのまま貼り付けて、どちらも追加と検証に成功しました。25.12.0 では、Dropbear の `ssh-keygen` で失敗していた前回の追加も、もう一度実行すると直りました。
- **本物のファームウェア更新**（エミュレーター上の標準 x86-64 ルーター丸ごと）、2026-12-22：1 台は 23.05.5 から 24.10.4、さらに 25.12.7 へ、もう 1 台は 24.10.4 から 25.12.7 へ、設定を残して `sysupgrade` で更新しました。どちらも毎回 1 分ほどで、何もしなくてもトンネルが戻りました。
- **OpenSSH クライアントをパッケージで入れた状態でのファームウェア更新**（同じくエミュレーター上のルーター、23.05.5 から 24.10.4）、2026-12-23：パッケージの ssh で動いていたトンネルは、更新後に戻りませんでした。先に一度追加し直して、同じ鍵のまま内蔵クライアントに切り替えておくと、更新後約 1 分で自動で復帰しました。

さらに Telepy の自動テストでは、CI のたびに、サーバーが配信するスクリプトを本物の `/bin/sh` で本物のゲートウェイに対して実行しています。

<details>
<summary>テストの詳しい記録と Docker での手順</summary>

**自動テスト（CI のたび）**

- バックエンドのユニットテストで、情報の許可リスト、soft レスポンス、チェックサム、exec での書き込みコマンドを確認しています。
- API のテストで、soft レスポンス、`/api/join/gateway`、`/config` による復旧、フォームの content type、情報がチケット・イベント・デバイスのインストール情報に入ることを確認しています。
- スクリプトのテストでは、サーバーが返すスクリプト（チェックサム込み）を本物の `/bin/sh` で実行し、テスト用 lab の本物のゲートウェイと本物の HTTP リスナーに対して動かします。デバイスの sshd 役は lab のマシンです。
- このテストでは、壊れたファイルや CRLF、`--check` がトークンを使わずファイルも書かないこと、ポート違いのメッセージ、検証までの実際の追加、記録の内容、アンインストール後にトンネルが切れることを確認しています。macOS の `/bin/sh` と OpenSSH 10.3 ですべて通っています。

**標準の OpenWrt 23.05.5 rootfs**（x86-64 を OrbStack 上でエミュレート。ash、BusyBox 1.36、Dropbear 2022.82 のサーバーと dbclient、uclient-fetch、procd を `/sbin/init` として起動、`--privileged`）：

- `--check` が通りました。ホスト鍵は 2 つとも `dropbearkey -y` から取得し、厳密なハンドシェイクで検証済み。ゲートウェイの 2 つのホスト鍵も固定しました。
- 実際の追加は接続から検証まで成功しました（root、`/etc/dropbear/authorized_keys` 経由）。dbclient には修正を当てたゲートウェイを使っています。コンテナ再起動後、procd がトンネルを自動で復帰させました。
- サーバーを再起動すると、dbclient が `-K 30` によって約 1 分で切断を検知し、procd が 10 秒後に再接続しました。
- デバイスの鍵リストは exec の代替経路を通り（`installed`、`verified`）、パネルには `/etc/dropbear/authorized_keys` が表示されました。
- 調査で procd のサービス、プロセス、鍵、記録が見つかりました。アンインストール後は init.d と rc.d のエントリ、プロセスが消え、鍵は残り、ゲートウェイの forward は解放されました。

**同じ rootfs に `opkg install openssh-client openssh-keygen` を追加**（Dropbear サーバー、OpenSSH 9.8 クライアント、ssh-keyscan なし）：`--check` が通り、ホスト鍵は同じく `dropbearkey -y` から取得、キープアライブには OpenSSH の ServerAlive を使いました。

**内蔵クライアント（2026-11-01）**：`openssh-client` のない標準 rootfs（ssh・ssh-keygen・ssh-keyscan なし、dbclient のみ）で、`x86_64-unknown-linux-musl` 向けの `telepy-carrier` を `CARRIER_DIR` に置き、`/api/join/carrier/<target>` がそのまま配信する構成です。

- `--check` は内蔵クライアントを選びました。`dropbearkey -y` の ed25519 ホスト鍵を `tunnel --probe` で検証し、ゲートウェイのプローブは SSH ポートで成功、互換モードなしです。
- 実際の追加では `telepy-carrier keygen` で鍵を作り、procd サービス `telepy-<id>` が `telepy-<id>-ws.bin tunnel …` を実行して、接続から検証まで成功しました（RSS 約 7 MB）。コンテナ再起動後も procd が復帰させました。
- 自動への切り替えは、先に新しいほうをつないでから古いほうを外す形で、`--server` と `--ws` の両方を持つ新しいインストール ID のサービスに移りました。
- サービスとサービス鍵ごとトンネルを削除すると、`/etc/init.d` と `/root/.ssh` に Telepy のファイルは残らず、プロセスもありませんでした。

**Alpine 3.20**（ash、Dropbear 2024.85 サーバー、OpenSSH 9.7 クライアント、procd なし）：`--check` が通り、keyscan と dropbearkey の両方の取得元を検証しました。バックグラウンドのループと crond の `@reboot` として実際に追加して検証に成功し、アンインストールでプロセスと crontab の行が消えました。

**実機（2026-10-30、本番サーバーから `telepy exec` で実行、開発用サーバーは同じ LAN 内）**：

- **GL-AR750S**（OpenWrt 22.03.4、mips、BusyBox 1.35、OpenSSH 8.9p1 クライアント、Dropbear 2022.82 サーバー、curl）：
  - `--check` が通りました。`dropbearkey -y` 由来の 2 つのホスト鍵は正しく、`/etc/ssh/*.pub` の 2 つは「いま待ち受けているサーバーではない」と正しく判定されて無視されました。
  - ゲートウェイのプローブは ServerAlive ありでタイムアウトし、なしでは成功したため、スクリプトが自動で互換モードに切り替えました。
  - 実際の追加で procd サービス `telepy-caqgap9k` が入り、接続から検証まで成功しました（root、互換モード）。
  - アンインストール後は本番の `telepy-47xzwr2e` だけが残って動き続けました。開発用サーバーの forward は解放され、鍵と authorized_keys の行は設計どおり残りました（開発用の行は手で削除）。
  - Dropbear とネットワークの設定には一切触れていません。
- **GL-MT3000**（GL 21.02-SNAPSHOT、aarch64、BusyBox 1.33、OpenSSH 8.4p1、Dropbear 2024.86）：`--check` が通り、キープアライブは SSH のまま（ServerAlive のハンドシェイクは正常）、ホスト鍵は `dropbearkey -y` から取得（ecdsa を含む）。事前チェックのみです。
- 2 台とも BusyBox の `nc` に `-w` がなく（使い方を表示するだけ）、バナーは `ssh -v` から取りました。スクリプトは今では、`-w` が失敗すると watchdog の下で `nc` をもう一度実行します。

**Docker での手順**。ホストで Telepy サーバーを直接動かしている前提です（API は 18872、ゲートウェイは 24872、`SERVER_DOMAIN=host.docker.internal`）。

```sh
docker run -d --platform linux/amd64 --privileged --cgroupns=host --name telepy-wrt openwrt/rootfs:x86-64-23.05.5 /sbin/init
docker exec telepy-wrt sh -c 'wget -O /root/j.sh http://host.docker.internal:18872/api/join/install.sh && sh /root/j.sh --check'
docker exec telepy-wrt sh /root/j.sh --token tpj_…        # 標準：内蔵クライアント（CARRIER_DIR に telepy-carrier）+ procd
docker exec telepy-wrt sh -c 'opkg update && opkg install openssh-client openssh-keygen' && docker exec telepy-wrt sh /root/j.sh --check
```

</details>
