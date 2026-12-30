//! 這台電腦的 SSH 金鑰：ssh 實際會送哪幾把（`ssh -G` 的 IdentityFile + agent 裡的）、它們的 SHA256 指紋，以及
//! Telepy 的 ssh 檢查（`POST /api/reverse/server/{id}/ssh-check`）回答的每一關要怎麼說給人聽。
//! 為什麼要有：`telepy ssh` 把事情交給系統的 OpenSSH，金鑰不對時只剩一句 `Permission denied (publickey)`，看的人不知道
//! 是 Telepy 不認得這把金鑰、裝置的清單上沒有它、還是別的原因。這裡的純函式（指紋、`ssh -G` 解析、說明文字）都有單元測試；
//! 執行 `ssh -G` / `ssh-add -L` / `ssh-keygen` 的只有 [`offered`] 與 [`public_of`]。
//! This computer's SSH keys: which ones ssh really offers (`ssh -G`'s IdentityFile lines plus the agent's), their
//! SHA256 fingerprints, and how to put each answer of Telepy's ssh check into words. Why: `telepy ssh` hands over to
//! the system OpenSSH, and a key problem used to end in a bare `Permission denied (publickey)` that said nothing about
//! whether Telepy didn't know the key, the device's list lacked it, or something else. The pure parts (fingerprints,
//! parsing `ssh -G`, the wording) are unit-tested; only [`offered`] and [`public_of`] run ssh's tools.

use crate::cmd::choose::shell_word;
use crate::json::JsonAt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use base64::Engine as _;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// 一把這台電腦會送出的公鑰。/ One public key this computer offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalKey {
    /// `SHA256:…`（與 `ssh-keygen -lf` 相同）。/ As `ssh-keygen -lf` prints it.
    pub fingerprint: String,
    /// `<type> <base64> [comment]`，去掉頭尾空白。/ The public key line, trimmed.
    pub line: String,
    /// IdentityFile（agent 裡的 = None）。/ The IdentityFile (None for agent keys).
    pub path: Option<PathBuf>,
}

/// ssh 會送出的金鑰，加上讀不到公鑰的私鑰檔（有密碼又沒有 `.pub`：說不準它是不是登記過的那把）。
/// The keys ssh offers, plus private key files whose public half couldn't be read (passphrase, no `.pub`).
#[derive(Debug, Clone, Default)]
pub struct Offered {
    pub keys: Vec<LocalKey>,
    pub unreadable: Vec<PathBuf>,
}

impl Offered {
    pub fn fingerprints(&self) -> Vec<String> {
        self.keys.iter().map(|k| k.fingerprint.clone()).collect()
    }

    /// 送出的第一把有檔案的金鑰（要登記時預設用它）。/ The first offered key with a file (the default to register).
    pub fn first_file(&self) -> Option<&LocalKey> {
        self.keys.iter().find(|k| k.path.is_some())
    }

    pub fn find(&self, fingerprint: &str) -> Option<&LocalKey> {
        self.keys.iter().find(|k| k.fingerprint == fingerprint)
    }
}

/// 公鑰那一行的類型（第一欄），格式不對 = None。/ The key type (first field), None when the line isn't a public key.
pub fn key_type(line: &str) -> Option<&str> {
    let mut it = line.split_whitespace();
    let t = it.next()?;
    it.next()?;
    (t.starts_with("ssh-") || t.starts_with("ecdsa-sha2-") || t.starts_with("sk-")).then_some(t)
}

/// OpenSSH 的 SHA256 指紋：base64 那一欄解開、SHA-256、不補 `=` 的 base64。內容開頭必須是同一個類型名稱。
/// The OpenSSH SHA256 fingerprint: the base64 field decoded, hashed, re-encoded without padding. The blob must start
/// with the same type name.
pub fn fingerprint(line: &str) -> Option<String> {
    let t = key_type(line)?;
    let blob = base64::engine::general_purpose::STANDARD.decode(line.split_whitespace().nth(1)?).ok()?;
    let len = u32::from_be_bytes(blob.get(..4)?.try_into().ok()?) as usize;
    if blob.get(4..4 + len)? != t.as_bytes() {
        return None;
    }
    Some(format!("SHA256:{}", base64::engine::general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(&blob))))
}

/// `ssh -G` 的輸出裡跟金鑰有關的：IdentityFile（照順序）、IdentitiesOnly、IdentityAgent。
/// What `ssh -G` says about keys: the IdentityFile lines in order, IdentitiesOnly and IdentityAgent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SshG {
    pub identity_files: Vec<String>,
    pub identities_only: bool,
    pub identity_agent: Option<String>,
}

pub fn parse_ssh_g(text: &str) -> SshG {
    let mut g = SshG::default();
    for line in text.lines() {
        let Some((k, v)) = line.trim().split_once(' ') else { continue };
        match k.to_ascii_lowercase().as_str() {
            "identityfile" => g.identity_files.push(v.trim().to_string()),
            "identitiesonly" => g.identities_only = v.trim().eq_ignore_ascii_case("yes"),
            "identityagent" => g.identity_agent = Some(v.trim().to_string()),
            _ => {}
        }
    }
    g
}

