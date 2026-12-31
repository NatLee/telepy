//! webhook 訊息的句子：依每個 webhook 選的語言（English / 繁體中文 / 日本語）從事件的結構化欄位組出來。
//! 這些訊息直接進 Slack / Discord…，沒有前端可以翻譯，所以在這裡做。純函式，欄位缺了就留空白，不會失敗。
//! Webhook sentences in the webhook's language, built from the event's structured fields. Messages go straight
//! into chat apps with no frontend to translate them, so it happens here. Pure; missing fields render empty.

use serde_json::Value;

use super::catalog::Kind;
use super::TunnelRef;
use crate::util::utc_minutes;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    ZhTw,
    Ja,
}

impl Lang {
    pub const ALL: &'static [Lang] = &[Lang::En, Lang::ZhTw, Lang::Ja];

    pub fn as_str(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::ZhTw => "zh-TW",
            Lang::Ja => "ja",
        }
    }

    pub fn parse(s: &str) -> Option<Lang> {
        Self::ALL.iter().copied().find(|l| l.as_str() == s)
    }

    /// 使用者的介面語言（`auto` / 沒設 → English）。/ From a UI language preference.
    pub fn from_pref(s: Option<&str>) -> Lang {
        s.and_then(Lang::parse).unwrap_or(Lang::En)
    }

    /// 「在 Telepy 打開」連結的字。/ The link label.
    pub fn open_label(self) -> &'static str {
        match self {
            Lang::En => "Open in Telepy",
            Lang::ZhTw => "在 Telepy 開啟",
            Lang::Ja => "Telepy で開く",
        }
    }
}

fn s<'a>(data: &'a Value, key: &str) -> &'a str {
    data.get(key).and_then(Value::as_str).unwrap_or("")
}

