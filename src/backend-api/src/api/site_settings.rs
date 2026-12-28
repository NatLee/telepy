//! `/api/site/settings`（site_settings app）：`{"values": {...}, "meta": {...}}`。
//! meta 的 label/description 直接取自 Django model 的 verbose_name/help_text（前端以字典優先、meta 退回）。

use crate::util::JsonAt;
use axum::http::HeaderMap;
use axum::extract::State;
use axum::Json;
use serde_json::{json, Map, Value};

use super::AppJson;
use crate::access_change::Doer;
use crate::auth::AuthUser;
use crate::db::{self, settings::{NamesChange, SettingValue, SiteSettings}};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::util::{came_and_went, from_to, on_off, origin_only, quoted};
use utoipa_axum::{router::OpenApiRouter, routes};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(get_settings, update_settings))
}

#[derive(Clone, Copy)]
enum Kind {
    Bool,
    Int,
    Str(usize),
    /// 可以空白（= 關閉）；有值就必須是 http(s) 網址。/ May be blank (= off); otherwise an http(s) URL.
    Url(usize),
    /// 可以空白的短文字（`signin_page_message`）。/ Short text that may be blank.
    Text(usize),
    /// 逗號分隔的 email 網域清單，可以空白（= 系統預設）。/ Comma-separated email domains; may be blank (= the system default).
    Domains(usize),
    /// 可以空白的字串（空白 = 沒設 / 預設）。/ A string that may be blank (= unset / the default).
    Opt(usize),
    /// 固定幾個值之一。/ One of a fixed set of values.
    Choice(&'static [&'static str]),
}

struct FieldMeta {
    name: &'static str,
    kind: Kind,
    label: &'static str,
    description: &'static str,
}