/// `~` 與 `%d`（家目錄）、`%%`；其他 token 不認得就照原樣（找不到檔就略過）。家目錄是 `$HOME`；ssh 自己用帳號的家目錄，
/// 平常兩者相同（測試把 HOME 指到暫存目錄時不同，所以測試明寫 `-i`）。
/// Expand `~`, `%d` (home) and `%%`; other tokens stay as they are (the file then isn't found and is skipped). Home is
/// `$HOME`; ssh itself uses the account's home, normally the same place (tests point HOME elsewhere, hence their `-i`).
pub fn expand_path(raw: &str, home: &Path) -> PathBuf {
    let home_s = home.to_string_lossy();
    let s = if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        format!("{home_s}/{rest}")
    } else if raw == "~" {
        home_s.to_string()
    } else {
        raw.to_string()
    };
    PathBuf::from(s.replace("%d", &home_s).replace("%%", "%"))
}

/// 給人看的路徑：家目錄寫成 `~`。/ A path for people: the home directory as `~`.
pub fn display_path(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.to_string_lossy().replace('\\', "/")),
        _ => path.display().to_string(),
    }
}

/// `ssh-add -L` 的公鑰行（「沒有金鑰」的說明句子不算）。/ Public key lines from `ssh-add -L` (not its "no identities" text).
pub fn agent_lines(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| fingerprint(l).is_some()).map(str::to_string).collect()
}

/// 主機名稱 → 金鑰名稱的底：去掉網域與 `.local`，留英數 `.-_`，最多 40 個字。
/// A host name → the base of a key name: no domain / `.local`, letters, digits and `.-_` only, at most 40.
pub fn name_base(hostname: &str) -> String {
    let short = hostname.trim().split('.').next().unwrap_or("");
    let clean: String = short.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(40).collect();
    if clean.is_empty() {
        "telepy-cli".to_string()
    } else {
        clean
    }
}

/// 不跟已有的金鑰名稱撞（不分大小寫）：`base`、`base-2`、`base-3`…。/ A name none of the existing ones has (ignoring case).
pub fn unique_name(base: &str, taken: &[String]) -> String {
    let free = |n: &str| !taken.iter().any(|t| t.eq_ignore_ascii_case(n));
    if free(base) {
        return base.to_string();
    }
    (2..).map(|i| format!("{base}-{i}")).find(|n| free(n)).unwrap_or_default()
}

/// 網頁「新增金鑰」視窗的網址（公鑰、名稱先填好；`from=cli` 讓網頁說是誰要加的）。
/// The web's add-key dialog with the key and name filled in (`from=cli` lets the page say who asked).
pub fn add_url(server: &str, line: &str, name: &str) -> String {
    format!("{}/tunnels/keys?add={}&name={}&from=cli", server.trim_end_matches('/'), urlencoding::encode(line), urlencoding::encode(name))
}

/// 這台裝置的金鑰面板（網頁）。/ The device's key panel in the web.
pub fn device_url(server: &str, tunnel_id: i64) -> String {
    format!("{}/tunnels/keys/devices?device={tunnel_id}", server.trim_end_matches('/'))
}

/// 隧道頁，順便請網頁確認身分（step-up）。/ The tunnel page, asking the web to confirm it's you (step-up).
pub fn step_up_url(server: &str, tunnel_id: i64) -> String {
    format!("{}/tunnels/{tunnel_id}?stepUp=1", server.trim_end_matches('/'))
}

/// 說明的語氣：擋住了 / 可能會擋 / 等一下。/ The tone of an explanation: blocked / may be refused / waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Bad,
    Warn,
}

/// 一個問題的說明：第一行是發生什麼事，之後是細節與怎麼修。/ One problem in words: what happens, then details and the fix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explained {
    pub tone: Tone,
    pub lines: Vec<String>,
}

/// 說明是給打了哪個指令的人看的：建議他打的，得是那個指令有的旗標、說的是同一把金鑰。
/// Whose question the explanation answers: what it says to type has to have the flag it names, and be about the same key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ran<'a> {
    /// `telepy ssh` 和其他要連線的，都有 `--no-check`。`own_key` = 這次自己指定了金鑰（`-i`）：不是平常會送的那幾把。
    /// `telepy ssh` and the others about to connect, all with a `--no-check`. `own_key` = this one named its key (`-i`), which is none
    /// of those offered otherwise.
    Connect { own_key: bool },
    /// `telepy keys check`：這台電腦會送的那幾把。/ `telepy keys check`: the keys this computer offers.
    Check,
    /// `telepy keys add <檔案> --device`：只有那一把，私鑰不一定在這台電腦上。
    /// `telepy keys add <file> --device`: that key alone, whose private half need not be on this computer.
    Add(&'a Path),
}

/// 說明要用到的事。/ What the wording needs.
pub struct Ctx<'a> {
    pub ran: Ran<'a>,
    /// 要照打的那一行怎麼開頭（[`crate::cmd::choose::telepy`]：打過的 `--server` 也在裡面）。
    /// How a line to type begins ([`crate::cmd::choose::telepy`]: with the `--server` that was typed).
    pub telepy: &'a str,
    pub server: &'a str,
    pub tunnel: &'a str,
    pub tunnel_id: i64,
    pub account: &'a str,
    pub home: &'a Path,
}

fn key_label(k: &Value) -> String {
    tr!("\"{}\" ({})", k["name"].as_str().unwrap_or("?"), k["fingerprint"].as_str().unwrap_or("?"))
}

/// 這台電腦送出的金鑰，一行一把（最多 4 把，其餘算數量）。/ The offered keys, one per line (4 at most, then a count).
fn offered_lines(offered: &Offered, home: &Path) -> Vec<String> {
    let mut out: Vec<String> = offered
        .keys
        .iter()
        .take(4)
        .map(|k| match &k.path {
            Some(p) => format!("    {}  {}", display_path(p, home), k.fingerprint),
            None => tr!("    (ssh agent)  {}", k.fingerprint),
        })
        .collect();
    if offered.keys.len() > 4 {
        out.push(tr!("    … and {} more", offered.keys.len().saturating_sub(4)));
    }
    out
}

