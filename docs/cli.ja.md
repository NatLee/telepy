# `telepy` コマンドラインと個人用 API トークン

<p align="center"><a href="./cli.md">English</a> | <a href="./cli.zh-TW.md">繁體中文</a> | <b>日本語</b></p>

`telepy` は、ターミナルから使う Telepy です。トンネルの一覧表示、`ssh`・`scp`・`sftp` でのデバイスへの直接接続、1 台またはラベルの付いた全デバイスでのコマンド実行、ファイルのコピー、ライブセッションの確認と終了、ターミナル録画の再生、ツールボックスのスニペット実行ができます。`uptime` 1 回のためにブラウザーを開くのは大げさだ、と感じる人向けです。

スクリプトや CI も同じコマンドを使います。ブラウザーでサインインする代わりに、**個人用 API トークン**を持たせます。

トークンと CLI のサインインは、どちらも Web の **API** ページ（サイドバーの「連携」→ API）で管理します。タブは 4 つです。

- **CLI のサインイン**：`telepy login` を実行したすべてのコンピューター。
- **あなたのトークン**：トークンの作成、確認、失効。
- **トークンで呼べるもの**：すべてのエンドポイントを、そのままコピーできる `curl` と対応する `telepy` コマンド付きで。
- **アクティビティ**：トークンと CLI のサインインが行ったこと。

## インストール

いちばん手軽なのは Web の**コマンド**ページ（サイドバーの「コマンド」）です。一覧の最初のグループ「**telepy CLI：導入と説明**」に、ブラウザーから判別したお使いのコンピューター向けのインストールコマンドと、お使いのサーバー向けのサインインコマンドが表示されます。すべてのコマンドの一覧もあります。例も同じページにあり、自分のトンネル、アカウント、ラベル、グループ、スニペットで埋めた状態で載っています。ターミナルの `telepy examples` も同じものです。

手作業でインストールする場合は次のとおりです。`v2.8.0` 以降のすべての Telepy リリースに、次の CLI が含まれます。

- macOS arm64 と x86_64
- Linux x86_64 と arm64（静的リンク、musl）
- Windows x86_64

どれもそのリリースのタグからビルドされ、同じバージョンを報告します（`telepy --version`）。ファイル名にはバージョンが入らないので、`releases/latest/download/…` は常に最新版を指します。

```sh
# macOS / Linux
TARGET=aarch64-apple-darwin   # x86_64-apple-darwin, x86_64-unknown-linux-musl, aarch64-unknown-linux-musl
curl -fsSL "https://github.com/NatLee/telepy/releases/latest/download/telepy-$TARGET.tar.gz" | tar xz telepy
sudo mkdir -p /usr/local/bin && sudo install -m 755 telepy /usr/local/bin/ && rm telepy
telepy --version
```

```powershell
# Windows：%LOCALAPPDATA%\telepy に展開し、PATH に追加します（追加は 1 回だけ）
$dir = "$env:LOCALAPPDATA\telepy"
Invoke-WebRequest https://github.com/NatLee/telepy/releases/latest/download/telepy-x86_64-pc-windows-msvc.zip -OutFile "$env:TEMP\telepy.zip"
Expand-Archive "$env:TEMP\telepy.zip" $dir -Force
$p = [Environment]::GetEnvironmentVariable("Path", "User")
if (($p -split ";") -notcontains $dir) { [Environment]::SetEnvironmentVariable("Path", "$p;$dir", "User") }
$env:Path += ";$dir"
telepy --version
```

バージョンを指定するときは、代わりに `…/releases/download/v2.11.0/telepy-$TARGET.tar.gz` を使います。

`ssh`・`scp`・`sftp` には、PATH 上にシステムの OpenSSH クライアントも必要です。`telepy doctor` が確認してくれます。

### ダウンロードしたファイルを確かめる

各アーカイブの隣には `.sha256` があり、各リリースには `SHA256SUMS` があります。`curl -fsSL …/telepy-$TARGET.tar.gz.sha256 | sha256sum -c` で確認できます（macOS では `shasum -a 256 -c`）。

バイナリーには Apple や Microsoft の署名がありません。`curl` ではなくブラウザーでダウンロードした場合、macOS で動かす前に `xattr -d com.apple.quarantine telepy` が必要です。

リリースのファイルが本当に Telepy のものだと確かめる手段が、さらに 2 つあります。どちらもアカウントは不要です。

- **ビルドの来歴**：リリースの各ファイルは、ビルド自身が証明しています（GitHub artifact attestation）。`gh attestation verify telepy-$TARGET.tar.gz --repo NatLee/telepy` を実行すると、どのコミットのどの workflow 実行がこのバイト列を作ったかが分かります。
- **署名付きのチェックサム一覧**：`SHA256SUMS` は Telepy のリリース鍵で署名されています。OpenSSH の ed25519 鍵で、公開鍵は [`src/backend-api/src/release_key.rs`](../src/backend-api/src/release_key.rs) にあります。署名は OpenSSH の署名形式の `SHA256SUMS.sig` なので、OpenSSH だけで検証できます。

  ```sh
  echo "telepy-release $(sed -n 's/^ *"\(ssh-ed25519 [^"]*\)".*/\1/p' release_key.rs | head -1)" > allowed_signers
  ssh-keygen -Y verify -f allowed_signers -I telepy-release -n telepy-release -s SHA256SUMS.sig < SHA256SUMS
  sha256sum -c --ignore-missing SHA256SUMS
  ```

  そのファイルの鍵の行を手で貼ってもかまいません。`allowed_signers` は `telepy-release <鍵>` の 1 行だけです。

`telepy update` はこの検証を自分で行います。Telepy サーバーがリリースからデバイス用の補助プログラムを取得するときも同じです。どちらも、`SHA256SUMS` がないリリースや、Telepy のリリース鍵で署名されていないリリースは受け付けません。自分の鍵で署名し直すミラーでは、`TELEPY_RELEASE_KEYS`（公開鍵の行を 1 つ以上、改行か `;` で区切る）で内蔵の鍵を差し替えられます。

### 自分でビルドする

Rust 1.88 以降が必要です。

```sh
cargo install --locked --git https://github.com/NatLee/telepy telepy-cli
```

このビルドが報告するバージョンは Cargo.toml の `0.1.0` です。ビルド時に `TELEPY_VERSION` を設定すると、別のバージョンを刻印できます。

### アップデート

```sh
telepy update --check        # 新しいリリースは出ている？
telepy update                # ダウンロードし、リリースの署名付き SHA256SUMS で確かめてから、この telepy を置き換える
telepy update --to v2.9.0    # 指定したリリースにする（古い版に戻すときも）
```

`telepy update` が行うことは次のとおりです。

1. リリースから、このプラットフォーム用のアーカイブをダウンロードします。
2. `SHA256SUMS` が Telepy のリリース鍵で署名されていないか、アーカイブの SHA-256 が一致しなければ、受け付けません。
3. 新しいバイナリーを古いものの隣に書き込んで差し替え、その `--version` を実行します。macOS と Linux では古いものをリンクとして残し、新しいものを 1 回の名前変更で上書きするので、そのパスが空になる瞬間はありません。
4. それが失敗したら、古いものを元に戻します。

端末ではプログレスバーが、どこまで落ちたか、速度、残り時間を表示します。ウィンドウの幅を変えれば並べ直し、数秒データが来なければそう伝えます。差し替え前の Ctrl+C は何も変えずに止まります。差し替え中の Ctrl+C は差し替えが終わるまで待つので、telepy がなくなることはありません。パイプやスクリプトには、これまでと同じ行がそのまま出ます。

telepy があるフォルダーへの書き込み権限が必要です（`/usr/local/bin` なら `sudo telepy update`）。`cargo install` や Homebrew でインストールした telepy は、それらのツールに任せます。Windows では実行中のファイルを削除できないので、古い `.exe` の名前を変えておき、次回の実行時に片付けます。

リリースビルドは、新しいリリースが出ていないかも自分で確認します。

- 1 日に 1 回まで、バックグラウンドで、2 秒のタイムアウト付き。
- stderr がターミナルで、`CI` が設定されていないときだけ。
- 新しいものがあれば、コマンドが成功したあとに 1 行で知らせます。

`TELEPY_NO_UPDATE_CHECK=1` でオフにできます。`TELEPY_RELEASES_URL` を使うと、確認と `telepy update` の両方を `https://github.com/NatLee/telepy/releases` のミラーに向けられます。最新のタグは `/latest` のリダイレクトから読むので、GitHub API のレート制限は関係ありません。

`telepy doctor` はバージョンと、新しいものが出ているかどうかを表示します（警告であり、失敗にはなりません）。自分でビルドした telepy は、自分からは確認しません。

### telepy を削除する

```sh
telepy uninstall --dry-run   # 一覧だけ：何が消えて何が残るか
telepy uninstall             # 一覧を出し、ssh 設定の扱いを聞いてから「Remove …? [y/N]」
```

`telepy uninstall` は何かに触れる前に、telepy がこのコンピューターに置いたものをすべて一覧にします。ssh ホストは 1 台ずつ 1 行で、ほかにサインイン、設定フォルダー、`~/.ssh/telepy` の作業ファイル、Telepy VPN サービス、シェルの起動ファイルにある補完の行、telepy 本体が並びます。

ssh 設定は 2 通りから選べます。既定の**残す**では、ホストはそのまま残り、サーバーのブロックから `telepy _carrier` の段を外して Telepy の SSH ポートに直接つなぎます。telepy がなくなっても `ssh <デバイス>` や VS Code はそのまま使えます。**削除**（`r`、または `--purge`）は `~/.ssh/telepy.conf`、`~/.ssh/telepy.d` のファイル、`~/.ssh/config` の Include と Telepy のブロック、`~/.ssh/telepy_known_hosts` を消します。自分で書いた行は残ります。変更したファイルには `.bak` が残ります。

Web からの CLI サインインは最後にサーバー側で取り消します。API トークンは API ページで取り消すまで有効です。VPN サービスと `/usr/local/bin` の telepy には管理者権限が要るので、sudo（または Windows の確認）が聞いてくることがあります。VPN サービスを外せなかったときは telepy も残すので、もう一度実行できます。Homebrew や `cargo install` で入れた telepy は、それらのツールに任せます。`--yes` なら確認しません。

### Tab 補完

`telepy completions` を実行すると、シェルの設定ファイルに追加する 1 行が表示されます。zsh なら次のとおりです。

```sh
eval "$(telepy completions zsh)"     # ~/.zshrc に追加
```