const META: &[FieldMeta] = &[
    FieldMeta { name: "allow_registration", kind: Kind::Bool, label: "Allow registration", description: "是否開放自行註冊（帳密或 Google）。關閉時只有管理員能建立帳號（使用者 → 新增使用者）。變更後立即生效。" },
    FieldMeta { name: "registration_approval", kind: Kind::Bool, label: "Approve sign-ups first", description: "開放註冊時，新帳號要等管理員在使用者頁核准才能用；關掉 = 註冊完直接開通。" },
    FieldMeta { name: "valid_register_domains", kind: Kind::Domains(512), label: "Allowed Registration Email Domains", description: "允許用 Google 登入的 email 網域白名單,用逗號分隔(例如 gmail.com,mycorp.com);網域須完全相符,子網域要另外列出。只有這些網域的 Google 帳號能登入或註冊。留空則使用系統預設 gmail.com。變更後立即生效。" },
    FieldMeta { name: "remote_browser_session_idle_timeout", kind: Kind::Int, label: "Remote Browser Session Idle Timeout (seconds)", description: "閒置多久沒有心跳就自動關閉並回收該瀏覽器 session(秒),避免沒人用的 session 一直占用資源與目標機連線。你開著瀏覽器分頁時,伺服器每 20 秒會自動續命,所以正常使用不會被關;只有分頁關掉/斷線後才開始倒數。變更後即時生效。" },
    FieldMeta { name: "remote_browser_max_sessions", kind: Kind::Int, label: "Remote Browser Max Concurrent Sessions", description: "同時可存在的代理瀏覽器 session 數上限,用來控管資源。達到上限時,新的「開啟瀏覽器」會被拒絕並提示稍後再試。設 0 = 不限制。下次開啟瀏覽器時生效。" },
    FieldMeta { name: "remote_browser_geometry", kind: Kind::Str(32), label: "Remote Browser Screen Geometry", description: "每個代理瀏覽器桌面的解析度,格式「寬x高」(例如 1280x720、1920x1080)。下次開啟瀏覽器時生效。" },
    FieldMeta { name: "remote_browser_ssh_timeout", kind: Kind::Int, label: "Remote Browser SSH Proxy Timeout (seconds)", description: "開啟瀏覽器時,等待『ssh -D SOCKS 代理』把本地埠拉起來的逾時(秒)。此連線經 telepy-ssh兩跳到目標裝置,冷啟較久;太短會把「還在連」誤判成裝置離線。下次開啟瀏覽器時生效。" },
    FieldMeta { name: "remote_browser_ssh_attempts", kind: Kind::Int, label: "Remote Browser SSH Proxy Attempts", description: "SOCKS 代理起不來時的重試次數(含第一次)。第一次連線是冷的常較慢,第二次因連線已暖通常就會成功;真的離線的裝置會很快失敗、不會空等。建議 ≥ 2。下次開啟瀏覽器時生效。" },
    FieldMeta { name: "remote_browser_kasm_create_timeout", kind: Kind::Int, label: "Remote Browser Startup Timeout (seconds)", description: "開啟瀏覽器時,等待瀏覽器容器把桌面(Xkasmvnc)與 chromium 起好的逾時(秒)。冷啟或機器忙碌時較久,太短會讓開啟失敗;太長則卡住較久才報錯。下次開啟瀏覽器時生效。" },
    FieldMeta { name: "remote_browser_max_resolution", kind: Kind::Int, label: "Remote Browser Max Resolution", description: "代理瀏覽器桌面大小的上限（長邊，像素，640–16384）。面板、佔滿視窗或全螢幕比這個大時，等比縮到這個值，再在使用者的瀏覽器裡放大。畫面是在 Telepy 伺服器上算的，解析度越高越吃 CPU。對連線中的瀏覽器下一次改大小時生效。" },
    FieldMeta { name: "remote_browser_homepage", kind: Kind::Str(512), label: "Remote Browser Homepage", description: "代理瀏覽器啟動時自動開啟的首頁網址(需含 http:// 或 https://)。下次開啟瀏覽器時生效。" },
    FieldMeta { name: "remote_browser_language", kind: Kind::Str(16), label: "Remote Browser Language", description: "代理瀏覽器的介面語系與 Accept-Language,格式如 zh-TW、en-US、ja-JP。也影響反爬蟲的navigator.languages(空語系是機器人特徵)。下次開啟瀏覽器時生效。" },
    FieldMeta { name: "ai_session_idle_timeout", kind: Kind::Int, label: "AI Session Idle Timeout (seconds)", description: "AI 工具（MCP）開的 SSH session 閒置多久沒有指令就自動關閉(秒)。執行中的指令不算閒置。變更後對新開的 session 生效。" },
    FieldMeta { name: "ai_session_max_lifetime", kind: Kind::Int, label: "AI Session Max Lifetime (seconds)", description: "AI 工具開的 SSH session 最長存活時間(秒),到期一律關閉(包含正在執行的指令)。變更後對新開的 session 生效。" },
    FieldMeta { name: "lan_scan_enabled", kind: Kind::Bool, label: "Allow LAN discovery", description: "允許通道擁有者與 ADMIN 分享者經由裝置掃描它所在的區網(只探測私有網段、由裝置的 sshd 發出連線,不在裝置上安裝任何東西)。關閉後只能手動新增跳板機。每次掃描都會記錄在該通道的 Logs。" },
    FieldMeta { name: "device_ip_lookup_url", kind: Kind::Url(512), label: "Device public IP lookup", description: "裝置的公網 IP 先問 Telepy 自己(/api/whoami);Telepy 看到的不是公網位址時(前面的代理或 Docker 把來源換掉了,或裝置跟 Telepy 在同一個 NAT 後面),裝置改問這個網址,它要用純文字回傳呼叫者的 IP(例如 https://api.ipify.org、https://ifconfig.me/ip)。每台裝置每次連上最多問一次、連著時每天一次。留空 = 不問第三方,看不到時只顯示內網 IP。" },
    FieldMeta { name: "tunnel_names_refused", kind: Kind::Opt(crate::tunnel_names_refused::RAW_MAX), label: "Names no tunnel is given", description: "新的通道不能取的名稱,用逗號分開;可以用 * 代表任意一段字(例如 *.corp.example)。通道的名稱會變成每個安裝者 SSH 設定裡的 Host,所以叫 github.com 的通道會讓那台電腦上的 git@github.com 連到通道的裝置:把這個環境裡真的主機名稱列在這裡。只管新取的名稱(建立、改名、加入),已經叫這個名字的通道不動。留空 = 名單什麼都不擋。變更後立即生效。" },
    FieldMeta { name: "lan_scan_user_agent", kind: Kind::Opt(crate::lan::fingerprint::USER_AGENT_MAX), label: "LAN scan User-Agent", description: "區網掃描辨識網頁時(每個開著的網頁 port 送一個 GET /)帶的 User-Agent,被掃的機器會在紀錄裡看到它。留空 = 一般的桌面 Chrome,看起來就是一次普通的瀏覽;要讓對方認得出是掃描,就填自己的字串(一行、只能用 ASCII)。下次掃描時生效。" },
    FieldMeta { name: "carrier_auto_update", kind: Kind::Bool, label: "Keep device carriers up to date", description: "裝置走網頁 port 時用的小幫手（telepy-carrier）：每天最多問一次 release 頁有沒有新版，有就在背景把伺服器快取裡比較舊的換掉，結果通知每個管理員。只有快取裡已經有從 release 抓來的載體時才會連外；手動放進去的不動。關閉後只在伺服器健康頁按「全部更新」或執行 telepy-server fetch-carriers 時才更新。" },
    FieldMeta { name: "carrier_device_update", kind: Kind::Bool, label: "Update carriers on devices", description: "伺服器拿到新的載體之後，也送到已經裝好的裝置上：裝置在線上時，經它目前的連線送過去、核對 sha256、試跑一次再換上（正在跑的那份照舊，下次重連才用新的）。只動 Telepy 自己裝的那個檔，絕不降版，看不出版本的不碰。/ Once the server has a newer carrier, hand it to devices that already have one: while the device is online, over its current connection, checked by sha256 and run once before it replaces the old file (the running copy goes on; the next reconnect uses the new one). Only the file Telepy installed, never a downgrade, never a file whose version can't be read." },
    FieldMeta { name: "carrier_user_agent", kind: Kind::Opt(crate::lan::fingerprint::USER_AGENT_MAX), label: "Device carrier User-Agent", description: "裝置走網頁 port 時，載體（telepy-carrier 與 python3 版）的 WebSocket 與代理 CONNECT 帶的 User-Agent。留空 = 一般的桌面 Chrome，只看 UA 的公司代理與防火牆會當成一般的瀏覽；代理只放行特定字串時填那一串（一行、只能用 ASCII）。TLS 指紋不會變，看指紋的服務（例如 Cloudflare 的 bot 偵測）仍認得出不是瀏覽器。之後新加入或切換連線方式的裝置才會用到。" },
    FieldMeta { name: "proxy_enabled", kind: Kind::Bool, label: "Allow the device proxy", description: "讓已授權的 app 與 API token（scope proxy:use）把通道當成網路代理：連線由裝置的 sshd 連出去，所以對方看到的是裝置的位址，也連得到裝置的區網與 localhost。預設開啟；關閉後對所有人關閉。開著時仍受通道權限、帳號、功能權限與通道的二次驗證設定限制；每段代理連線都記在通道的紀錄裡，可在即時連線頁結束。" },
    FieldMeta { name: "proxy_max_connections", kind: Kind::Int, label: "Proxy connections per credential and tunnel", description: "一個憑證（一個 app 授權或一把 API token）經同一條通道同時最多幾條 TCP 連線（每個 CONNECT 或 SOCKS 連線算一條）。瀏覽器開一個網頁常常同時用掉十幾條，經裝置的 VPN 更多。達到上限時新的連線會被拒絕（429 proxy_busy）。1 到 1024，下一條連線起生效。" },
    FieldMeta { name: "proxy_max_sessions", kind: Kind::Int, label: "Tunnels at once per credential", description: "一個憑證同時最多經幾條通道代理。每個「憑證、通道、裝置帳號」是一個代理 session：第一條連線進來時開，60 秒沒有連線就關；同一條通道換一個裝置帳號也算一個。超過時經新通道的連線被拒絕（429 proxy_busy），已經開著的不受影響。1 到 64，下一個 session 起生效。" },
    FieldMeta { name: "datasets_auto_update", kind: Kind::Bool, label: "Keep IP and vendor data up to date", description: "IP 的國家 / 網路業者（DB-IP Lite）與網卡廠商表（IEEE OUI）：每天最多看一次，已經裝好的資料舊了就在背景下載新的（DB-IP 每月一版，廠商表 30 天一次），換上後立刻生效、不用重啟，結果記在稽核紀錄。還沒裝過的不會自己下載，先在伺服器狀態頁按一次「下載」。查詢一律在本機，不把任何 IP 送出去。" },
    FieldMeta { name: "notify_user_webhooks", kind: Kind::Bool, label: "Personal webhooks", description: "讓每個人在 Webhooks 頁設定自己的 webhook,收他在網頁上本來就會收到的通知(自己通道的狀態、分享、核准、登入…)。關閉後個人 webhook 全部暫停不送,管理員的全站 webhook 不受影響。" },
    FieldMeta { name: "notify_private_targets", kind: Kind::Bool, label: "Allow private network targets", description: "允許個人 webhook 連到內網、本機或雲端 metadata 這類位址(例如公司內部的 Mattermost)。伺服器會照使用者填的網址連線,開啟前請確認內網沒有不該被觸碰的服務。全站 webhook 一律允許。" },
    FieldMeta { name: "notify_push", kind: Kind::Bool, label: "Push notifications", description: "Let people turn on push notifications on their devices (Preferences → Notifications): the notifications they get in the web reach their phone or computer even when Telepy is closed. Telepy encrypts each message for that device; the browser's push service (Google, Apple, Mozilla or Microsoft) carries it without being able to read it. Off = nothing is pushed; the devices stay subscribed." },
    FieldMeta { name: "notify_push_max_delay", kind: Kind::Int, label: "Longest wait before an offline push (seconds)", description: "Everyone picks how long a tunnel must stay offline before their phone is told (Preferences → Notifications); this is the longest they may pick. Shorter blips never send anything. 0 to 86400." },
    FieldMeta { name: "notify_push_per_hour", kind: Kind::Int, label: "Online / offline pushes per person per hour", description: "At most this many online / offline / degraded pushes reach one person in an hour. After that one push says more changes are waiting, and the rest show in Telepy only. 1 to 500." },
    FieldMeta { name: "notify_max_webhooks", kind: Kind::Int, label: "Webhooks per person", description: "每個人最多可以建立幾個個人 webhook。0 到 100。" },
    FieldMeta { name: "user_key_max_days", kind: Kind::Int, label: "Personal key lifetime (days)", description: "個人 SSH 金鑰最長可以用幾天。設了之後,新增或續期的金鑰都必須在這個天數內到期(沒填就自動用最長效期);到期的金鑰會被 gateway 拒絕,並從裝置的 authorized_keys 移除。設 0 = 不限制。" },
    FieldMeta { name: "api_token_max_days", kind: Kind::Int, label: "API token lifetime (days)", description: "API token 最長可以用幾天。設了之後,新的 token 都必須在這個天數內到期,也不能選「不會到期」;已經建立的 token 不受影響。設 0 = 不限制(可以選不會到期)。" },
    FieldMeta { name: "api_token_allow_never", kind: Kind::Bool, label: "Personal API tokens may never expire", description: "允許大家建立不會到期的個人 API token。關掉之後,新的個人 token 一定要有到期日;已經建立的 token 不受影響。設了「API token lifetime (days)」時,不論這個開關都一定要到期。" },
    FieldMeta { name: "machine_token_allow_never", kind: Kind::Bool, label: "Tunnel tokens may never expire", description: "允許通道 token 不會到期。關掉之後,新的通道 token 一定要有到期日;已經建立的不受影響。設了「API token lifetime (days)」時,不論這個開關都一定要到期。" },
    FieldMeta { name: "api_call_rows_per_credential", kind: Kind::Int, label: "API call log: rows per token", description: "每把 API token、每把通道 token、每個 CLI 登入各自最多保留幾筆呼叫明細(每個呼叫一筆,各有自己的時間,不會合併)。某一個到達上限時,只清它自己的:先清最舊的成功讀取(GET、狀態 400 以下),失敗與變更留得最久;別人的紀錄不受影響。呼叫量與圖表讀的是每小時的統計,不會因此變少。調低後一小時內生效。1000 到 1000000,預設 20000。" },
    FieldMeta { name: "api_call_rows_total", kind: Kind::Int, label: "API call log: rows on the whole site", description: "全站最多保留幾筆呼叫明細,用來限制資料庫大小(每 10 萬筆大約 27 MB)。到達這個上限時,不分是誰的,最舊的明細先清掉——所以它應該比「每把 token 的筆數 × 常用的 token 數」大;到達時管理區的「所有 API 活動」會提醒。實際使用的值不會低於每把 token 的筆數。10000 到 10000000,預設 500000。" },
    FieldMeta { name: "api_call_hourly_days", kind: Kind::Int, label: "API call log: days of hourly counts", description: "每小時的呼叫統計(次數、失敗數、耗時)保留幾天。呼叫量的圖表與每把 token 的摘要讀的是它,所以明細被清掉之後數字仍然完整。超過的天數每小時清一次。30 到 3650,預設 400。" },
    FieldMeta { name: "mfa_require_totp", kind: Kind::Bool, label: "Require an authenticator app", description: "要求每個帳號都設定驗證器 App(TOTP)。還沒設定的使用者登入後只能先完成設定,才能使用其他功能。開啟前你自己的帳號必須已經設定好。變更後立即生效。" },
    FieldMeta { name: "mfa_require_passkey", kind: Kind::Bool, label: "Require a passkey", description: "要求每個帳號都至少註冊一把 passkey。還沒註冊的使用者登入後只能先完成註冊,才能使用其他功能。passkey 需要以網域名稱(不是 IP)開啟網站。開啟前你自己的帳號必須已經有 passkey。變更後立即生效。" },
    FieldMeta { name: "recording_retention_days", kind: Kind::Int, label: "Keep terminal recordings (days)", description: "開了「錄下網頁終端機」的通道，錄影檔要留幾天；超過就連檔案一起刪掉（每小時清一次）。設 0 = 一直留。" },
    FieldMeta { name: "command_approval_timeout", kind: Kind::Int, label: "Command approval timeout (seconds)", description: "指令規則要求核准時，等 owner / ADMIN 多久(秒)；沒人回應就當作拒絕，終端機那一行被取消。核准後 agent 的同一個指令 10 分鐘內可以跑一次。" },
    FieldMeta { name: "terminal_detach_max_secs", kind: Kind::Int, label: "Keep detached terminals for at most (seconds)", description: "網頁終端機斷線(換網路、筆電睡著、重新整理)後,shell 最多留多久等同一個人接回來(秒)。每個人在偏好設定裡選自己要留多久(預設斷線就結束),實際用的是兩者較小的那個;通道也可以設成一律斷線就結束。設 0 = 關閉這個功能。0 到 86400。" },
    FieldMeta { name: "signin_lifetime", kind: Kind::Int, label: "Stay signed in for (seconds)", description: "網頁登入沒有任何造訪多久後要重新登入(秒)。只要有來,效期就從那時重新起算(分頁開著時瀏覽器會在背景自動續期),所以常用的人不會被登出;登出則立刻結束。300(5 分鐘)到 31536000(365 天)。" },
    FieldMeta { name: "signin_access_lifetime", kind: Kind::Int, label: "Access token lifetime (seconds)", description: "每顆短效 access token 的有效時間(秒);到期前瀏覽器會自動用登入 session 換一顆新的,使用者不會察覺。越短,外洩的 token 能用的時間越短。60(1 分鐘)到 86400(24 小時)。" },
    FieldMeta { name: "signin_max_failures", kind: Kind::Int, label: "Wrong passwords before a lockout", description: "同一個帳號名稱從同一個 IP 連續打錯幾次密碼就暫時鎖住(只擋那個 IP,本人從別處照樣能登入)。鎖住期間不比對密碼。設 0 = 不限。0 到 100。" },
    FieldMeta { name: "signin_lockout_minutes", kind: Kind::Int, label: "Lockout (minutes)", description: "打錯太多次後要等幾分鐘才能再試,時間到自己解開。1 到 1440(24 小時)。" },
    FieldMeta { name: "ai_max_sessions_per_user", kind: Kind::Int, label: "AI Sessions per User", description: "每位使用者同時可開的 AI SSH session 數上限(所有已授權的 app 合計)。設 0 = 不允許 AI 開 session。下次開 session 時生效。" },
    FieldMeta { name: "desktop_enabled", kind: Kind::Bool, label: "Allow remote desktop", description: "允許在網頁裡開裝置（或它區網裡主機）的 RDP / VNC 桌面。連線由裝置的 sshd 轉接到目標，經 guacd 轉成瀏覽器畫面；每個 session 都記錄在該通道的 Logs。關閉後不能再開新的 session，已開著的不受影響。" },
    FieldMeta { name: "desktop_max_sessions", kind: Kind::Int, label: "Remote Desktop Max Concurrent Sessions", description: "同時可開的遠端桌面 session 數上限（整站合計）。達到上限時新的連線會被拒絕並提示稍後再試。設 0 = 不限制。" },
    FieldMeta { name: "desktop_session_idle_timeout", kind: Kind::Int, label: "Remote Desktop Idle Timeout (seconds)", description: "遠端桌面多久沒有鍵盤 / 滑鼠 / 剪貼簿輸入就自動斷線(秒)。設 0 = 不自動斷線。變更後即時生效。" },
    FieldMeta { name: "desktop_clipboard", kind: Kind::Str(16), label: "Remote Desktop Clipboard Limit", description: "剪貼簿最多能開到哪個方向：both = 雙向、to_remote = 只能把文字貼進遠端、off = 關閉。每個人在桌面頁或偏好設定裡自己選方向，實際用的是兩者較窄的那個；RDP / VNC 由伺服器（guacd）把關，RustDesk 由瀏覽器裡的核心套用。遠端瀏覽器也照這個上限，由它的顯示伺服器把關。下次開桌面或瀏覽器時生效。" },
    FieldMeta { name: "desktop_max_resolution", kind: Kind::Int, label: "Remote Desktop Max Resolution", description: "Telepy 向遠端要的桌面大小上限（長邊，像素，640–16384）。瀏覽器視窗或選的固定大小比較大時，等比縮到這個值，畫面仍塞滿視窗、在瀏覽器裡放大。適用 RDP 與會跟著改大小的 VNC；其他 VNC 與 RustDesk 維持遠端自己的解析度。對新開的 session 生效。" },
    FieldMeta { name: "desktop_file_transfer", kind: Kind::Bool, label: "Remote Desktop File Transfer (RustDesk)", description: "允許在網頁內的 RustDesk 連線裡上傳 / 下載檔案（桌面頁的「檔案」面板）。關閉後面板不出現，中繼也會拒絕 RustDesk 的檔案傳輸登入。RDP / VNC 不經這裡傳檔。下次開面板時生效。" },
    FieldMeta { name: "signin_page_style", kind: Kind::Str(16), label: "Sign-in page look", description: "登入頁的樣子:standard = 產品介紹 + 連線示意圖;discreet = 只寫 Telepy 的低調畫面(動畫背景 + 一句話),不提遠端連線相關的任何字,路過的人只看得到一個叫 Telepy 的登入畫面;tapi = 吉祥物 Tapi 在一杯珍奶裡陪你登入(會對表單有反應),不列產品介紹。變更後立即生效。" },
    FieldMeta { name: "signin_oauth_style", kind: Kind::Str(16), label: "App connection sign-in page look", description: "MCP 應用程式要求連接、使用者還沒登入時看到的 OAuth 登入頁:standard = 連接流程與要求的權限;discreet = 同樣的低調畫面,只寫要連接的應用程式與會回到哪裡(權限仍會在登入後的同意頁列出);tapi = Tapi 版畫面,卡片上照樣列出應用程式、回到哪裡與權限。變更後立即生效。" },
    FieldMeta { name: "signin_cli_style", kind: Kind::Str(16), label: "CLI sign-in page look", description: "在終端機打 telepy login、瀏覽器還沒登入時看到的那一頁:standard = 跟應用程式連接頁一樣的流程與權限;discreet = 同樣的低調畫面,只寫 telepy CLI 與它從哪台電腦登入(權限仍會在登入後的同意頁列出);tapi = Tapi 版畫面,卡片上照樣列出 CLI 與權限。變更後立即生效。" },
    FieldMeta { name: "signin_consent_style", kind: Kind::Str(16), label: "Approval page look", description: "登入後允許 MCP 應用程式或 telepy login 的授權頁(/oauth/authorize):standard = 連接流程面板與步驟;discreet = 只寫 Telepy 的低調外框;tapi = 戴墨鏡的 Tapi 在格子紙的審核櫃台，允許時蓋章(CLI 完成頁 = 終端機場景)。三種都列出應用程式、導回哪裡、權限與通道。telepy login 登入完成後顯示的那一頁也跟著它。變更後立即生效。" },
    FieldMeta { name: "signin_device_code", kind: Kind::Bool, label: "Sign in to the CLI with a code", description: "讓 telepy login 在沒有瀏覽器的電腦(例如透過 SSH)顯示一組代碼，在任何裝置打開 /oauth/device 輸入代碼核可。預設關閉：別人傳來的代碼可以被拿來騙你核可他的終端機。用代碼登入的 CLI 不能管理帳號(telepy admin users)。變更後立即生效。" },
    FieldMeta { name: "client_ip_hops", kind: Kind::Str(8), label: "Trusted proxy hops", description: "How Telepy finds a visitor's address in X-Forwarded-For. auto = every internal address at the right end is a proxy (Traefik, a Nginx Proxy Manager in front) and the first public one is the visitor; a number from 0 to 10 = skip exactly that many entries from the right, Traefik included (1 = Traefik only, 2 = plus a TLS proxy or load balancer with a public address). Too high a number lets visitors choose their own address. Applies at once. TRUSTED_PROXY_HOPS in .env takes over." },
    FieldMeta { name: "client_ip_header", kind: Kind::Opt(64), label: "Client address header", description: "Take the visitor's address from this header instead (for example CF-Connecting-IP or X-Real-IP). Only set it when the proxy in front always overwrites the header, otherwise visitors can choose their own address. Blank = not used. Applies at once. CLIENT_IP_HEADER in .env takes over." },
    FieldMeta { name: "client_ip_cloudflare", kind: Kind::Choice(&crate::server_settings::Cloudflare::VALUES), label: "Cloudflare", description: "How Cloudflare's CF-Connecting-IP header is used. auto = only when the request reached Telepy from a Cloudflare address (nobody can fake that without going through Cloudflare); always = whenever the header is there (only when Cloudflare is always in front); off = ignored. Applies at once." },
    FieldMeta { name: "server_device_probe", kind: Kind::Bool, label: "Ask devices for their addresses", description: "Once per connection (and daily), log in to each connected device to read its host name, LAN addresses, public address and health facts. Off = no background logins; the lists then show only what the gateway sees. Applies from the next round (within 30 seconds). DEVICE_PROBE in .env takes over." },
    FieldMeta { name: "server_gateway_proxy_protocol_from", kind: Kind::Opt(512), label: "PROXY protocol from", description: "IP addresses or CIDRs of a TCP (L4) proxy in front of the SSH gateway that sends a PROXY protocol header, comma or space separated. Connections from these addresses may carry the header and their real source is used; nobody else is ever trusted. Blank = off. Applies to new connections. GATEWAY_PROXY_PROTOCOL_FROM in .env takes over." },
    FieldMeta { name: "server_log_level", kind: Kind::Opt(256), label: "Log level", description: "error, warn, info, debug or trace, or a full filter such as info,telepy_server=debug. Blank = info (debug when DEBUG=true). Applies at once. LOG_LEVEL in .env takes over." },
    FieldMeta { name: "server_openapi_enabled", kind: Kind::Bool, label: "API reference (Swagger)", description: "Serve the API reference page and /api/openapi.json to signed-in people. Off = both answer 404. Applies at once. OPENAPI_ENABLED in .env takes over." },
    FieldMeta { name: "server_google_client_id", kind: Kind::Opt(256), label: "Google client ID", description: "The OAuth client ID of Google sign-in: the sign-in button uses it and Google sign-ins are checked against it. Blank = no Google sign-in. Applies at once. SOCIAL_GOOGLE_CLIENT_ID in .env takes over." },
    FieldMeta { name: "server_public_url", kind: Kind::Url(512), label: "Web address", description: "The address people open Telepy at, like https://telepy.example.com (no path). Used for the OAuth issuer, links in scripts and webhooks, the passkey domain and devices' address lookups. Blank = taken from each request's X-Forwarded-* headers. Changing it makes passkeys registered under another domain stop working. Applies at once. PUBLIC_URL in .env takes over." },
    FieldMeta { name: "server_ssh_host", kind: Kind::Opt(253), label: "SSH host", description: "The name devices and laptops connect their SSH to (the gateway port). Blank = the same name as the web. Set it when the web name goes through a proxy that only carries web ports (Cloudflare, another CDN, an HTTP load balancer…): that name then cannot reach the SSH port, so give SSH a name that goes straight to this server. Only new scripts and SSH configs use it; installed devices keep the name they were set up with. SSH_SERVER_DOMAIN in .env takes over." },
    FieldMeta { name: "server_proxy_url", kind: Kind::Url(512), label: "Proxy address", description: "The address programs put in their proxy setting to use the device proxy, like https://proxy.example.com:8443 (no path). It needs the proxy endpoint to be listening (PROXY_BIND in .env) and a name that reaches it without a CDN in between, because a CDN does not pass CONNECT. Blank = no proxy address: the device proxy then only rides WebSockets on the web address, and telepy proxy turns that into an ordinary proxy on the person's own computer." },
    FieldMeta { name: "app_name_mode", kind: Kind::Choice(&crate::app_manifest::MODES), label: "App name", description: "The name Telepy gets when someone installs it as an app (the home screen, the dock, the app's window) and the title of its notifications. telepy = Telepy; domain = this site's domain, so two Telepy servers on one computer or phone can be told apart; custom = the name below. Browsers pick a new name up the next time they check the app. Everyone can see it, signed in or not." },
    FieldMeta { name: "app_name", kind: Kind::Opt(64), label: "Custom app name", description: "Used when the app name is set to custom. Up to 30 characters; home screens often show only the first 12 or so." },
    FieldMeta { name: "signin_page_message", kind: Kind::Text(SIGNIN_MESSAGE_MAX), label: "Discreet sign-in page lines", description: "低調登入頁在 Telepy 下面像打字一樣出現的句子,一行一句(最多 6 句、每句 80 字)。一句 = 打出來後留著;兩句以上 = 打出來、刪掉、換下一句輪流。留空 = 輪播內建的幾句問候語(會跟著訪客的語言)。登入前任何人都看得到,不要寫內部資訊。" },
];