/// 一個問題 → 說明。`check` = 伺服器的回答。不認得的問題（較新的伺服器）= None。
/// One problem → its explanation; `check` is the server's answer. An unknown problem (a newer server) = None.
pub fn explain(problem: &str, check: &Value, offered: &Offered, c: &Ctx) -> Option<Explained> {
    let dev_key = check.at("device").at("key");
    let (t, a) = (c.tunnel, c.account);
    let (telepy, target) = (c.telepy, shell_word(&format!("{t}@{a}")));
    // 要在那一行裡說是哪個檔的金鑰：剛加的，和連線自己指定的。平常會送的不必說，`keys add`、`keys check` 自己找得到。
    // The key whose file the line has to name: one just added, and one the connection named. Those offered otherwise need no
    // naming: `keys add` and `keys check` find them by themselves.
    let named = |k: Option<&LocalKey>| match c.ran {
        Ran::Add(file) => Some(file.to_path_buf()),
        Ran::Connect { own_key: true } => k.and_then(|k| k.path.clone()),
        Ran::Connect { own_key: false } | Ran::Check => None,
    };
    let add = |file: Option<PathBuf>| match file {
        Some(f) => format!("{telepy} keys add {}", shell_word(&f.to_string_lossy())),
        None => format!("{telepy} keys add"),
    };
    // 打了就會把這把金鑰放上裝置的那一行。/ The line that puts this key on the device.
    let fix = match named(dev_key.at("fingerprint").as_str().and_then(|fp| offered.find(fp))) {
        Some(file) => format!("{} --device {target}", add(Some(file))),
        None => format!("{telepy} keys check {target} --yes"),
    };
    let e = |tone, lines: Vec<String>| Some(Explained { tone, lines });
    match problem {
        "keys_off" => e(Tone::Bad, vec![
            ts!("Personal SSH keys are turned off for your account, so Telepy's gateway refuses every key you offer.").into(),
            ts!("  Ask a Telepy admin to turn them back on (Admin → Users & access → Feature access).").into(),
        ]),
        "no_key" if offered.keys.is_empty() && offered.unreadable.is_empty() => e(Tone::Bad, vec![
            ts!("This computer has no SSH key, and Telepy only lets ssh in with a key you registered.").into(),
            tr!("  Fix: {add}   (creates ~/.ssh/id_ed25519 with ssh-keygen, then adds it in your browser)", add = add(None)),
        ]),
        "no_key" => {
            let mut lines = vec![ts!("Telepy doesn't know any SSH key this computer offers, so its gateway will refuse ssh (\"Permission denied (publickey)\").").to_string()];
            if !offered.keys.is_empty() {
                lines.push(ts!("  This computer offers:").into());
                lines.extend(offered_lines(offered, c.home));
            }
            for p in &offered.unreadable {
                lines.push(match c.ran {
                    Ran::Connect { .. } => tr!("  Couldn't read the public half of {} (no .pub next to it); if that one is registered, run with --no-check.", display_path(p, c.home)),
                    Ran::Check | Ran::Add(_) => tr!("  Couldn't read the public half of {} (no .pub next to it); if that one is registered, try: {} ssh {target} --no-check", display_path(p, c.home), telepy),
                });
            }
            let registered = check["registered"].as_i64().unwrap_or(0);
            lines.push(match registered {
                0 => ts!("  You haven't added any key to Telepy yet.").into(),
                1 => ts!("  The key you added to Telepy belongs to another computer.").into(),
                n => tr!("  The {n} keys you added to Telepy belong to other computers."),
            });
            let first = offered.first_file();
            let add = add(named(first));
            lines.push(match first.and_then(|k| k.path.as_ref()) {
                Some(p) => tr!("  Fix: {add}   (adds {}.pub in your browser)", display_path(p, c.home)),
                None => tr!("  Fix: {add}"),
            });
            e(Tone::Bad, lines)
        }
        "key_expired" => {
            let k = check["matched"].as_array().and_then(|m| m.iter().find(|k| k["expired"] == true)).cloned().unwrap_or(Value::Null);
            let when = k.at("expires_at").as_str().map(|s| s.get(..10).unwrap_or(s).to_string()).unwrap_or_default();
            e(Tone::Bad, vec![
                tr!("Your key {} expired on {when}; Telepy's gateway refuses expired keys.", key_label(&k)),
                tr!("  Renew it on the Keys page: {}/tunnels/keys", c.server.trim_end_matches('/')),
            ])
        }
        "no_access" => e(Tone::Bad, vec![
            tr!("You may not use any account on {t}, so Telepy won't open a path to it."),
            tr!("  Ask its owner to allow an account (the web app's Request access on {}/tunnels/{}).", c.server.trim_end_matches('/'), c.tunnel_id),
        ]),
        "account_not_allowed" => e(Tone::Bad, vec![tr!("'{a}' is not an account you may use on {t}.")]),
        "step_up" => e(Tone::Bad, vec![
            tr!("{t} asks you to confirm it's you in the Telepy web app first (step-up); until then the gateway refuses ssh."),
            tr!("  Confirm at {}, then run this again within 15 minutes.", step_up_url(c.server, c.tunnel_id)),
        ]),
        "offline" => {
            let mut lines = vec![tr!("{t} is offline right now, so there is nothing to connect to ({}).", format!("{telepy} status {}", shell_word(t)))];
            // 要放上去的金鑰，等裝置回來 Telepy 自己會放：沒有要再打的。/ A key that is to go there is put there by Telepy once the device is back: nothing to type again.
            let next = match c.ran {
                Ran::Connect { .. } => Some(ts!("  Run with --no-check to try anyway.")),
                Ran::Check if check.at("device").at("state") == "pending" => None,
                Ran::Add(_) if on_the_list(check) => None,
                Ran::Check | Ran::Add(_) => Some(ts!("  Run this again when it is back online.")),
            };
            lines.extend(next.map(Into::into));
            e(if matches!(c.ran, Ran::Add(_)) && next.is_none() { Tone::Warn } else { Tone::Bad }, lines)
        }
        // 要連線的只是提醒：[`certain`]。/ Only a warning to what connects: [`certain`].
        "not_on_device" => e(if matches!(c.ran, Ran::Connect { .. }) { Tone::Warn } else { Tone::Bad }, vec![
            tr!("Your key {} isn't in {a}'s authorized_keys on {t}, and it isn't on {t}'s key list for {a}.", key_label(dev_key)),
            tr!("  Unless {t} takes keys from somewhere else as well, it will refuse this one. Fix: {fix}   (puts it on the list; Telepy installs it within seconds)"),
        ]),
        "not_listed" => {
            let mut lines = vec![tr!("Telepy hasn't put your key {} on {t} for {a} (it isn't on the device's key list).", key_label(dev_key))];
            lines.extend(check.at("device").at("error").as_str().map(|why| tr!("  Telepy couldn't check that account's authorized_keys just now: {why}")));
            lines.push(tr!("  Unless it was added there another way, {t} will refuse it. Fix: {fix}"));
            e(Tone::Warn, lines)
        }
        "unverified" => e(Tone::Warn, vec![
            tr!("By Telepy's records your key {} is installed for {a} on {t}, but that account's authorized_keys couldn't be checked just now: {}", key_label(dev_key), check.at("device").at("error").as_str().unwrap_or(ts!("unknown error"))),
            tr!("  If {t} refuses it, look at that file, its permissions and sshd's settings on the device. See {}", device_url(c.server, c.tunnel_id)),
        ]),
        "pending" => e(Tone::Warn, vec![
            tr!("Your key {} is on {t}'s key list but not installed for {a} yet.", key_label(dev_key)),
            if check.at("tunnel").at("online") == false { ts!("  Telepy installs it once the device is back.") } else { ts!("  Telepy keeps trying in the background.") }.into(),
        ]),
        "sync_error" => e(Tone::Warn, vec![
            tr!("Telepy couldn't install your key {} for {a} on {t}: {}", key_label(dev_key), check.at("device").at("error").as_str().unwrap_or(ts!("unknown error"))),
            tr!("  ssh will probably be refused; see {}", device_url(c.server, c.tunnel_id)),
        ]),
        _ => None,
    }
}

