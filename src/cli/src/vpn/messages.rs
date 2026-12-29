//! 說給人看的：輸出一行的語氣、「VPN up」底下的標籤、重連的間隔、被結束時的說明與結束碼。
//! What people are told: the tone of an output line, the labels under "VPN up", the reconnect delay, and the note
//! and exit code when the connection was ended.

use crate::json::JsonAt;

use serde_json::Value;

/// 一行 VPN 輸出裡的一段該用什麼語氣（上色用；沒有顏色時就是原字）。/ The tone of one piece of a VPN output line (for colour; without colour it is the text as is).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    /// 好消息：VPN 起來了、連線回來了。/ Good news: the VPN is up, the connection is back.
    Good,
    /// 次要的：標籤、提示、收工。/ Secondary: labels, hints, the end.
    Dim,
    /// 要注意：斷線重連中、有東西沒做成。/ Worth a look: reconnecting, something that could not be done.
    Warn,
}

/// VPN 接通了。/ The VPN is up.
pub const UP: &str = wire_str!("VPN up");

/// 都收回了：最後一行。/ Everything is put back: the last line.
pub const DOWN: &str = wire_str!("VPN down.");

/// 「VPN up」底下每一行開頭的標籤（對齊成一欄）。/ The labels that start the lines under "VPN up" (aligned as one column).
pub const UP_LABELS: [&str; 5] = [wire_str!("carried"), wire_str!("rest"), wire_str!("names"), wire_str!("kept"), wire_str!("IPv6")];

/// 不是全部流量時「VPN up」底下說的那句：其他流量照舊從這台電腦出去，所以網站看到的位址沒變。有人開了 VPN 去查
/// 自己的 IP、發現沒變，才想起來要用 `--all`（那時它還不是預設）。
/// What "VPN up" says when not everything goes through: the rest still leaves from this computer, so sites see the same address.
/// Someone brought the VPN up, looked up their IP, found it unchanged, and only then remembered `--all` (not yet the default).
pub const REST_NOTE: &str = wire_str!("everything else, the internet included, still leaves from this computer (same public IP); with --all instead, it goes through the device too");

/// 標籤欄寬。/ The label column's width.
pub fn up_line(label: &str, text: &str) -> String {
    format!("  {label:<9}{text}")
}

/// 舊版的服務在 IPv6 收不進來、又有路出去時照樣把 VPN 開起來，只說這一行（這一版的引擎不開，直接回錯誤）。
/// What an older service says when it brings the VPN up although IPv6 could not be taken in and has a way out (this version's
/// engine does not start, and answers with an error).
pub fn v6_went_around(line: &str) -> bool {
    let begins = V6_AROUND_OLDER.split(" (").next().unwrap_or(V6_AROUND_OLDER);
    line.trim_start().strip_prefix("IPv6").is_some_and(|said| said.trim_start().starts_with(begins))
}

/// 那一行本身：這一版的引擎不說了，留在這裡是為了認得它，也為了照樣翻得出來。
/// That line itself: this version's engine no longer says it; it is kept to be known, and to be said in the user's language all the same.
pub const V6_AROUND_OLDER: &str = wire_str!("could not be taken into the VPN ({why}): sites that support IPv6 may still see this computer's own address");

/// 把引擎的一行輸出拆成有語氣的幾段：「VPN up」綠色、標籤與提示淡色、斷線與做不成的事黃色，其他照原樣。
/// Split one line of the engine's output into toned pieces: "VPN up" green, labels and hints dim, drops and failures
/// yellow, everything else as it is.
pub fn tones(line: &str) -> Vec<(Tone, &str)> {
    if let Some(rest) = line.strip_prefix(UP) {
        return vec![(Tone::Good, UP), (Tone::Plain, rest)];
    }
    if line == DOWN || line.trim() == "Press Ctrl-C to stop." {
        return vec![(Tone::Dim, line)];
    }
    if let Some(body) = line.strip_prefix("  ") {
        if UP_LABELS.iter().any(|l| body.strip_prefix(l).is_some_and(|r| r.starts_with(' '))) {
            if let Some((label, text)) = line.split_at_checked(11).filter(|(_, text)| !text.is_empty()) {
                return vec![(Tone::Dim, label), (if text.starts_with("could not") { Tone::Warn } else { Tone::Plain }, text)];
            }
        }
        if body.contains("is back") {
            return vec![(Tone::Good, line)];
        }
        if body.contains("could not") || body.contains("is down") || body.contains("did not") || body.contains("No Telepy carrier") {
            return vec![(Tone::Warn, line)];
        }
        if body.contains("doesn't go through the VPN") {
            return vec![(Tone::Dim, line)];
        }
    }
    vec![(Tone::Plain, line)]
}