| シェル | ファイル | 追加する行 |
| --- | --- | --- |
| bash | `~/.bashrc`（macOS は `~/.bash_profile`） | `eval "$(telepy completions bash)"` |
| zsh | `~/.zshrc` | `eval "$(telepy completions zsh)"` |
| fish | `~/.config/fish/config.fish` | `telepy completions fish \| source` |
| PowerShell | `$PROFILE` | `telepy completions powershell \| Out-String \| Invoke-Expression` |
| elvish | `~/.config/elvish/rc.elv` | `eval (telepy completions elvish \| slurp)` |

コマンドとオプションに加えて、トンネル名、アカウント（`box@` の後に Tab）、`--label`、`--group`、`telepy run` で使うツールボックスのスニペット、`cp` / `scp` のデバイス側（`box:`）も補完します。Tab を押すたびに telepy が呼ばれ、設定ディレクトリの小さなキャッシュから答えます。サーバーへの問い合わせは多くても 30 秒に 1 回で、待つのは長くて 2 秒です。サーバーに届かないときに遅くなるのはその 1 回だけで、あとはキャッシュの名前が出てきます。サインアウトするとキャッシュも消えます。補完できるのは名前までで、どのデバイスを再起動するつもりだったかは補完してくれません。

古いシェルについて：bash の行は macOS 付属の bash 3.2 でも動きます（そこでは `source <(…)` が黙って何もしないので `eval` を使います）。`~/.zshrc` が zsh の補完システムを読み込んでいなければ、zsh の行が読み込みます。素の `sh`、`dash`、BusyBox の `ash`（OpenWrt）にはプログラム可能な補完がないので、追加するものはありません。Tab はこれまでどおりファイル名を補完します。PowerShell は 5.0 以降が必要です。

### 色

ターミナルでは、いくつかの箇所に色が付きます。`ls` と `status` のトンネルの状態（オンラインは緑、低下は黄、オフラインは薄字）、`doctor` の ✓ / ✗ / !、複数のデバイスで `exec` したときの各デバイスのプレフィックスと終了コード、`api activity` の HTTP ステータスコード、そして `--help` です。使うのは基本の 16 色と太字・薄字だけなので、ターミナル自身の配色に従い、古いターミナルでも読めます。デバイス自身の出力（`exec` の出力）は手を加えずにそのまま流します。

次の場合は色を付けません。

- 出力がパイプやファイルのとき（`telepy ls | grep …` はプレーンテキストを受け取ります）
- `NO_COLOR` が設定されているか、`CLICOLOR=0` のとき
- `TERM` が `dumb`、または設定されていないとき（cron や一部のサービス）
- Windows のコンソールを ANSI モードにできないとき（Windows 10 より前）。制御コードではなくプレーンテキストを出力します

`--color always`（または `CLICOLOR_FORCE=1`）ならパイプにも色を付けます（`less -R` と組み合わせるときなど）。`--color never` はその回だけ色を消します。環境変数よりオプションが優先されます。

**URL はクリックできます。** ターミナルのハイパーリンクに対応していると分かっているターミナル（VS Code、iTerm2、WezTerm、Ghostty、kitty、Alacritty、foot、Windows Terminal、Konsole、GNOME Terminal などの VTE ターミナル）では、telepy が表示する URL はリンクになり、Cmd または Ctrl を押しながらクリックすると開きます。長い URL が 2 行に折り返されても、どちらの行からも URL 全体が開きます。括弧の中の URL でも、括弧やその後の句点は URL に含めません。見える文字はどちらでも同じです。それ以外のターミナルや tmux・screen の中では URL はプレーンテキストのままで、URL を自分で見つけるターミナルならそのままクリックできます。telepy が知らないが対応しているターミナルでは `FORCE_HYPERLINK=1` でオンに、`FORCE_HYPERLINK=0` でオフにできます。色と同じく、リンクはパイプやファイルには出さず、`--color never` のときも出しません。

**2 つの形式：人が読む用と、スクリプトが読む用。** ターミナルでは、telepy は読みやすいように並べます。`doctor`、`status`、`whoami` は小さなグループに分け、ラベルを 1 列にそろえます。時刻はこのコンピューターのタイムゾーンで、どれくらい前かも添えます。コマンドの結果の前には ✓ / ! / ✗ を付け、サーバーを待つ間はスピナーを出します。文はウィンドウの幅（最大 100 桁）で折り返し、文中のコマンドは 1 行にまとめたままにするので、そのままコピーできます。表が広すぎるときは `…` で切ってウィンドウに収めます。それでも収まらない場合、`api activity` のような長い一覧は重要度の低い列を省き、どの列を省いたかを表の下に示します。それでも列が多すぎる表（80 桁のウィンドウでの `api tokens` など）は、ターミナルに 1 行を 2 行へ折り返させる代わりに、1 件ずつ小さなブロックで表示します。`--help` もウィンドウの幅に合わせ、`telepy --help` のコマンド一覧は用途ごとにまとめてあります。出力がパイプやファイルに向かうときは、どのコマンドも安定した形式で出力します。グループ分けも折り返しも切り詰めもせず、時刻はサーバーが返したまま、スピナーもありません。これはスクリプトがずっと読んできた形式で、変わっていません。`--plain`（または `TELEPY_PLAIN=1`）を付けるとターミナルでもその形式になります。`--json` があるコマンドなら、解析にはそれがいちばん確実です。

**名前はターミナルに細工できません。** トンネル、ラベル、LAN ホスト、アプリの名前は他の人が付けたもので、ターミナルは制御文字のとおりに動きます。エスケープシーケンス 1 つで画面を消したり、すでに表示された行を書き換えたり、ウィンドウのタイトルを変えたりできます。telepy は、Telepy から届いたすべての文字列について、表示や保存の前にこれらの文字（と、文字の並びを逆にしたり隠したりする不可視文字）を取り除きます。表のセルは必ず 1 行なので、名前で偽の行を作ることもできません。そのまま残すのは 2 つだけです。`exec` や `run` で実行したコマンドの出力（`ssh` と同じく、デバイス自身の出力です）と、デバイス上のパスです。

## サインイン

```sh
telepy login https://telepy.example.com                 # ブラウザー：OAuth + PKCE、ループバックへのコールバック
telepy login https://telepy.example.com --scope "tunnels:read"            # すべてより少ない権限だけを求める
telepy login https://telepy.example.com --no-browser    # ブラウザーを開かず、サインイン用の URL を表示する
telepy login https://telepy.example.com --token tpt_…   # 個人用 API トークン（API ページ → あなたのトークン）。--with-token でも可
telepy whoami                                           # 誰として、どのトークン / アプリで、スコープ、トンネル、有効期限
telepy logout
```