fn values_json(s: &SiteSettings) -> Value {
    let mut m = Map::new();
    m.insert("allow_registration".into(), json!(s.allow_registration));
    m.insert("registration_approval".into(), json!(s.registration_approval));
    m.insert("valid_register_domains".into(), json!(s.valid_register_domains));
    m.insert("remote_browser_session_idle_timeout".into(), json!(s.remote_browser_session_idle_timeout));
    m.insert("remote_browser_max_sessions".into(), json!(s.remote_browser_max_sessions));
    m.insert("remote_browser_geometry".into(), json!(s.remote_browser_geometry));
    m.insert("remote_browser_ssh_timeout".into(), json!(s.remote_browser_ssh_timeout));
    m.insert("remote_browser_ssh_attempts".into(), json!(s.remote_browser_ssh_attempts));
    m.insert("remote_browser_kasm_create_timeout".into(), json!(s.remote_browser_kasm_create_timeout));
    m.insert("remote_browser_homepage".into(), json!(s.remote_browser_homepage));
    m.insert("remote_browser_max_resolution".into(), json!(s.remote_browser_max_resolution));
    m.insert("remote_browser_language".into(), json!(s.remote_browser_language));
    m.insert("ai_session_idle_timeout".into(), json!(s.ai_session_idle_timeout));
    m.insert("ai_session_max_lifetime".into(), json!(s.ai_session_max_lifetime));
    m.insert("ai_max_sessions_per_user".into(), json!(s.ai_max_sessions_per_user));
    m.insert("lan_scan_enabled".into(), json!(s.lan_scan_enabled));
    m.insert("device_ip_lookup_url".into(), json!(s.device_ip_lookup_url));
    m.insert("tunnel_names_refused".into(), json!(s.tunnel_names_refused));
    m.insert("lan_scan_user_agent".into(), json!(s.lan_scan_user_agent));
    m.insert("carrier_auto_update".into(), json!(s.carrier_auto_update));
    m.insert("carrier_device_update".into(), json!(s.carrier_device_update));
    m.insert("carrier_user_agent".into(), json!(s.carrier_user_agent));
    m.insert("proxy_enabled".into(), json!(s.proxy_enabled));
    m.insert("proxy_max_connections".into(), json!(s.proxy_max_connections));
    m.insert("proxy_max_sessions".into(), json!(s.proxy_max_sessions));
    m.insert("datasets_auto_update".into(), json!(s.datasets_auto_update));
    m.insert("notify_user_webhooks".into(), json!(s.notify_user_webhooks));
    m.insert("notify_private_targets".into(), json!(s.notify_private_targets));
    m.insert("notify_max_webhooks".into(), json!(s.notify_max_webhooks));
    m.insert("user_key_max_days".into(), json!(s.user_key_max_days));
    m.insert("api_token_max_days".into(), json!(s.api_token_max_days));
    m.insert("api_token_allow_never".into(), json!(s.api_token_allow_never));
    m.insert("machine_token_allow_never".into(), json!(s.machine_token_allow_never));
    m.insert("api_call_rows_per_credential".into(), json!(s.api_call_rows_per_credential));
    m.insert("api_call_rows_total".into(), json!(s.api_call_rows_total));
    m.insert("api_call_hourly_days".into(), json!(s.api_call_hourly_days));
    m.insert("desktop_enabled".into(), json!(s.desktop_enabled));
    m.insert("desktop_max_sessions".into(), json!(s.desktop_max_sessions));
    m.insert("desktop_session_idle_timeout".into(), json!(s.desktop_session_idle_timeout));
    m.insert("desktop_clipboard".into(), json!(s.desktop_clipboard));
    m.insert("desktop_max_resolution".into(), json!(s.desktop_max_resolution));
    m.insert("desktop_file_transfer".into(), json!(s.desktop_file_transfer));
    m.insert("mfa_require_totp".into(), json!(s.mfa_require_totp));
    m.insert("mfa_require_passkey".into(), json!(s.mfa_require_passkey));
    m.insert("recording_retention_days".into(), json!(s.recording_retention_days));
    m.insert("command_approval_timeout".into(), json!(s.command_approval_timeout));
    m.insert("signin_lifetime".into(), json!(s.signin_lifetime));
    m.insert("signin_access_lifetime".into(), json!(s.signin_access_lifetime));
    m.insert("signin_max_failures".into(), json!(s.signin_max_failures));
    m.insert("signin_lockout_minutes".into(), json!(s.signin_lockout_minutes));
    m.insert("terminal_detach_max_secs".into(), json!(s.terminal_detach_max_secs));
    m.insert("signin_page_style".into(), json!(s.signin_page_style));
    m.insert("signin_oauth_style".into(), json!(s.signin_oauth_style));
    m.insert("signin_cli_style".into(), json!(s.signin_cli_style));
    m.insert("signin_consent_style".into(), json!(s.signin_consent_style));
    m.insert("signin_device_code".into(), json!(s.signin_device_code));
    m.insert("signin_page_message".into(), json!(s.signin_page_message));
    m.insert("client_ip_hops".into(), json!(s.client_ip_hops));
    m.insert("client_ip_header".into(), json!(s.client_ip_header));
    m.insert("client_ip_cloudflare".into(), json!(s.client_ip_cloudflare));
    m.insert("server_device_probe".into(), json!(s.server_device_probe));
    m.insert("server_gateway_proxy_protocol_from".into(), json!(s.server_gateway_proxy_protocol_from));
    m.insert("server_log_level".into(), json!(s.server_log_level));
    m.insert("server_openapi_enabled".into(), json!(s.server_openapi_enabled));
    m.insert("server_google_client_id".into(), json!(s.server_google_client_id));
    m.insert("server_public_url".into(), json!(s.server_public_url));
    m.insert("server_ssh_host".into(), json!(s.server_ssh_host));
    m.insert("server_proxy_url".into(), json!(s.server_proxy_url));
    m.insert("app_name_mode".into(), json!(s.app_name_mode));
    m.insert("app_name".into(), json!(s.app_name));
    m.insert("notify_push".into(), json!(s.notify_push));
    m.insert("notify_push_max_delay".into(), json!(s.notify_push_max_delay));
    m.insert("notify_push_per_hour".into(), json!(s.notify_push_per_hour));
    Value::Object(m)
}

