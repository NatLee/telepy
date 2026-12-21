# Telepy ドキュメント

<p align="center"><a href="./README.md">English</a> | <a href="./README.zh-TW.md">繁體中文</a> | <b>日本語</b></p>

はじめての方は、まず[プロジェクトの README](../README.ja.md) で Telepy とは何か、どうインストールするかをご覧ください。以下のドキュメントはさらに詳しい内容で、どれも英語・繁体字中国語・日本語でそろっています。

## まず図で見る

[**図で見る Telepy**](./visual-guide.ja.md) には、アプリの情報ボタンの先にある図といくつかの録画をまとめています。デバイスの追加、ターミナル、ファイル、リモートデスクトップ、共有、コマンドルール、鍵、通知、CLI、サーバーの状態を扱っています。

## Telepy を使う

| ドキュメント | 内容 |
| --- | --- |
| [サーバーのインストール](./install.ja.md) | Docker Compose でのコマンド 1 行インストール: 尋ねること、すること、最初のサインイン、前に HTTPS を置く方法、アップグレードとバックアップ |
| [1 行のコマンドでデバイスを追加](./device-join.ja.md) | スクリプトが何をするか、対応デバイス、残るもの、失敗したときの対処 |
| [リモートデスクトップ](./remote-desktop.ja.md) | ブラウザーで使う RDP・VNC・RustDesk：接続方法の選び方、接続先のコンピューターに必要なもの、RDP / VNC への接続、保存したログイン |
| [リモートデスクトップ：接続中の操作](./remote-desktop-using.ja.md) | 画面と拡大・縮小、複数モニターのうち 1 つだけ表示、クリップボード、音声、キーボードと入力メソッド、接続経路と遅延 |
| [リモートデスクトップ：ブラウザーで RustDesk](./remote-desktop-rustdesk.ja.md) | コンピューターの RustDesk の準備、ブラウザーでの接続、ファイル、転送したポート経由の RustDesk アプリ |
| [リモートデスクトップ：トラブルシューティングとリファレンス](./remote-desktop-reference.ja.md) | 失敗したときの対処、サイト設定と guacd、内部のしくみ、API |
| [リモートブラウザ](./remote-browser.ja.md) | デバイス側からネットに出る Chromium、その制限とトラブルシューティング |
| [デバイスプロキシ](./proxy.ja.md) | トンネルを、自分のブラウザーやツール、連携アプリのためのネットワークプロキシとして使う：有効化、`telepy proxy`、アプリ向け API、確認と記録の内容 |
| [コマンドラインと API トークン](./cli.ja.md) | インストールとサインイン、CLI ガイドのほかのページの案内 |
| [普段使うコマンド](./cli-commands.ja.md) | トンネル、SSH、自分の SSH 鍵と `~/.ssh/config`、コマンドの実行、ファイルのコピー、LAN ホスト、ポートフォワーディング |
| [デバイスのネットワーク](./cli-vpn.ja.md) | デバイスの向こうのネットワーク全体には `telepy vpn`、そこにあるスクリプト用ブラウザーには `telepy browse` |
| [トークン、スクリプト、呼び出しログ](./cli-tokens.ja.md) | トークンにできること、スコープ、トンネルトークン、CI と curl、呼び出しログ |
| [コマンド一覧](./cli-reference.ja.md) | コマンドと必要なスコープ、終了コード、環境変数、トラブルシューティング |
| [MCP](./mcp.ja.md) | MCP クライアントの接続と承認、エージェントにできること・できないこと |
| [Webhook](./webhooks.ja.md) | 個人用とサイト全体の Webhook：イベント、形式、署名、再試行 |
| [アカウントとパスワード](./accounts.ja.md) | アカウントの作成（設定リンク、Google の招待、一時パスワード）、停止・公開・承認制の登録、パスワードの変更、最初のパスワードの設定、サインインできない人へのリセットリンクと一時パスワード、管理者が誰もサインインできないときのサーバーコマンド |
| [シングルサインオン（OIDC）](./sso.ja.md) | Okta、Entra ID、Google Workspace、Keycloak などでのサインイン：設定、誰が入れるか、グループとロール、トンネルのグループ共有、プロバイダーによるアカウント作成（SCIM）、アカウント連携 |

## 内部のしくみ

| ドキュメント | 内容 |
| --- | --- |
| [バックエンドがデバイスに接続する仕組み](./device-connections.ja.md) | バックエンドからデバイスの sshd までの接続の全体像、ポートの使われ方と足りなくなるか、まだできていないこと、テスト |
| [接続経路：デバイスからゲートウェイまで](./device-connections-gateway.ja.md) | SSH ポート、Web ポート（WebSocket）、自動、内蔵 SSH クライアント、自前のキャリア、PROXY protocol |
| [鍵、マシンの識別、共有接続](./device-connections-identity.ja.md) | 鍵によるトンネルの識別、ホスト鍵の固定、1 台のマシンに持ち主は 1 人、トンネルごとのサービス鍵、デバイスとアカウントごとに 1 本の共有接続 |
| [Telepy がデバイスに残すもの](./device-connections-names.ja.md) | インストール ID、インストール内容の調査、オフラインにせずに名前を変える、余分なコピー |
| [レイテンシの数字の出どころ](./latency-deep-dive.ja.md) | 各区間をどう測り、どう表示するか |
| [ベンチマーク：Django 対 Rust](./benchmarks.ja.md) | バックエンドを書き直したときの実測値 |
| [README のスクリーンショットの作り方](./screenshots/README.ja.md) | すべての画像の元になっているデモサーバー |

## エンジニアリングノート

書かれた当時のまま、繁体字中国語だけで残しているノートもあります。当時の見込み違いも、そのまま残してあります。

- [Rust バックエンド移行計画](./engineering/rust-migration-plan.md)
- RustDesk の調査：[最初の試作](./engineering/rustdesk-spike.md)と [Telepy を ID／リレーサーバーにする案](./engineering/rustdesk-id-server.md)
- [記事](./engineering/articles/)

Dropbear クライアントを russh の厳格な鍵交換に通す修正（[issue #804](https://github.com/Eugeny/russh/issues/804)、[PR #805](https://github.com/Eugeny/russh/pull/805)）は上流の russh 0.65.1 でリリースされ、Telepy でも使っています。

リリースノートは [GitHub Releases](https://github.com/NatLee/telepy/releases) にあります。
