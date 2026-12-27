# 安裝 Telepy 伺服器

<p align="center"><a href="./install.md">English</a> | <b>繁體中文</b> | <a href="./install.ja.md">日本語</a></p>

一行指令，就能把一台裝好 Docker 的機器變成跑著的 Telepy，管理員帳號也已經建好。同一行指令加上 `--upgrade` 再跑一次，就會升級到新版。這一頁說明它會問什麼、做了什麼、怎麼在前面加 HTTPS，以及做到一半停掉時該怎麼辦。

想從原始碼建置的話，[專案 README](../README.zh-TW.md#快速開始) 也有那種做法。

## 一行指令

你需要一台 Linux 伺服器（amd64 或 arm64）或一台 Mac，裝好 Docker 與 Compose 外掛（2.20 以上）。Mac 上用 Docker Desktop 或 OrbStack 都可以。

```bash
curl -fsSL https://github.com/NatLee/telepy/releases/latest/download/install.sh | sh -s -- --domain telepy.example.com
```

`--domain` 是裝置與瀏覽器連到這台伺服器用的名稱（或 IPv4 位址）。它會寫進每台裝置的 SSH 設定，也會跟著每台裝置記住的主機金鑰，所以請挑一個不會換的：指向這台機器的 DNS 名稱最好。沒給的話安裝程式會在終端機上問你；沒有終端機就停下來，請你補上。`--domain localhost` 只適合在這台機器上試用，因為別處的裝置連「localhost」，連到的是它自己。

安裝程式用你目前的帳號執行。如果這個帳號不能用 Docker，它會直接告訴你：改用 `sudo` 執行，或把自己加進 `docker` 群組。

<details>
<summary>所有選項</summary>

| 選項 | 作用 | 預設 |
| --- | --- | --- |
| `--domain <名稱>` | 這台伺服器的名稱或 IPv4 位址 | 執行時詢問 |
| `--ssh-domain <名稱>` | 給裝置 SSH 用的另一個名稱，網頁名稱經過 CDN 或只轉網頁的代理時用 | 跟 `--domain` 一樣 |
| `--public-url <網址>` | 大家打開的網址，例如 `https://telepy.example.com`（你的 HTTPS 代理） | 無 |
| `--dir <路徑>` | Telepy 放在哪裡 | `~/telepy` |
| `--name <名稱>` | 這套 Telepy 在這台主機上的名字，要裝第二套時用（小寫英文、數字、`-`、`_`） | `main` |
| `--web-port <埠>` | 網頁、API 與 WebSocket 的連接埠 | `8787` |
| `--ssh-port <埠>` | 裝置建立通道時連的連接埠 | `24242` |
| `--local-only` | 網頁連接埠只開在 127.0.0.1 | 所有介面 |
| `--admin <名稱>` | 要建立的管理員帳號 | `admin` |
| `--link-file <路徑>` | 把管理員的設定連結寫進這個檔，而不是印在終端機 | 終端機 |
| `--version <x.y.z>` | 安裝指定版本，而不是最新版 | 最新版 |
| `--upgrade` | 把已安裝的 Telepy 升級到最新版（或 `--version` 指定的版本） | |
| `-y`、`--yes` | 什麼都不問 | |

每個選項也都能用環境變數給（`TELEPY_DOMAIN`、`TELEPY_DIR`、`TELEPY_WEB_PORT`……、`TELEPY_UPGRADE=1`），`curl … | sh` 不方便帶參數時很好用。`sh install.sh --help` 會列出全部。

</details>

## 它做了什麼

1. 檢查 Docker、Compose 的版本、處理器類型，以及兩個連接埠有沒有空著。
2. 下載某一版的檔案（Compose 檔、`.env.example`、Traefik 的設定），對照那一版的 `SHA256SUMS`；有 `ssh-keygen` 的話，也用 Telepy 的發行金鑰檢查 `SHA256SUMS` 的簽名。只要有一個檔對不上，就在寫入任何東西之前停下來。
3. 從 `.env.example` 寫出 `.env`，填上你的選擇和一組全新的隨機 `INTERNAL_API_TOKEN`。`SECRET_KEY` 留空：後端第一次啟動時會自己產生一把，放在資料資料夾裡。
4. 從 GitHub 的容器倉庫拉預先建好的映像（`ghcr.io/natlee/telepy-server`、`-frontend`、`-kasm-browser`，amd64 與 arm64 都有）。
5. 準備資料庫並建立管理員，而且是在**任何連接埠打開之前**，所以剛好先看到新頁面的人，沒辦法搶先註冊變成管理員。
6. 啟動全部服務，等後端回報健康，經過 Traefik 實際打開一次頁面，再跑 `telepy-server doctor`。

安裝資料夾裡會有：

| 路徑 | 是什麼 |
| --- | --- |
| `.env` | 你的設定，只有你讀得到 |
| `docker-compose.yml`、`src/configs/traefik/dynamic.yml`、`.env.example`、`VERSION` | 發行版的檔案，升級時會被換掉 |
| `telepy-data/` | 資料庫、自動產生的 `secret_key`、下載的資料 |
| `ssh/ssh_host_keys/` | SSH gateway 的主機金鑰，每台裝置都記得它們 |
| `telepy-logs/` | 紀錄檔 |
| `backups/` | 每次升級一份備份 |
| `.telepy-install` | 標記這個資料夾是安裝程式裝的，以及做到哪一步 |

`telepy-data/` 和 `ssh/ssh_host_keys/` 要一起備份。資料庫少了它的 `secret_key`，就打不開裡面加密存放的東西；主機金鑰換了，每台裝置都會把伺服器當陌生人。

之後它就是一個普通的 Compose 專案：`cd ~/telepy` 之後，`docker compose ps`、`docker compose logs -f backend`、`docker compose exec backend telepy-server doctor` 都跟平常一樣用。

## 第一次登入

安裝最後會給你管理員的設定連結。它只能用一次、24 小時內有效，打開後設定密碼。這個連結跟密碼一樣重要，所以只會印在終端機上，不會出現在腳本可能記下來的輸出裡。沒有終端機時，它會寫進一個只有你讀得到的檔案（安裝資料夾裡的 `admin-setup-link.txt`，或 `--link-file` 指定的檔），用完請刪掉。

在前面加上 HTTPS 之前，這個頁面是純 HTTP，輸入的密碼會以明文經過網路。從別台電腦操作的話，請改走 SSH：

```bash
ssh -L 8787:127.0.0.1:8787 you@telepy.example.com
```

然後把連結裡的位址換成 `http://localhost:8787`。這只適合用來設密碼：加裝置請從伺服器的真實位址操作，因為 Telepy 會把你打開頁面時用的位址寫進裝置的設定。連結弄丟或過期了：

```bash
cd ~/telepy && docker compose exec backend telepy-server reset-password admin
```

## 在前面加上 HTTPS

平常使用時，請在網頁連接埠前面放一層 HTTPS 代理（Caddy、nginx、Nginx Proxy Manager、雲端的負載平衡器都行），並在 `.env` 告訴 Telepy：

- `PUBLIC_URL=https://telepy.example.com`：大家打開的網址。通行金鑰和 MCP 連接器都需要它。
- `TRUSTED_PROXY_IPS`：Traefik 看到的代理位址。其他來源帶來的轉送標頭一律不採用。不確定該填什麼？先留空，透過代理打開**管理 → 伺服器狀態 → Telepy 怎麼看你的位址**，畫面上顯示的那個位址就是要填的。

改完在安裝資料夾裡執行 `docker compose up -d`。代理跟 Telepy 在同一台機器上時，`WEB_BIND_IP=127.0.0.1`（或安裝時加 `--local-only`）可以讓純 HTTP 的連接埠不對外。代理跑在另一個 Docker 容器裡的話，它連不到 127.0.0.1，這時請留空。

裝置不經過網頁代理：它們直接連 SSH 連接埠（`24242`），請在防火牆放行。如果網頁名稱經過只轉網頁流量的代理，請用 `SSH_SERVER_DOMAIN` 給 SSH 一個自己的名稱。

## 升級

```bash
curl -fsSL https://github.com/NatLee/telepy/releases/latest/download/install.sh | sh -s -- --upgrade
```

（不是裝在 `~/telepy` 的話加上 `--dir`）。它會依序：

1. 下載並檢查新版，在舊版繼續運作的同時拉好新映像。拉不下來的話，什麼都沒動。
2. 停下 Telepy，把 `telepy-data/`、主機金鑰、`.env` 和發行版檔案備份成 `backups/telepy-<舊版本>-<時間>.tar.gz`。備份失敗的話，會把舊版重新啟動。
3. 換上新版的檔案，把 `.env` 的 `TELEPY_VERSION` 改成新版。你設定的值都會留著；新版新增的變數會以註解的形式加進去，你設定之前什麼都不會變。
4. 啟動新版，等它回報健康。

沒加 `--upgrade`（或用 `--version`／`TELEPY_VERSION` 指定要升到哪一版）時，安裝程式只會確認目前的版本有在跑，絕不會趁你不注意升級。存下來的 `install.sh` 會指定它自己那一版，所以請用上面那行指令，它每次都會拿最新版。它也不會把舊版裝到新版上面：資料庫的變更是單向的。

**退回舊版**就是還原備份。在安裝資料夾裡（Linux 上要用 root，因為資料檔屬於容器），把下面的檔名換成清單上你要的那一份備份：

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

封存檔會先解到一個新資料夾，檢查過資料庫、`.env` 與主機金鑰，才停下 Telepy。被換掉的東西不會刪掉：升級後的資料、主機金鑰、`.env` 和稽核紀錄的檢查點，都搬到新的 `after-upgrade-…` 資料夾。還沒停下 Telepy 就結束的話，什麼都沒變：刪掉它建的 `restore-…` 資料夾，再來一次。升級之後發生的事（新的通道、登入、紀錄）不在備份裡。

## 做到一半停掉時

再跑一次同一行指令就好。寫好 `.env` 之後才停下的安裝（拉映像逾時、連接埠剛好被別人搶走），會沿用同一份設定與密鑰接著做；管理員會拿到一個新連結，而不是多出第二個帳號。備份完成後才停下的升級，會繼續升到新版，並沿用那一份備份。

安裝程式不碰它沒裝過的資料夾：裡面有其他檔案的資料夾，或 Telepy 的 git checkout 都一樣。資料庫或主機金鑰不見了的已安裝 Telepy，它也不會啟動，因為空的資料庫會讓下一個訪客註冊成管理員。請先從 `backups/` 還原。

被強制中斷的安裝程式（重開機、`kill -9`）可能會留下 `.telepy-install.lock`；確定沒有安裝程式在跑之後，刪掉那個資料夾再執行一次即可。

安裝程式預期 Docker daemon 就在同一台機器上：`DOCKER_HOST` 指向別台的話，容器會到那台機器上找資料資料夾。

## 自己檢查下載的檔案

`curl … | sh` 會執行收到的任何東西。想先看過腳本，或是在自動化流程裡不希望下載到一半的腳本被執行：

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

這跟 `telepy` 命令列用的是同一把金鑰、同一套檢查（[命令列說明](./cli.zh-TW.md)有解釋）；Mac 上用 `shasum -a 256 -c` 代替 `sha256sum -c`。映像也附有建置來源證明：`gh attestation verify oci://ghcr.io/natlee/telepy-server:3.0.0 --repo NatLee/telepy`。

## 從 git checkout 改用映像

從 git checkout 跑的伺服器，不必重裝就能改用發行版映像。在它的 `.env` 裡，版本填你要的那一個[發行版](https://github.com/NatLee/telepy/releases)：

```bash
TELEPY_IMAGE_PREFIX=ghcr.io/natlee/telepy-
TELEPY_VERSION=3.0.0
```

然後執行 `docker compose pull && docker compose up -d --no-build`。資料、金鑰與設定都留在原地。`docker-compose.override.yml` 裡自己寫了 `image:` 的（例如 `telepy-server:prod`）會蓋過這兩個值，請先拿掉那幾行，再用 `docker compose config --images` 確認。兩個都留空，就回到從 checkout 建置。安裝程式的 `--upgrade` 只管它自己裝的資料夾，所以這種伺服器升級的方式是改 `TELEPY_VERSION`（先備份）。

預建的映像使用預設的腳本政策（`CSP_SCRIPT_SRC` 留空）。要改它，就得從原始碼建置前端。