fn meta_json() -> Value {
    let mut m = Map::new();
    for f in META {
        let kind = match f.kind {
            Kind::Bool => "boolean",
            Kind::Int => "integer",
            Kind::Str(_) => "string",
            Kind::Url(_) => "url",
            Kind::Text(_) => "text",
            Kind::Domains(_) => "string",
            Kind::Opt(_) => "string",
            Kind::Choice(_) => "choice",
        };
        let mut entry = json!({ "label": f.label, "description": f.description, "type": kind });
        if let Kind::Choice(choices) = f.kind {
            entry.put("choices", json!(choices));
        }
        // 留空時實際用的值（設定頁拿來當提示文字）。/ What a blank value means (the page shows it as the placeholder).
        if let Some(d) = blank_default(f.name) {
            entry.put("default", json!(d));
        }
        m.insert(f.name.into(), entry);
    }
    Value::Object(m)
}

/// 可以留空的字串設定裡，留空代表某個內建值的那些。/ Blank-able string settings whose blank stands for a built-in value.
fn blank_default(name: &str) -> Option<&'static str> {
    match name {
        "lan_scan_user_agent" | "carrier_user_agent" => Some(crate::lan::fingerprint::DEFAULT_USER_AGENT),
        _ => None,
    }
}

#[utoipa::path(get, path = "/api/site/settings", tag = "Site Settings", security(("bearer" = [])), responses((status = 200, description = "values + meta; empty objects for non-admins", body = super::schemas::SiteSettingsResponse)))]
async fn get_settings(State(state): State<AppState>, AuthUser(me): AuthUser) -> ApiResult<Json<Value>> {
    if !me.is_superuser {
        return Ok(Json(json!({ "values": {}, "meta": {} })));
    }
    let s = db::settings::get_solo(&state.db).await?;
    Ok(Json(json!({ "values": values_json(&s), "meta": meta_json(), "env": state.config.env_json() })))
}

