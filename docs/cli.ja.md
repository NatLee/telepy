# `telepy` コマンドラインと個人用 API トークン

<p align="center"><a href="./cli.md">English</a> | <a href="./cli.zh-TW.md">繁體中文</a> | <b>日本語</b></p>

`telepy` は、ターミナルから使う Telepy です。トンネルの一覧表示、`ssh`・`scp`・`sftp` でのデバイスへの直接接続、1 台またはラベルの付いた全デバイスでのコマンド実行、ファイルのコピー、ライブセッションの確認と終了、ターミナル録画の再生、ツールボックスのスニペット実行ができます。`uptime` 1 回のためにブラウザーを開くのは大げさだ、と感じる人向けです。

スクリプトや CI も同じコマンドを使います。ブラウザーでサインインする代わりに、**個人用 API トークン**を持たせます。

トークンと CLI のサインインは、どちらも Web の **API** ページ（サイドバーの「連携」→ API）で管理します。タブは 4 つです。

- **CLI のサインイン**：`telepy login` を実行したすべてのコンピューター。
- **あなたのトークン**：トークンの作成、確認、失効。
- **トークンで呼べるもの**：すべてのエンドポイントを、そのままコピーできる `curl` と対応する `telepy` コマンド付きで。
- **アクティビティ**：トークンと CLI のサインインが行ったこと。

このページではインストールとサインインを説明します。ほかの内容はそれぞれ別のページにあります。