/// 斷線後隔多久重連：1、2、4…最多 30 秒。/ How long to wait before reconnecting: 1, 2, 4… at most 30 s.
pub fn reconnect_delay(attempt: u32) -> u64 {
    (1u64 << attempt.min(5)).min(30)
}

/// `telepy vpn` 的結束碼：有人在 Telepy 的即時連線頁按了「結束」（自己按的也算）。跟「其他錯誤」的 1 分開，顧著它的
/// 程式（systemd `RestartPreventExitStatus=5`、shell 迴圈）才認得出這是「請停下來」，不會又把它開回來。
/// `telepy vpn`'s exit code when someone pressed End on Telepy's Live sessions page (yourself included). Kept apart
/// from the 1 of "any other error" so whatever supervises it (systemd `RestartPreventExitStatus=5`, a shell loop) can
/// tell "asked to stop" and does not bring it straight back.
pub const EXIT_ENDED: i32 = 5;
/// 連線是因為失去權限、功能被關掉而被收掉的：跟 403 一樣是 4（Telepy 不准），重開也會被拒絕。
/// The connection was closed because access was lost or the feature turned off: 4, like a 403 (Telepy doesn't allow
/// it); starting again would be refused too.
pub const EXIT_NOT_ALLOWED: i32 = 4;

/// 「結束」之後多久內筆電的 ssh 一定已經斷了（毫秒）：gateway 丟掉連線到 ssh 自己結束，中間只隔網路。
/// How soon after End the laptop's ssh has certainly dropped (ms): only the network sits between the gateway dropping
/// the connection and ssh ending.
pub const ENDED_LAG_MS: u64 = 5_000;
/// 兩邊各自計時的誤差（毫秒）。/ Slack for the two sides timing separately (ms).
pub(super) const ENDED_SLACK_MS: u64 = 500;

/// 伺服器給的字（使用者名稱、原因）放進一句話之前：一行、沒有控制字元與看不見的字元（`crate::clean`），並限制長度。
/// Text from the server (a username, a reason) before it goes into a sentence: one line, no control or invisible
/// characters (`crate::clean`), and a capped length.
pub fn printable(text: &str, max: usize) -> String {
    let kept = crate::clean::line(text);
    let kept = kept.trim();
    if kept.chars().count() <= max {
        return kept.to_string();
    }
    let mut cut: String = kept.chars().take(max).collect();
    cut.push('…');
    cut
}

/// 這條 VPN 的連線是被結束的：要說的那句與結束碼。/ This VPN's connection was ended: the sentence to say and the exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndedBy {
    pub note: String,
    /// [`EXIT_ENDED`] 或 [`EXIT_NOT_ALLOWED`]。/ [`EXIT_ENDED`] or [`EXIT_NOT_ALLOWED`].
    pub code: i32,
}

/// 斷掉的那條 `ssh -D`，從這台電腦看到的時間（都是毫秒，都以「發現它斷了」為終點，除了最後兩個）。
/// The `ssh -D` that dropped, as timed on this computer (all in ms, all ending when the drop was noticed, except the last two).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dropped {
    /// 從啟動 ssh 起。/ Since ssh was started.
    pub since_spawn_ms: u64,
    /// 從 ssh 連上（SOCKS 開始聽）起。/ Since ssh was connected (its SOCKS port listening).
    pub since_ready_ms: u64,
    /// 斷線到「開始問 Telepy」。/ From the drop to asking Telepy.
    pub asked_after_ms: u64,
    /// 斷線到「答案回來」。/ From the drop to the answer being back.
    pub answered_after_ms: u64,
}