/// DRF 欄位驗證（BooleanField / IntegerField / CharField max_length、不可空白）。
fn parse_value(f: &FieldMeta, v: &Value) -> Result<SettingValue, ApiError> {
    match f.kind {
        Kind::Bool => match v {
            Value::Bool(b) => Ok(SettingValue::Bool(*b)),
            Value::String(s) if matches!(s.to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "on") => Ok(SettingValue::Bool(true)),
            Value::String(s) if matches!(s.to_ascii_lowercase().as_str(), "false" | "0" | "no" | "off") => Ok(SettingValue::Bool(false)),
            Value::Number(n) if n.as_i64() == Some(1) => Ok(SettingValue::Bool(true)),
            Value::Number(n) if n.as_i64() == Some(0) => Ok(SettingValue::Bool(false)),
            _ => Err(ApiError::field(f.name, "Must be a valid boolean.")),
        },
        Kind::Int => match v {
            Value::Number(n) => n.as_i64().ok_or_else(|| ApiError::field(f.name, "A valid integer is required.")).map(SettingValue::Int),
            Value::String(s) => s.trim().parse::<i64>().map(SettingValue::Int).map_err(|_| ApiError::field(f.name, "A valid integer is required.")),
            _ => Err(ApiError::field(f.name, "A valid integer is required.")),
        },
        Kind::Str(max) => match v {
            Value::String(s) if s.is_empty() => Err(ApiError::field(f.name, "This field may not be blank.")),
            Value::String(s) if s.chars().count() > max => Err(ApiError::field(f.name, format!("Ensure this field has no more than {max} characters."))),
            Value::String(s) => Ok(SettingValue::Str(s.clone())),
            Value::Null => Err(ApiError::field(f.name, "This field may not be null.")),
            other => Ok(SettingValue::Str(other.to_string())),
        },
        Kind::Url(max) => match v {
            Value::String(s) if s.trim().is_empty() => Ok(SettingValue::Str(String::new())),
            Value::String(s) if s.chars().count() > max => Err(ApiError::field(f.name, format!("Ensure this field has no more than {max} characters."))),
            Value::String(s) => match reqwest::Url::parse(s.trim()) {
                Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some() => Ok(SettingValue::Str(s.trim().to_string())),
                _ => Err(ApiError::field(f.name, "Enter a valid http:// or https:// URL, or leave it blank.")),
            },
            _ => Err(ApiError::field(f.name, "Enter a valid http:// or https:// URL, or leave it blank.")),
        },
        Kind::Text(max) => match v {
            Value::String(s) => normalize_text(s, max).map(SettingValue::Str).map_err(|msg| ApiError::field(f.name, msg)),
            Value::Null => Ok(SettingValue::Str(String::new())),
            _ => Err(ApiError::field(f.name, "Not a valid string.")),
        },
        Kind::Domains(max) => match v {
            Value::String(s) => normalize_domains(s, max).map(SettingValue::Str).map_err(|msg| ApiError::field(f.name, msg)),
            Value::Null => Ok(SettingValue::Str(String::new())),
            _ => Err(ApiError::field(f.name, "Not a valid string.")),
        },
        Kind::Opt(max) => match v {
            Value::String(s) if s.trim().chars().count() > max => Err(ApiError::field(f.name, format!("Ensure this field has no more than {max} characters."))),
            Value::String(s) => Ok(SettingValue::Str(s.trim().to_string())),
            Value::Null => Ok(SettingValue::Str(String::new())),
            _ => Err(ApiError::field(f.name, "Not a valid string.")),
        },
        Kind::Choice(choices) => match v {
            Value::String(s) if choices.contains(&s.trim().to_ascii_lowercase().as_str()) => Ok(SettingValue::Str(s.trim().to_ascii_lowercase())),
            _ => Err(ApiError::field(f.name, format!("Must be one of: {}.", choices.join(", ")))),
        },
    }
}