/// `geo` 物件裡的地點：`Example Net, TW`（沒有業者名稱就用 AS 號碼）；沒有資料 = 空字串。
/// The place in a `geo` object: network owner (else the AS number) and country; empty without data.
fn ip_place(geo: &Value) -> String {
    let org = geo.get("org").and_then(Value::as_str).filter(|o| !o.is_empty()).map(str::to_string);
    let network = org.or_else(|| geo.get("asn").and_then(Value::as_u64).map(|n| format!("AS{n}")));
    let country = geo.get("country").and_then(Value::as_str).filter(|c| !c.is_empty()).map(str::to_string);
    [network, country].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// `203.0.113.9 (Example Net, TW)`；中日文用全形括號。/ An address with its place; full-width brackets in CJK.
fn with_place(ip: &str, place: &str, lang: Lang) -> String {
    match (place.is_empty(), lang) {
        (true, _) => ip.to_string(),
        (false, Lang::En) => format!("{ip} ({place})"),
        (false, _) => format!("{ip}（{place}）"),
    }
}

fn tri(lang: Lang, en: String, zh: String, ja: String) -> String {
    match lang {
        Lang::En => en,
        Lang::ZhTw => zh,
        Lang::Ja => ja,
    }
}

/// 指令只取一行、最多 120 字。/ One line of a command, at most 120 characters.
fn cmd(data: &Value) -> String {
    let one = s(data, "command").replace('\n', " ⏎ ");
    match one.char_indices().nth(120) {
        Some((i, _)) => format!("{}…", one.get(..i).unwrap_or_default()),
        None => one,
    }
}

/// 登入方式與失敗原因的說法（不認得的照原樣）。/ Sign-in methods and failure reasons in words (unknown ones as they are).
fn sign_in_word(lang: Lang, code: &str) -> String {
    let (en, zh, ja) = match code {
        "password" => ("password", "密碼", "パスワード"),
        "google" => ("Google", "Google", "Google"),
        "passkey" => ("passkey", "passkey", "パスキー"),
        "bad_password" => ("wrong password", "密碼錯誤", "パスワードが違います"),
        "mfa_failed" => ("wrong second factor", "第二步驟驗證錯誤", "2 段階目の認証に失敗"),
        "inactive" => ("account disabled", "帳號已停用", "アカウントが無効"),
        "google_account_conflict" => ("username taken by a password account", "帳號名稱已被密碼帳號使用", "ユーザー名がパスワードのアカウントと重複"),
        other => (other, other, other),
    };
    tri(lang, en.to_string(), zh.to_string(), ja.to_string())
}

/// 短標題（ntfy 標題、Teams 卡片標題、JSON 的 `title`）。/ The short title.
pub fn title(kind: Kind, lang: Lang) -> String {
    let (zh, ja) = match kind {
        Kind::TunnelOffline => ("通道離線", "トンネルがオフライン"),
        Kind::TunnelOnline => ("通道恢復連線", "トンネルが再接続"),
        Kind::TunnelDegraded => ("SSH 沒有回應", "SSH が応答しない"),
        Kind::TunnelRecovered => ("SSH 恢復回應", "SSH が復旧"),
        Kind::TunnelIpChanged => ("裝置換了 IP", "デバイスの IP が変更"),
        Kind::TunnelLeft => ("通道在裝置上被移除了", "デバイス側でトンネルを削除"),
        Kind::TunnelHostKeyChanged => ("裝置的 host key 變了", "ホストキーが変更"),
        Kind::DeviceClaimAttempt => ("別的帳號想接管裝置", "別アカウントによるデバイスの登録"),
        Kind::DeviceWarning => ("裝置需要注意", "デバイスの要確認"),
        Kind::LanNewHosts => ("網路上有新機器", "ネットワークに新しいマシン"),
        Kind::LanWatchedHost => ("注意的機器有變化", "注目しているマシンに変化"),
        Kind::ShareReceived => ("有通道分享給你", "トンネルが共有されました"),
        Kind::ShareEnded => ("分享結束", "共有の終了"),
        Kind::ShareByCredential => ("用你的帳號改了分享", "あなたのアカウントで共有が変更されました"),
        Kind::AccessRequested => ("存取申請", "アクセス申請"),
        Kind::AccessDecided => ("存取申請有結果了", "アクセス申請の結果"),
        Kind::CommandApprovalRequested => ("指令等待核准", "コマンドの承認待ち"),
        Kind::CommandApprovalDecided => ("指令申請有結果了", "コマンド申請の結果"),
        Kind::CommandBlocked => ("指令被擋下", "コマンドをブロック"),
        Kind::SessionStarted => ("有人開了連線", "セッション開始"),
        Kind::SessionWatched => ("有人在看你的終端機", "ターミナルを見ている人がいます"),
        Kind::McpSessionOpened => ("MCP agent 開了 session", "MCP エージェントのセッション開始"),
        Kind::McpSessionClosed => ("MCP agent 的 session 關閉", "MCP エージェントのセッション終了"),
        Kind::AccountSignIn => ("新的登入", "新しいサインイン"),
        Kind::AccountSignInNewDevice => ("新裝置登入", "新しいデバイスからのサインイン"),
        Kind::AccountSignInFailed => ("登入失敗", "サインイン失敗"),
        Kind::KeyExpiring => ("SSH 金鑰快到期", "SSH 鍵の期限が近い"),
        Kind::KeyExpired => ("SSH 金鑰已到期", "SSH 鍵の期限切れ"),
        Kind::TokenUnused => ("API token 很久沒用了", "API トークンが長期間未使用"),
        Kind::UserCreated => ("新帳號", "新しいアカウント"),
        Kind::UserRegistrationRequested => ("有人申請帳號", "アカウントの申請"),
        Kind::CarriersUpdated => ("裝置載體已更新", "デバイスのキャリアを更新"),
        Kind::CarriersUpdateFailed => ("裝置載體更新失敗", "デバイスのキャリアの更新に失敗"),
        Kind::Test => ("測試", "テスト"),
    };
    tri(lang, kind.title().to_string(), zh.to_string(), ja.to_string())
}

fn session_what(lang: Lang, kind: &str, account: &str) -> String {
    let acc = |en: &str, zh: &str, ja: &str| -> String {
        if account.is_empty() {
            tri(lang, en.to_string(), zh.to_string(), ja.to_string())
        } else {
            tri(lang, format!("{en} as {account}"), format!("{zh}（帳號 {account}）"), format!("{ja}（アカウント {account}）"))
        }
    };
    match kind {
        "terminal" => acc("a web terminal", "網頁終端機", "Web ターミナル"),
        "lan_terminal" => acc("a terminal to a LAN host", "到區網主機的終端機", "LAN ホストへのターミナル"),
        "files" => acc("the file manager", "檔案管理", "ファイルマネージャー"),
        "browser" => acc("a remote browser", "遠端瀏覽器", "リモートブラウザー"),
        "desktop" => acc("a remote desktop", "遠端桌面", "リモートデスクトップ"),
        "rustdesk" => acc("a RustDesk session", "RustDesk 連線", "RustDesk セッション"),
        other => acc(other, other, other),
    }
}

/// 改了分享的是哪個登入或 token，照它自己說的名字。/ The sign-in or token that changed sharing, by the name it goes by.
fn credential(lang: Lang, via: &Value) -> String {
    let name = s(via, "name");
    let sign_in = via.get("sign_in").and_then(Value::as_i64).unwrap_or(0);
    match s(via, "kind") {
        "cli" => {
            let unverified = !name.is_empty() && via.get("verified").and_then(Value::as_bool) == Some(false);
            let about = [
                (!name.is_empty()).then(|| name.to_string()),
                unverified.then(|| tri(lang, "name not verified".into(), "名稱未查證".into(), "名前は未確認".into())),
                Some(tri(lang, format!("sign-in {sign_in}"), format!("登入 {sign_in}"), format!("サインイン {sign_in}"))),
            ];
            let about: Vec<String> = about.into_iter().flatten().collect();
            tri(lang, format!("telepy CLI ({})", about.join(", ")), format!("telepy CLI（{}）", about.join("，")), format!("telepy CLI（{}）", about.join("、")))
        }
        "token" => tri(lang, format!("API token \"{name}\""), format!("API token「{name}」"), format!("API トークン「{name}」")),
        _ => tri(lang, format!("The app \"{name}\" (sign-in {sign_in})"), format!("app「{name}」（登入 {sign_in}）"), format!("アプリ「{name}」（サインイン {sign_in}）")),
    }
}

/// 一段時間裡有什麼：「VIEW: pi, until 2026-12-31 15:59 UTC, through the group ops」。
/// What is held for one stretch of time: "VIEW: pi, until 2026-12-31 15:59 UTC, through the group ops".
fn stretch(lang: Lang, c: &Value, group: &str) -> String {
    let until = Some(s(c, "expires_at")).filter(|at| !at.is_empty()).map(utc_minutes);
    let level = match s(c, "permission") {
        "" => {
            return match until {
                None => tri(lang, "no access any more".into(), "不能用了".into(), "アクセスなし".into()),
                Some(at) => tri(lang, format!("no access until {at}"), format!("到 {at} 為止不能用"), format!("{at} までアクセスなし")),
            }
        }
        level => level.to_uppercase(),
    };
    let accounts = c.get("accounts").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
    let level = match accounts.as_str() {
        _ if c.get("every_account").and_then(Value::as_bool) == Some(true) => level,
        "" => tri(lang, format!("{level}, no account"), format!("{level}，沒有登入帳號"), format!("{level}、アカウントなし")),
        some => tri(lang, format!("{level}: {some}"), format!("{level}：{some}"), format!("{level}：{some}")),
    };
    let through = (!group.is_empty()).then(|| tri(lang, format!("through the group {group}"), format!("經由群組 {group}"), format!("グループ {group} 経由")));
    let until = until.map(|at| tri(lang, format!("until {at}"), format!("到 {at}"), format!("{at} まで")));
    let parts: Vec<String> = [Some(level), until, through].into_iter().flatten().collect();
    parts.join(match lang {
        Lang::En => ", ",
        Lang::ZhTw => "，",
        Lang::Ja => "、",
    })
}

/// 誰（或哪個群組）在哪條通道，現在有什麼、接著又會怎樣：「bob on nas (EDIT: pi, until 2026-12-24 18:40 UTC; then VIEW: pi)」。
/// Who (or which group) on which tunnel, what they have now and what comes next: "bob on nas (EDIT: pi, until 2026-12-24 18:40 UTC; then VIEW: pi)".
fn has_now(lang: Lang, c: &Value) -> String {
    let (tunnel, user, group) = (s(c, "tunnel"), s(c, "user"), s(c, "group"));
    let who = if user.is_empty() {
        tri(lang, format!("the group {group} on {tunnel}"), format!("{tunnel} 的群組 {group}"), format!("{tunnel} のグループ {group}"))
    } else {
        tri(lang, format!("{user} on {tunnel}"), format!("{tunnel} 的 {user}"), format!("{tunnel} の {user}"))
    };
    let from = match s(c, "from") {
        "" => String::new(),
        at => {
            let at = utc_minutes(at);
            tri(lang, format!("from {at}: "), format!("從 {at} 起："), format!("{at} から："))
        }
    };
    let first = stretch(lang, c, if user.is_empty() { "" } else { group });
    let next = c.get("then").and_then(Value::as_array).into_iter().flatten().map(|after| {
        let after = stretch(lang, after, s(after, "group"));
        // 中文後面接英文字母或數字才空一格。/ Chinese takes a space only before Latin letters and digits.
        let gap = if after.starts_with(|c: char| c.is_ascii()) { " " } else { "" };
        tri(lang, format!("; then {after}"), format!("；之後{gap}{after}"), format!("。その後は{gap}{after}"))
    });
    let next: String = next.collect();
    let more = match c.get("more_later").and_then(Value::as_u64).unwrap_or(0) {
        0 => String::new(),
        n => tri(lang, format!("; and {n} more {} after that", if n == 1 { "change" } else { "changes" }), format!("；之後還會再變 {n} 次"), format!("。その後さらに {n} 回変わります")),
    };
    let what = format!("{from}{first}{next}{more}");
    tri(lang, format!("{who} ({what})"), format!("{who}（{what}）"), format!("{who}（{what}）"))
}

/// 事件的完整句子。/ The event's sentence.
pub fn sentence(kind: Kind, lang: Lang, tunnel: Option<&TunnelRef>, d: &Value) -> String {
    let t = tunnel.map(|t| t.name.as_str()).unwrap_or("");
    let port = tunnel.map(|t| t.reverse_port).unwrap_or(0);
    let by = s(d, "by");
    match kind {
        Kind::TunnelOffline => tri(lang, format!("{t} is offline (port {port})"), format!("{t} 離線了（port {port}）"), format!("{t} がオフラインになりました（ポート {port}）")),
        Kind::TunnelOnline => tri(lang, format!("{t} is back online (port {port})"), format!("{t} 恢復連線了（port {port}）"), format!("{t} が再接続しました（ポート {port}）")),
        Kind::TunnelDegraded => tri(
            lang,
            format!("{t} is connected, but its SSH server is not answering (port {port})"),
            format!("{t} 的通道還連著，但 SSH 沒有回應（port {port}）"),
            format!("{t} のトンネルは接続中ですが、SSH が応答しません（ポート {port}）"),
        ),
        Kind::TunnelRecovered => tri(lang, format!("{t} answers SSH again (port {port})"), format!("{t} 的 SSH 恢復回應了（port {port}）"), format!("{t} の SSH が再び応答しています（ポート {port}）")),
        Kind::TunnelIpChanged => {
            let (ip, prev) = (s(d, "ip"), s(d, "previous_ip"));
            // 換了業者 / 國家時說出來，並附上兩邊在哪（有資料才有）。/ Another network or country is named, with both places.
            let (to, from) = (ip_place(&d["geo"]), ip_place(&d["previous_geo"]));
            let (now, was) = (with_place(ip, &to, lang), with_place(prev, &from, lang));
            match s(d, "change") {
                "country" => tri(
                    lang,
                    format!("{t} connected from a new IP address in another country: {now}, was {was}"),
                    format!("{t} 從另一個國家的新 IP 連上來：{now}，之前是 {was}"),
                    format!("{t} が別の国の新しい IP アドレスから接続しました：{now}、以前は {was}"),
                ),
                "network" => tri(
                    lang,
                    format!("{t} connected from a new IP address on another network: {now}, was {was}"),
                    format!("{t} 從另一家網路業者的新 IP 連上來：{now}，之前是 {was}"),
                    format!("{t} が別のネットワークの新しい IP アドレスから接続しました：{now}、以前は {was}"),
                ),
                _ => tri(lang, format!("{t} connected from a new IP address: {ip} (was {prev})"), format!("{t} 從新的 IP 連上來：{ip}（之前是 {prev}）"), format!("{t} が新しい IP アドレスから接続しました：{ip}（以前は {prev}）")),
            }
        }
        Kind::TunnelLeft => {
            let from = s(d, "from");
            tri(
                lang,
                format!("The tunnel service of {t} was removed on the device (reported from {from}). The tunnel is still in Telepy: delete it if it is not coming back."),
                format!("{t} 的通道服務在裝置上被移除了（從 {from} 回報）。通道還留在 Telepy：不打算接回來的話可以刪除。"),
                format!("{t} のトンネルサービスがデバイス側で削除されました（{from} から通知）。トンネルは Telepy に残っています。戻す予定がなければ削除してください。"),
            )
        }
        Kind::TunnelHostKeyChanged => {
            let fp = s(d, "fingerprint");
            tri(
                lang,
                format!("{t} presented a different SSH host key ({fp}). Connections are blocked until the owner reviews it."),
                format!("{t} 出示了不同的 SSH host key（{fp}），擁有者確認之前連線都會被擋下。"),
                format!("{t} が別の SSH ホストキー（{fp}）を提示しました。所有者が確認するまで接続はブロックされます。"),
            )
        }
        Kind::DeviceClaimAttempt => {
            let other = s(d, "by_tunnel");
            tri(
                lang,
                format!("Tunnel {other} of {by} pointed at the SSH server of {t} and was refused"),
                format!("{by} 的通道 {other} 指向 {t} 的 SSH 伺服器，已被拒絕"),
                format!("{by} のトンネル {other} が {t} の SSH サーバーを指していたため拒否されました"),
            )
        }
        Kind::LanNewHosts => {
            let count = d.get("count").and_then(Value::as_u64).unwrap_or(0);
            let list: Vec<String> = d.get("hosts").and_then(Value::as_array).into_iter().flatten().take(5).map(|h| {
                let (name, address) = (s(h, "name"), s(h, "address"));
                if name.is_empty() || name == address { address.to_string() } else { format!("{name} ({address})") }
            }).collect();
            let more = count.saturating_sub(list.len() as u64);
            let list = list.join(", ");
            tri(
                lang,
                format!("{count} new machine(s) on the network behind {t}: {list}{}", if more > 0 { format!(" and {more} more") } else { String::new() }),
                format!("{t} 背後的網路出現 {count} 台新機器：{list}{}", if more > 0 { format!("，還有 {more} 台") } else { String::new() }),
                format!("{t} の背後のネットワークに新しいマシンが {count} 台：{list}{}", if more > 0 { format!("、ほか {more} 台") } else { String::new() }),
            )
        }
        Kind::LanWatchedHost => {
            let (host, address) = (s(d, "host"), s(d, "address"));
            let who = if host.is_empty() || host == address { address.to_string() } else { format!("{host} ({address})") };
            let ports = |k: &str, sign: char| d.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64).map(|p| format!("{sign}{p}")).collect::<Vec<_>>();
            let delta = [ports("opened", '+'), ports("closed", '-')].concat().join(" ");
            match s(d, "state") {
                "down" => tri(lang, format!("{who} behind {t} wasn't seen in the last scan"), format!("{t} 背後的 {who} 這次掃描沒看到"), format!("{t} の背後の {who} が今回のスキャンで見えませんでした")),
                "up" => tri(lang, format!("{who} behind {t} is back"), format!("{t} 背後的 {who} 又出現了"), format!("{t} の背後の {who} が戻りました")),
                _ => tri(lang, format!("{who} behind {t} changed ports: {delta}"), format!("{t} 背後的 {who} port 變了：{delta}"), format!("{t} の背後の {who} のポートが変わりました：{delta}")),
            }
        }
        Kind::DeviceWarning => {
            let (avail, total) = (s(d, "avail"), s(d, "total"));
            match s(d, "warning") {
                "disk" => tri(
                    lang,
                    format!("{t}: the root disk is almost full ({avail} free of {total})"),
                    format!("{t} 的根磁碟快滿了（剩 {avail}，共 {total}）"),
                    format!("{t} のルートディスクの空きが少なくなっています（空き {avail} / {total}）"),
                ),
                "memory" => tri(
                    lang,
                    format!("{t} is low on memory ({avail} available of {total})"),
                    format!("{t} 的記憶體快不夠了（可用 {avail}，共 {total}）"),
                    format!("{t} のメモリが不足しています（利用可能 {avail} / {total}）"),
                ),
                "load" => {
                    let (load, cpus) = (s(d, "load1"), d.get("cpus").and_then(Value::as_u64).unwrap_or(0));
                    tri(
                        lang,
                        format!("{t} is under heavy load (load average {load} on {cpus} CPUs)"),
                        format!("{t} 的負載很高（1 分鐘平均負載 {load}，{cpus} 顆 CPU）"),
                        format!("{t} の負荷が高くなっています（1 分間のロードアベレージ {load}、CPU {cpus} 個）"),
                    )
                }
                "reboot" => tri(
                    lang,
                    format!("{t} needs a reboot to finish installing updates"),
                    format!("{t} 需要重新開機才能裝完更新"),
                    format!("{t} は更新を完了するために再起動が必要です"),
                ),
                _ => {
                    let detail = s(d, "detail");
                    tri(lang, format!("{t} needs attention: {detail}"), format!("{t} 需要注意：{detail}"), format!("{t} の確認が必要です：{detail}"))
                }
            }
        }
        Kind::ShareReceived => {
            let perm = s(d, "permission").to_uppercase();
            let group = s(d, "group");
            if group.is_empty() {
                tri(lang, format!("{by} shared {t} with you ({perm})"), format!("{by} 把 {t} 分享給你（{perm}）"), format!("{by} が {t} をあなたと共有しました（{perm}）"))
            } else {
                tri(
                    lang,
                    format!("You can use {t} through the group {group} ({perm})"),
                    format!("你透過群組 {group} 可以用 {t}（{perm}）"),
                    format!("グループ {group} を通じて {t} を使えるようになりました（{perm}）"),
                )
            }
        }
        Kind::ShareEnded => {
            let user = s(d, "user");
            let ended = match s(d, "reason") {
                "left" => tri(lang, format!("{user} left {t}"), format!("{user} 離開了 {t}"), format!("{user} が {t} の共有から抜けました")),
                "expired" => tri(lang, format!("{user}'s access to {t} expired"), format!("{user} 對 {t} 的分享到期了"), format!("{user} の {t} への共有が期限切れになりました")),
                "group" => {
                    let group = s(d, "group");
                    tri(
                        lang,
                        format!("{user}'s access to {t} through the group {group} ended"),
                        format!("{user} 透過群組 {group} 對 {t} 的存取結束了"),
                        format!("{user} のグループ {group} を通じた {t} へのアクセスが終了しました"),
                    )
                }
                _ => tri(lang, format!("{by} revoked {user}'s access to {t}"), format!("{by} 撤銷了 {user} 對 {t} 的存取"), format!("{by} が {user} の {t} へのアクセスを取り消しました")),
            };
            // 沒有的是自己的那一筆，群組還給的。/ Only their own share is gone; a group still gives it.
            match s(d, "now_group") {
                "" => ended,
                group => tri(lang, format!("{ended}; they now have what the group {group} gives"), format!("{ended}，現在照群組 {group} 的設定"), format!("{ended}。現在はグループ {group} の設定に従っています")),
            }
        }
        Kind::ShareByCredential => {
            let via = d.get("via").unwrap_or(&Value::Null);
            let list: Vec<String> = d.get("changes").and_then(Value::as_array).into_iter().flatten().map(|c| has_now(lang, c)).collect();
            let more = d.get("others").and_then(Value::as_u64).filter(|n| *n > 0);
            let more = more.map(|n| tri(lang, format!(" and {n} more"), format!("，還有 {n} 筆"), format!("、ほか {n} 件"))).unwrap_or_default();
            let (who, page) = (credential(lang, via), if s(via, "kind") == "app" { "MCP" } else { "API" });
            tri(
                lang,
                format!("{who} changed sharing with your account: {}{more}. Not you? Revoke it on the {page} page.", list.join(", ")),
                format!("{who}用你的帳號改了分享：{}{more}。不是你的話，請到 {page} 頁撤銷。", list.join("、")),
                format!("{who}があなたのアカウントで共有を変更しました：{}{more}。心当たりがなければ、{page} ページで取り消してください。", list.join("、")),
            )
        }
        Kind::AccessRequested => {
            let reason = s(d, "reason");
            let base = tri(lang, format!("{by} asks for more access to {t}"), format!("{by} 申請 {t} 更多的存取權限"), format!("{by} が {t} へのアクセス追加を申請しています"));
            if reason.is_empty() {
                base
            } else {
                format!("{base}: {reason}")
            }
        }
        Kind::AccessDecided => match s(d, "status") {
            "approved" => {
                let until = utc_minutes(s(d, "ends_at"));
                tri(lang, format!("{by} approved your access request on {t} (until {until})"), format!("{by} 核准了你在 {t} 的存取申請（到 {until}）"), format!("{by} が {t} へのアクセス申請を承認しました（{until} まで）"))
            }
            _ => tri(lang, format!("{by} declined your access request on {t}"), format!("{by} 拒絕了你在 {t} 的存取申請"), format!("{by} が {t} へのアクセス申請を却下しました")),
        },
        Kind::CommandApprovalRequested => {
            let (c, account) = (cmd(d), s(d, "account"));
            tri(lang, format!("{by} wants to run `{c}` on {t} as {account}"), format!("{by} 想在 {t} 以 {account} 執行 `{c}`"), format!("{by} が {t} で {account} として `{c}` を実行しようとしています"))
        }
        Kind::CommandApprovalDecided => {
            let c = cmd(d);
            let reason = s(d, "reason");
            let tail = if reason.is_empty() { String::new() } else { format!(": {reason}") };
            match s(d, "status") {
                "approved" => tri(lang, format!("{by} approved your command `{c}` on {t}"), format!("{by} 核准了你在 {t} 的指令 `{c}`"), format!("{by} が {t} でのコマンド `{c}` を承認しました")),
                "denied" => tri(lang, format!("{by} denied your command `{c}` on {t}{tail}"), format!("{by} 拒絕了你在 {t} 的指令 `{c}`{tail}"), format!("{by} が {t} でのコマンド `{c}` を却下しました{tail}")),
                "expired" => tri(lang, format!("Nobody decided on your command `{c}` on {t} in time"), format!("你在 {t} 的指令 `{c}` 逾時沒有人核准"), format!("{t} でのコマンド `{c}` は時間内に承認されませんでした")),
                _ => tri(lang, format!("Your command `{c}` on {t} was cancelled{tail}"), format!("你在 {t} 的指令 `{c}` 已取消{tail}"), format!("{t} でのコマンド `{c}` はキャンセルされました{tail}")),
            }
        }
        Kind::CommandBlocked => {
            let (c, rule) = (cmd(d), s(d, "rule"));
            tri(
                lang,
                format!("The rule `{rule}` blocked a command by {by} on {t}: `{c}`"),
                format!("規則 `{rule}` 擋下了 {by} 在 {t} 的指令：`{c}`"),
                format!("ルール `{rule}` が {t} での {by} のコマンドをブロックしました：`{c}`"),
            )
        }
        Kind::SessionStarted => {
            let what = session_what(lang, s(d, "kind"), s(d, "account"));
            tri(lang, format!("{by} opened {what} on {t}"), format!("{by} 在 {t} 開了{what}"), format!("{by} が {t} で{what}を開きました"))
        }
        Kind::SessionWatched => {
            let account = s(d, "account");
            tri(
                lang,
                format!("{by} is watching your web terminal on {t} (as {account})"),
                format!("{by} 正在看你在 {t} 的網頁終端機（帳號 {account}）"),
                format!("{by} が {t} のあなたの Web ターミナル（アカウント {account}）を見ています"),
            )
        }
        Kind::McpSessionOpened if s(d, "kind") == "browser" => {
            let (client, account) = (s(d, "client"), s(d, "account"));
            tri(
                lang,
                format!("{client} ({by}) opened a remote browser through {t} as {account}"),
                format!("{client}（{by}）以 {account} 經 {t} 開了遠端瀏覽器"),
                format!("{client}（{by}）が {account} として {t} 経由のリモートブラウザを開きました"),
            )
        }
        Kind::McpSessionOpened => {
            let (client, account) = (s(d, "client"), s(d, "account"));
            tri(
                lang,
                format!("{client} ({by}) opened an SSH session to {t} as {account}"),
                format!("{client}（{by}）以 {account} 開了到 {t} 的 SSH session"),
                format!("{client}（{by}）が {account} として {t} への SSH セッションを開きました"),
            )
        }
        Kind::McpSessionClosed if s(d, "kind") == "browser" => {
            let (client, reason) = (s(d, "client"), s(d, "reason"));
            tri(
                lang,
                format!("The remote browser of {client} ({by}) on {t} was closed ({reason})"),
                format!("{client}（{by}）在 {t} 的遠端瀏覽器已關閉（{reason}）"),
                format!("{client}（{by}）の {t} 経由のリモートブラウザが終了しました（{reason}）"),
            )
        }
        Kind::McpSessionClosed => {
            let (client, reason) = (s(d, "client"), s(d, "reason"));
            tri(
                lang,
                format!("The SSH session of {client} ({by}) on {t} was closed ({reason})"),
                format!("{client}（{by}）在 {t} 的 SSH session 已關閉（{reason}）"),
                format!("{client}（{by}）の {t} への SSH セッションが終了しました（{reason}）"),
            )
        }
        Kind::AccountSignIn | Kind::AccountSignInFailed => {
            let user = s(d, "user");
            let ip = s(d, "ip");
            let place = match (ip, s(d, "country")) {
                ("", _) => String::new(),
                (ip, "") => ip.to_string(),
                (ip, c) => format!("{ip}, {c}"),
            };
            let method = sign_in_word(lang, s(d, "method"));
            if kind == Kind::AccountSignIn {
                tri(lang, format!("{user} signed in ({method}) from {place}"), format!("{user} 從 {place} 登入（{method}）"), format!("{user} が {place} からサインインしました（{method}）"))
            } else {
                let reason = sign_in_word(lang, s(d, "reason"));
                tri(lang, format!("Failed sign-in to {user} ({method}, {reason}) from {place}"), format!("有人從 {place} 登入 {user} 失敗（{method}，{reason}）"), format!("{place} から {user} へのサインインに失敗しました（{method}、{reason}）"))
            }
        }
        Kind::AccountSignInNewDevice => {
            let user = s(d, "user");
            let place = match (s(d, "ip"), s(d, "country")) {
                ("", _) => String::new(),
                (ip, "") => ip.to_string(),
                (ip, c) => format!("{ip}, {c}"),
            };
            let device = match s(d, "device") {
                "" => tri(lang, "an unknown browser".into(), "不明的瀏覽器".into(), "不明なブラウザー".into()),
                d => d.to_string(),
            };
            tri(
                lang,
                format!("{user} signed in from a new device: {device} at {place}. If this wasn't you, sign it out under Preferences → Security."),
                format!("{user} 從新的裝置登入：{device}，位置 {place}。如果不是你，請到「偏好設定 → 安全性」把它登出。"),
                format!("{user} が新しいデバイスからサインインしました：{device}（{place}）。心当たりがなければ「設定 → セキュリティ」でサインアウトしてください。"),
            )
        }
        Kind::KeyExpiring => {
            let (name, when) = (s(d, "name"), s(d, "expires_label"));
            match d.get("days_left").and_then(Value::as_i64).unwrap_or(1) {
                n if n <= 1 => tri(lang, format!("Your SSH key {name} expires within a day ({when})"), format!("你的 SSH 金鑰 {name} 一天內就會到期（{when}）"), format!("SSH 鍵 {name} は 1 日以内に期限切れになります（{when}）")),
                n => tri(lang, format!("Your SSH key {name} expires in {n} days ({when})"), format!("你的 SSH 金鑰 {name} 會在 {n} 天內到期（{when}）"), format!("SSH 鍵 {name} は {n} 日以内に期限切れになります（{when}）")),
            }
        }
        Kind::TokenUnused => {
            let (name, days) = (s(d, "name"), d.get("idle_days").and_then(Value::as_i64).unwrap_or(crate::auth::api_tokens::UNUSED_DAYS));
            tri(
                lang,
                format!("Your API token {name} never expires and has not been used for {days} days. Revoke it on the API page if nothing needs it any more."),
                format!("你的 API token {name} 不會到期，而且已經 {days} 天沒用過了。如果已經沒有東西需要它，請到 API 頁撤銷。"),
                format!("API トークン {name} は期限がなく、{days} 日間使われていません。もう不要であれば、API ページで取り消してください。"),
            )
        }
        Kind::KeyExpired => {
            let name = s(d, "name");
            tri(
                lang,
                format!("Your SSH key {name} has expired: Telepy no longer accepts it and removes it from devices. Renew it on the Keys page."),
                format!("你的 SSH 金鑰 {name} 已到期：Telepy 不再接受它，也會把它從裝置上移除。請到金鑰頁續期。"),
                format!("SSH 鍵 {name} の期限が切れました。Telepy はこの鍵を受け付けず、デバイスからも削除します。鍵ページで更新してください。"),
            )
        }
        Kind::UserCreated => {
            let (user, via) = (s(d, "user"), s(d, "via"));
            tri(lang, format!("New account {user} ({via})"), format!("新帳號 {user}（{via}）"), format!("新しいアカウント {user}（{via}）"))
        }
        Kind::UserRegistrationRequested => {
            let user = s(d, "user");
            tri(
                lang,
                format!("{user} signed up and is waiting for an administrator. Approve or decline under Users & access → Users."),
                format!("{user} 申請了帳號，正在等管理員核准。到「使用者與權限 → 使用者」核准或拒絕。"),
                format!("{user} がアカウントを申請し、管理者の承認を待っています。「ユーザーとアクセス → ユーザー」で承認または拒否してください。"),
            )
        }
        Kind::CarriersUpdated => {
            let tag = s(d, "tag");
            let list = d.get("targets").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
            let who = s(d, "by");
            let (by_en, by_zh, by_ja) = if who.is_empty() { (String::new(), String::new(), String::new()) } else { (format!(" by {who}"), format!("（{who} 按的）"), format!("（{who} が実行）")) };
            tri(
                lang,
                format!("Device carriers updated to {tag}{by_en}: {list}. Devices get the new carrier the next time they are set up for the web port."),
                format!("裝置載體已更新到 {tag}{by_zh}：{list}。裝置下次設定走網頁 port 時就會拿到新的。"),
                format!("デバイスのキャリアを {tag} に更新しました{by_ja}：{list}。デバイスは次に Web ポート用に設定されたときに新しいものを受け取ります。"),
            )
        }
        Kind::CarriersUpdateFailed => {
            let why = s(d, "error");
            tri(
                lang,
                format!("Updating the device carriers failed: {why}. Devices keep getting the carriers already on the server."),
                format!("裝置載體更新失敗：{why}。裝置照樣拿伺服器上現有的載體。"),
                format!("デバイスのキャリアの更新に失敗しました：{why}。デバイスはサーバーにある既存のキャリアを引き続き受け取ります。"),
            )
        }
        Kind::Test => tri(lang, format!("Test message from {by}: this webhook works."), format!("{by} 送的測試訊息：這個 webhook 可以用。"), format!("{by} からのテストメッセージ：この webhook は動作しています。")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tunnel() -> TunnelRef {
        TunnelRef { id: 1, name: "office-pi".into(), reverse_port: 1025 }
    }

    #[test]
    fn every_kind_renders_in_every_language() {
        let data = json!({"by": "bob", "command": "rm -rf /tmp/x", "user": "alice", "ip": "203.0.113.9", "status": "approved", "kind": "terminal"});
        let mut kinds = super::super::catalog::ALL.to_vec();
        kinds.push(Kind::Test);
        for k in kinds {
            for l in Lang::ALL {
                let s = sentence(k, *l, Some(&tunnel()), &data);
                assert!(!s.trim().is_empty(), "{} {:?}", k.name(), l);
                assert!(!title(k, *l).is_empty());
            }
        }
    }

    #[test]
    fn sentences_use_the_fields() {
        let s = sentence(Kind::TunnelIpChanged, Lang::En, Some(&tunnel()), &json!({"ip": "203.0.113.9", "previous_ip": "198.51.100.1"}));
        assert_eq!(s, "office-pi connected from a new IP address: 203.0.113.9 (was 198.51.100.1)");
        // 換了業者 / 國家：說出來，附上兩邊在哪。/ Another network or country is named, with both places.
        let moved = |change: &str| json!({"ip": "203.0.113.9", "previous_ip": "198.51.100.1", "change": change, "geo": {"country": "JP", "org": "Example Mobile", "asn": 64501}, "previous_geo": {"country": "TW", "org": null, "asn": 64500}});
        let s = sentence(Kind::TunnelIpChanged, Lang::En, Some(&tunnel()), &moved("country"));
        assert_eq!(s, "office-pi connected from a new IP address in another country: 203.0.113.9 (Example Mobile, JP), was 198.51.100.1 (AS64500, TW)");
        let s = sentence(Kind::TunnelIpChanged, Lang::ZhTw, Some(&tunnel()), &moved("network"));
        assert_eq!(s, "office-pi 從另一家網路業者的新 IP 連上來：203.0.113.9（Example Mobile, JP），之前是 198.51.100.1（AS64500, TW）");
        let s = sentence(Kind::TunnelIpChanged, Lang::Ja, Some(&tunnel()), &json!({"ip": "203.0.113.9", "previous_ip": "198.51.100.1", "change": "country"}));
        assert_eq!(s, "office-pi が別の国の新しい IP アドレスから接続しました：203.0.113.9、以前は 198.51.100.1");
        let s = sentence(Kind::TunnelIpChanged, Lang::En, Some(&tunnel()), &moved("unknown"));
        assert_eq!(s, "office-pi connected from a new IP address: 203.0.113.9 (was 198.51.100.1)");
        let s = sentence(Kind::DeviceWarning, Lang::En, Some(&tunnel()), &json!({"warning": "disk", "avail": "1.2 GB", "total": "32 GB"}));
        assert_eq!(s, "office-pi: the root disk is almost full (1.2 GB free of 32 GB)");
        let s = sentence(Kind::DeviceWarning, Lang::ZhTw, Some(&tunnel()), &json!({"warning": "load", "load1": "9.10", "cpus": 4}));
        assert_eq!(s, "office-pi 的負載很高（1 分鐘平均負載 9.10，4 顆 CPU）");
        let s = sentence(Kind::DeviceWarning, Lang::Ja, Some(&tunnel()), &json!({"warning": "reboot"}));
        assert_eq!(s, "office-pi は更新を完了するために再起動が必要です");
        let s = sentence(Kind::TunnelOffline, Lang::ZhTw, Some(&tunnel()), &json!({}));
        assert_eq!(s, "office-pi 離線了（port 1025）");
        let s = sentence(Kind::ShareEnded, Lang::En, Some(&tunnel()), &json!({"user": "carol", "reason": "expired"}));
        assert_eq!(s, "carol's access to office-pi expired");
        // 自己的分享結束、群組還給的：不管怎麼結束的，都再說現在照哪個群組。/ Their own share ended and a group still gives it: whatever ended it, the group is named too.
        let over = |reason: &str, lang| sentence(Kind::ShareEnded, lang, Some(&tunnel()), &json!({"user": "carol", "by": "bob", "reason": reason, "now_group": "ops"}));
        assert_eq!(over("expired", Lang::En), "carol's access to office-pi expired; they now have what the group ops gives");
        assert_eq!(over("left", Lang::ZhTw), "carol 離開了 office-pi，現在照群組 ops 的設定");
        assert_eq!(over("revoked", Lang::Ja), "bob が carol の office-pi へのアクセスを取り消しました。現在はグループ ops の設定に従っています");
        let decided = |lang, status: &str| sentence(Kind::AccessDecided, lang, Some(&tunnel()), &json!({"by": "alice", "status": status, "ends_at": "2026-12-24T18:40:00Z"}));
        assert_eq!(decided(Lang::En, "approved"), "alice approved your access request on office-pi (until 2026-12-24 18:40 UTC)");
        assert_eq!(decided(Lang::ZhTw, "approved"), "alice 核准了你在 office-pi 的存取申請（到 2026-12-24 18:40 UTC）");
        assert_eq!(decided(Lang::Ja, "approved"), "alice が office-pi へのアクセス申請を承認しました（2026-12-24 18:40 UTC まで）");
        assert_eq!(decided(Lang::En, "denied"), "alice declined your access request on office-pi");
        let s = sentence(Kind::SessionStarted, Lang::Ja, Some(&tunnel()), &json!({"by": "bob", "kind": "files", "account": "pi"}));
        assert_eq!(s, "bob が office-pi でファイルマネージャー（アカウント pi）を開きました");
    }

    #[test]
    fn sign_in_codes_become_words() {
        let d = json!({"user": "alice", "method": "password", "reason": "bad_password", "ip": "203.0.113.9", "country": "TW"});
        assert_eq!(sentence(Kind::AccountSignInFailed, Lang::En, None, &d), "Failed sign-in to alice (password, wrong password) from 203.0.113.9, TW");
        assert_eq!(sentence(Kind::AccountSignInFailed, Lang::ZhTw, None, &d), "有人從 203.0.113.9, TW 登入 alice 失敗（密碼，密碼錯誤）");
    }

    #[test]
    fn new_device_sign_in() {
        let d = json!({"user": "alice", "ip": "203.0.113.9", "country": "JP", "device": "Firefox · Windows"});
        assert!(sentence(Kind::AccountSignInNewDevice, Lang::En, None, &d).starts_with("alice signed in from a new device: Firefox · Windows at 203.0.113.9, JP."));
        assert!(sentence(Kind::AccountSignInNewDevice, Lang::ZhTw, None, &d).starts_with("alice 從新的裝置登入：Firefox · Windows"));
        assert!(sentence(Kind::AccountSignInNewDevice, Lang::Ja, None, &json!({"user": "alice"})).contains("不明なブラウザー"));
    }

    #[test]
    fn sharing_changed_with_your_account_reads_well_in_every_language() {
        let kind = Kind::parse("share.by_credential").expect("the event");
        let has = |user: Option<&str>, group: Option<&str>, permission: Option<&str>, accounts: &[&str], from: Option<&str>| {
            json!({"tunnel": "nas", "user": user, "group": group, "permission": permission, "every_account": permission == Some("admin"), "accounts": accounts, "expires_at": null, "from": from})
        };
        let changes = [
            has(Some("bob"), Some("ops"), Some("view"), &["pi", "root"], None),
            has(Some("carol"), None, None, &[], None),
            has(None, Some("leads"), Some("edit"), &[], Some("2026-12-24T12:00:00Z")),
        ];
        let d = json!({"via": {"kind": "cli", "name": "server-7", "sign_in": 41, "verified": false}, "changes": changes, "others": 27});
        let want = [
            "telepy CLI (server-7, name not verified, sign-in 41) changed sharing with your account: bob on nas (VIEW: pi, root, through the group ops), carol on nas (no access any more), \
             the group leads on nas (from 2026-12-24 12:00 UTC: EDIT, no account) and 27 more. Not you? Revoke it on the API page.",
            "telepy CLI（server-7，名稱未查證，登入 41）用你的帳號改了分享：nas 的 bob（VIEW：pi, root，經由群組 ops）、nas 的 carol（不能用了）、\
             nas 的群組 leads（從 2026-12-24 12:00 UTC 起：EDIT，沒有登入帳號），還有 27 筆。不是你的話，請到 API 頁撤銷。",
            "telepy CLI（server-7、名前は未確認、サインイン 41）があなたのアカウントで共有を変更しました：nas の bob（VIEW：pi, root、グループ ops 経由）、nas の carol（アクセスなし）、\
             nas のグループ leads（2026-12-24 12:00 UTC から：EDIT、アカウントなし）、ほか 27 件。心当たりがなければ、API ページで取り消してください。",
        ];
        for (lang, want) in Lang::ALL.iter().zip(want) {
            assert_eq!(sentence(kind, *lang, None, &d), want);
        }
        // 什麼都沒有的那一段也會過去：之後又有了。/ A stretch without any access ends as well: they have it again after that.
        let mut out = has(Some("carol"), None, None, &[], Some("2026-12-24T12:00:00Z"));
        out["expires_at"] = json!("2026-12-24T18:00:00Z");
        let d = json!({"via": {"kind": "token", "name": "ci"}, "changes": [out], "others": 0});
        for (lang, want) in Lang::ALL.iter().zip([
            "API token \"ci\" changed sharing with your account: carol on nas (from 2026-12-24 12:00 UTC: no access until 2026-12-24 18:00 UTC). Not you? Revoke it on the API page.",
            "API token「ci」用你的帳號改了分享：nas 的 carol（從 2026-12-24 12:00 UTC 起：到 2026-12-24 18:00 UTC 為止不能用）。不是你的話，請到 API 頁撤銷。",
            "API トークン「ci」があなたのアカウントで共有を変更しました：nas の carol（2026-12-24 12:00 UTC から：2026-12-24 18:00 UTC までアクセスなし）。心当たりがなければ、API ページで取り消してください。",
        ]) {
            assert_eq!(sentence(kind, *lang, None, &d), want);
        }
        // 之後的每一段接著說；再多的只說還有幾次。/ What follows is told stretch by stretch, and beyond that only how many more changes there are.
        let stretch = |permission: Option<&str>, accounts: &[&str], group: Option<&str>, until: Option<&str>| {
            json!({"group": group, "permission": permission, "every_account": permission == Some("admin"), "accounts": accounts, "expires_at": until, "from": "2026-12-24T18:40:00Z"})
        };
        for (more_later, ends) in [(1, ["; and 1 more change after that", "；之後還會再變 1 次", "。その後さらに 1 回変わります"]), (2, ["; and 2 more changes after that", "；之後還會再變 2 次", "。その後さらに 2 回変わります"])] {
            let mut now = has(Some("bob"), None, Some("admin"), &[], None);
            now["expires_at"] = json!("2026-12-24T18:40:00Z");
            now["then"] = json!([stretch(None, &[], None, Some("2026-12-25T08:00:00Z")), stretch(Some("view"), &["pi"], Some("ops"), Some("2026-12-31T15:59:00Z"))]);
            now["more_later"] = json!(more_later);
            let d = json!({"via": {"kind": "token", "name": "ci"}, "changes": [now], "others": 0});
            for ((lang, said), end) in Lang::ALL.iter().zip([
                "bob on nas (ADMIN, until 2026-12-24 18:40 UTC; then no access until 2026-12-25 08:00 UTC; then VIEW: pi, until 2026-12-31 15:59 UTC, through the group ops",
                "nas 的 bob（ADMIN，到 2026-12-24 18:40 UTC；之後到 2026-12-25 08:00 UTC 為止不能用；之後 VIEW：pi，到 2026-12-31 15:59 UTC，經由群組 ops",
                "nas の bob（ADMIN、2026-12-24 18:40 UTC まで。その後は 2026-12-25 08:00 UTC までアクセスなし。その後は VIEW：pi、2026-12-31 15:59 UTC まで、グループ ops 経由",
            ]).zip(ends) {
                let text = sentence(kind, *lang, None, &d);
                assert!(text.contains(&format!("{said}{end}{}", if *lang == Lang::En { ")" } else { "）" })), "{text}");
            }
        }
        let by = |via: Value| Lang::ALL.iter().map(|l| sentence(kind, *l, None, &json!({"via": via, "changes": [], "others": 0}))).collect::<Vec<_>>();
        for (via, starts, page) in [
            (json!({"kind": "cli", "name": "", "sign_in": 41, "verified": true}), ["telepy CLI (sign-in 41) ", "telepy CLI（登入 41）", "telepy CLI（サインイン 41）"], "API"),
            (json!({"kind": "token", "name": "ci"}), ["API token \"ci\" ", "API token「ci」", "API トークン「ci」"], "API"),
            (json!({"kind": "app", "name": "notes", "sign_in": 44}), ["The app \"notes\" (sign-in 44) ", "app「notes」（登入 44）", "アプリ「notes」（サインイン 44）"], "MCP"),
        ] {
            let ends = [format!("on the {page} page."), format!("請到 {page} 頁撤銷。"), format!("{page} ページで取り消してください。")];
            for ((s, start), end) in by(via).iter().zip(starts).zip(ends) {
                assert!(s.starts_with(start) && s.ends_with(&end), "{s}");
            }
        }
    }

    #[test]
    fn long_commands_are_one_short_line() {
        let long = format!("echo {}\nrm x", "a".repeat(300));
        let s = sentence(Kind::CommandBlocked, Lang::En, Some(&tunnel()), &json!({"command": long, "by": "bob", "rule": "rm"}));
        assert!(!s.contains('\n') && s.contains('…'));
    }

    #[test]
    fn languages() {
        assert_eq!(Lang::parse("zh-TW"), Some(Lang::ZhTw));
        assert_eq!(Lang::from_pref(Some("auto")), Lang::En);
        assert_eq!(Lang::from_pref(None), Lang::En);
        assert_eq!(Lang::from_pref(Some("ja")), Lang::Ja);
    }

    #[test]
    fn lan_alerts_read_well() {
        let d = json!({"count": 2, "hosts": [{"name": "nas", "address": "192.168.1.20"}, {"name": "192.168.1.40", "address": "192.168.1.40"}]});
        assert_eq!(sentence(Kind::LanNewHosts, Lang::En, Some(&tunnel()), &d), "2 new machine(s) on the network behind office-pi: nas (192.168.1.20), 192.168.1.40");
        assert!(sentence(Kind::LanNewHosts, Lang::ZhTw, Some(&tunnel()), &d).contains("2 台新機器"));
        let w = |state: &str| json!({"host": "nas", "address": "192.168.1.20", "state": state, "opened": [443], "closed": [80]});
        assert_eq!(sentence(Kind::LanWatchedHost, Lang::En, Some(&tunnel()), &w("down")), "nas (192.168.1.20) behind office-pi wasn't seen in the last scan");
        assert_eq!(sentence(Kind::LanWatchedHost, Lang::En, Some(&tunnel()), &w("up")), "nas (192.168.1.20) behind office-pi is back");
        assert_eq!(sentence(Kind::LanWatchedHost, Lang::En, Some(&tunnel()), &w("ports")), "nas (192.168.1.20) behind office-pi changed ports: +443 -80");
        assert!(sentence(Kind::LanWatchedHost, Lang::Ja, Some(&tunnel()), &w("up")).contains("戻りました"));
        assert_eq!(title(Kind::LanNewHosts, Lang::ZhTw), "網路上有新機器");
    }

}