/// `ssh -D` 斷了：是不是有人在 Telepy 把這個 session 結束了（`GET /api/sessions/ended` 的回應）？是的話 VPN 停下來、
/// 不重連；None = 一般斷線，照舊重連。
/// 同一個人在同一條通道上可以有好幾條筆電 ssh（另一個 `telepy ssh`、VS Code、`--carrier` 的第二條），清單裡它們長得
/// 一樣，所以**兩件事都要對得上這一條**才算：
/// 1. **什麼時候被結束**：`ms_ago` 落在「斷線到現在」（問之前、答案回來各量一次）往前最多 `ENDED_LAG_MS`——結束一
///    定在斷線之前一點點，不會在之後，也不會早很多。
/// 2. **活了多久**（伺服器有給 `lived_ms` 時）：伺服器在 ssh 啟動之後、連上之前記下這個 session，所以它活的時間不會
///    比「啟動到斷線」長，也不會比「連上到斷線」短超過 `ENDED_LAG_MS`。
///
/// 只看 1 不夠（審查時指出的）：有人把問 Telepy 的請求拖慢幾秒、或裝置看準另一條 ssh 被結束的那一刻把 VPN 這條也
/// 斷掉，另一條的紀錄就會被當成這一條的，VPN 誤停，還把責任算到按結束的人頭上。另一條要同時也「活得一樣久」才騙
/// 得過 2，那得在同一秒啟動。
///
/// `ssh -D` dropped: did someone end this session in Telepy (the answer of `GET /api/sessions/ended`)? Then the VPN
/// stops instead of reconnecting; None = an ordinary drop, reconnect as before.
/// One person may hold several laptop ssh sessions on one tunnel (another `telepy ssh`, VS Code, `--carrier`'s second
/// one) and they look alike in the list, so **two things must both fit this one**:
/// 1. **When it was ended**: `ms_ago` lies between "since the drop" (measured before asking and again when the answer
///    is back) and at most `ENDED_LAG_MS` earlier — an end comes just before its drop, never after and never long before.
/// 2. **How long it lived** (when the server sends `lived_ms`): the server records the session after ssh was started
///    and before it was connected, so its life is no longer than "start to drop" and no more than `ENDED_LAG_MS`
///    shorter than "connected to drop".
///
/// 1 alone is not enough (found in review): someone holding the request to Telepy back for a few seconds, or a device
/// dropping the VPN's connection at the moment another ssh is ended, makes that other record pass for this one — a
/// false stop, blamed on whoever pressed End. To get past 2 as well the other session must have lived equally long,
/// that is, been started in the same second.
pub fn ended_by(answer: &Value, tunnel_id: i64, d: Dropped) -> Option<EndedBy> {
    let when_fits = |ms: u64| ms < d.since_spawn_ms && ms.saturating_add(ENDED_SLACK_MS) >= d.asked_after_ms && ms <= d.answered_after_ms.saturating_add(ENDED_LAG_MS);
    let life_fits = |lived: u64| lived <= d.since_spawn_ms.saturating_add(ENDED_SLACK_MS) && lived.saturating_add(ENDED_LAG_MS + ENDED_SLACK_MS) >= d.since_ready_ms;
    let e = answer["ended"].as_array()?.iter().find(|e| {
        e["kind"] == "ssh"
            && e.at("tunnel").at("id").as_i64() == Some(tunnel_id)
            && e["ms_ago"].as_u64().is_some_and(when_fits)
            // 舊伺服器沒有這個欄位：只看 1。/ An older server has no such field: 1 alone.
            && (e["lived_ms"].is_null() || e["lived_ms"].as_u64().is_some_and(life_fits))
    })?;
    let who = match (e["by_me"].as_bool(), e["by"].as_str().map(|by| printable(by, 64))) {
        (Some(true), _) => ts!("You").to_string(),
        (_, Some(by)) if !by.is_empty() => by,
        _ => ts!("Someone").to_string(),
    };
    Some(match e["reason"].as_str().map(|why| printable(why, 200)).filter(|why| !why.is_empty()) {
        // 這時「誰」是伺服器自己（"Telepy (access changed)"）或改設定的管理員，原因才是重點。
        // Here "who" is the server itself ("Telepy (access changed)") or the admin who changed a setting; the reason is the point.
        Some(why) => EndedBy { note: tr!("Telepy closed this VPN's connection: {why}."), code: EXIT_NOT_ALLOWED },
        None => EndedBy { note: tr!("{who} ended this VPN's connection from Telepy's Live sessions page."), code: EXIT_ENDED },
    })
}

/// 被結束之後第二行說的話（依結束碼）。/ The second line after an end (by exit code).
pub fn ended_hint(code: i32) -> String {
    if code == EXIT_NOT_ALLOWED {
        tr!("  So the VPN stops here instead of reconnecting (exit code {code}). Starting it again needs that access back.")
    } else {
        tr!("  So the VPN stops here instead of reconnecting (exit code {code}). Nothing was revoked: the same command starts it again.")
    }
}