ブラウザーでのサインインは、CLI が使うすべての権限（`tunnels:read ssh:exec ssh:files network:scan browser:use proxy:use`）を求めます。どれを許可するかは承認ページで選べます。古いサーバーがまだ知らないものは自動的に省かれます。各スコープでできることは[スコープ](#スコープ)を見てください。

承認すると、ブラウザーは Telepy の「サインイン完了」ページに移ります。CLI に今できることと、試せるコマンドがいくつか表示されます。見た目は**サイト設定 → サインイン**にある承認ページの設定に従います。このページがない古い Telepy サーバーでは、CLI 自身が描く小さなページが表示されます。

### CLI のサインインは MCP アプリではありません

ブラウザーでのサインインは MCP アプリと同じ OAuth の承認を使うので、承認ページにも見覚えがあるはずです。それでも CLI は MCP アプリではありません。

- **API** ページの **CLI のサインイン**に、コンピューターごとに 1 件表示されます。その呼び出しは API アクティビティに入ります。MCP アプリの一覧には現れません。
- サインアウトはそこか、`telepy logout` で行います。
- 同じコンピューターで `telepy login` をもう一度実行すると、以前のサインインを置き換えるか尋ねられます。
- CLI のサインインは 1 人あたり最大 10 件です。11 件目を作ると、最も長く使われていないものがサインアウトされます。
- ブラウザーでのサインインは **MCP アプリ**機能に従い、管理者はこれをオフにできます（**管理 → ユーザーとアクセス → 機能の権限**）。トークンはそれとは関係なく使えます。

### サインイン情報の保存場所

CLI はアクセストークンとリフレッシュトークンを保存します。

- **macOS**：キーチェーン。Apple の `security` ツールを通して読み書きします。キーチェーンが信頼するのは telepy ではなくこのツールなので、`telepy update` のたびに Mac のパスワードを求めるウインドウが出ることはありません（古いバージョンが保存したサインインを移すときに、もう一度だけ聞かれることがあります）。
- **Windows**：資格情報マネージャー。
- **Linux**、および `TELEPY_NO_KEYRING=1` を設定した場合やキーリングが使えなかった場合：設定ディレクトリー内の `credentials.json`（モード 0600）。設定ディレクトリーは `TELEPY_CONFIG_DIR`、なければ `$XDG_CONFIG_HOME/telepy` か `~/.config/telepy` です（Windows では `%APPDATA%\telepy`）。

`telepy logout` はサインイン情報を忘れます。ブラウザーでのサインインなら、サーバー側でも失効させます。トークンは、API ページで失効させるまで有効です。

CI では何も保存する必要がありません。[CI で](#ci-で)を見てください。

### パスワードと 2 段階認証

```sh
telepy password                                    # Telepy のパスワードを変更
telepy mfa                                         # 設定の確認：認証アプリ、パスキー、リカバリーコードの残り
telepy mfa totp add --save-codes telepy-codes.txt  # 認証アプリを設定（QR コードはターミナルに表示）
telepy mfa totp remove                             # 認証アプリを外す（機種変更なら remove してから add）
telepy mfa recovery-codes                          # リカバリーコードを作り直す
telepy mfa passkey add                             # パスキーを追加（ブラウザーで）
```

どれも途中で入力を求めるので、ターミナルが必要です。パスワードは入力中も表示されません。コードは表示されます。1 回しか使えないので、打ち間違いにはすぐ気づけて、肩越しに見られても損はありません。秘密の値はコマンドラインにもパイプにも通らないので、スクリプトからは実行できません。

- **`telepy password`** は現在のパスワードと新しいパスワード（2 回）を尋ね、送る前に Web アプリと同じ規則（8 文字以上、アカウント名と同じでない、現在のものと同じでない）で確かめます。変更すると、アカウントにサインインしているブラウザーがすべてサインアウトされ、このコンピューターのブラウザーも例外ではありません。CLI はブラウザーではないので、残しておく「今のブラウザー」がないからです。`--keep-sign-ins` を付けるとそのまま残ります。どちらの場合も、この telepy、ほかの CLI サインイン、API トークンはそのまま使えます。
- **パスワードのないアカウント**（Google、シングルサインオン、パスキーだけで入るもの）は、最初のパスワードを Web アプリで設定します。サインインした直後に**環境設定 → セキュリティ**を開いてください。すでに 2 段階認証があるなら、`telepy password` でもコードを入れたあとに設定できます。
- **最初の認証アプリにはパスワードが要ります**：アカウントにまだ 2 段階目がないとき、`telepy mfa totp add` は Telepy のパスワードを尋ねます。ノート PC からコピーされたサインインが自分の認証アプリを登録し、以後の「本人確認」をすべて通ってしまうのを防ぐためです。2 段階目ができてからの変更（`totp remove`、`recovery-codes`、もう一つ追加）は、認証アプリのコードかリカバリーコードを求めます。
- **QR コード**はターミナルの配色に関係なく白地に黒で描くので、ダークテーマでもライトテーマでもスマートフォンで読み取れます。下には手入力用のキー（4 文字ずつ）と `otpauth://` リンクも出ます。ターミナルの幅が QR コードより狭いときや `--no-qr` のときは描きません。
- **リカバリーコード**が表示されるのは一度だけ、最初の 2 段階目を設定したときと作り直したときです。`--save-codes <ファイル>` を付けると、新しいファイルにも書き出します。macOS と Linux では自分だけが読めるファイル（モード 0600）になります。Windows ではファイルの権限がフォルダーに従うので、自分専用のフォルダーを選んでください。すでにあるファイルを上書きすることはありません。アカウントにすでに 2 段階認証がある場合、認証アプリを追加しても新しいリカバリーコードは作られず、telepy はファイルに書かなかったことを知らせます。
- **パスキーはブラウザーで**：パスキーはブラウザーやスマートフォンが Telepy 自身のページと一緒に作るもの（WebAuthn）で、ターミナルは加われません。`telepy mfa passkey add` はブラウザーで**環境設定 → セキュリティ**を開き、リンクを表示して QR コードでも描くので、スマートフォンで自分のパスキーを追加することもできます。そのあと最大 10 分待ち、新しいパスキーが現れたらその名前を伝えます。名前の変更や削除もそちらで行います。

### 管理者：ターミナルからアカウントを管理する

```sh
telepy admin users                                     # すべてのアカウント：管理者か、2 段階認証、最後のサインイン、何を待っているか
telepy admin users ls --pending                        # 承認待ちの申請
telepy admin users create alice --email alice@example.com --role ops --group sre
telepy admin users create bob --email bob@example.com --google
telepy admin users create carol --temporary-password
telepy admin users reset-password dave                 # 1 回限りのリセットリンク
telepy admin users reset-password dave --temporary     # 代わりに一時パスワード
telepy admin users approve erin --role ops
telepy admin users decline frank --reason "Not on the team"
```

Web アプリの**ユーザー**ページにある管理者向けのアカウント操作を、ターミナルから行えます。必要なのは、自分のコンピューターでの `telepy login` のブラウザーサインインです。API トークン（`TELEPY_TOKEN`、`--token`）、トンネルトークン、MCP アプリは、一覧の表示も含めて拒否されます。さらに、変更のたびに認証アプリのコードかリカバリーコードを 1 つ求めます。1 分前に入力したばかりでも毎回です。理由は単純で、ノート PC からコピーされたサインインはサインインにすぎず、あなたのスマートフォンではないからです。この 2 つの決まりがあるので、それだけではアカウントの作成もリセットリンクの発行もできません。2 段階認証のない管理者は、先に有効にしてください（`telepy mfa totp add`）。認証アプリのコードは 1 回しか使えないので、同じ 30 秒のうちに 2 つ変更するならコードも 2 つ要ります。次のコードを待ってください。コードはプロンプトで入力し、コマンドラインには載せないので、これらのコマンドにはターミナルが必要です。

- **ロールとグループは名前で**：`--role` と `--group` には**ユーザーとアクセス**に表示される名前を渡します（名前全体、大文字小文字は区別しません。複数ならフラグを繰り返します）。どれにも当たらない名前や、複数に当たる名前は、何かを作る前に拒否され、入力したコードも消費されません。
- **リンクか一時パスワードか**：新しいアカウントには、既定で 1 回限りの設定リンクが発行されます（`--expires 1h|24h|3d|7d`、指定がなければ 3 日）。`reset-password` も同じ種類のリンクです。パスワードは相手が自分で決め、2 段階認証はそのまま残り、相手としてサインインしているブラウザーはすべてサインアウトされます（`--keep-sign-ins` で残せます）。リンクは表示され、QR コードでも描かれます。Telepy はメールを送らないので、届けるのはあなたです。リンクを開いた人がパスワードを決められるので、相手にだけ渡してください。
- **一時パスワード**（`create --temporary-password`、`reset-password --temporary`）は、このコンピューターで作る 16 文字で、0 と O のような紛らわしい文字は使わず、一度だけ表示されます。相手は次のサインインで変更します。使えるのは 7 日間で、telepy が最終日を表示します。それを過ぎると、別の一時パスワードかリセットリンクが必要です。一時パスワードでのリセットは相手の 2 段階認証も削除し、すべての場所でサインアウトさせます。何もかもなくした人のためのものだからです。相手はそのあと 2 段階認証を設定し直します。
- **Google**：`create --google --email <アドレス>` で作ったアカウントは、まったく同じ確認済みアドレスの Google アカウントで初めてサインインしたときに、そのアカウントと結び付きます。サーバー側で Google サインインの設定が必要です。
- **申請**：`ls --pending` で、誰が、どの方法で、どんなメモを添えて、どこから申請したかがわかります。`approve` で受け入れます（`--role`、`--group`、`--admin` は `create` と同じ）。`decline --reason` はアカウントを無効のまま 7 日後に削除し、相手は正しいパスワードでサインインしたときに理由を目にします。
- **ここでできないこと**：アカウントの無効化、既存アカウントを管理者にすること、ほかの人の 2 段階認証のリセット、ロールとアクセス。これらは Web アプリで行います。

### Tapi について

ターミナルでは、`telepy login` と問題のない `telepy doctor` の結果の横に、Telepy の小さなお化け Tapi が表示されます。横のテキストはターミナルの幅に合わせて折り返され、幅が狭いと Tapi の下に回り、非常に狭いと Tapi は省かれます。

出力をパイプしているときは表示されず、`NO_COLOR` では色なしで描かれます。お化けが苦手なら `TELEPY_NO_MASCOT=1` を設定してください。もう出てきません。

## 普段使うコマンド

![CLI がデバイスに届く経路](images/ja/cli-flow.png)

ターゲットはトンネルで、デバイスのアカウントを付けることもできます。`box` ならトンネルのデフォルトのアカウント、`box@pi` なら `pi` を使います（`pi@box` でも可）。`telepy <コマンド> --help` で、そのコマンドのすべてのオプションと、最後にその例を表示できます。`telepy examples` はトピック別（`telepy examples forward`）やコマンド別（`telepy examples lan wake`）に例を表示します。

### トンネルを探す

```sh
telepy ls                                  # NAME  HEALTH  LATENCY  ACCOUNTS  LABELS  GROUP  SEEN
telepy ls --label env=prod --online --json
telepy ls --group "Lab"
telepy status box                          # ヘルス、グローバル IP と LAN のアドレス、稼働時間、デバイス情報と警告
```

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
telepy rsync -avz --progress ./site box@pi:~/site   # rsync のオプションはいつもどおり。telepy のもの（--identity、--ssh-opt、--via）は先に
```

これらはシステムの OpenSSH を実行し、**あなた自身の個人用 SSH 鍵**で、Telepy のゲートウェイとトンネルを通ってログインします。Web の **SSH 設定**ダイアログが用意するのと同じ経路です。

`telepy rsync` は同じ ssh を `-e` としてシステムの rsync に渡すので、デバイス側にも rsync が必要です。rsync 自身の `-i`（`--itemize-changes`）はそのまま使えるよう、ここでの鍵のオプションは `--identity` です。自分で `-e` を渡すと Telepy を迂回してしまうので拒否します。

実行のたびに `~/.ssh/telepy/` に 2 つのファイルを書き込みます（フォルダーは `TELEPY_SSH_DIR` で移せます）。

- `<alias>.conf`：生成された設定。ProxyCommand がこのファイル自身を指しています。
- `known_hosts-<server>`：固定された Telepy ゲートウェイのホスト鍵。

そのうえで OpenSSH を `-F` 付きで起動します。あなた自身の `~/.ssh/config` には一切触れません。

### 自分の SSH 鍵

`ssh`・`scp`・`sftp`・`forward` には、Telepy が知っていて、デバイスのそのアカウントも受け入れる個人用 SSH 鍵が必要です。OpenSSH を起動する前に、telepy はこのコンピューターが差し出す鍵（既定の鍵ファイル、`-i`、ssh-agent の鍵）が各段階でどうなるかを Telepy に尋ねます。何かに阻まれていれば、どの段階で、どう直せばよいかを伝えます。OpenSSH の `Permission denied (publickey)` と、おまけの `Connection closed by UNKNOWN port 65535` だけを残すことはありません。ターミナルでは、その場で直すかどうかも尋ねます。

- **Telepy がその鍵を知らない**：Web のキーのページが鍵を入力済みの状態で開くので、そこで確認します。telepy は鍵が現れるまで待ちます。このコンピューターに鍵がまだなければ、先に `ssh-keygen` で作ります。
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
✓ this computer    offers 1 key(s): ~/.ssh/id_ed25519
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
telepy config remove nas                   # 1 台外す。以後 update も戻さない
telepy config install --all --file ~/.ssh/config   # 1 つのファイルだけに書く、以前と同じやり方（update は触れない）
```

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

`exec` は Telepy を通してトンネルごとに短命のセッションを開き、コマンドを実行してから閉じます（`POST /api/ai/sessions`、続いて `POST /api/ai/sessions/{id}/exec`）。このセッションは MCP エージェントと同じ扱いで、後片付け、コマンドルール、監査も同じです。タイムアウトは、指定しなければ 60 秒です。1 人が同時に持てるセッション数には上限があります（サイト設定の **AI Sessions per User**、既定は 3）。対象がそれより多いときは、残りが順番を待ちます。コマンドはすべてのデバイスで実行され、一度に動くのが数台になるだけです。自分のほかのプログラム（MCP エージェント、別の `exec`）が開いているセッションも数に入ります。それらで枠が埋まっているときは、対象は失敗し、メッセージに上限が出ます。

コマンドは **AI アクティビティ**ページに、トークンの名前（ブラウザーでのサインインなら CLI のアプリ名）で表示されます。

### ファイルをコピーする

```sh
telepy cp box@pi:/var/log/syslog ./syslog
telepy cp ./config.yml box@pi:/etc/app/
telepy cp box/admin@nas:/srv/backup/db.tgz .   # デバイスの奥のマシン
```

`cp` は Telepy の API を通して SFTP でコピーし、`ssh:files` スコープが必要です。デバイスの奥のマシンには、スラッシュの後にそのマシンを書きます：`<tunnel>[@account]/[login@]<host>:<path>`。ホストは `lan ls` に出るラベル・アドレス・id のどれでも構いません。デバイスの sshd が中継を開き、Telepy は自分の鍵でそのマシンにログインします。パスワードを使うには `TELEPY_LAN_PASSWORD` を設定します（一度だけ使い、保存しません）。どちらのマシンにも何もインストールしません。`scp` は OpenSSH を使う方法で、個人用 SSH 鍵が必要です。

デバイス側がフォルダー、またはフォルダーへのリンク（Mac の `/tmp` など）のときは、ファイルは元の名前のままその中に置かれます。

ダウンロードはそのままディスクに書き込みます（デバイス上のフォルダーは 1 つの zip になります）。アップロードは 8 MiB ずつ送るので、Telepy の前にあるプロキシがリクエストサイズを制限していても（Cloudflare は 100 MB）大きなファイルを送れ、途切れた部分だけ送り直します。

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

### ネットワーク全体（VPN）

```sh
telepy vpn box 192.168.1.0/24                          # そのネットワークのすべてのマシンに、それぞれのアドレスで
telepy vpn box                                         # Telepy が知っているデバイスのネットワーク（自分と重なるものは除外）
telepy vpn box 192.168.1.0/24 --dns-domain corp.lan    # corp.lan の名前も。名前はデバイスが引く
telepy vpn box 192.168.1.0/24 --dns-domain corp.lan --dns-server 192.168.1.1   # …またはそのネットワークの DNS サーバーに聞く
telepy vpn box 192.168.1.0/24 --no-carrier             # TCP と DNS だけ。デバイスでは何も実行しない
telepy vpn box --all                                   # すべてをデバイス経由に：サイトにはデバイスのアドレスが見える
telepy vpn box --all --check --probe 192.168.1.20:22   # まず試す（管理者権限は不要）
```

`telepy vpn` は、Ctrl+C を押すまで、デバイスの向こうのネットワークにこのコンピューターから届くようにします。`ssh`、ブラウザー、データベースクライアントなど TCP を使うものなら何でも、そのネットワークにいるのと同じように `192.168.1.20` に接続できます。このコンピューターにネットワークデバイスとルートを追加するため、管理者権限が必要です。初回にその与え方を聞かれます（詳しくは下の **管理者権限**）。

**デバイスには手を出しません。** デバイスには何もインストール、コピー、実行しません。シェルもスクリプトも Python もありません。各接続は、デバイスの sshd が `ssh -L` や `ssh -D` のためにもともと行っている TCP 転送と同じものです。TCP 転送を許可している sshd なら動きます（ルーターの Dropbear でも）。デバイスのログに残るのは、転送付きの SSH ログイン 1 回だけです。よく似た sshuttle はデバイスで小さな Python プログラムを動かします。`telepy vpn` が動かすのは、デバイスにもともと Telepy の carrier があるときのそれだけで（後述）、VPN が動いている間だけです。`--no-carrier` を付ければそれも動かしません。

| | 何が起きるか |
| --- | --- |
| このコンピューター | ネットワークデバイス（`utun` / `tun`、Windows では `telepy` という名前の Wintun アダプター）と、ネットワークごとのルート。`--dns-domain` を使うときは `/etc/resolver/<ドメイン>`（macOS）、そのデバイスの systemd-resolved 設定（Linux）、または名前解決ポリシーのルール（Windows）も。Ctrl+C ですべて削除します。`telepy vpn` が強制終了された場合（電源が落ちた場合も）、ネットワークデバイスとそのルートは自然に消え、残ったものは次の `telepy vpn` が削除します。 |
| その間 | Telepy を通る SSH 接続 1 本（127.0.0.1 の `ssh -D`）。切れたら `telepy vpn` が 1、2、4…最大 30 秒おきにつなぎ直し、その間もネットワークデバイスは残ります。Telepy の**ライブセッション**ページで終了された場合（自分で、またはそのトンネルを管理する人が）はつなぎ直しません。誰が終了したかを表示して VPN を片付け、5 で終了します。権限は取り消されていないので、同じコマンドでまた始められます。権限が取り消されて接続が閉じられた場合は 4 で終了し、始め直しても拒否されます。 |
| デバイス | その sshd が、ログインしたアカウントで各接続を開きます。デバイスに carrier があれば、その `vpn-agent` も VPN が動いている間だけ動きます（`--no-carrier` のときは動きません） |
| 名前（`--dns-domain`） | このコンピューターが、ドメインの名前に 198.18.128.0/17 の代わりのアドレスで答えます。そのアドレスへの接続は名前のままデバイスに渡り、デバイスの sshd がデバイス自身の方法（`/etc/hosts`、その DNS サーバー…）で名前を引きます |
| 名前（`--dns-server`） | ドメインの名前は、代わりにその DNS サーバーへデバイス経由の TCP で問い合わせます。本物の答え（すべてのレコード種別）が返り、デバイスが Mac でも使えます |
| 接続 | VPN はまずデバイスから接続し、それが成功してからあなたのプログラムの接続を通します。閉じたポートは開いているように見えず、すぐに「接続拒否」になります |

**管理者権限。** ネットワークデバイスとルートの追加には管理者権限が必要で、最初の `telepy vpn` でその取り方を聞かれます。*毎回聞く*：sudo がパスワードを聞くか（macOS、Linux）、Windows が確認ダイアログを出します。何もインストールしません。*Touch ID*（macOS。このアカウントに指紋が登録されているときだけ表示され、既定になります。Touch ID キーボードのない Mac mini では出ません）：sudo がパスワードの代わりに指紋を使います。telepy が `/etc/pam.d/sudo_local` に目印付きの 1 行を加えて Mac 全体の sudo で Touch ID を有効にするので、telepy だけでなく sudo を使うものすべてが指紋になります。*Telepy VPN サービス*：インストール時に 1 回だけ聞かれ、その後は聞かれません。`telepy config vpn-admin` でいまの方法を表示・切り替えでき（`ask`、`touchid`、`password`、`service`）、`telepy doctor` にも表示されます。root または管理者のターミナルで実行すれば `telepy vpn` は何も聞きません。`--check` にはどれも要りません。

**Telepy VPN サービス**（`telepy vpn-service install`、`remove`、何も付けなければ状態表示）は、ネットワークデバイスを代わりに作る常駐の小さなプログラムです。Windows ではシステムサービス、macOS では LaunchDaemon、Linux では systemd のサービスです。コンピューターと一緒に起動し、強制終了されてもシステムが起動し直すので、権限をもう一度聞かれることはありません。管理者だけが変更できるフォルダー（`C:\Program Files\Telepy`、`/Library/PrivilegedHelperTools/telepy-vpn`、`/usr/local/lib/telepy-vpn`）にある自分用の telepy を実行し、インストールしたアカウントだけが使え、一度に扱う VPN は 1 つです。`telepy update` に追従します。リリースをサービスに渡すと、サービス自身が Telepy の署名を確認し、新しいバージョンにだけ切り替わります。遅れているサービスは次の `telepy vpn` で追いつきます。`remove` はサービス、そのフォルダー、あなたのアカウントの鍵を削除します。

**Windows では。** ネットワークデバイスは `telepy.exe` の隣にある `wintun.dll` が作ります。WireGuard プロジェクトの Wintun 0.14.1 をそのまま同梱したもので、独自のライセンス（リリース zip の `wintun-LICENSE.txt`）に従い、Telepy の一部ではありません。ファイルがないとき（これより古いバージョンから `telepy update` した場合）は、`telepy vpn` が同じ署名済みの Telepy リリースから取得し、読み込む前に毎回 SHA-256 を確認します。ルートは `netsh` で追加し、Ctrl+C を押すかウィンドウを閉じるとアダプターと一緒に消えます。VPN は一度に 1 つです。

ネットワークを指定しないと、Telepy がデバイスから知ったネットワークを使い、このコンピューター自身も属しているものは除きます（自分の LAN をよそへ向けると切れてしまうため）。それでも向けたいときは指定してください。Telepy サーバー自身を含むネットワークでも問題ありません。サーバーのアドレスは元の経路のままなので、VPN が自分の接続を自分の中に向けることはありません。既定で対象になるのは、デバイス自身のインターフェースがつながっているネットワークだけです。クラウドのネットワークにあるデバイスは、ルーター経由でほかのサブネットにも届くことがよくあります。それらも指定するか、`--all` を使ってください。それ以外の通信（インターネットを含む）はこれまでどおりこのコンピューターから出ていくので、「自分の IP」を調べるサイトには元のアドレスが見えます。VPN が上がったときに `telepy vpn` もそう表示します。

**すべてをデバイス経由にする（`--all`）。** デバイスから外に出たいときに使います。デバイスのアドレスしか通さないサービスや、インターフェースがつながっている 1 つのサブネットだけでなく、デバイスが届くすべてのサブネットに用があるときです。サイトにはデバイスのアドレスが見えます。

- 2 つの経路（`0.0.0.0/1` と `128.0.0.0/1`）を VPN に向けます。デフォルト経路には一切触れないので、異常終了してもデフォルト経路を失うことはなく、Ctrl+C ですべて元に戻ります。
- Telepy サーバーへの通信は元の経路のままです（アドレスごとにホスト経路を 1 つ追加し、30 秒ごとに引き直します）。VPN 自身の接続がそこへ向かうからです。
- このコンピューターが直接つながっているネットワークはローカルのままです。プリンターもルーターもそのまま使えます。
- 実行中は IPv6 を拒否します。そうしないと、IPv6 を持つコンピューターはデュアルスタックのサイトへ VPN を迂回して自分のアドレスで出てしまいます。プログラムはすぐに IPv4 に切り替わります。
- **このコンピューターに接続してきた相手には、これまでどおり応答が届きます。** ほかの相手にサービスを提供しているコンピューターでは、そのままだと応答が VPN に吸い込まれ、相手に届きません。Telepy サーバー自身がまさにそうです。各デバイスのトンネルは外から入ってくる接続で、この VPN が通るトンネルも例外ではありません。そこで、このコンピューターが待ち受けているポートに接続しているアドレスごとに、来た道を戻るホスト経路を追加します。VPN の開始時にすでに接続している相手は先に、あとから来た相手は現れた時点で追加します（新しい相手の最初の接続は 1 秒ほど長くかかります）。その経路がある間は、このコンピューターからそのアドレスへの接続も VPN を通りません。相手の最後の接続が閉じてから 10 分後に経路を外します。
- DNS サーバーが自分のローカルネットワークにある場合、名前は引き続きそこで引かれます。公開 DNS サーバー（`1.1.1.1`）は、ほかの通信と同じくデバイスを経由します。
- ルーターの向こうにある、自分のネットワークの DNS サーバー（社内の、プライベートアドレスのものなど）には、デバイスからは届きません。`telepy vpn` は最初の問い合わせでそれに気づき（6 秒ほどかかります）、その旨を 1 行で知らせます。以後、そのサーバーは VPN を通らず、元の経路のままになります。
- ほかの理由でデバイスから問い合わせられない DNS サーバー（デバイス側のネットワークが遮断している、TCP での問い合わせを受け付けないなど）の代わりには、デバイス自身が名前を引きます。プログラムには `--dns-domain` のときと同じく 198.18.128.0/17 の代わりのアドレスが見え、接続するときに名前がデバイスへ渡されます。その旨を 1 行で知らせ、そのサーバーには 5 分ごとにもう一度試します。デバイスの sshd が名前を受け取れる必要があるので、carrier のない Mac デバイスではできません。

**両側が同じネットワークの場合。** デバイス側が 192.168.1.0/24 で、こちらも同じなら、丸ごと経路を向けると自分のネットワークが切れてしまいます。`telepy vpn` はそのネットワークを外し、代わりに Telepy が知っているホスト（`telepy lan scan` や `telepy lan add` のもの）を 1 台ずつ経由させます。こちら側で自分のコンピューター、ゲートウェイ、DNS サーバーに当たるアドレスは除きます。ほかのホストは自分で指定します：`telepy vpn box 192.168.1.50`。

**まず試す（`--check`）。** `telepy vpn box --check` は何も起動せず、管理者権限も要りません。何を経由させるか、何を外すかとその理由、何が元の経路のままかを表示してから、実際に SSH 接続を開き、デバイス経由でいくつかのホストに接続します。スキャンで開いたポートが見つかったホストと、`--probe ホスト:ポート` で指定したものです。これが通れば VPN も通ります。通らなければ、どのホストがどう失敗したかを表示します。

**SSH 鍵なしで（`--over proxy`）。** VPN は自分の SSH 接続の代わりに、Telepy のデバイスプロキシを通すこともできます：`telepy vpn box --over proxy`。各接続は Web のポート経由で Telepy に届き、これまでどおりデバイスの sshd が接続を開くので、デバイス側は何も変わりません。必要なのは `proxy:use`（とデバイスプロキシがオンであること）で、SSH 鍵は要りません。トンネルトークンはこの指定がなくても常にこの経路を使います。`--dns-domain` の名前は Telepy がデバイスのやり方で調べるため、Mac のデバイスでも `--dns-server` なしで使えます。デバイスの carrier には SSH の経路が必要なので、ここでは使いません。Telepy はこれをトンネル上のプロキシセッションとして記録し、サイトの同時接続数の上限（サイト設定 → **デバイスプロキシ** →「**認証情報とトンネルごとの接続数**」、既定は 128）が適用されます。`--check` も同じように使えます。

TCP は通り、DNS も通ります。デバイスの向こうの DNS サーバーへの問い合わせ（UDP 53 番）は TCP に変えて送ります。DNS サーバーはもともと TCP にも応じます。デバイスの carrier がなければ、ping とその他の UDP は通りません。SSH が運ぶのは TCP だけだからです。黙ってタイムアウトするのではなく、すぐに「フィルターされた」と返り、`telepy vpn` も最初に一度説明します。`--dns-domain` 以外の名前はローカルのままです。デバイスが Mac で carrier もないときは、`--dns-domain` に `--dns-server` が必要です。Apple の sshd は名前への接続を頼まれると SSH 接続全体を切ってしまうので、そのネットワークの DNS サーバー、アドレス（`telepy lan ls box` で一覧できます）、またはこのコンピューターの `/etc/hosts` を使ってください。アイドル状態の接続は、両端が保っている限り切れません（SSH を 1 時間放っておいても大丈夫です）。アクセスのルールは `telepy ssh` と同じで、`tunnels:read`、個人の SSH 鍵、そのデバイスで使えるアカウントが必要です。デバイスの sshd は TCP 転送を許可している必要があります（許可されていなければ `telepy vpn` が知らせます）。動いている間、Telepy はあなたをこのトンネルの SSH セッションとして表示します。

**接続の終わり方と、同時に持てる数**：プログラムが閉じた接続は、デバイス側でもすぐに閉じられます。片方向だけ閉じる（送り終えてから返事を待つ）場合もそのまま伝わるので、そういうプログラムも返事を受け取れます。片方が話し終えたあと、もう片方が 2 分間何も送らなければ、VPN はその接続を片付けます。Linux の NAT ルーターと同じ決まりです。両方向とも開いている接続には、この時間制限はありません。接続はどれも、このコンピューターの `ssh` の中でも 1 つ分の場所を使います。macOS と Linux では、`telepy vpn` が自分と ssh の開けるファイル数の上限を引き上げるので、数千本まで余裕があります。Windows の ssh が開けるファイルは 256 個までで、これは変えられません。そのため VPN が同時に運べる接続はおよそ 230 本です。超えた分の新しい接続はすぐに拒否され（その旨を 1 行で知らせます）、ほかの接続が閉じればまたつながります。`--over proxy` のときは間に ssh がなく、上限はデバイスプロキシのもの（既定 128 本、サイト設定で変更可）になります。相手がいつまでも閉じない接続は、相手が閉じるまで ssh 自身が持ち続けます。そうした接続で ssh がいっぱいになり、30 秒たっても空かないときは、`telepy vpn` が ssh を起動し直します。その時点で VPN を通っていた接続は切れ、プログラムがつなぎ直します。デバイスの SSH サーバーにも独自の上限があり、いっぱいなのがそちらのときは、その旨を別に 1 行で知らせます。デバイスの carrier が v2.38.0 以降なら、接続は ssh の転送をまったく通らず、ここに書いた ssh の上限はどれも当てはまりません。次の段落を見てください。

**デバイスの carrier：ping、UDP、同じ接続の中の TCP。** 「自動」または「Web ポート」の方法で追加したデバイス（と内蔵 SSH クライアントを使うデバイス）には、ログインするアカウントの `~/.ssh` に Telepy の carrier がもともとあります。デバイスに carrier があれば、`telepy vpn` は VPN が動いている間だけその `vpn-agent` を、同じ SSH 接続の中の別セッションで起動します（接続を共有できない Windows の OpenSSH では、もう 1 本接続します）。その接続の入出力だけで動き、ファイルは書かず、root も不要で、接続が終わると（Ctrl+C、接続の切断、`telepy` の強制終了）一緒に終わります。`--no-carrier` を付ければ使いません。増えること：

- **ping**：そのアカウントが root なしで ping できる場合（Linux は `net.ipv4.ping_group_range`、macOS は常に可）；
- **あらゆる UDP**（NTP、SNMP、syslog、UDP の LAN DNS…）をデバイスのアドレスから送ります；
- **`--dns-domain` の名前をデバイスが引きます**。デバイスが Mac でも使えます。
- **TCP 接続も同じ接続の中を通ります**（デバイスの carrier が v2.38.0 以降の場合）。接続ごとにこのコンピューターの `ssh` やデバイスの SSH サーバーの枠を 1 つずつ使うことがなくなるので、どちらの上限も関係なくなります（Windows の ssh の 256 ファイルも同じです）。VPN が接続を手放すと、相手がいつまでも閉じなくても、デバイス側ですぐに閉じられます。つながらなかった接続には理由が付きます（拒否された、デバイスから経路がない、応答がない）。この機能が使われているとき、`telepy vpn` は「TCP connections … go through it」と表示します。carrier が古い場合、TCP はこれまでどおり ssh の転送を通ります。デバイスの sshd が転送を制限している（`AllowTcpForwarding` がオフ、または `PermitOpen` がある）ときは、その決まりが効くよう TCP は sshd の転送のままにし、その旨を 1 行で知らせます。`telepy vpn` は起動時に、誰も使っていないポートへの接続をデバイスに頼んで判断します。

そのために何かをインストールすることはありません。デバイスに carrier がない、または以前のリリースの carrier のときは、`telepy vpn` がそう伝え、これまでどおり TCP と DNS だけを運びます。デバイスのサービスを設定し直すと（トンネルページの「デバイスから Telepy へ」タブ）新しい carrier になります。このコンピューターでは、エンジンは 127.0.0.1 のローカルポート経由でその接続につながります。このポートは、あなただけが読めるファイルにある使い捨てのトークンにしか応じません。

### デバイスのネットワーク上のブラウザー

```sh
telepy browse ports box                        # デバイス自身が提供しているもの：ポートと対応する URL
ID=$(telepy browse box http://192.168.1.1/)   # デバイスのネットワーク上でブラウザーを開き（browser:use）、その ID を表示する
telepy browse text "$ID" --selector main
telepy browse shot "$ID" -o router.png
telepy browse click "$ID" --text "Status"
telepy browse type "$ID" "#q" "uptime" --enter
telepy browse go "$ID" http://192.168.1.1/logs
telepy browse ls
telepy browse close "$ID"
```

`browse` は**スクリプト用ブラウザー**を操作します。デバイスの前に座っているかのようにブラウズする本物の Chromium で、デバイスの LAN、localhost、グローバル IP が見えます。ルーターの管理ページ、社内ダッシュボード、その IP や地域だけを許可するサイトなどに届きます。

- 操作は 1 回に 1 つで、それぞれ 30 秒までです。
- 各ブラウザーは完全な Chromium で、1 人あたりのセッション数の上限（サイト設定の「ユーザーあたりの AI セッション数」）に数えられます。スクリプトによる確認、スクリーンショット、小規模なスクレイピング向けです。大量のクロールに使うと、サーバーが泣きます。
- ブラウザーはアイドル時に自動で閉じます。
- すべての操作が AI アクティビティログに残ります。入力したテキストは、`--show` を付けない限り長さだけが記録されます。
- 本人確認（ステップアップ）を求めるトンネルは、これを拒否します。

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

## コマンド一覧

どのコマンドも `--server <url>` と `--token tpt_…`（または `TELEPY_URL` と `TELEPY_TOKEN`）を受け付け、その実行で使うサーバーと認証情報を選べます。色は `--color auto|always|never` で選べます。

<details>
<summary>すべてのコマンド、その働きと必要なスコープ</summary>

| コマンド | 働き | スコープ |
| --- | --- | --- |
| `telepy login <url>` | ブラウザーでサインイン。`--token` / `--with-token` でトークンを使ってサインイン、`--scope` と `--no-browser` は前述のとおり | — |
| `telepy logout` | サインイン情報を忘れる。ブラウザーでのサインインはサーバー側でも失効 | — |
| `telepy whoami` | 誰として、どのトークンまたはアプリで、スコープ、トンネル、有効期限 | — |
| `telepy password` | Telepy のパスワードを変更。`--keep-sign-ins` を付けない限り、アカウントにサインインしているブラウザーはすべてサインアウト | — |
| `telepy mfa` | 2 段階認証：設定の確認（`--json`）、`totp add`（`--no-qr`、`--save-codes`）、`totp remove`、`recovery-codes`（`--save-codes`）、`passkey add`（ブラウザーで） | — |
| `telepy admin users` | 管理者向け：アカウント一覧（`--pending`：承認待ちの申請、`--json`）、`create <名前>`（`--email`、`--admin`、`--role`、`--group`、`--google`、`--temporary-password`、`--expires`）、`reset-password <名前>`（`--temporary`、`--keep-sign-ins`）、`approve <名前>`、`decline <名前>`（`--reason`）。`telepy login` のみ、変更のたびにコードが必要 | — |
| `telepy ls` | トンネルとヘルス、遅延、アカウント、ラベル、グループ。`--label`、`--group`、`--online`、`--json` | `tunnels:read` |
| `telepy status <tunnel>` | 1 つのトンネル：ヘルス、グローバル IP と LAN のアドレス、稼働時間、デバイス情報と警告 | `tunnels:read` |
| `telepy ssh <target>` | デバイスに SSH。`-N`、`-L`、`-R`、`-D`、`-i`、`--ssh-opt`、`--via`、`--` のあとにコマンド | `tunnels:read` + 自分の SSH 鍵 |
| `telepy scp [-r] <from>… <to>` | scp でコピー。リモート側は `<tunnel>[@account]:<path>` | `tunnels:read` + 自分の SSH 鍵 |
| `telepy sftp <target>` | デバイスへの sftp を開く | `tunnels:read` + 自分の SSH 鍵 |
| `telepy rsync [rsync のオプション…] <from>… <to>` | 同じ ssh で rsync 同期。`--identity`、`--ssh-opt`、`--via` は rsync のオプションより前に | `tunnels:read` + 自分の SSH 鍵 |
| `telepy forward <target> <host>[:port]` | デバイスの向こうのポートをこのコンピューターに転送（`ssh -L`）。`--open`、`--local`、`--https` | `tunnels:read` + 自分の SSH 鍵 |
| `telepy vpn-service [status\|install\|remove]` | 任意のサービス。入れておくと `telepy vpn` の開始時に毎回管理者権限を取る必要がありません。`status`（既定）は何が入っていて何を使っているかを表示します | なし |
| `telepy config vpn-admin [ask\|touchid\|password\|service]` | このコンピューターで `telepy vpn` が管理者権限をどう取るかを表示・選択します（`ask` = 次回もう一度聞く。`touchid` は macOS のみ） | なし |
| `telepy vpn <target> [<network>…]` | Ctrl+C までデバイスの向こうのネットワーク全体に届くようにします（TCP と DNS、`--dns-domain` の名前、`--dns-server` で DNS を指定可。デバイスに carrier があれば ping と UDP も）。`--no-carrier` ならデバイスでは何も実行しません。切れたら自動でつなぎ直します。管理者権限が必要で、選んだ方法で取得します | `tunnels:read` + あなたの SSH 鍵 |
| `telepy config install` | デバイスを `~/.ssh/telepy.d/` の専用ファイルに入れ、`~/.ssh/config` の先頭から読み込む。トンネル名（1 アカウントだけなら `box@root`）か `--all`、`--print`、`--file`、ポートを一つに固定する `--via ssh` か `--via web`、`--take-over` | `tunnels:read` |
| `telepy config update` | そのファイルを Telepy に合わせて最新にする。`--check`、`--json`、`--take-over` | `tunnels:read` |
| `telepy config remove` | そのファイルからトンネルを外す。`--all` でファイルごと削除 | — |
| `telepy config tidy` | ssh の設定を簡略化。`--check`、`--wildcards`、`--yes`、`--file`。サインイン不要 | — |
| `telepy exec <targets> -- <command>` | 1 台以上のデバイスでコマンドを実行。`--label`、`--group`、`-u`、`--timeout`（デフォルト 60、最大 600）、`--wait-approval`、`--json` | `ssh:exec` |
| `telepy cp <from> <to>` | SFTP でデバイス（またはその奥のマシン：`<tunnel>/[login@]<host>:<path>`）とファイルをやり取り | `ssh:files` |
| `telepy sessions` | 自分のトンネルのライブセッション。ノート PC の ssh は、Telepy のどちらのポートから入ったかを `VIA` 列で示す | `tunnels:read` |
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
| `telepy lan rm <tunnel> <host>` | ID、アドレス、ラベルでホストを削除 | `tunnels:manage` |
| `telepy browse <target> [url]` | スクリプト用ブラウザーを開き、ID を表示（`browse open` と同じ） | `browser:use` |
| `telepy browse ls` / `go` / `text` / `shot` / `click` / `type` / `close` | このサインインで開いているブラウザーの一覧、または ID で 1 つを操作 | `browser:use` |
| `telepy api tokens` | 自分のトークンと呼び出しの集計 | — |
| `telepy api activity` | トークンと CLI のサインインによる呼び出し（[呼び出しログ](#呼び出しログ)を参照） | — |
| `telepy keys` | Telepy にある自分の SSH 鍵と、このコンピューターにあるのはどれか。`--json` | — |
| `telepy keys add [file]` | このコンピューターの鍵を追加：鍵を入力済みのキーのページが開くので、そこで確認。`--name`、`--device <target>` | — |
| `telepy keys check <target>` | `telepy ssh` が入れるかを段階ごとに確認。`--yes` でそのアカウント向けにデバイスのリストへ鍵を載せる。`--json` | `tunnels:read`（`--yes` は `ssh:exec`） |
| `telepy doctor` | サーバー、サインイン、スコープ、有効期限、手元の ssh ツール、バージョンを確認 | — |
| `telepy update` | telepy を更新。`--check`、`--to <version>` | — |
| `telepy uninstall` | 置いたものを一覧にしてから telepy を削除。`--dry-run`、`--yes`、`--purge`（ssh ホストも） | — |
| `telepy completions [shell]` | bash、zsh、fish、powershell、elvish の Tab 補完スクリプトを出力。シェルを省くと、どのファイルにどの行を追加するかを表示 | — |
| `telepy examples [topic\|command]` | トピック別（`forward`、`network`…）またはコマンド別（`lan wake`）の例。省くとトピックの一覧。`--output` を付けると各例の出力例も表示します。サインイン不要 | — |

</details>

### 終了コード

- 1 つのターゲットに対する `exec` と `run` は、リモートコマンドの終了コードで終了します。タイムアウトして強制終了された場合は 124、Telepy が拒否したか実行できなかった場合は 255 です。
- ターゲットが複数あるときは、どれかが失敗すると `exec` は 1 で終了します。
- `ssh`・`scp`・`sftp` は OpenSSH の終了コードで終了します。鍵の確認で OpenSSH の前に止まった場合は 1 です（理由が表示されます）。
- Telepy がサインインを受け付けない場合（HTTP 401：トークンの期限切れ、取り消し、誤り）は 3 で終了します。CI で「トークンを替える」を区別できます。
- 受け付けたが許可されない場合（HTTP 403：スコープ、機能、権限が足りない）は 4 で終了します。
- `vpn` は Ctrl+C で止めると 0、ライブセッションページで誰か（自分を含む）が終了を押したときは **5**、権限の取り消しや機能の無効化で接続が閉じられたときは 4 で終了します。5 はほかの意味では使わないので、VPN を見張っているプログラムは「止めるよう求められた」と「故障」を区別できます。systemd ユニットで `Restart=on-failure` を使うなら `RestartPreventExitStatus=4 5` を足し、シェルのループはこの 2 つで止めてください。止まるのは、終了が確かに自分の接続のものだったときだけです。つまり、自分の接続が切れたのと同じ瞬間に起き、終了されたセッションの長さが自分の接続とちょうど同じ場合です。それ以外はネットワークの切断として、これまでどおりつなぎ直します。
- Telepy からのその他のエラーは 1 で終了し、サーバーのメッセージを表示します。

## トークンとスコープ

### 4 つの入り口、4 つの鍵

![4 つの入り口：1 つを取り消しても他はそのまま](images/ja/ways-in.gif)

```
 このブラウザー ──────────────────── Web サインインセッション ───────────────────────────────┐
                                                                                             │
 スクリプト / CI ─────────────────── API トークン（スコープ · トンネル · 有効期限） ─────────┤
                                                                                             │
 あなたのコンピューターの telepy ─── CLI のサインイン（OAuth、コンピューターごとに 1 つ） ───├──▶ Telepy ──── トンネル経由の SSH ───▶ あなたのデバイス
                                                                                             │
 MCP アプリ ──────────────────────── OAuth の許可（このアプリを承認済み） ───────────────────┘

 API トークンを失効させると：
 スクリプト / CI ─────────────✂── （ただちに拒否され、開いている exec セッションは閉じる）
 このブラウザー、CLI のサインイン、MCP アプリ ── そのまま動き続ける
```

この図のライブ版は、API ページの **4 つの入り口**ボタンの先にあります。「もし…」スイッチを切り替えると、トークンの失効、CLI のサインアウト、アプリの切断、Web からのサインアウトが、それぞれ自分の経路だけを切ることが分かります。トークンごとの図は**あなたのトークン → しくみ**にあります。

### トークンにできること、できないこと

- **トークンはあなた自身です**：あなたのトンネル、そこで使えるアカウント、管理者があなたに設定した機能スイッチ、コマンドルールがすべてそのまま適用されます。あなたが持っている以上の権限は得られません。
- **アカウントを勝手には操作できません**：Web へのサインイン、トークンの追加作成、パスキーの追加はできません。パスワードと 2 段階認証は変更できますが（`telepy password`、`telepy mfa`）、そのたびに Web アプリと同じ証明を同じリクエストに添える必要があります。現在のパスワード、コード、最初の 2 段階目を設定するときはアカウントのパスワードです。開かれているのは許可リストにある REST ルートだけで、それぞれ 1 つのスコープが必要です。**トークンで呼べるもの**タブは同じリスト（`GET /api/auth/tokens/routes`）から作られているので、サーバーの動作と食い違うことはありません。
- **ほかの人のアカウントは管理できません**：管理者用のアカウントコマンド（`telepy admin users`）は、管理者自身のものも含めてすべてのトークンを拒否します。受け付けるのは `telepy login` のブラウザーサインインだけで、変更のたびにコードが必要です（[管理者：ターミナルからアカウントを管理する](#管理者ターミナルからアカウントを管理する)）。
- **SSH 鍵は追加できません**：鍵の一覧を読むことと、追加済みの鍵をデバイスのリストに載せること（`ssh:exec` が必要）はできますが、鍵の追加は Web で行います。`telepy keys add` がそのページを開きます。
- **ステップアップのトンネルには使えません**：本人確認を求めるトンネルは、MCP エージェントと同じようにトークンを拒否します。
- **期限は自分で選びます**：日数、日付、または**無期限**を選べます。無期限のトークンは誰かが取り消すまで使えるため、作成時に確認を求められ、一覧には常に印が付き、90 日間使われなかったときに Telepy が 1 回お知らせします（代わりに取り消すことはありません）。管理者向けのサイト設定は 2 つあります。「個人 API トークンを無期限にできる」（既定はオン。オフにすると新しい個人トークンには必ず期限日が必要）と、「API トークンの有効期間（日）」（設定すると新しいトークンはその日数以内に期限切れにする必要があり、前のスイッチに関係なく**無期限**は選べなくなります）です。作成済みのトークンは変わりません。失効はただちに反映されます。
- **管理者が止められます**：管理者は、全員・ロール・特定の 1 人に対して **API トークン**機能をオフにでき（**管理 → ユーザーとアクセス → 機能の権限**）、その人のトークンは動かなくなります。管理者があなたに対してオフにした他の機能（Web ターミナル、ファイルマネージャーなど）も、トークンからは 403 `feature_disabled` で拒否されます。
- **アカウントが無効になると一時停止します**：管理者があなたのアカウントを無効にすると、トークンと CLI のサインインは失効ではなく一時停止になります。無効の間は拒否され、有効に戻せばまた使えます。

### スコープ

| スコープ | どこで起きるか | トークンにできること | CLI コマンド |
| --- | --- | --- | --- |
| `tunnels:read` | Telepy 内のみ | トンネル一覧、状態、稼働時間、アカウント、生成された ssh config、ライブセッションの取得 | `ls`、`status`、`ssh`、`scp`、`sftp`、`config install`、`config update`、`sessions`、`lan ls` |
| `ssh:exec` | デバイスでシェル | exec セッションを開いてコマンドを実行（コマンドルールが適用されます）、録画とスニペットの読み取り | `exec`、`run`、`recordings`、`snippets` |
| `ssh:files` | デバイスで SFTP | すべての SFTP 操作 | `cp` |
| `network:scan` | デバイスからその LAN へ | LAN スキャン（MCP の `lan_scan`、スキャン用 REST ルート） | — |
| `browser:use` | ブラウザは Telepy、通信はデバイス経由 | デバイス経由のスクリプト用ブラウザー：MCP のブラウザーツールと `/api/browser/sessions*` | `browse` |
| `proxy:use` | デバイスから先へ接続、シェルなし | デバイスから出ていく接続。デバイスが届く任意の `host:port` へ（`/ws/proxy/`、プロキシアドレス） | `proxy`、`vpn` |
| `tunnels:manage` | Telepy 内のみ | トンネルの作成 / 変更 / 削除 / 共有、ラベル、LAN ホスト、セッションの終了（トークン専用） | `sessions end`、`lan add` / `rm` |

`tunnels:read` と `tunnels:manage` 以外は、トンネルのアカウントのどれかでデバイスにログインします。デバイスでシェルを開くのは `ssh:exec` だけです。Web では、権限を与える場所ならどこでも、名前の横にそのコードが出ます。

`tunnels:read` には、デバイスの背後にある LAN ホストの一覧も含まれます（`telepy lan ls`、`GET /api/reverse/lan/topology`）。

`ssh`・`scp`・`sftp` に必要なのは `tunnels:read` だけです。Telepy は ssh config を渡すだけで、その先はシステムの OpenSSH があなたの個人用 SSH 鍵でゲートウェイ経由でログインします。

### トンネルトークン

個人トークンはあなた自身です。ビルドサーバーや夜間ジョブには向きません。あなたが使えるすべてのトンネルが見え、あなたのアカウントが止まった日に一緒に止まるからです。**トンネルトークン**は、代わりに 1 本のトンネルに属します。（以前のバージョンではマシントークンと呼んでいて、API のパスは今もその名前です：`…/machine-tokens`。）

トンネルのページで作成します：**アクセス → トンネルトークン → トンネルトークンを追加**。作成できるのは、トンネルのオーナーと Admin 権限を持つ人だけです。

- **トンネルは 1 本**：見えるのも届くのもそのトンネルだけです。共有、グループ、ロールは関係ありません。
- **アカウントは 1 つ**：作成時にデバイスのアカウントを選び、ほかのアカウントではログインできません。あとでそのアカウントがトンネルから削除されると、トークンはまったくログインできなくなります。
- **自分のトンネルは必ず見えます**：すべてのトンネルトークンに `tunnels:read` が付きます。これがないと何もできないためです。
- **管理はできません**：`tunnels:manage` は持てず、鍵の変更、共有、削除、トークンの追加はできません。`browser:use`、`proxy:use` は選べますが、デバイスの先まで届くため、チェックを入れるとダイアログが知らせます。`proxy:use` では接続先をリストに限ることもできます。[デバイスを 1 つの接続先専用にする](proxy.ja.md#デバイスを-1-つの接続先専用にする)を参照してください。
- **ネットワークのスキャンはできません**：スキャンにはトンネルの所有者か Admin が必要で、トークンはそのどちらでもないため、`network:scan` は持てません。`ssh:exec` があれば、デバイス上でスキャナーを自分で実行できます。コマンドルールはいつもどおり適用されます。
- **MCP には使えません**：`/mcp` はトンネルトークンを受け付けません。MCP アプリは、サインインした人が OAuth で承認します（[mcp.ja.md](mcp.ja.md) を参照）。無人のシステムは `telepy` か REST API を使います。
- **誰のアカウントでもありません**：作成した人が退職しても無効になっても使えます。トンネルを削除すると取り消され、トンネルを管理できる人はいつでも取り消せます。
- **ステップアップのトンネルには発行できません**：人が操作しないシステムには第 2 要素がありません。
- **誰が作ったかが効くのは一度だけ**：オーナーが作ったものは、オーナーのアカウントがどうなっても影響を受けません。Admin 権限を持つ共有相手が作ったものは、その人が Admin を失う、共有から抜ける、無効になると止まります。Admin を外す人は残すものを選べ、以後はオーナーが管理します。
- **期限**の決まりは個人トークンと同じで、専用のサイトスイッチ「トンネルトークンを無期限にできる」（既定はオン）があります。
- **管理者**は「トンネルトークン」機能で、誰が作成できるかを決めます。全員に対してオフにすると、すべてのトンネルトークンが止まります。

外部システムが使うのは、みんなと同じ `telepy` です。

```bash
export TELEPY_URL=https://telepy.example.com
export TELEPY_TOKEN=tpt_…
telepy whoami                      # tunnel token of <トンネル>、logs in as <アカウント>
telepy exec -- uptime              # トンネル名は省略できます。見えるのは自分のトンネルだけです
telepy cp ./release.tar.gz :/tmp/  # :パス = そのトンネル
telepy vpn 10.0.5.0/24             # proxy:use が必要
```

トンネルトークンには自分のトンネルしか見えないため、`exec`、`status`、`run`、`proxy`、`vpn` ではトンネル名を省略でき、`cp` は `:パス` で指定できます（使えるトンネルが 1 本だけの人も同じです）。

`telepy ssh`、`scp`、`sftp`、`rsync`、`forward` は SSH を使い、個人の SSH 鍵が必要ですが、トンネルトークンにはありません。これらのコマンドはその旨を伝え、`exec`、`cp`、`proxy`、`vpn` を案内します。`telepy vpn` は使えます。自動で Telepy のデバイスプロキシを通るため（VPN の節の **SSH 鍵なしで** を参照）、トークンに `proxy:use` を付けてください。

トンネルトークンが行ったことはすべて記録されます。作成と取り消しはトンネルのログ、各リクエストはその行の**呼び出し**、コマンドとファイルは **AI アクティビティ**に残ります。

まとめて見るには **API** ページを開きます。「**トンネルトークン**」タブには、あなたが所有者または Admin であるすべてのトンネルのトンネルトークンが並び、「**アクティビティ**」タブにはその呼び出しがあなた自身のものと一緒に表示されます（「**トークンまたはサインイン**」で 1 つ選ぶと、その呼び出しだけになります）。

## スクリプト、CI、その他のクライアント

### CI で

API ページでトークンを作ります（**あなたのトークン → トークンを作成**）。ジョブに必要なスコープを選んでください。あとはサインインの代わりに、変数を 2 つ設定します。

```sh
export TELEPY_URL=https://telepy.example.com
export TELEPY_TOKEN=tpt_…
telepy exec --label env=prod -- uptime
```

コマンドごとに `--server` と `--token` を渡しても同じです。ランナーには何も保存されず、`CI` が設定されていれば CLI は更新を確認しません。

ファイルに入ったトークン（Docker や Kubernetes のシークレットなど）は、`--token-file /run/secrets/telepy` か `TELEPY_TOKEN_FILE` で読み込めます。末尾の改行はそのままで構いません。シェルの履歴に残さずにマシンへ保存するなら、パイプで渡します：`telepy login https://telepy.example.com --with-token - < token.txt`。トークンの期限が 7 日以内になると、実行のたびに stderr へ 1 回知らせます（stdout はスクリプト向けの形式のまま）。壊れる前に CI のログで気づけます。

### curl で

```sh
curl -H "Authorization: Bearer $TELEPY_TOKEN" https://telepy.example.com/api/reverse/server/dashboard
```

**トークンで呼べるもの**タブには、すべてのエンドポイントについて、ベース URL を埋めた `curl` があり、シークレットは `$TELEPY_TOKEN` になっています。一度エクスポートしておけば十分です。ページが本物のシークレットを再び表示することはありません。パス変数もシェル変数です（`$TUNNEL_ID`、`$ID`、`$HOST_ID`）。

### MCP クライアントで

```json
{ "mcpServers": { "telepy": { "url": "https://telepy.example.com/mcp", "headers": { "Authorization": "Bearer tpt_…" } } } }
```

`/mcp` では、トークンは OAuth アプリのトークンと同じように動作します。ツール、スコープ、トンネルの制限も同じです。ただし、あなたに対して **API トークン**と **MCP アプリ**の両方の機能がオンになっている必要があります。ツールについては [mcp.ja.md](mcp.ja.md) を参照してください。

## 呼び出しログ

個人用 API トークンや CLI のブラウザーサインインで行われたすべての REST リクエストが、読み取りも含めて記録されます。個人用トークンで行われたすべての MCP ツール呼び出しも同様です。MCP アプリのツール呼び出しは、もともと AI アクティビティログにあります。

拒否されたリクエストも記録されます。`token_route`、`token_scope`、そしてトークンのトンネル範囲外に対する `404` です。

1 行には、日時、誰か、どのトークンまたはアプリか、メソッドと**ルートのテンプレート**（クエリ文字列は含みません）、トンネル、ステータス、所要時間、IP が入ります。MCP の行は `MCP <tool>` で、ステータスは 200、ツールがエラーを返した場合は 400 とエラーの冒頭部分です。

### Web で

- **API → アクティビティ**には、自分の呼び出しが日ごとに表示されます。トークンや CLI のサインイン（どちらも**呼び出し**ボタンからここへ移動できます）、ステータス（OK / 4xx / 5xx）、メソッドで絞り込んだり、検索したりできます。
- **あなたのトークン**には、トークンごとに直近 24 時間と 7 日間の呼び出し数、エラー数、合計が表示されます。古いログの行が消えても、合計（`call_count`）は数え続けます。
- 管理者は、管理セクションの**サイト全体の活動 → API アクティビティ**で全員分を見られ、人で絞り込めます。「ユーザーを管理」ダイアログからもリンクされています。

スクリプトからも同じ一覧を読めます：`GET /api/auth/tokens/calls?scope=mine|all&token_id=&grant_id=&user_id=&username=&status=&method=&limit=&before=`。

### ターミナルで

```sh
telepy api tokens                          # 自分のトークン：スコープ、有効期限、最終利用、24 時間 / 7 日の呼び出し数、エラー
telepy api activity                        # トークンと CLI のサインインによる直近 50 件の呼び出し
telepy api activity --api-token ci --status 4xx --since 2h
telepy api activity --method DELETE --limit 200 --json
telepy api activity --follow               # tail -f のように、2 秒ごとに新しい呼び出しを表示。Ctrl+C で終了
telepy api activity --all --user bob       # 管理者：全員分、または特定の 1 人分
```

`telepy api activity` は一覧を新しい順に表示します。ローカルタイムゾーンでの時刻、トークンまたはアプリ、メソッド、ルート、トンネル、ステータス、所要時間、IP です。絞り込みは次のとおりです。

- `--api-token <name|id|prefix>`：1 つのトークンの呼び出しだけ。グローバルの `--token` はすでにサインインの上書きに使われているので、別の名前になっています。
- `--status ok|4xx|5xx|error` と `--method GET…|MCP`。
- `--since 30m|2h|7d|<RFC 3339>`。
- `--limit N`：デフォルト 50、最大 1000。古いページは `before` で取得します。
- `--all` / `--user <name|id>`：管理者向けの表示です。それ以外の人には「Only admins can see other people's API activity」と表示されます。
- `--follow`：直近の呼び出しを古い順に表示し、その後は新しい呼び出しが来るたびに表示します（2 秒ごと。`--json` なら 1 行に 1 オブジェクト）。自分自身のポーリングは表示されないので、自分の姿をひたすら眺め続けることにはなりません。

`telepy api tokens` は、トークンごとの同じ集計付きでトークンを一覧します。トークンと CLI のブラウザーサインインは、追加のスコープなしでこの 2 つのエンドポイント（`GET /api/auth/tokens`、`GET /api/auth/tokens/calls`）を読めます。トークンの作成と失効は、引き続き Web でしかできません。

### ほかに記録されるもの、保存期間

- トークンで行った書き込み（共有、ラベル、LAN ホスト、セッションの終了など）は、そのトンネルの**ログ**にも `token_call` の項目を残します。
- ログの行はバックグラウンドでまとめて書き込まれます。キューが満杯のときは呼び出しを破棄して件数だけ数え、リクエストを待たせることはありません。
- 呼び出しは 1 件ごとに行と時刻を持ち、まとめられることはありません。行は 90 日間保持され、削除されたユーザーの分は一緒に消えます。
- トークンやサインインごとに最新 20,000 行（サイト設定）を保持します。忙しいトークン（毎秒ポーリングするトンネルトークンなど）が押し出すのは自分の古い行だけで、ほかの人の行には影響しません。古い成功した読み取りから消え、失敗と変更が最後まで残ります。
- 件数はこの明細に依存しません。アクティビティ一覧の上の「**呼び出し数**」とトークンごとの要約は、1 時間ごとの集計（400 日間保持）を読みます。期間（24 時間から 90 日）を選ぶと、呼び出しと失敗の推移と、よく呼ばれるルートが分かります。
- 管理者は**サイト設定 → 登録と鍵**で 3 つの上限を決めます。トークンごとの行数、サイト全体の行数、1 時間ごとの集計の日数です。あるトークンが自分の上限に達しても、消えるのはそのトークン自身の古い行だけで、アクティビティページには明細がいつまでさかのぼれるかが表示されます。サイト全体の上限に達すると、誰のものかに関係なく最も古い行から消え、「**すべての API アクティビティ**」が管理者に引き上げを促します。
- 呼び出しログはハッシュチェーンではありません。量が多く、1 人分の行を消すとチェーンが壊れてしまうためです。**ログ**にある `token_call` イベントのほうはハッシュチェーンでつながっています。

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
| `TELEPY_NO_UPDATE_CHECK=1` | 1 日 1 回の新しいリリースの確認をしない |
| `TELEPY_NO_KEY_CHECK=1` | `ssh` / `scp` / `sftp` / `forward` の前に鍵を確認しない。`--no-check` と同じ |
| `TELEPY_RELEASES_URL` | リリースページのミラー。更新の確認と `telepy update` で使う |
| `TELEPY_RELEASE_KEYS` | 内蔵の鍵の代わりに信頼するリリース公開鍵（署名し直すミラー向け） |
| `TELEPY_NO_MASCOT=1` | `login` と `doctor` の横に Tapi を表示しない |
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
- **`Permission denied (publickey)`**：`telepy keys check <tunnel>[@account]` を実行すると、鍵がどの段階で断られているか（Telepy が知らない、期限切れ、デバイスのそのアカウントにない、ステップアップが必要…）が分かり、`--yes` で直せるものは直します。`telepy ssh` も最初に同じ確認をします。Web ではトンネルの **SSH 設定**ダイアログでも確認できます（「鍵でログインできるか確認する」）。
- **ssh が「connection is not using a post-quantum key exchange algorithm」と警告する**：OpenSSH 10.1 以降は、最後につながった SSH サーバーに耐量子鍵交換がないと、このような 3 行を表示します。Telepy では、これはデバイス自身の SSH サーバーのことで、Telepy のことではありません。Telepy の SSH ポートは耐量子鍵交換に対応していて、警告が指しているのは最後の区間、つまりあなたのコンピューターからデバイスの sshd までです。デバイスの OpenSSH を 9.0 以上にすれば出なくなります（`KexAlgorithms` でこの種のアルゴリズムを外していないかも確認してください）。`telepy vpn` はこの 3 行を、同じ内容の 1 行に置き換えます。これは警告であってエラーではありません。接続はそのまま使え、暗号化もこれまでどおりです。
- **`telepy vpn` が「DNS server … can't be asked through the device」と言う**：コンピューターがその DNS サーバーへ送った問い合わせが VPN に入り、デバイスはそこから答えをもらえませんでした。行の後半が、そのあとどうなるかを示します。そのサーバーは自分のネットワークに残る（もともと自分側のものだった）、デバイス自身が名前を引く、または打つ手がなく、そのサーバーに尋ねた名前は解決できない、のどれかです。最後の場合は、デバイスから届く DNS サーバーを設定するか、デバイスに Telepy の carrier を入れて（「自動」の方法でサービスを設定し直す）、DNS を UDP のままデバイスから送ってください。
- **Telepy のどちらのポートにも届かない**：telepy はそれぞれが何を返したかを示します。HTTPS しか通らないネットワークでも Web ポートには届くので、両方だめならたいていはサーバー自体が止まっているか、ここから届きません。`telepy doctor` がサーバーを確認します。`--via ssh` や `--via web` を付けていれば、そのポートしか試しません。
- **403 `token_scope`**：このコマンドに必要なスコープがトークンにありません（[スコープ](#スコープ)を参照）。そのスコープを持つトークンを作るか、`--scope` を付けてサインインし直してください。
- **403 `token_route`**：そのエンドポイントはトークンにはまったく開かれていません。アカウント、2 段階認証、トークン自体の管理は Web でしかできません。
- **Web では見えるトンネルで 404 になる**：そのトークンは別のトンネルに限定されています。
- **403 `feature_disabled`**：管理者がその機能をあなたに対してオフにしています。トークンにも Web と同じ答えが返ります。
- **トンネルがトークンや `browse` を拒否する**：本人確認（ステップアップ）を求めるトンネルです。トークンやスクリプト用ブラウザーは本人確認ができないので、そのトンネルは Web から使ってください。
- **アカウントを無効にされてから何もかも拒否される**：トークンと CLI のサインインは、失効ではなく一時停止しています。管理者がアカウントを有効に戻せば、また使えます。
- **`exec` がコマンドルールで止まる**：ルールがコマンドを承認待ちにしています。`--wait-approval` を付けると待ち続けます（最大 10 分）。
- **`telepy update` がバイナリーを置き換えられない**：telepy があるフォルダーへの書き込み権限が必要です（`/usr/local/bin` なら `sudo telepy update`）。`cargo install` や Homebrew でインストールした場合は、そちらで更新してください。
- **「Only admins can see other people's API activity.」と出る**：`--all` / `--user` を外せば、自分の分を見られます。

## メンテナー向け：リリースのビルド

<details>
<summary>GitHub リリースが CLI をビルドし、署名して添付するまで</summary>

GitHub リリースを公開すると（`gh release create v2.7.0 …`）、`.github/workflows/release-cli.yml` が動きます。

1. そのタグから 5 つのターゲットをビルドします。`TELEPY_VERSION` には、先頭の `v` を除いたタグが入ります。
2. 各ビルドにスモークテストを行います。`telepy --version` がそのバージョンを表示しなければなりません。
3. ファイルの来歴を証明し、それぞれの `.sha256` と一緒にリリースへ添付します。
4. `RELEASE_SIGNING_KEY` secret（OpenSSH の ed25519 秘密鍵）で署名した `SHA256SUMS` を加えます。この secret がなければ、release ジョブは失敗します。

Actions タブから workflow を手動で実行することもできます。タグを指定すると、既存のそのリリースにファイルを（再）添付します。指定しなければ試験ビルドとなり、ファイルはその実行の artifacts に残るだけです。

バージョン刻印より前のタグ（`v2.8.0` など）にも同じ方法でビルドを付けられ、その CLI は Cargo.toml の `0.1.0` を報告します。`v2.8.0` 以降のすべての Telepy リリースには、そこからビルドした CLI が含まれ、CLI 専用のタグはありません。

</details>