- [普段使うコマンド](cli-commands.ja.md)：トンネルの検索、SSH、自分の SSH 鍵と `~/.ssh/config`、コマンドの実行、ファイルのコピー、LAN ホスト、ポートフォワーディング、コマンドページ。
- [デバイスのネットワーク](cli-vpn.ja.md)：`telepy vpn` と `telepy browse`。
- [トークン、スクリプト、呼び出しログ](cli-tokens.ja.md)：トークンにできること、スコープ、トンネルトークン、CI、curl、MCP クライアント、呼び出しログ。
- [コマンド一覧](cli-reference.ja.md)：コマンドと必要なスコープ、終了コード、環境変数、トラブルシューティング、リリースのビルド。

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
try { $k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey("Environment"); $raw = [string]$k.GetValue("Path", "", "DoNotExpandEnvironmentNames")
if (@($raw -split ";" | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd("\") }) -notcontains $dir) { $k.SetValue("Path", ((@($raw.TrimEnd(";"), $dir) | Where-Object { $_ }) -join ";"), "ExpandString"); [Environment]::SetEnvironmentVariable("TelepyPathRefresh", "1", "User"); [Environment]::SetEnvironmentVariable("TelepyPathRefresh", $null, "User") } } catch { Write-Warning "Could not add $dir to your PATH ($_); run telepy as $dir\telepy.exe" }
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

Rust 1.89 以降が必要です。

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

telepy が管理者しか変更できないフォルダーにある場合（インストールコマンドが置く `/usr/local/bin` がそうです）も、`telepy update` とだけ打てば大丈夫です。sudo がパスワードを尋ねるかもしれないことをダウンロードの前に伝え、sudo を通すのは最後の差し替えだけです。その差し替え側でも、署名と SHA-256 をもう一度確かめます。パスワードを入れなかったり間違えたりしても、何も変わりません。パスワードを入力できる人がいない場所（スクリプトや cron）ではダウンロードの前に止まるので、root で `sudo telepy update` を実行してください。`cargo install` や Homebrew でインストールした telepy は、それらのツールに任せます。Windows では実行中のファイルを削除できないので、古い `.exe` の名前を変えておき、次回の実行時に片付けます。

リリースビルドは、新しいリリースが出ていないかも自分で確認します。

- 1 日に 1 回まで、バックグラウンドで、2 秒のタイムアウト付き。
- stderr がターミナルで、`CI` が設定されていないときだけ。
- 新しいものがあれば、コマンドが成功したあとに 1 行で知らせます。

`TELEPY_NO_UPDATE_CHECK=1` でオフにできます。`TELEPY_RELEASES_URL` を使うと、確認と `telepy update` の両方を `https://github.com/NatLee/telepy/releases` のミラーに向けられます。最新のタグは `/latest` のリダイレクトから読むので、GitHub API のレート制限は関係ありません。

`telepy doctor` はバージョンと、新しいものが出ているかどうかを表示します（警告であり、失敗にはなりません）。自分でビルドした telepy は、自分からは確認しません。

### telepy CLI を削除する

ここで削除するのは `telepy` コマンドで、トンネルではありません。トンネルは Telepy に残り、このコンピューターで動いているものも動き続けます。トンネルの削除には `telepy rm <tunnel>` か Web を使います。トンネルを、それが動いているデバイスから外す方法は [Linux・macOS](./device-join.ja.md#削除する) または [Windows](./device-join.ja.md#先に試す残るもの削除) を参照してください。

```sh
telepy uninstall --dry-run   # 一覧だけ：何が消えて何が残るか
telepy uninstall             # 一覧を出し、ssh 設定の扱いを聞いてから「Remove …? [y/N]」
```

`telepy uninstall` は何かに触れる前に、CLI がこのコンピューターに置いたものをすべて一覧にします。ssh ホストは 1 台ずつ 1 行で、ほかにサインイン、設定フォルダー、`~/.ssh/telepy` の作業ファイル、Telepy VPN サービス、シェルの起動ファイルにある補完の行、telepy 本体が並びます。

ssh 設定は 2 通りから選べます。既定の**残す**では、ホストはそのまま残り、サーバーのブロックから `telepy _carrier` の段を外して Telepy の SSH ポートに直接つなぎます。CLI がなくなっても `ssh <デバイス>` や VS Code はそのまま使えます。**削除**（`r`、または `--purge`）は `~/.ssh/telepy.conf`、`~/.ssh/telepy.d` のファイル、`~/.ssh/config` の Include と Telepy のブロック、`~/.ssh/telepy_known_hosts` を消します。自分で書いた行は残ります。このコンピューターのトンネルが最後のファイルで Telepy を確認している間は（1 行のコマンドで追加した Windows PC がそうです）、それも残します。変更したファイルには `.bak` が残ります。

Web からの CLI サインインは最後にサーバー側で取り消します。API トークンは API ページで取り消すまで有効です。VPN サービスと `/usr/local/bin` の telepy には管理者権限が要るので、sudo（または Windows の確認）が聞いてくることがあります。VPN サービスを外せなかったときは CLI も残すので、もう一度実行できます。Homebrew や `cargo install` で入れた telepy は、それらのツールに任せます。`--yes` なら確認しません。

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

コマンドとオプションに加えて、トンネル名、アカウント（`box@` の後に Tab）、`--label`、`--group`、`telepy run` で使うツールボックスのスニペット、`cp` / `scp` のデバイス側（`box:`）、デバイスの先にある LAN のホスト（`ssh box/`、`cp box/`、`forward box`、`lan show box` の後に Tab）も補完します。Tab を押すたびに telepy が呼ばれ、設定ディレクトリの小さなキャッシュから答えます。サーバーへの問い合わせは多くても 30 秒に 1 回で、待つのは長くて 2 秒です。サーバーに届かないときに遅くなるのはその 1 回だけで、あとはキャッシュの名前が出てきます。サインアウトするとキャッシュも消えます。補完できるのは名前までで、どのデバイスを再起動するつもりだったかは補完してくれません。

古いシェルについて：bash の行は macOS 付属の bash 3.2 でも動きます（そこでは `source <(…)` が黙って何もしないので `eval` を使います）。`~/.zshrc` が zsh の補完システムを読み込んでいなければ、zsh の行が読み込みます。素の `sh`、`dash`、BusyBox の `ash`（OpenWrt）にはプログラム可能な補完がないので、追加するものはありません。Tab はこれまでどおりファイル名を補完します。PowerShell は 5.0 以降が必要です。

### 色

ターミナルでは、いくつかの箇所に色が付きます。`ls` と `status` のトンネルの状態（オンラインは緑、低下は黄、オフラインは薄字）、`doctor` の ✓ / ✗ / !、複数のデバイスで `exec` したときの各デバイスのプレフィックスと終了コード、`api activity` の HTTP ステータスコード、そして `--help` です。使うのは基本の 16 色と太字・薄字だけなので、ターミナル自身の配色に従い、古いターミナルでも読めます。デバイス自身の出力（`exec` の出力）は手を加えずにそのまま流します。

次の場合は色を付けません。

- 出力がパイプやファイルのとき（`telepy ls | grep …` はプレーンテキストを受け取ります）
- `NO_COLOR` が設定されているか、`CLICOLOR=0` のとき
- `TERM` が `dumb`、または設定されていないとき（cron や一部のサービス）
- Windows のコンソールを ANSI モードにできないとき（Windows 10 より前）。制御コードではなくプレーンテキストを出力します

`--color always`（または `CLICOLOR_FORCE=1`）ならパイプにも色を付けます（`less -R` と組み合わせるときなど）。`--color never` はその回だけ色を消します。環境変数よりオプションが優先されます。

**URL はクリックできます。** ターミナルのハイパーリンクに対応していると分かっているターミナル（VS Code、iTerm2、WezTerm、Ghostty、kitty、Alacritty、foot、Windows Terminal、Konsole、GNOME Terminal などの VTE ターミナル）では、telepy が表示する URL はリンクになり、Cmd または Ctrl を押しながらクリックすると開きます。括弧の中の URL でも、括弧やその後の句点は URL に含めません。見える文字はどちらでも同じです。telepy が表示する文の中では、長い URL を 2 行に分けることはありません。URL だけの行にそのまま表示し、折り返しはターミナルに任せるので、どのターミナルでも URL 全体をクリックまたはコピーできます。ラベルの横に並ぶ値（`telepy status` や `telepy doctor` の一覧）や、telepy が描き直す画面（メニュー、`telepy examples`）では、長い URL が 2 行になることがあります。URL がリンクになるターミナルでは、どちらの行からも URL 全体が開きます。それ以外のターミナルや tmux・screen の中では URL はプレーンテキストのままで、URL を自分で見つけるターミナルならそのままクリックできます。telepy が知らないが対応しているターミナルでは `FORCE_HYPERLINK=1` でオンに、`FORCE_HYPERLINK=0` でオフにできます。色と同じく、リンクはパイプやファイルには出さず、`--color never` のときも出しません。

**2 つの形式：人が読む用と、スクリプトが読む用。** ターミナルでは、telepy は読みやすいように並べます。`doctor`、`status`、`whoami` は小さなグループに分け、ラベルを 1 列にそろえます。時刻はこのコンピューターのタイムゾーンで、どれくらい前かも添えます。コマンドの結果の前には ✓ / ! / ✗ を付け、サーバーを待つ間はスピナーを出します。文はウィンドウの幅（最大 100 桁）で折り返し、文中のコマンドは 1 行にまとめたままにするので、そのままコピーできます。表が広すぎるときは `…` で切ってウィンドウに収めます。それでも収まらない場合、`api activity` のような長い一覧は重要度の低い列を省き、どの列を省いたかを表の下に示します。それでも列が多すぎる表（80 桁のウィンドウでの `api tokens` など）は、ターミナルに 1 行を 2 行へ折り返させる代わりに、1 件ずつ小さなブロックで表示します。`--help` もウィンドウの幅に合わせ、`telepy --help` のコマンド一覧は用途ごとにまとめてあります。出力がパイプやファイルに向かうときは、どのコマンドも安定した形式で出力します。グループ分けも折り返しも切り詰めもせず、時刻はサーバーが返したまま、スピナーもありません。これはスクリプトがずっと読んできた形式で、変わっていません。`--plain`（または `TELEPY_PLAIN=1`）を付けるとターミナルでもその形式になります。`--json` があるコマンドなら、解析にはそれがいちばん確実です。

**名前はターミナルに細工できません。** トンネル、ラベル、LAN ホスト、アプリの名前は他の人が付けたもので、ターミナルは制御文字のとおりに動きます。エスケープシーケンス 1 つで画面を消したり、すでに表示された行を書き換えたり、ウィンドウのタイトルを変えたりできます。telepy は、Telepy から届いたすべての文字列について、表示や保存の前にこれらの文字（と、文字の並びを逆にしたり隠したりする不可視文字）を取り除きます。表のセルは必ず 1 行なので、名前で偽の行を作ることもできません。そのまま残すのは 2 つだけです。`exec` や `run` で実行したコマンドの出力（`ssh` と同じく、デバイス自身の出力です）と、デバイス上のパスです。

### 言語

telepy は英語、繁体字中国語（`zh-TW`）、日本語（`ja`）で話します。`--help`、`telepy examples`、メニュー、コマンドの表示、そしてエラーもです。エラーは次に何をすればよいかも伝えます。言語はコンピューターに合わせます。最初の `telepy login` で一度だけ聞かれ（`TELEPY_LANG` を設定しているとき、`--with-token` を付けたとき、パイプの中では聞かれません）、あとからいつでも変えられます。

```sh
telepy language            # メニューから選ぶ
telepy language ja         # すぐに日本語へ
telepy language auto       # またこのコンピューターに合わせる
TELEPY_LANG=en telepy ls   # この 1 回だけ
```

次の場合は英語のままです。

- 出力がパイプやファイルのとき、または `--plain` や `--json` を付けたとき。スクリプトはどのコンピューターでも同じ文字を読みます
- ターミナルが文字を表示できないかもしれないとき。文字セットが UTF-8 でない、`TERM` が `linux`（Linux マシン自身のテキストコンソール）か `dumb`、またはシステムの言語が異なる古い Windows コンソールです。`TELEPY_LANG` を設定すれば、それでも表示します
- コンピューターの言語がそれ以外のとき。簡体字中国語のコンピューターでは繁体字中国語になります

文字の代わりに四角が並ぶなら、フォントにその文字がありません。`telepy language en` と入力してください（この 1 行は、読めるようにわざと英字だけにしてあります）。コマンド、オプション、パス、スコープはどの言語でも同じで、デバイスやサーバーが返す文もそのままです。Tab 補完の説明は英語です。このドキュメントの出力例は英語版です。

## サインイン

```sh
telepy login                                            # サーバーのアドレスを尋ねる。Enter で前回のサーバー
telepy login https://telepy.example.com                 # ブラウザー：OAuth + PKCE、ループバックへのコールバック
telepy login https://telepy.example.com --scope "tunnels:read"            # すべてより少ない権限だけを求める
telepy login https://telepy.example.com --no-browser    # ブラウザーを開かず、サインイン用の URL を表示する（承認はこのコンピューターで）
telepy login https://telepy.example.com --device        # コードでサインイン。SSH 越しなど、どの端末からでも承認できる
telepy login https://telepy.example.com --no-device     # SSH 越しでもコードは使わない
telepy login https://telepy.example.com --token tpt_…   # 個人用 API トークン（API ページ → あなたのトークン）。--with-token でも可
telepy whoami                                           # 誰として、どのトークン / アプリで、スコープ、トンネル、有効期限
telepy logout
```

アドレスを省略すると、ターミナルでは入力を求められます。ブラウザーのアドレスバーにあるとおりに入力してください（ページ全体のアドレスを貼り付けてもかまいません）。打ち間違えたら、もう一度尋ねます。前回サインインしたサーバーが既定値になり、`telepy logout` のあとも覚えています。スクリプトでは何も尋ねません。アドレスをコマンドに書いてください。

先に `telepy login` を実行しておく必要はありません。ターミナルでは、サインインが必要なコマンドが、サインインしていないとき、保存されたサインインが見つからないとき、有効期限が切れたときに、その場でサインインするかどうかを尋ね、サインインが済むと入力したコマンドをそのまま続けます。

```
$ telepy ls
telepy.example.com へのサインインの有効期限が切れました。今すぐサインインし直しますか？ [Y/n]
```

尋ねるのはコマンドが何かをする前で、「いいえ」と答えればいつものエラーになります。スクリプトには尋ねません（ターミナルがない、`--json`、`--plain`、CI、または `--token` / `TELEPY_TOKEN` でトークンを渡した場合）。これまでどおり、そのエラーと終了コードが返ります。ついさっき取り消されたばかりで、アクセストークンがまだ有効なサインインは、コマンドの最初のリクエストで初めて分かり、そのときはこれまでどおり失敗します。

ブラウザーでのサインインは、CLI が普段使う権限（`tunnels:read ssh:exec ssh:files network:scan browser:use proxy:use tunnels:join`）を求めます。どれを許可するかは承認ページで選べます。`telepy join` でマシンをアカウントに加えられる `tunnels:join` は、最初はチェックが外れています。最初は求めないものが 2 つあります。誰がトンネルを使えるかを決める `tunnels:share` と、トンネルを削除する `tunnels:delete` です。ブラウザーでサインインしていれば、それが必要なコマンド（`telepy share add` や `telepy rm` など）をターミナルで実行したときにサインインし直して求め、承認ページで確認してからチェックできます。トークンを使う場合、ターミナルでない場合、`--yes` を付けた `telepy share …` の場合は、そこで止まって何が足りないかを伝えます。共有を一覧するだけの `telepy share ls` は、なくても使えます。その場合はログインアカウント、期限、グループ自体の行が省かれ、理由が表示されます。古いサーバーがまだ知らないスコープは自動的に省かれます。各スコープでできることは[スコープ](cli-tokens.ja.md#スコープ)を見てください。

承認すると、ブラウザーは Telepy の「サインイン完了」ページに移ります。CLI に今できることと、試せるコマンドがいくつか表示されます。見た目は**サイト設定 → サインイン**にある承認ページの設定に従います。このページがない古い Telepy サーバーでは、CLI 自身が描く小さなページが表示されます。

### コードでサインイン

ふだんのサインインは、このコンピューターに戻ってきます。承認ページが、telepy がここで開いたポートに結果を渡すからです。SSH で入っているときや、デスクトップのないコンピューターでは、それをするブラウザーがここにありません。そこでコードでサインインします（OAuth の device authorization grant、RFC 8628 です）。

```text
$ telepy login https://telepy.example.com --device
To approve the CLI, open this address on any device and enter the code:

  https://telepy.example.com/oauth/device

  Code: BCDF-GHJK

Waiting for approval… (Ctrl+C to stop)
✓ Signed in to https://telepy.example.com as alice (credentials in the config file).
```

スマートフォンやノート PC でそのアドレスを開き、まだなら Telepy にサインインして、コードを入力します。あとはいつもの承認ページと同じく、CLI に許可することを選びます。承認すると、数秒でターミナル側のサインインが終わります。コードは 1 回だけ使え、10 分で無効になります。

- **自動で選ばれます**：`--device` がなくても、SSH 接続らしいとき（`SSH_CONNECTION` か `SSH_TTY` がある）、または Linux と BSD でデスクトップがないとき（`DISPLAY` も `WAYLAND_DISPLAY` もない）は、`telepy login` はコードを使い、その理由を 1 行で伝えます。`BROWSER` が設定されていればブラウザーがあるものとみなします。VS Code Remote はこれでアドレスを手元のコンピューターに送り返すので、そこではふだんのサインインが使えます。`--device` はどこでもコードを使い、`--no-device` は決して使いません。`--no-browser` の意味は変わりません（ふだんのサインインで、承認はこのコンピューター、ブラウザーは開かない）。
- **管理者がオンにするまではオフです**。場所は**サイト設定 → サインイン**です。オフのサーバーでは、ふだんのサインインのまま、承認はこのコンピューターで行う必要があると伝えます。`--device` を付けたときは、そう伝えて止まります。
- **入力するのは、自分のターミナルに今出たコードだけ**：誰かからコードやリンクが送られてきて承認を頼まれたら、それはあなたのアカウントに入ろうとしている人です。承認ページにも同じ注意が出て、リクエスト元の場所とあなたの場所が並べて表示されます。
- **信頼は少し控えめです**：CLI が名乗るコンピューター名は確かめようがないので、コードでのサインインが「同じコンピューター」の以前のサインインを置き換えることはありません（下にある 1 人 10 件の上限はそのまま数えます）。`telepy admin users` も実行できません。`tunnels:share` も持てません。共有したものは、サインインを取り消しても残るからです。そのコンピューターから共有するときは [API トークン](cli-tokens.ja.md#トークンでトンネルを共有する)を使ってください。

### CLI のサインインは MCP アプリではありません

ブラウザーでのサインインは MCP アプリと同じ OAuth の承認を使うので、承認ページにも見覚えがあるはずです。それでも CLI は MCP アプリではありません。

- **API** ページの **CLI のサインイン**に、コンピューターごとに 1 件表示されます（コードでのサインインはサインインごとに 1 件）。その呼び出しは API アクティビティに入ります。MCP アプリの一覧には現れません。
- サインアウトはそこか、`telepy logout` で行います。
- 同じコンピューターで `telepy login` をもう一度実行すると、以前のサインインを置き換えるか尋ねられます（コードでのサインインは別です。前の節を参照）。
- CLI のサインインは 1 人あたり最大 10 件です。11 件目を作ると、最も長く使われていないものがサインアウトされます。
- ブラウザーでのサインインは **MCP アプリ**機能に従い、管理者はこれをオフにできます（**管理 → ユーザーとアクセス → 機能の権限**）。トークンはそれとは関係なく使えます。

### サインイン情報の保存場所

CLI はアクセストークンとリフレッシュトークンを保存します。

- **macOS**：キーチェーン。Apple の `security` ツールを通して読み書きします。キーチェーンが信頼するのは telepy ではなくこのツールなので、`telepy update` のたびに Mac のパスワードを求めるウインドウが出ることはありません（古いバージョンが保存したサインインを移すときに、もう一度だけ聞かれることがあります）。
- **Windows**：資格情報マネージャー。
- **Linux**、および `TELEPY_NO_KEYRING=1` を設定した場合やキーリングが使えなかった場合：設定ディレクトリー内の `credentials.json`（モード 0600）。設定ディレクトリーは `TELEPY_CONFIG_DIR`、なければ `$XDG_CONFIG_HOME/telepy` か `~/.config/telepy` です（Windows では `%APPDATA%\telepy`）。

`telepy logout` はサインイン情報を忘れます。ブラウザーでのサインインなら、サーバー側でも失効させます。トークンは、API ページで失効させるまで有効です。

CI では何も保存する必要がありません。[CI で](cli-tokens.ja.md#ci-で)を見てください。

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
- **パスワードのないアカウント**（Google、シングルサインオン、パスキーでサインインするもの）は、ここで入力するものがありません。最初の認証アプリは、Web アプリの**環境設定 → セキュリティ**で設定します。そこでは Google かシングルサインオンで本人確認ができます。すでにパスキーがあれば、ここで `telepy mfa totp add` も使えます（リカバリーコードを尋ねます）。最初のパスワードも Web アプリの同じ場所で設定します。2 段階目があるアカウントなら、`telepy password` でも設定できます。例外はシングルサインオンでサインインするアカウントです。そのプロバイダーがオンの間は[パスワードを付けられず](./accounts.ja.md#最初のパスワードを設定する)、`telepy password` は何も入力しないうちにそう知らせます。
- **最初の認証アプリにはパスワードが要ります**：アカウントにまだ 2 段階目がないとき、`telepy mfa totp add` は Telepy のパスワードを尋ねます。ノート PC からコピーされたサインインが自分の認証アプリを登録し、以後の「本人確認」をすべて通ってしまうのを防ぐためです。2 段階目ができてからの変更（`totp remove`、`recovery-codes`、もう一つ追加）は、認証アプリのコードかリカバリーコードを求めます。telepy が尋ねるのは、アカウントにまだあるものだけです。リカバリーコードを使い切ると、認証アプリのコードだけになります。そのときパスキーしかないアカウントには入力できるコードがないので、telepy は Web アプリの**環境設定 → セキュリティ**を案内します。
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

Web アプリの**ユーザー**ページにある管理者向けのアカウント操作を、ターミナルから行えます。必要なのは、自分のコンピューターでの `telepy login` のブラウザーサインインです。コードでのサインイン、API トークン（`TELEPY_TOKEN`、`--token`）、トンネルトークン、MCP アプリは、一覧の表示も含めて拒否されます（自分のコンピューターで、ブラウザーでサインインした `telepy login` から実行してください）。さらに、変更のたびに認証アプリのコードかリカバリーコードを 1 つ求めます。1 分前に入力したばかりでも毎回です。理由は単純で、ノート PC からコピーされたサインインはサインインにすぎず、あなたのスマートフォンではないからです。この 2 つの決まりがあるので、それだけではアカウントの作成もリセットリンクの発行もできません。2 段階認証のない管理者は、先に有効にしてください（`telepy mfa totp add`）。認証アプリのコードは 1 回しか使えないので、同じ 30 秒のうちに 2 つ変更するならコードも 2 つ要ります。次のコードを待ってください。コードはプロンプトで入力し、コマンドラインには載せないので、これらのコマンドにはターミナルが必要です。

- **ロールとグループは名前で**：`--role` と `--group` には**ユーザーとアクセス**に表示される名前を渡します（名前全体、大文字小文字は区別しません。複数ならフラグを繰り返します）。どれにも当たらない名前や、複数に当たる名前は、何かを作る前に拒否され、入力したコードも消費されません。
- **リンクか一時パスワードか**：新しいアカウントには、既定で 1 回限りの設定リンクが発行されます（`--expires 1h|24h|3d|7d`、指定がなければ 3 日）。`reset-password` も同じ種類のリンクです。パスワードは相手が自分で決め、2 段階認証はそのまま残り、相手としてサインインしているブラウザーはすべてサインアウトされます（`--keep-sign-ins` で残せます）。リンクは表示され、QR コードでも描かれます。Telepy はメールを送らないので、届けるのはあなたです。リンクを開いた人がパスワードを決められるので、相手にだけ渡してください。
- **一時パスワード**（`create --temporary-password`、`reset-password --temporary`）は、このコンピューターで作る 16 文字で、0 と O のような紛らわしい文字は使わず、一度だけ表示されます。相手は次のサインインで変更します。使えるのは 7 日間で、telepy が最終日を表示します。それを過ぎると、別の一時パスワードかリセットリンクが必要です。一時パスワードでのリセットは相手の 2 段階認証も削除し、すべての場所でサインアウトさせます。何もかもなくした人のためのものだからです。相手はそのあと 2 段階認証を設定し直します。
- **Google**：`create --google --email <アドレス>` で作ったアカウントは、まったく同じ確認済みアドレスの Google アカウントで初めてサインインしたときに、そのアカウントと結び付きます。サーバー側で Google サインインの設定が必要です。
- **申請**：`ls --pending` で、誰が、どの方法で、どんなメモを添えて、どこから申請したかがわかります。`approve` で受け入れます（`--role`、`--group`、`--admin` は `create` と同じ）。`decline --reason` はアカウントを無効のまま 7 日後に削除し、相手は正しいパスワードでサインインしたときに理由を目にします。
- **ここでできないこと**：アカウントの無効化、既存アカウントを管理者にすること、ほかの人の 2 段階認証のリセット、ロールとアクセス。これらは Web アプリで行います。

### Tapi について

ターミナルでは、`telepy login` と問題のない `telepy doctor` の結果の横に、Telepy の小さなお化け Tapi が表示されます。横のテキストはターミナルの幅に合わせて折り返され、幅が狭いと Tapi の下に回り、非常に狭いと Tapi は省かれます。

出力をパイプしているときは表示されず、`NO_COLOR` では色なしで描かれます。お化けが苦手なら `TELEPY_NO_MASCOT=1` を設定してください。もう出てきません。