/**
 * 一個 email 網域：小寫、去掉前面的 `@` 或整個信箱的使用者部分、結尾的 `.`；要是合法的主機名稱（ASCII、至少兩段、
 * 每段 1–63 字、不以 `-` 開頭或結尾、最後一段不是純數字）。不支援萬用字元，子網域要另外列出。與前端 `lib/registerDomains.ts` 一致。
 * One email domain: lower-cased, a leading `@` or a whole address's local part and a trailing `.` removed; must be a valid
 * hostname (ASCII, at least two labels, 1–63 characters each, no leading / trailing `-`, last label not all digits). No
 * wildcards: subdomains are listed separately. Mirrors `lib/registerDomains.ts`.
 */
pub fn normalize_domain(raw: &str) -> Result<String, String> {
    let mut d = raw.trim();
    if let Some((_, after)) = d.rsplit_once('@') {
        d = after;
    }
    let d = d.trim().trim_end_matches('.').to_ascii_lowercase();
    if d.is_empty() {
        return Err("is empty".into());
    }
    if d.contains('*') {
        return Err("wildcards are not supported; list each subdomain".into());
    }
    if !d.is_ascii() {
        return Err("use the ASCII (xn--) form of the domain".into());
    }
    if d.len() > 253 {
        return Err("is longer than 253 characters".into());
    }
    if !d.contains('.') {
        return Err("needs a dot, like example.com".into());
    }
    for label in d.split('.') {
        if label.is_empty() {
            return Err("has an empty part between dots".into());
        }
        if label.len() > 63 {
            return Err("has a part longer than 63 characters".into());
        }
        if !label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err("may only contain letters, digits, hyphens and dots".into());
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err("has a part that starts or ends with a hyphen".into());
        }
    }
    if d.rsplit('.').next().is_some_and(|tld| tld.bytes().all(|b| b.is_ascii_digit())) {
        return Err("must end in a name, not a number".into());
    }
    Ok(d)
}

/**
 * 網域清單：以逗號、分號或空白分開，逐一正規化、去重（保留順序），用逗號接起來；空白 = 沿用系統預設。
 * 第一個壞掉的值會被點名。接起來的長度不可超過 `max`。
 * A domain list: split on commas, semicolons or whitespace, each normalised and de-duplicated (order kept), joined with
 * commas; blank = the system default. The first bad value is named. The joined text may not exceed `max`.
 */
pub fn normalize_domains(raw: &str, max: usize) -> Result<String, String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.split(|c: char| c == ',' || c == ';' || c.is_whitespace()).filter(|p| !p.is_empty()) {
        let d = normalize_domain(part).map_err(|why| format!("\"{part}\" {why}."))?;
        if !out.contains(&d) {
            out.push(d);
        }
    }
    let joined = out.join(",");
    if joined.chars().count() > max {
        return Err(format!("Ensure this field has no more than {max} characters."));
    }
    Ok(joined)
}

/// 登入頁與授權頁的三種樣子（Tapi 版每一頁有自己的場景）。/ The three looks of the sign-in and approval pages (the Tapi look has a scene per page).
pub const SIGNIN_STYLES: [&str; 3] = ["standard", "discreet", "tapi"];
/// 低調登入頁的句子：一行一句，最多幾句、每句幾個字。/ The discreet page's lines: how many, and characters per line.
const SIGNIN_MESSAGE_LINES: usize = 6;
const SIGNIN_LINE_MAX: usize = 80;
/// 整段的上限（六句各 80 字加換行，永遠不會比逐行的限制先碰到）。/ The whole text (never reached before the per-line limits).
pub const SIGNIN_MESSAGE_MAX: usize = SIGNIN_MESSAGE_LINES * (SIGNIN_LINE_MAX + 1);

/**
 * 低調登入頁的句子（一行一句，輪流打出來）：換行統一成 `\n`、每句去頭尾空白、空行拿掉；超過句數、某句太長、
 * 整段太長或有其他控制字元就拒絕。與前端 `lib/signinLook.ts` 的 `joinLines` / `messageProblem` 一致。
 * The discreet page's lines (one per line, typed in turn): newlines normalised to `\n`, each line trimmed, blank
 * lines dropped; too many lines, a line or the whole text too long, or other control characters are refused.
 * Mirrors `joinLines` / `messageProblem` in the frontend's `lib/signinLook.ts`.
 */
fn normalize_text(raw: &str, max: usize) -> Result<String, String> {
    let lines: Vec<&str> = raw.split('\n').map(|l| l.trim_end_matches('\r').trim()).filter(|l| !l.is_empty()).collect();
    let text = lines.join("\n");
    if text.chars().any(|c| c.is_control() && c != '\n') {
        return Err("Use plain text without control characters.".into());
    }
    if lines.len() > SIGNIN_MESSAGE_LINES {
        return Err(format!("Use at most {SIGNIN_MESSAGE_LINES} lines."));
    }
    if lines.iter().any(|l| l.chars().count() > SIGNIN_LINE_MAX) {
        return Err(format!("Keep each line to {SIGNIN_LINE_MAX} characters or fewer."));
    }
    if text.chars().count() > max {
        return Err(format!("Ensure this field has no more than {max} characters."));
    }
    Ok(text)
}