/// 答案說的那一把在裝置的清單上：裝好了，或等著裝。檔案裡有、清單上沒有的不算：可能是手動加的，也可能是正要拿掉的，Telepy 說的是同一句。純函式。
/// Whether the key the answer speaks of is on the device's list: installed, or about to be. One that is in the file and not on the list isn't: it may have been
/// added by hand or be about to be taken off, and Telepy says the same of both. Pure.
pub fn on_the_list(check: &Value) -> bool {
    matches!(check.at("device").at("state").as_str(), Some("installed" | "pending"))
}

/// 檢查的答案能不能確定 ssh 會失敗（這時就不交給 OpenSSH，免得多一句看不懂的錯誤）。擋在 Telepy 這一關的才算。裝置收不收由裝置決定：金鑰不在檔案裡，
/// 它也可能從別的地方認得（`AuthorizedKeysCommand`、只有 root 讀得到的檔），連了才知道。說「這幾把進不去」的，在還有一把讀不到的私鑰時也不確定。
/// Whether the answer means ssh will certainly fail (then OpenSSH isn't started for another cryptic error). Only what Telepy itself stops does. What
/// the device takes is up to the device: a key that isn't in the file may be known to it from elsewhere (`AuthorizedKeysCommand`, a file only root can
/// read), and trying is how to find out. Nor is a refusal of the keys it was asked about certain when there is one more private key, which couldn't be read.
pub fn certain(problem: &str, offered: &Offered) -> bool {
    match problem {
        "no_key" | "key_expired" => offered.unreadable.is_empty(),
        "keys_off" | "no_access" | "account_not_allowed" | "step_up" | "offline" => true,
        _ => false,
    }
}

// ---------------------------------------------------------------- running ssh's tools

