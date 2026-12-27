# Telepy サーバーのインストール

<p align="center"><a href="./install.md">English</a> | <a href="./install.zh-TW.md">繁體中文</a> | <b>日本語</b></p>

Docker が入ったマシンなら、コマンド 1 行で Telepy が動き出し、管理者アカウントもできあがります。同じコマンドに `--upgrade` を付けてもう一度実行すれば、新しいリリースに上がります。このページでは、インストーラーが何を尋ね、何をするのか、HTTPS をどう前に置くのか、途中で止まったときにどうするのかを説明します。

ソースからビルドしたい場合は、[プロジェクトの README](../README.ja.md#クイックスタート) にその手順もあります。

## コマンド 1 行

Linux サーバー（amd64 か arm64）か Mac に、Docker と Compose プラグイン（2.20 以降）が必要です。Mac なら Docker Desktop でも OrbStack でも動きます。

```bash
curl -fsSL https://github.com/NatLee/telepy/releases/latest/download/install.sh | sh -s -- --domain telepy.example.com
```

`--domain` は、デバイスとブラウザーがこのサーバーにたどり着くための名前（または IPv4 アドレス）です。各デバイスの SSH 設定にも、各デバイスが覚えるホスト鍵にも結び付くので、変わらないものを選んでください。このマシンを指す DNS 名がいちばんです。省略するとターミナルで尋ねられ、ターミナルがなければ追加するよう言って止まります。`--domain localhost` はこのマシンだけで試すためのものです。よそのデバイスにとっての「localhost」は、そのデバイス自身ですから。

インストーラーは今のユーザーのまま動きます。そのユーザーが Docker を使えなければ、そう伝えて止まります。`sudo` で実行するか、`docker` グループに入ってください。

<details>
<summary>すべてのオプション</summary>

| オプション | 内容 | 既定値 |
| --- | --- | --- |
| `--domain <名前>` | このサーバーの名前か IPv4 アドレス | 実行時に尋ねる |
| `--ssh-domain <名前>` | デバイスの SSH 用の別名。Web の名前が CDN や Web 専用のプロキシを通るときに使う | `--domain` と同じ |
| `--public-url <URL>` | 利用者が開くアドレス。例: `https://telepy.example.com`（あなたの HTTPS プロキシ） | なし |
| `--dir <パス>` | Telepy を置く場所 | `~/telepy` |
| `--name <名前>` | このホスト上での Telepy の名前。2 つ目を動かすときに使う（小文字の英字、数字、`-`、`_`） | `main` |
| `--web-port <ポート>` | Web ページ、API、WebSocket のポート | `8787` |
| `--ssh-port <ポート>` | デバイスがトンネルのために接続するポート | `24242` |
| `--local-only` | Web のポートを 127.0.0.1 だけで公開する | すべてのインターフェース |
| `--admin <名前>` | 作成する管理者アカウント | `admin` |
| `--link-file <パス>` | 管理者のセットアップリンクを、ターミナルではなくこのファイルに書く | ターミナル |
| `--version <x.y.z>` | 最新版ではなく、このリリースを入れる | 最新版 |
| `--upgrade` | インストール済みの Telepy を最新版（または `--version`）に上げる | |
| `-y`、`--yes` | 何も尋ねない | |

どのオプションも環境変数で渡せます（`TELEPY_DOMAIN`、`TELEPY_DIR`、`TELEPY_WEB_PORT`、…、`TELEPY_UPGRADE=1`）。`curl … | sh` で引数を付けにくいときに便利です。`sh install.sh --help` で一覧が出ます。

</details>

## インストーラーがすること

1. Docker、Compose のバージョン、プロセッサーの種類、2 つのポートが空いているかを確かめます。
2. あるリリースのファイル（Compose ファイル、`.env.example`、Traefik の設定）をダウンロードし、そのリリースの `SHA256SUMS` と照合します。`ssh-keygen` があれば、`SHA256SUMS` の署名も Telepy のリリース鍵で確かめます。1 つでも合わなければ、何も書き込まないうちに止まります。
3. `.env.example` から `.env` を作り、あなたの指定と新しいランダムな `INTERNAL_API_TOKEN` を書き込みます。`SECRET_KEY` は空のままです。バックエンドが最初の起動時にデータフォルダーへ生成します。
4. ビルド済みのイメージを GitHub のコンテナレジストリから取得します（`ghcr.io/natlee/telepy-server`、`-frontend`、`-kasm-browser`。amd64 と arm64）。
5. データベースを準備し、**どのポートも開く前に**管理者を作成します。できたてのページを最初に見つけた誰かが、先に登録して管理者になることはできません。
6. すべてを起動し、バックエンドが正常と報告するのを待ち、Traefik 経由で一度ページを開いてから `telepy-server doctor` を実行します。

インストール先にできるもの:

| パス | 中身 |
| --- | --- |
| `.env` | あなたの設定。読めるのはあなただけ |
| `docker-compose.yml`、`src/configs/traefik/dynamic.yml`、`.env.example`、`VERSION` | リリースのファイル。アップグレードで置き換わる |
| `telepy-data/` | データベース、生成された `secret_key`、ダウンロードしたデータ |
| `ssh/ssh_host_keys/` | SSH ゲートウェイのホスト鍵。すべてのデバイスが覚えている |
| `telepy-logs/` | ログ |
| `backups/` | アップグレードごとのバックアップ |
| `.telepy-install` | インストーラーが入れたフォルダーであること、どこまで進んだか |

`telepy-data/` と `ssh/ssh_host_keys/` は一緒にバックアップしてください。`secret_key` のないデータベースは、中に暗号化して保存したものを開けません。ホスト鍵が変われば、すべてのデバイスがサーバーを見知らぬ相手として扱います。

あとは普通の Compose プロジェクトです。`cd ~/telepy` すれば、`docker compose ps`、`docker compose logs -f backend`、`docker compose exec backend telepy-server doctor` がいつもどおり使えます。

## 最初のサインイン

最後に、管理者のセットアップリンクが表示されます。1 回だけ、24 時間有効で、開くとパスワードを決めるページになります。このリンクはパスワード同然なので、表示はターミナルだけです。スクリプトが記録するかもしれない出力には書きません。ターミナルがないときは、あなただけが読めるファイル（インストール先の `admin-setup-link.txt` か、`--link-file` で指定したファイル）に書きます。使い終わったら消してください。

前に HTTPS を置くまで、このページは素の HTTP です。入力したパスワードは読める形でネットワークを流れます。別のコンピューターからは SSH 経由で開いてください。

```bash
ssh -L 8787:127.0.0.1:8787 you@telepy.example.com
```

そしてリンクのアドレスを `http://localhost:8787` に読み替えます。これはパスワードを決めるためだけです。デバイスの追加はサーバーの本当のアドレスから行ってください。Telepy はページを開いたときのアドレスをデバイスの設定に書き込みます。リンクをなくした、期限が切れた、というときは:

```bash
cd ~/telepy && docker compose exec backend telepy-server reset-password admin
```

## 前に HTTPS を置く

普段使いには、Web のポートの前に HTTPS プロキシ（Caddy、nginx、Nginx Proxy Manager、クラウドのロードバランサーなど）を置き、`.env` で Telepy に知らせます。

- `PUBLIC_URL=https://telepy.example.com`: 利用者が開くアドレス。パスキーと MCP コネクターに必要です。
- `TRUSTED_PROXY_IPS`: Traefik から見たプロキシのアドレス。それ以外から来た転送ヘッダーは使いません。何を書けばいいかわからなければ、いったん空のままプロキシ経由で**管理 → サーバーの状態 → Telepy から見たあなたのアドレス**を開いてください。そこに出るアドレスを書きます。

インストール先で `docker compose up -d` を実行すれば反映されます。プロキシが同じマシンにあるなら、`WEB_BIND_IP=127.0.0.1`（インストール時なら `--local-only`）で素の HTTP のポートを外に出さずに済みます。別の Docker コンテナで動くプロキシからは 127.0.0.1 に届かないので、その場合は空のままにします。

デバイスは Web のプロキシを通りません。SSH のポート（`24242`）に直接つなぐので、ファイアウォールで通してください。Web の名前が Web 通信しか運ばないプロキシの後ろにあるなら、`SSH_SERVER_DOMAIN` で SSH に専用の名前を付けます。

## アップグレード

```bash
curl -fsSL https://github.com/NatLee/telepy/releases/latest/download/install.sh | sh -s -- --upgrade
```

（`~/telepy` 以外に入れたなら `--dir` を付けます）。順に次のことをします。

1. 新しいリリースをダウンロードして確かめ、古いバージョンが動いたままのうちにイメージを取得します。取得に失敗しても、何も変わっていません。
2. Telepy を止め、`telepy-data/`、ホスト鍵、`.env`、リリースのファイルを `backups/telepy-<旧バージョン>-<日時>.tar.gz` にバックアップします。バックアップに失敗したら、古いバージョンをもう一度起動します。
3. リリースのファイルを入れ替え、`.env` の `TELEPY_VERSION` を新しい番号にします。あなたの値はそのままです。このリリースで増えた変数はコメントアウトした形で追加されるので、設定するまで何も変わりません。
4. 新しいバージョンを起動し、正常になるのを待ちます。

`--upgrade`（または行き先のリリースを選ぶ `--version`／`TELEPY_VERSION`）なしで実行すると、インストール済みのバージョンが動いているかを確かめるだけです。知らないうちに上がることはありません。保存しておいた `install.sh` は自分のリリースを指定するので、毎回最新版を取ってくる上のコマンドを使ってください。新しい版の上に古い版を入れることもしません。データベースの変更は一方通行です。

**元に戻す**には、バックアップを復元します。インストール先で（Linux では root で。データのファイルはコンテナのものです）、下のファイル名を、一覧にある戻したいバックアップの名前に置き換えて実行します:

```bash
ls backups/
b=backups/telepy-2.52.0-20261227-101500.tar.gz
now=$(date +%Y%m%d-%H%M%S); r=restore-$now; k=after-upgrade-$now; a=telepy-logs/backend/audit-anchors.log
test -s $b && mkdir $r && tar -xzf $b -C $r &&
  test -s $r/telepy-data/db.sqlite3 && test -s $r/.env && test -s $r/ssh/ssh_host_keys/ssh_host_ed25519_key &&
  docker compose down && unset TELEPY_VERSION &&
  mkdir $k && mv telepy-data ssh/ssh_host_keys .env $k/ && { test ! -f $a || mv $a $k/; } &&
  mv $r/telepy-data $r/.env . && mv $r/ssh/ssh_host_keys ssh/ && cp -R $r/. . && rm -rf $r &&
  docker compose up -d
```

アーカイブを新しいフォルダーに展開し、データベース、`.env`、ホスト鍵を確かめてから Telepy を止めます。入れ替えるものは消しません。アップグレード後のデータ、ホスト鍵、`.env`、監査ログのチェックポイントは、新しい `after-upgrade-…` フォルダーに移します。Telepy が止まる前に終わった場合は何も変わっていません。作られた `restore-…` フォルダーを消してやり直してください。アップグレード後に起きたこと（新しいトンネル、サインイン、ログ）はバックアップに含まれません。

## 途中で止まったとき

同じコマンドをもう一度実行してください。`.env` を書いたあとで止まったインストール（イメージの取得がタイムアウトした、その間にポートを別のものに取られた、など）は、同じ設定と秘密情報のまま続きから進みます。管理者には 2 つ目のアカウントではなく、新しいリンクが出ます。バックアップのあとで止まったアップグレードは、そのバックアップを使ったまま新しいバージョンまで進みます。

インストーラーは、自分が入れていないフォルダーには手を出しません。ほかのファイルが入っているフォルダーも、Telepy の git チェックアウトも同じです。データベースやホスト鍵がなくなったインストール済みの Telepy も起動しません。空のデータベースは、次の訪問者を管理者として登録させてしまうからです。先に `backups/` から復元してください。

強制終了されたインストーラー（再起動、`kill -9`）は `.telepy-install.lock` を残すことがあります。インストーラーが動いていないことを確かめてから、そのフォルダーを消してもう一度実行してください。

インストーラーは Docker デーモンが同じマシンにあることを前提にしています。`DOCKER_HOST` が別のマシンを指していると、コンテナはデータフォルダーをそちらで探します。

## ダウンロードを自分で確かめる

`curl … | sh` は届いたものを何でも実行します。先にスクリプトを読みたいとき、あるいは途中で切れたダウンロードを決して実行したくない自動化では:

```bash
cd "$(mktemp -d)"
base=https://github.com/NatLee/telepy/releases/latest/download
curl -fsSLO $base/install.sh -O $base/SHA256SUMS -O $base/SHA256SUMS.sig &&
  curl -fsSLO https://raw.githubusercontent.com/NatLee/telepy/main/src/backend-api/src/release_key.rs &&
  echo "telepy-release $(sed -n 's/^ *"\(ssh-ed25519 [^"]*\)".*/\1/p' release_key.rs | head -1)" > allowed_signers &&
  ssh-keygen -Y verify -f allowed_signers -I telepy-release -n telepy-release -s SHA256SUMS.sig < SHA256SUMS &&
  grep -q ' install.sh$' SHA256SUMS &&
  sha256sum -c --ignore-missing SHA256SUMS &&
  sh install.sh --domain telepy.example.com
```

`telepy` コマンドラインと同じ鍵、同じ確認方法です（[コマンドラインのガイド](./cli.ja.md)に説明があります）。Mac では `sha256sum -c` の代わりに `shasum -a 256 -c` を使います。イメージにはビルドの出所証明も付いています: `gh attestation verify oci://ghcr.io/natlee/telepy-server:3.0.0 --repo NatLee/telepy`。

## git チェックアウトからイメージへ

git チェックアウトから動かしているサーバーも、入れ直さずにリリースのイメージへ切り替えられます。その `.env` に（`TELEPY_VERSION` は使いたい[リリース](https://github.com/NatLee/telepy/releases)のバージョン）:

```bash
TELEPY_IMAGE_PREFIX=ghcr.io/natlee/telepy-
TELEPY_VERSION=3.0.0
```

と書き、`docker compose pull && docker compose up -d --no-build` を実行します。データ、鍵、設定は元の場所のままです。`docker-compose.override.yml` で独自に `image:` を書いている場合（`telepy-server:prod` など）はそちらが優先されるので、先にその行を消し、`docker compose config --images` で確かめてください。両方を空に戻せば、チェックアウトからのビルドに戻ります。インストーラーの `--upgrade` が扱うのは自分で入れたフォルダーだけなので、こうしたサーバーは `TELEPY_VERSION` を書き換えて上げます（先にバックアップを）。

ビルド済みのイメージは、既定のスクリプトポリシー（`CSP_SCRIPT_SRC` が空）です。変えるにはフロントエンドをソースからビルドします。