#[utoipa::path(post, path = "/api/site/settings", tag = "Site Settings", security(("bearer" = [])), request_body(content = Object, description = "Partial update: {field: value, …} using the keys of `values`. `tunnel_names_refused` also takes a change, {\"add\": [names], \"remove\": [names]}, applied to the list as the server holds it now"), responses((status = 200, body = super::schemas::SiteSettingsResponse), (status = 400, description = "{field: [message]}", body = Object), (status = 403, body = super::schemas::ErrorBody)))]
async fn update_settings(State(state): State<AppState>, Doer(me, by): Doer, headers: HeaderMap, AppJson(body): AppJson<Value>) -> ApiResult<Json<Value>> {
    if !me.is_superuser {
        return Err(ApiError::forbidden("Permission denied. Only administrators can modify system settings."));
    }
    // 名單可以送增減（`{"add": [...], "remove": [...]}`，管理員的面板這樣送）：照資料庫現在的名單套用，面板手上的舊名單
    // 蓋不掉別筆。送字串 = 整份換掉（照舊）。要加的先檢查，壞掉的在任何東西寫進去之前就回錯。
    // The list may be sent as a change (`{"add": [...], "remove": [...]}`; the administrators' panel does): applied to
    // the list the database holds now, so an old copy in a panel cannot overwrite other entries. A string = the whole
    // list replaced (as before). What is added is checked first, so a bad entry is refused before anything is written.
    let names_change = match body.get(NAMES_REFUSED) {
        Some(Value::Object(change)) => {
            let (add, remove) = (names_of(change, "add")?, names_of(change, "remove")?);
            crate::tunnel_names_refused::normalize(&add.join(",")).map_err(|why| ApiError::field(NAMES_REFUSED, why))?;
            Some(NamesChange { add, remove })
        }
        _ => None,
    };
    let mut updates = Vec::new();
    for f in META {
        if f.name == NAMES_REFUSED && names_change.is_some() {
            continue;
        }
        if let Some(v) = body.get(f.name) {
            // SSH 主機不能是你現在看網頁用的名稱（PUBLIC_URL 另有其名時）：那個名稱的登入會被擋，等於把自己鎖在外面。
            // The SSH host must not be the name you are using the web at right now (when PUBLIC_URL names another):
            // sign-ins through it would be refused, locking you out.
            if f.name == "server_ssh_host" {
                let wanted = v.as_str().map(crate::ssh_host::strip_port).unwrap_or_default();
                let web = crate::ssh_host::web_host(state.config.public_base().as_deref());
                let here = crate::ssh_host::request_host(&headers);
                if !wanted.is_empty() && web.as_deref().is_some_and(|w| w != wanted) && here.as_deref() == Some(wanted.as_str()) {
                    return Err(ApiError::field(f.name, format!("That is the name you are using the web at right now; sign-ins through it would be refused. The web address is {} — open Telepy there to set this, or change the public address first.", web.unwrap_or_default())));
                }
            }
            // 環境變數有設的鍵鎖住：它說了算，存了也不會生效。/ A key whose variable is set is locked: it wins anyway.
            if let (Some(var), Some(_)) = (crate::server_settings::env_var(f.name), state.config.env_value(f.name)) {
                return Err(ApiError::field(f.name, crate::server_settings::locked_message(var)));
            }
            let value = normalize(f.name, parse_value(f, v)?)?;
            validate(f.name, &value)?;
            updates.push((f.name, value));
        }
    }
    // 開啟「必須有 TOTP / passkey」前，管理員自己要先有，否則會把自己鎖在設定畫面外（關閉永遠可以）。
    // Turning a requirement on needs that factor on the admin's own account first; turning it off is always allowed.
    let current = db::settings::get_solo(&state.db).await?;
    let turning_on = |name: &str, was: bool| !was && updates.iter().any(|(n, v)| *n == name && matches!(v, SettingValue::Bool(true)));
    let need_totp = turning_on("mfa_require_totp", current.mfa_require_totp);
    let need_passkey = turning_on("mfa_require_passkey", current.mfa_require_passkey);
    if need_totp || need_passkey {
        let mine = super::mfa::factors(&state, me.id).await?;
        if need_totp && !mine.totp {
            return Err(ApiError::field("mfa_require_totp", "Set up an authenticator app on your own account first."));
        }
        if need_passkey && mine.passkeys == 0 {
            return Err(ApiError::field("mfa_require_passkey", "Register a passkey on your own account first."));
        }
    }
    // 選了自訂名稱就要有名字（這次一起送、或之前存過的）。/ A custom app name needs a name (sent now or saved before).
    let saved = |name: &str, before: &str| -> String {
        updates.iter().find(|(n, _)| *n == name).and_then(|(_, v)| if let SettingValue::Str(s) = v { Some(s.clone()) } else { None }).unwrap_or_else(|| before.to_string())
    };
    if saved("app_name_mode", &current.app_name_mode) == "custom" && saved("app_name", &current.app_name).is_empty() {
        return Err(ApiError::field("app_name", "Enter a name, or choose Telepy or the domain."));
    }
    let touches_mfa = updates.iter().any(|(n, _)| n.starts_with("mfa_require_"));
    // 一起存、一起不存：名單的增減到這裡還可能被拒絕（加了之後整份太長，要看資料庫現在的名單才知道），那樣什麼都沒有寫。
    // Saved together or not at all: the change to the list may still be refused here (too long once added, which only the list
    // in the database can tell), and then nothing was written.
    let (before, after) = db::settings::save(&state.db, updates, names_change).await?.map_err(|why| ApiError::field(NAMES_REFUSED, why))?;
    if touches_mfa {
        state.mfa.requirement.invalidate_all();
    }
    state.webhooks.invalidate();
    // 伺服器設定的記憶體快照（log 等級也在這裡換）。換不成的話已經存了，那一行還是要寫。
    // The server settings snapshot (the log level switches here too). If that fails they are saved all the same, and have their line.
    let reloaded = state.config.reload_saved(&state.db).await;
    if let Some(what) = changes(&before, &after) {
        state.gateway.event("site_settings", None, None, None, format!("{by} changed the site settings: {what}")).await;
    }
    reloaded?;
    Ok(Json(json!({ "values": values_json(&after), "meta": meta_json(), "env": state.config.env_json() })))
}

/// 這次存檔改了什麼，照頁面的順序，每一項從什麼變成什麼；都沒有變 = `None`。
/// What a save changed, in the page's order, each from what to what; `None` when everything stayed the same.
fn changes(before: &SiteSettings, after: &SiteSettings) -> Option<String> {
    let (before, after) = (values_json(before), values_json(after));
    let changed: Vec<String> = META.iter().filter_map(|f| change(f, before.get(f.name)?, after.get(f.name)?)).collect();
    (!changed.is_empty()).then(|| changed.join("; "))
}

/// 用逗號分開的清單：說多了、少了哪幾筆，不說整份。/ Comma-separated lists: the log says what came and went, not the whole list.
const LISTS: [&str; 3] = ["valid_register_domains", NAMES_REFUSED, "server_gateway_proxy_protocol_from"];

fn change(f: &FieldMeta, was: &Value, is: &Value) -> Option<String> {
    if !LISTS.contains(&f.name) {
        return from_to(f.label, was, is, shown);
    }
    let entries = |v: &Value| -> Vec<String> { v.as_str().unwrap_or_default().split(',').map(|e| e.trim().to_string()).filter(|e| !e.is_empty()).collect() };
    came_and_went(&entries(was), &entries(is), String::clone).map(|said| format!("{}: {said}", f.label))
}

/// 一個設定值寫進紀錄的樣子。/ A setting's value as the log writes it.
fn shown(value: &Value) -> String {
    match value {
        Value::Bool(on) => on_off(on),
        Value::String(text) if text.is_empty() => "(blank)".to_string(),
        Value::String(text) => quoted(&origin_only(text)),
        other => other.to_string(),
    }
}

const NAMES_REFUSED: &str = "tunnel_names_refused";

/// 名單增減裡的一邊（`add` / `remove`）：一串字串，沒給 = 空的。/ One side of a change to the list (`add` / `remove`): a
/// list of strings, none when absent.
fn names_of(change: &Map<String, Value>, side: &str) -> Result<Vec<String>, ApiError> {
    let wrong = || ApiError::field(NAMES_REFUSED, "Send the names to add and to remove as lists of text: {\"add\": [\"…\"], \"remove\": [\"…\"]}.");
    match change.get(side) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items.iter().map(|item| item.as_str().map(str::to_string).ok_or_else(wrong)).collect(),
        Some(_) => Err(wrong()),
    }
}

/// 伺服器設定存檔前的整理與檢查（`server_settings` 的純函式）。/ Server settings, normalised and checked before saving.
fn normalize(name: &str, value: SettingValue) -> Result<SettingValue, ApiError> {
    use crate::server_settings as ss;
    let SettingValue::Str(s) = &value else { return Ok(value) };
    let checked = match name {
        "client_ip_hops" => ss::check_hops(s),
        "client_ip_header" => ss::check_header_name(s),
        "server_gateway_proxy_protocol_from" => ss::check_cidr_list(s),
        "server_log_level" => ss::check_log_level(s),
        "server_google_client_id" => ss::check_google_client_id(s),
        "server_public_url" => ss::check_public_url(s),
        "server_ssh_host" => ss::check_ssh_host(s),
        "server_proxy_url" => ss::check_proxy_url(s),
        "app_name" => crate::app_manifest::check_name(s),
        // 原封不動放進 HTTP 請求：一行、看得見的 ASCII。/ Goes into an HTTP request as is: one line of visible ASCII.
        "lan_scan_user_agent" | "carrier_user_agent" => crate::lan::fingerprint::check_user_agent(s),
        // 整理成存的樣子（小寫、去重、逗號分開），壞掉的那一筆會被點名。/ Tidied into its stored form; a bad entry is named.
        "tunnel_names_refused" => crate::tunnel_names_refused::normalize(s),
        _ => return Ok(value),
    };
    checked.map(SettingValue::Str).map_err(|msg| ApiError::field(name, msg))
}