/// ssh 連 `alias` 時會送的金鑰（照 `-F config` 與額外的選項）。找不到 ssh 就是空的。
/// The keys ssh offers when connecting to `alias` with `-F config` and the extra options; empty without ssh.
pub fn offered(config: &Path, alias: &str, extra: &[String], home: &Path) -> Offered {
    let out = Command::new("ssh").arg("-G").arg("-F").arg(config).args(extra).arg(alias).stdin(Stdio::null()).stderr(Stdio::null()).output();
    let Some(out) = out.ok().filter(|o| o.status.success()) else { return Offered::default() };
    let g = parse_ssh_g(&String::from_utf8_lossy(&out.stdout));
    let mut result = Offered::default();
    let push = |k: LocalKey, keys: &mut Vec<LocalKey>| {
        if !keys.iter().any(|x| x.fingerprint == k.fingerprint) {
            keys.push(k);
        }
    };
    // 檔案。/ The identity files.
    let mut files = Vec::new();
    for raw in &g.identity_files {
        let path = expand_path(raw, home);
        if !path.is_file() {
            continue;
        }
        match public_of(&path) {
            Some(line) => files.push(LocalKey { fingerprint: fingerprint(&line).unwrap_or_default(), line, path: Some(path) }),
            None => result.unreadable.push(path),
        }
    }
    // agent：ssh 先送 agent 裡的；IdentitiesOnly 時只送跟檔案相同的那幾把（那就已經在檔案裡了）。
    // The agent: ssh offers its keys first; with IdentitiesOnly only those matching a file (already listed).
    let agent_sock = match g.identity_agent.as_deref() {
        Some(a) if a.eq_ignore_ascii_case("none") => None,
        Some(a) if a != "SSH_AUTH_SOCK" && !a.starts_with('$') => Some(expand_path(a, home).to_string_lossy().to_string()),
        _ => std::env::var("SSH_AUTH_SOCK").ok().filter(|s| !s.is_empty()),
    };
    if !g.identities_only && (agent_sock.is_some() || cfg!(windows)) {
        let mut cmd = Command::new("ssh-add");
        cmd.arg("-L").stdin(Stdio::null()).stderr(Stdio::null());
        if let Some(sock) = &agent_sock {
            cmd.env("SSH_AUTH_SOCK", sock);
        }
        if let Ok(o) = cmd.output() {
            for line in agent_lines(&String::from_utf8_lossy(&o.stdout)) {
                let fp = fingerprint(&line).unwrap_or_default();
                // 有檔案的那把就記檔案（要登記時才找得到 .pub）。/ Keep the file for a key that has one.
                let k = files.iter().find(|f| f.fingerprint == fp).cloned().unwrap_or(LocalKey { fingerprint: fp, line, path: None });
                push(k, &mut result.keys);
            }
        }
    }
    for k in files {
        push(k, &mut result.keys);
    }
    result
}

/// 沒有特定主機時 ssh 會送的金鑰（預設的 IdentityFile + agent）：給 `keys ls`、`keys add`、`doctor`。
/// What ssh offers with no particular host (the default identity files + the agent), for `keys ls/add` and `doctor`.
pub fn offered_by_default(scratch: &Path, home: &Path) -> Offered {
    let empty = scratch.join("empty.conf");
    if !empty.exists() {
        let _ = std::fs::create_dir_all(scratch);
        let _ = std::fs::write(&empty, "");
    }
    offered(&empty, "telepy-keys", &[], home)
}

/// 一把私鑰（或公鑰檔）的公鑰行：先看旁邊的 `.pub`，再試 `ssh-keygen -y`（不問密碼；有密碼的就讀不到）。
/// The public line of a key file: its `.pub` first, then `ssh-keygen -y` without a passphrase prompt.
pub fn public_of(path: &Path) -> Option<String> {
    let text = |p: &Path| std::fs::read_to_string(p).ok().map(|t| t.trim().to_string()).filter(|l| fingerprint(l).is_some());
    if path.extension().is_some_and(|e| e == "pub") {
        return text(path);
    }
    let mut pubfile = path.as_os_str().to_owned();
    pubfile.push(".pub");
    if let Some(l) = text(Path::new(&pubfile)) {
        return Some(l);
    }
    let out = Command::new("ssh-keygen").args(["-y", "-P", ""]).arg("-f").arg(path).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && fingerprint(&line).is_some()).then_some(line)
}

/// 這台電腦的名稱（`hostname`）。/ This computer's name.
pub fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|h| !h.is_empty())
        .or_else(|| Command::new("hostname").stdin(Stdio::null()).stderr(Stdio::null()).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // `ssh-keygen -lf` 對這把的答案。/ What `ssh-keygen -lf` says for this key.
    const ED: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIP9okCJLGxc8/j1w3aE8G8wpr4HPc58yJqSSkyHATPgP alice@laptop";
    const ED_FP: &str = "SHA256:XrAviYRuym9sxS6l8fdPR+9txtD69RctrPT1vHi+5YY";

    #[test]
    fn fingerprints_match_ssh_keygen() {
        assert_eq!(fingerprint(ED).as_deref(), Some(ED_FP));
        assert_eq!(fingerprint(&format!("  {ED}  ")).as_deref(), Some(ED_FP), "surrounding blanks");
        assert_eq!(fingerprint("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIP9okCJLGxc8/j1w3aE8G8wpr4HPc58yJqSSkyHATPgP").as_deref(), Some(ED_FP), "no comment");
        // 類型對不上內容、不是 base64、不是公鑰。/ Type doesn't match the blob, not base64, not a key.
        assert_eq!(fingerprint("ssh-rsa AAAAC3NzaC1lZDI1NTE5AAAAIP9okCJLGxc8/j1w3aE8G8wpr4HPc58yJqSSkyHATPgP"), None);
        assert_eq!(fingerprint("ssh-ed25519 !!!"), None);
        assert_eq!(fingerprint("-----BEGIN OPENSSH PRIVATE KEY-----"), None);
        assert_eq!(fingerprint(""), None);
        assert_eq!(key_type(ED), Some("ssh-ed25519"));
        assert_eq!(key_type("ssh-ed25519"), None);
    }

    #[test]
    fn reads_ssh_g() {
        let g = parse_ssh_g("user pi\nidentitiesonly no\nidentityfile ~/.ssh/id_rsa\nidentityfile ~/.ssh/id_ed25519\nidentityagent none\n");
        assert_eq!(g.identity_files, ["~/.ssh/id_rsa", "~/.ssh/id_ed25519"]);
        assert!(!g.identities_only);
        assert_eq!(g.identity_agent.as_deref(), Some("none"));
        assert!(parse_ssh_g("IdentitiesOnly yes").identities_only);
        assert!(parse_ssh_g("").identity_files.is_empty());
    }

    #[test]
    fn paths() {
        let home = Path::new("/home/al");
        assert_eq!(expand_path("~/.ssh/id_rsa", home), PathBuf::from("/home/al/.ssh/id_rsa"));
        assert_eq!(expand_path("%d/.ssh/k", home), PathBuf::from("/home/al/.ssh/k"));
        assert_eq!(expand_path("/etc/k%%1", home), PathBuf::from("/etc/k%1"));
        assert_eq!(display_path(Path::new("/home/al/.ssh/id_rsa"), home), "~/.ssh/id_rsa");
        assert_eq!(display_path(Path::new("/opt/k"), home), "/opt/k");
    }

    #[test]
    fn agent_output() {
        assert!(agent_lines("The agent has no identities.\n").is_empty());
        assert_eq!(agent_lines(&format!("{ED}\nnot a key\n")), [ED]);
    }

    #[test]
    fn names() {
        assert_eq!(name_base("Alices-MacBook-Pro.local"), "Alices-MacBook-Pro");
        assert_eq!(name_base("box.example.com"), "box");
        assert_eq!(name_base("??"), "telepy-cli");
        assert_eq!(name_base(&"x".repeat(80)).len(), 40);
        let taken = vec!["laptop".to_string(), "Laptop-2".to_string()];
        assert_eq!(unique_name("laptop", &taken), "laptop-3");
        assert_eq!(unique_name("desk", &taken), "desk");
    }

    #[test]
    fn urls() {
        let u = add_url("https://t.example/", ED, "my laptop");
        assert!(u.starts_with("https://t.example/tunnels/keys?add=ssh-ed25519%20AAAA"), "{u}");
        assert!(u.ends_with("&name=my%20laptop&from=cli"), "{u}");
        assert!(!u.contains('+') || u.contains("%2B"), "a + in base64 must be escaped: {u}");
        assert_eq!(device_url("https://t.example", 4), "https://t.example/tunnels/keys/devices?device=4");
        assert_eq!(step_up_url("https://t.example", 4), "https://t.example/tunnels/4?stepUp=1");
    }

    fn ctx(home: &Path) -> Ctx<'_> {
        Ctx { ran: Ran::Connect { own_key: false }, telepy: "telepy", server: "https://t.example", tunnel: "box", tunnel_id: 4, account: "pi", home }
    }

    #[test]
    fn the_wording_names_the_hop_and_the_fix() {
        let home = Path::new("/home/al");
        let key = LocalKey { fingerprint: ED_FP.into(), line: ED.into(), path: Some(home.join(".ssh/id_ed25519")) };
        let offered = Offered { keys: vec![key], unreadable: vec![] };
        let none = Offered::default();
        let check = json!({"registered": 0, "matched": [], "device": {"key": null}});
        let x = explain("no_key", &check, &offered, &ctx(home)).unwrap();
        assert_eq!(x.tone, Tone::Bad);
        let text = x.lines.join("\n");
        assert!(text.contains("Permission denied (publickey)") && text.contains(ED_FP) && text.contains("~/.ssh/id_ed25519"), "{text}");
        assert!(text.contains("haven't added any key") && text.contains("telepy keys add   (adds ~/.ssh/id_ed25519.pub"), "{text}");
        let other = explain("no_key", &json!({"registered": 2}), &offered, &ctx(home)).unwrap().lines.join("\n");
        assert!(other.contains("The 2 keys you added to Telepy belong to other computers"), "{other}");
        let bare = explain("no_key", &check, &none, &ctx(home)).unwrap().lines.join("\n");
        assert!(bare.contains("has no SSH key") && bare.contains("ssh-keygen"), "{bare}");
        let locked = Offered { keys: vec![], unreadable: vec![home.join(".ssh/id_rsa")] };
        let l = explain("no_key", &check, &locked, &ctx(home)).unwrap().lines.join("\n");
        assert!(l.contains("~/.ssh/id_rsa") && l.contains("--no-check"), "{l}");

        let dev = json!({"device": {"key": {"name": "laptop", "fingerprint": ED_FP}, "error": "permission denied"}});
        // 不在那個帳號的檔案裡：`keys check` 是壞消息；要連線的，裝置還是可能從別的地方認得它，只是提醒。
        // Not in that account's file: bad news to `keys check`; to what connects it is a warning, since the device may still know it from elsewhere.
        for (ran, tone) in [(Ran::Check, Tone::Bad), (Ran::Connect { own_key: false }, Tone::Warn)] {
            let n = explain("not_on_device", &dev, &offered, &Ctx { ran, ..ctx(home) }).unwrap();
            assert_eq!(n.tone, tone, "{ran:?}");
            assert!(n.lines[0].starts_with("Your key \"laptop\"") && n.lines[0].contains("isn't in pi's authorized_keys on box") && n.lines[1].contains("telepy keys check box@pi --yes"), "{n:?}");
        }
        assert_eq!(explain("not_listed", &dev, &offered, &ctx(home)).unwrap().tone, Tone::Warn);
        assert!(explain("sync_error", &dev, &offered, &ctx(home)).unwrap().lines[0].ends_with(": permission denied"));
        // 紀錄說裝好了，剛剛卻沒能確認：為什麼，還有被拒絕時該看哪裡。/ Installed by the records, which couldn't be checked just now: why, and where to look when it is refused.
        let unread = explain("unverified", &dev, &offered, &ctx(home)).unwrap();
        assert_eq!(unread.tone, Tone::Warn);
        assert!(unread.lines[0].starts_with("By Telepy's records your key \"laptop\"") && unread.lines[0].ends_with(" couldn't be checked just now: permission denied"), "{unread:?}");
        assert!(unread.lines[1].contains("If box refuses it, look at that file") && unread.lines[1].contains("/tunnels/keys/devices?device=4"), "{unread:?}");
        // 不在清單上：剛剛去看卻沒能確認，才多說為什麼。/ Not on the list: why it isn't sure is added only when it looked and couldn't tell.
        let said = |error: Value| explain("not_listed", &json!({"device": {"key": dev["device"]["key"], "error": error}}), &offered, &ctx(home)).unwrap().lines.join("\n");
        assert!(said(json!("no route")).contains("couldn't check that account's authorized_keys just now: no route"), "{}", said(json!("no route")));
        assert!(!said(Value::Null).contains("couldn't check"), "{}", said(Value::Null));
        let exp = json!({"matched": [{"name": "old", "fingerprint": ED_FP, "expired": true, "expires_at": "2026-10-01T23:59:59+08:00"}]});
        assert!(explain("key_expired", &exp, &offered, &ctx(home)).unwrap().lines[0].contains("\"old\" (SHA256:") );
        assert!(explain("key_expired", &exp, &offered, &ctx(home)).unwrap().lines[0].contains("on 2026-10-01"));
        assert!(explain("step_up", &dev, &offered, &ctx(home)).unwrap().lines[1].contains("/tunnels/4?stepUp=1"));
        assert_eq!(explain("something_new", &dev, &offered, &ctx(home)), None);
    }

    /// 裝置離線：要連線的，說怎麼照樣試；看哪裡擋著的，回來再看一次；要把金鑰放上去的，沒有要再做的，Telepy 自己會接著放。在清單上等著的，也說是等裝置回來。
    /// With the device offline: what connects is told how to try anyway, what checks to look again later, and what puts a key there has nothing left to do, since
    /// Telepy goes on by itself. A key that waits on the list is said to wait for the device.
    #[test]
    fn an_offline_device_is_waited_for_by_telepy_not_by_the_person() {
        let home = Path::new("/home/al");
        let (try_anyway, again) = ("  Run with --no-check to try anyway.", "  Run this again when it is back online.");
        let add = Ran::Add(Path::new("phone.pub"));
        // (指令, 金鑰在裝置那裡的狀況, 「離線」的第二行, 是不是壞消息) / (the command, how the key stands on the device, the second line about being offline, whether that is bad news)
        for (ran, state, next, tone) in [
            (Ran::Connect { own_key: false }, "installed", Some(try_anyway), Tone::Bad),
            (Ran::Connect { own_key: false }, "pending", Some(try_anyway), Tone::Bad),
            (Ran::Check, "installed", Some(again), Tone::Bad),
            (Ran::Check, "pending", None, Tone::Bad),
            (add, "installed", None, Tone::Warn),
            (add, "pending", None, Tone::Warn),
            // 在檔案裡、不在清單上：Telepy 不會去管它（也可能正要拿掉）。/ In the file and not on the list: Telepy won't see to it (or is about to take it off).
            (add, "added_by_hand", Some(again), Tone::Bad),
        ] {
            let answer = json!({ "tunnel": { "online": false }, "device": { "state": state, "key": { "name": "phone", "fingerprint": ED_FP } } });
            let said = explain("offline", &answer, &Offered::default(), &Ctx { ran, ..ctx(home) }).unwrap();
            assert_eq!((said.tone, said.lines.get(1).map(String::as_str), said.lines.len()), (tone, next, 1 + usize::from(next.is_some())), "{ran:?} {state}: {:?}", said.lines);
        }
        for (online, last) in [(false, "  Telepy installs it once the device is back."), (true, "  Telepy keeps trying in the background.")] {
            let said = explain("pending", &json!({ "tunnel": { "online": online }, "device": { "key": { "name": "phone", "fingerprint": ED_FP } } }), &Offered::default(), &ctx(home)).unwrap();
            assert_eq!(said.lines.last().map(String::as_str), Some(last), "{online}");
        }
    }

    /// 建議再打的那一行，是打了這個指令的人打得下去、也說同一把金鑰的：`keys check` 看的是這台電腦會送的，剛加的那一把（手機的）不在
    /// 裡面；`--no-check` 只有要連線的指令有。
    /// The line it says to type is one the person who ran this very command can type, about the same key: `keys check` is about the
    /// keys this computer offers, which the one just added (a phone's) is not among, and only the commands that connect have a
    /// `--no-check`.
    #[test]
    fn the_line_to_type_fits_the_command_that_asked() {
        let home = Path::new("/home/al");
        let dev = json!({"device": {"key": {"name": "phone", "fingerprint": ED_FP}}});
        let locked = Offered { keys: vec![], unreadable: vec![home.join(".ssh/id_rsa")] };
        let check = "Fix: telepy keys check box@pi --yes";
        let add = format!("Fix: telepy keys add {} --device box@pi", if cfg!(windows) { "\"my phone.pub\"" } else { "'my phone.pub'" });
        // (指令, 金鑰不在裝置上, 有一把讀不到公鑰) / (the command, the key not on the device, a key whose public half can't be read)
        let cases = [
            (Ran::Connect { own_key: false }, check, "if that one is registered, run with --no-check."),
            (Ran::Check, check, "if that one is registered, try: telepy ssh box@pi --no-check"),
            (Ran::Add(Path::new("phone.pub")), "Fix: telepy keys add phone.pub --device box@pi", "if that one is registered, try: telepy ssh box@pi --no-check"),
            (Ran::Add(Path::new("my phone.pub")), &add, "if that one is registered, try: telepy ssh box@pi --no-check"),
        ];
        for (ran, fix, unread) in cases {
            let said = |problem: &str| explain(problem, &dev, &locked, &Ctx { ran, ..ctx(home) }).unwrap().lines;
            for missing in ["not_on_device", "not_listed"] {
                assert!(said(missing).last().unwrap().contains(fix), "{ran:?}: {:?}", said(missing));
            }
            assert!(said("no_key").iter().any(|l| l.ends_with(unread)), "{ran:?}: {:?}", said("no_key"));
        }
        // 連線自己指定的那一把（`-i`）不在平常會送的裡面：登記它、把它放上裝置，都說是哪個檔。/ The key a connection named (`-i`) is not among
        // those offered otherwise: registering it and putting it on the device both name its file.
        let work = Offered { keys: vec![LocalKey { fingerprint: ED_FP.into(), line: ED.into(), path: Some("/keys/work".into()) }], unreadable: vec![] };
        for (own_key, register, place) in [
            (false, "Fix: telepy keys add   (adds /keys/work.pub in your browser)", check),
            (true, "Fix: telepy keys add /keys/work   (adds /keys/work.pub in your browser)", "Fix: telepy keys add /keys/work --device box@pi"),
        ] {
            let said = |problem: &str| explain(problem, &dev, &work, &Ctx { ran: Ran::Connect { own_key }, ..ctx(home) }).unwrap().lines;
            assert!(said("no_key").last().unwrap().contains(register), "{:?}", said("no_key"));
            assert!(said("not_on_device").last().unwrap().contains(place), "{:?}", said("not_on_device"));
        }
        // 這次說了是哪台伺服器的，照打的每一行也都要說。/ With the server named this time, every line to type names it as well.
        let b = "telepy --server https://b.example";
        for (ran, problem, offered, line) in [
            (Ran::Check, "not_listed", &locked, "Fix: telepy --server https://b.example keys check box@pi --yes"),
            (Ran::Add(Path::new("phone.pub")), "not_on_device", &locked, "Fix: telepy --server https://b.example keys add phone.pub --device box@pi"),
            (Ran::Check, "no_key", &locked, "try: telepy --server https://b.example ssh box@pi --no-check"),
            (Ran::Check, "no_key", &locked, "Fix: telepy --server https://b.example keys add"),
            (Ran::Check, "no_key", &work, "Fix: telepy --server https://b.example keys add   (adds"),
            (Ran::Check, "no_key", &Offered::default(), "Fix: telepy --server https://b.example keys add   (creates"),
            (Ran::Check, "offline", &locked, "(telepy --server https://b.example status box)"),
        ] {
            let said = explain(problem, &dev, offered, &Ctx { ran, telepy: b, ..ctx(home) }).unwrap().lines.join("\n");
            assert!(said.contains(line), "{line}\n{said}");
        }
        // 很舊的通道名稱裡可以有空白。/ A very old tunnel name can have a blank in it.
        let old = explain("offline", &dev, &locked, &Ctx { tunnel: "office box", ..ctx(home) }).unwrap().lines;
        assert!(old[0].ends_with(if cfg!(windows) { "(telepy status \"office box\")." } else { "(telepy status 'office box')." }), "{old:?}");
        // 帳號裡有空白的（Windows 上常見）：加上引號。/ An account with a blank in it (common on Windows) is quoted.
        let odd = explain("not_listed", &dev, &locked, &Ctx { account: "Al Smith", ..ctx(home) }).unwrap().lines;
        assert!(odd.last().unwrap().contains(if cfg!(windows) { "check \"box@Al Smith\" --yes" } else { "check 'box@Al Smith' --yes" }), "{odd:?}");
    }

    /// 確定進不去的，都是擋在 Telepy 這一關的；裝置收不收，連了才知道。/ What is certain to be refused is what Telepy itself stops; what the device takes shows when it is tried.
    #[test]
    fn which_answers_are_certain() {
        let offered = Offered::default();
        assert!(certain("no_key", &offered) && certain("offline", &offered));
        for up_to_the_device in ["not_on_device", "not_listed", "unverified", "pending", "sync_error", "something a newer server says"] {
            assert!(!certain(up_to_the_device, &offered), "{up_to_the_device}");
        }
        // 有一把讀不到的：ssh 還是會送它，也許登記過、沒到期、就在裝置上。換哪一把都一樣的照樣確定。
        // One that couldn't be read: ssh offers it all the same, and it may be registered, unexpired and on the device. What no
        // key changes stays certain.
        let read = LocalKey { fingerprint: "SHA256:k".into(), line: "ssh-ed25519 AAAA".into(), path: Some(PathBuf::from("/read")) };
        for keys in [vec![], vec![read]] {
            let offered = Offered { keys, unreadable: vec![] };
            let locked = Offered { unreadable: vec![PathBuf::from("/k")], ..offered.clone() };
            for (problem, still) in [("no_key", false), ("key_expired", false), ("keys_off", true), ("account_not_allowed", true), ("offline", true)] {
                assert_eq!((certain(problem, &offered), certain(problem, &locked)), (true, still), "{problem}");
            }
        }
    }
}