/// 個別欄位的值域（型別檢查之外）。/ Per-field value constraints beyond the type check.
fn validate(name: &str, value: &SettingValue) -> Result<(), ApiError> {
    match (name, value) {
        ("desktop_clipboard", SettingValue::Str(s)) if !crate::desktop::Clipboard::VALUES.contains(&s.as_str()) => {
            Err(ApiError::field(name, format!("Must be one of: {}.", crate::desktop::Clipboard::VALUES.join(", "))))
        }
        ("signin_page_style" | "signin_oauth_style" | "signin_cli_style" | "signin_consent_style", SettingValue::Str(s)) if !SIGNIN_STYLES.contains(&s.as_str()) => {
            Err(ApiError::field(name, format!("Must be one of: {}.", SIGNIN_STYLES.join(", "))))
        }
        ("desktop_max_resolution" | "remote_browser_max_resolution", SettingValue::Int(n)) if !(640..=16384).contains(n) => Err(ApiError::field(name, "Must be between 640 and 16384.")),
        ("desktop_max_sessions" | "desktop_session_idle_timeout", SettingValue::Int(n)) if *n < 0 => Err(ApiError::field(name, "Must be 0 or more.")),
        // 網址會放進裝置上的 shell 指令。/ The URL goes into a shell command on the device.
        ("device_ip_lookup_url", SettingValue::Str(s)) if !s.is_empty() && !crate::device_info::safe_url(s) => {
            Err(ApiError::field(name, "Use only letters, digits and . - _ : / ? = & in the address."))
        }
        // 這三個值會進 kasm-browser 的命令列（Xkasmvnc 的參數、chromium 的啟動指令）：格式不對就不收。空字串 = 用預設。
        // These three reach kasm-browser's command lines (Xkasmvnc's arguments, chromium's launch command): a
        // malformed value is refused. Empty = the default.
        ("remote_browser_geometry", SettingValue::Str(s)) if !s.is_empty() && !crate::remote_browser::valid_geometry(s) => {
            Err(ApiError::field(name, "Use WIDTHxHEIGHT in pixels, for example 1280x720."))
        }
        ("remote_browser_language", SettingValue::Str(s)) if !s.is_empty() && !crate::remote_browser::valid_language(s) => {
            Err(ApiError::field(name, "Use a language tag such as zh-TW, en-US or ja-JP."))
        }
        ("remote_browser_homepage", SettingValue::Str(s)) if !s.is_empty() && !crate::remote_browser::valid_homepage(s) => {
            Err(ApiError::field(name, "Use an http:// or https:// address without spaces."))
        }
        ("proxy_max_connections", SettingValue::Int(n)) if !(1..=1024).contains(n) => Err(ApiError::field(name, "Must be between 1 and 1024.")),
        ("proxy_max_sessions", SettingValue::Int(n)) if !(1..=64).contains(n) => Err(ApiError::field(name, "Must be between 1 and 64.")),
        ("api_token_max_days", SettingValue::Int(n)) if !(0..=crate::auth::api_tokens::MAX_DAYS_SETTING).contains(n) => Err(ApiError::field(name, "Must be between 0 and 3650 days.")),
        ("user_key_max_days" | "recording_retention_days", SettingValue::Int(n)) if !(0..=crate::db::settings::MAX_DAYS).contains(n) => {
            Err(ApiError::field(name, "Must be between 0 and 3650 days (0 = no limit)."))
        }
        ("api_call_rows_per_credential", SettingValue::Int(n)) if !(1_000..=1_000_000).contains(n) => Err(ApiError::field(name, "Must be between 1000 and 1000000 rows.")),
        ("api_call_rows_total", SettingValue::Int(n)) if !(10_000..=10_000_000).contains(n) => Err(ApiError::field(name, "Must be between 10000 and 10000000 rows.")),
        ("api_call_hourly_days", SettingValue::Int(n)) if !(30..=3650).contains(n) => Err(ApiError::field(name, "Must be between 30 and 3650 days.")),
        ("notify_max_webhooks", SettingValue::Int(n)) if !(0..=100).contains(n) => Err(ApiError::field(name, "Must be between 0 and 100.")),
        ("notify_push_max_delay", SettingValue::Int(n)) if !(0..=86_400).contains(n) => Err(ApiError::field(name, "Must be between 0 and 86400 seconds.")),
        ("notify_push_per_hour", SettingValue::Int(n)) if !(1..=500).contains(n) => Err(ApiError::field(name, "Must be between 1 and 500.")),
        ("command_approval_timeout", SettingValue::Int(n)) if !(30..=86_400).contains(n) => Err(ApiError::field(name, "Must be between 30 and 86400 seconds.")),
        ("terminal_detach_max_secs", SettingValue::Int(n)) if !crate::terminal_detach::SITE_MAX_RANGE.contains(n) => Err(ApiError::field(name, "Must be between 0 and 86400 seconds.")),
        ("signin_lifetime", SettingValue::Int(n)) if !crate::auth::sessions::SIGNIN_LIFETIME_RANGE.contains(n) => {
            Err(ApiError::field(name, "Must be between 300 seconds (5 minutes) and 31536000 seconds (365 days)."))
        }
        ("signin_access_lifetime", SettingValue::Int(n)) if !crate::auth::sessions::ACCESS_LIFETIME_RANGE.contains(n) => {
            Err(ApiError::field(name, "Must be between 60 seconds (1 minute) and 86400 seconds (24 hours)."))
        }
        ("signin_max_failures", SettingValue::Int(n)) if !(0..=crate::signin_limit::MAX_FAILURES_SETTING).contains(n) => Err(ApiError::field(name, "Must be between 0 and 100.")),
        ("signin_lockout_minutes", SettingValue::Int(n)) if !(1..=crate::signin_limit::MAX_LOCKOUT_MINUTES).contains(n) => {
            Err(ApiError::field(name, "Must be between 1 and 1440 minutes."))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains_are_normalised_and_deduplicated() {
        assert_eq!(normalize_domains(" Gmail.com, @MyCorp.com ;alice@mycorp.com  sub.mycorp.com. ", 512).unwrap(), "gmail.com,mycorp.com,sub.mycorp.com");
        assert_eq!(normalize_domains("", 512).unwrap(), "", "blank = the system default");
        assert_eq!(normalize_domains(" , ,", 512).unwrap(), "");
        assert_eq!(normalize_domains("xn--fiqs8s.cn", 512).unwrap(), "xn--fiqs8s.cn");
    }

    #[test]
    fn bad_domains_are_named() {
        for bad in ["localhost", "*.mycorp.com", "a..com", "-a.com", "a-.com", "exa_mple.com", "1.2.3.4", "公司.tw", "mycorp.123"] {
            let e = normalize_domains(&format!("gmail.com,{bad}"), 512);
            assert!(e.is_err(), "{bad} should be refused");
            assert!(e.unwrap_err().contains(bad), "the message names {bad}");
        }
        assert!(normalize_domains("my corp@.com", 512).is_err(), "split on the space: `my` has no dot");
        assert!(normalize_domains(&format!("{}.com", "a".repeat(64)), 512).is_err(), "label over 63");
        assert!(normalize_domains(&format!("{}.com", "a".repeat(250)), 512).is_err(), "domain over 253");
    }

    #[test]
    fn domains_respect_the_length_limit() {
        let many: Vec<String> = (0..60).map(|i| format!("d{i:02}.example.com")).collect();
        let e = normalize_domains(&many.join(","), 512).unwrap_err();
        assert!(e.contains("512"));
        assert!(normalize_domains(&many[..20].join(","), 512).is_ok());
    }

    #[test]
    fn signin_lines_are_trimmed_and_limited() {
        let max = SIGNIN_MESSAGE_MAX;
        assert_eq!(normalize_text("  Hello \r\n\n   \n  world  \n", max).unwrap(), "Hello\nworld", "trimmed, blank lines dropped");
        assert_eq!(normalize_text("   \n \n", max).unwrap(), "", "blank = the built-in lines");
        assert!(normalize_text(&"字".repeat(80), max).is_ok(), "counted in characters, not bytes");
        assert_eq!(normalize_text(&"x".repeat(81), max).unwrap_err(), "Keep each line to 80 characters or fewer.");
        let six = vec!["a"; 6].join("\n");
        assert!(normalize_text(&six, max).is_ok());
        assert_eq!(normalize_text(&format!("{six}\nb"), max).unwrap_err(), "Use at most 6 lines.");
        assert!(normalize_text(&vec!["字".repeat(80); 6].join("\n"), max).is_ok(), "the whole-text cap never bites first");
        assert!(normalize_text("tab\there", max).is_err());
        assert!(normalize_text("bell\u{7}", max).is_err());
    }
}
