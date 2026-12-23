//! `telepy config` 的分派與 `config tidy`；`doctor` / `config install` 共用的連法說明；設定檔的讀、寫（只有自己能讀）、
//! 備份與 `~/…` 的寫法。
//! `telepy config` and `config tidy`; the way-in wording `doctor` and `config install` share; reading and writing
//! config files (owner-only), backups, and paths written as `~/…`.

use super::*;

/// `doctor` 的「現在走哪個 port」：auto 的連線改走網頁 port 時，`telepy-carrier` 在暫存目錄記下時間，30 分鐘內先試
/// 網頁 port；沒有記錄 = 走 SSH 的 port。/ `doctor`'s "which port right now": when an auto connection takes the web
/// port, `telepy-carrier` stamps a file in the temp dir and tries the web port first for 30 minutes; no stamp = the SSH port.
pub(super) fn right_now(tcp: &str, url: &str, now: i64) -> (String, Option<String>) {
    let path = telepy_carrier::Memory::for_route(tcp, url).path;
    let stamp = std::fs::read_to_string(&path).ok().and_then(|t| t.split_whitespace().next()?.parse::<i64>().ok());
    right_now_parts(tcp, stamp, now)
}

/// `right_now` 的文字（純函式，測試用）：結論與後面那半句接成一行，跟腳本看到的一樣。/ The text of `right_now` (pure,
/// for tests): the finding and the clause after it in one line, as scripts see it.
#[cfg(test)]
pub(crate) fn right_now_text(tcp: &str, stamp: Option<i64>, now: i64) -> String {
    match right_now_parts(tcp, stamp, now) {
        (said, Some(more)) => format!("{said}; {more}"),
        (said, None) => said,
    }
}

/// 結論，與（有的話）之後的事：給人看時是值與底下的提示。/ The finding and, when there is one, what comes next: for
/// people the value and a hint under it.
fn right_now_parts(tcp: &str, stamp: Option<i64>, now: i64) -> (String, Option<String>) {
    let keep = telepy_carrier::REMEMBER.as_secs() as i64;
    let at = |t: i64| chrono::TimeZone::timestamp_opt(&chrono::Local, t, 0).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default();
    match stamp.filter(|t| now.saturating_sub(*t) < keep) {
        Some(t) => (tr!("the web port: the SSH port {tcp} didn't answer at {}", at(t)), Some(tr!("it is tried first again after {}", at(t.saturating_add(keep))))),
        None => (tr!("the SSH port {tcp} (the web port only when it doesn't answer)"), None),
    }
}

/// 一種連法用一句話說：`config install` 寫完、`doctor` 都用這句。/ One way in, in words: for `config install` and `doctor`.
pub(crate) fn way_in(via: &str) -> &'static str {
    match via {
        "web" => ts!("only through its web port (carried by telepy)"),
        "ssh" => ts!("only on its SSH port"),
        _ => ts!("on its SSH port, and through its web port when that doesn't answer (carried by telepy)"),
    }
}

/// `telepy config tidy`：在這台電腦上簡化 ~/.ssh/config（規則跟網頁的 SSH config 編輯器一樣，見 `tidy.rs`）——列出改了什麼、
/// 值得看一下的行與差異，問過才寫回去，寫之前備份成 `<檔名>.bak`。`--check` 只回報，能更短或有值得看的行就結束碼 1。
/// `telepy config tidy`: simplify ~/.ssh/config on this computer (the web SSH config editor's rules, see `tidy.rs`) —
/// lists what changed, lines worth a look and the diff, asks before writing and backs up to `<file>.bak` first.
/// `--check` only reports and exits 1 when the file could be shorter or has lines worth a look.
pub(crate) fn config_tidy(file: Option<PathBuf>, wildcards: bool, check: bool, yes: bool) -> Result<i32> {
    use std::io::{BufRead, IsTerminal};
    let target = file.unwrap_or_else(|| creds::home_dir().join(".ssh").join("config"));
    let text = std::fs::read_to_string(&target).with_context(|| tr!("reading {}", target.display()))?;
    // `config install` 寫的檔整份由 telepy 產生：簡化了 `config update` 就當成被改過、不再更新它。
    // A file `config install` wrote is generated whole: simplifying it would make `config update` see an edit and stop.
    if managed::parse(&text).is_ok() {
        bail!(tr!("{} is written by `telepy config install` and kept current by `telepy config update`; there is nothing to simplify by hand.", tilde(&target)));
    }
    let r = tidy::tidy(&text, wildcards);
    let paint = |style: anstyle::Style, s: &str| color::out(style, s);
    if !r.failed.is_empty() {
        bail!(tr!("The final check found a difference for {}, so nothing was changed. Please report this config.", r.failed.join(ts!(", "))));
    }
    let worth: Vec<&tidy::Note> = r.notes.iter().filter(|n| !matches!(n, tidy::Note::Wall { .. })).collect();
    let changed = r.text != text;
    let changes: Vec<String> = r
        .changes
        .iter()
        .map(|c| match c {
            tidy::Change::Duplicate { n, key, host } => tr!("line {n}: {key} is set again in the same block (Host {host}); removed, ssh only reads the first"),
            tidy::Change::Repeat { n, key, host, by } => tr!("line {n}: {key} repeats what line {by} already gives Host {host}; removed"),
            tidy::Change::Shared { hosts, keys, removed, telepy: true } => tr!("{} written once for {} ({removed} lines moved into one telepy shared block)", keys.join(ts!(", ")), hosts.join(" ")),
            tidy::Change::Shared { hosts, keys, removed, telepy: false } => tr!("{} written once for {} ({removed} lines moved into one block)", keys.join(ts!(", ")), hosts.join(" ")),
            tidy::Change::Wildcard { pattern, hosts } => tr!("Host {pattern} instead of {} (also applies to other names matching {pattern})", hosts.join(" ")),
        })
        .collect();
    let looks: Vec<String> = worth
        .iter()
        .filter_map(|n| Some(match n {
            tidy::Note::Shadowed { n, key, host, by, value, winner } => tr!("line {n}: {key} {value} (Host {host}) never takes effect: line {by} already sets {winner}"),
            tidy::Note::Unknown { n, key } => tr!("line {n}: {key} is not an OpenSSH option; ssh refuses the whole file unless IgnoreUnknown lists it"),
            tidy::Note::Ignored { n, key } => tr!("line {n}: ssh ignores {key}, an option it no longer supports"),
            tidy::Note::Invalid { n } => tr!("line {n} can't be read (an unclosed quote?); its block is left alone"),
            tidy::Note::Wall { .. } => return None,
        }))
        .collect();
    let editor = ts!("The SSH config editor in Telepy (SSH config editor in the sidebar) offers one-click fixes for these.");
    let checked = tr!("Checked {} names: ssh reads each one exactly as before.", r.checked.len());
    if ui::human() {
        // 給人看：一句結果、「改了什麼」與「值得看一下」各一組，每一項一個記號，太長的句子在記號後面折行。
        // For people: the outcome, then "What changed" and "Worth a look" as groups, a mark per item, long sentences
        // wrapping under their own start.
        let mut groups = Vec::new();
        if changed {
            ui::say_out(ui::Mark::Ok, &tr!("{}: {} -> {} lines ({} -> {} settings)", tilde(&target), r.before.lines, r.after.lines, r.before.settings, r.after.settings));
            ui::hint_out(&checked);
            let mut what = ui::Group::new(ts!("What changed"));
            for line in &changes {
                what.marked(ui::Mark::Off, "", line.clone());
            }
            groups.push(what);
        } else {
            ui::say_out(ui::Mark::Ok, &tr!("{}: nothing to simplify.", tilde(&target)));
        }
        if !looks.is_empty() {
            let mut look = ui::Group::new(ts!("Worth a look"));
            for line in &looks {
                look.marked(ui::Mark::Warn, "", line.clone());
            }
            groups.push(look);
        }
        if !groups.is_empty() {
            outln!();
        }
        ui::print(&groups);
        if !looks.is_empty() {
            ui::hint_out(editor);
        }
    } else {
        if changed {
            outln!("{}: {} -> {} lines ({} -> {} settings). {checked}", target.display(), r.before.lines, r.after.lines, r.before.settings, r.after.settings);
            outln!("\nWhat changed:");
            for line in &changes {
                outln!("  - {line}");
            }
        } else {
            ui::say_out(ui::Mark::Ok, &tr!("{}: nothing to simplify.", target.display()));
        }
        if !looks.is_empty() {
            outln!("\nWorth a look:");
            for line in &looks {
                outln!("  {} {line}", paint(color::WARN, "!"));
            }
            outln!("  {editor}");
        }
    }
    if changed {
        outln!();
        outln!("{}", paint(color::BOLD, &format!("--- {}", if ui::human() { tilde(&target) } else { target.display().to_string() })));
        outln!("{}", paint(color::BOLD, "+++ simplified"));
        for h in tidy::hunks(&tidy::diff(&text, &r), 2) {
            match h {
                None => outln!("{}", paint(color::CODE, "@@")),
                Some(l) if l.sign == '-' => outln!("{}", paint(color::BAD, &format!("-{}", l.text))),
                Some(l) if l.sign == '+' => outln!("{}", paint(color::GOOD, &format!("+{}", l.text))),
                Some(l) => outln!(" {}", l.text),
            }
        }
    }
    if check {
        return Ok(i32::from(changed || !worth.is_empty()));
    }
    if !changed {
        return Ok(0);
    }
    let backup = PathBuf::from(format!("{}.bak", target.display()));
    if !yes {
        if !std::io::stdin().is_terminal() {
            if ui::human_err() {
                eoutln!();
                ui::say(ui::Mark::Off, ts!("Not written."));
                ui::hint(&tr!("Run again with --yes to write it (the current file is kept as {}).", tilde(&backup)));
            } else {
                eoutln!("\nNot written. Run again with --yes to write it (the current file is kept as {}).", backup.display());
            }
            return Ok(0);
        }
        out!("{}", tr!("\nWrite it to {}? The current file is kept as {}. [y/N] ", target.display(), backup.display()));
        telepy_carrier::out::flush();
        // 問句沒送到（輸出寫不出去）就不等回答：看不到問題的「y」不算數。/ A question that could not be shown waits
        // for no answer: a "y" to an unseen question does not count.
        if telepy_carrier::out::failed() {
            return Ok(0);
        }
        let mut answer = String::new();
        std::io::stdin().lock().read_line(&mut answer)?;
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
            ui::say_out(ui::Mark::Off, ts!("Not written."));
            return Ok(0);
        }
    }
    std::fs::write(&backup, &text).with_context(|| tr!("writing {}", backup.display()))?;
    // 覆寫既有的檔：權限（例如 600）照舊。/ Overwriting the existing file keeps its permissions (e.g. 600).
    std::fs::write(&target, &r.text).with_context(|| tr!("writing {}", target.display()))?;
    ui::say_out(ui::Mark::Ok, &tr!("Wrote {} ({} -> {} lines); the previous version is {}.", target.display(), r.before.lines, r.after.lines, backup.display()));
    Ok(0)
}

pub(crate) fn config(api: &Api, a: ConfigArgs) -> Result<i32> {
    match a.action {
        ConfigAction::Install { tunnels, all, print, file: Some(file), via, fallback, .. } => {
            fallback_gone(fallback.as_deref());
            config_cmd::into_file(api, &tunnels, all, print, &file, via.as_deref().unwrap_or("auto"))
        }
        ConfigAction::Install { tunnels, all, print, file: None, via, fallback, take_over } => {
            fallback_gone(fallback.as_deref());
            config_cmd::run(api, config_cmd::Run::Install { tunnels, all, via, print, take_over })
        }
        ConfigAction::Update { check, json, take_over } => config_cmd::run(api, config_cmd::Run::Update { check, json, take_over }),
        ConfigAction::Remove { tunnels, all } => config_cmd::remove(api, &tunnels, all),
        ConfigAction::Fallback { .. } => {
            ui::say(ui::Mark::Warn, &tr!("telepy config fallback is gone: Telepy's SSH port is tried first and its web port when that doesn't answer, by itself. To keep to one port, run `telepy config install --via ssh` or `--via web` (or give `telepy ssh` the same flag). {}", api.server));
            Ok(0)
        }
        // 這兩個不用登入，`run_command` 先做掉了；真的走到這裡就照做。/ These two need no sign-in and `run_command` runs them first; should one get here, it is simply run.
        ConfigAction::Tidy { file, wildcards, check, yes } => config_tidy(file, wildcards, check, yes),
        ConfigAction::VpnAdmin { value } => admin::config(value.as_deref()),
    }
}

/// 讀一個設定檔；不存在 = 空的。其他讀不到的情況（權限、不是 UTF-8…）是錯誤：當成空檔會把整份檔案換掉。
/// Read a config file; a missing one is empty. Any other failure (permissions, not UTF-8…) is an error: counting it as
/// empty would replace the whole file.
pub(crate) fn read_or_empty(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        // 指向不存在的檔的連結（dotfiles 還沒放好）不是「沒有檔」：寫下去會把連結換成一般的檔。
        // A link to a missing file (dotfiles not in place yet) is not "no file": writing would replace the link.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) => {
            Err(anyhow!(tr!("{} is a link to a file that isn't there; nothing was changed\n  Put the file it points to in place, or remove the link.", tilde(path))))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(anyhow!("{}{}", tr!("can't read {}: {e}; nothing was changed", tilde(path)), what_to_do(&e))),
    }
}

/// 讀寫檔案失敗時怎麼辦（自己一行，縮兩格）；只說確定的，不知道的就不說。
/// What to do about a file that can't be read or written (a line of its own, two spaces in). Only what is sure; else nothing.
fn what_to_do(e: &std::io::Error) -> &'static str {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => ts!("\n  Your account may not do that: check whose the file and its folder are, and their permissions."),
        std::io::ErrorKind::InvalidData => ts!("\n  It is not UTF-8 text: open it in an editor, save it as UTF-8, and run this again."),
        _ => "",
    }
}

fn cannot_write(path: &Path, e: &std::io::Error) -> anyhow::Error {
    anyhow!("{}{}", tr!("can't write {}: {e}", tilde(path)), what_to_do(e))
}

/// 寫檔並設成只有自己能讀寫（ssh 不讀群組可寫的設定檔）。先寫到同一個目錄的暫存檔再換上，寫到一半斷掉時原檔還在；
/// 連結（dotfiles 常把 ~/.ssh/config 連到別處）寫的是它指到的檔，連結本身留著。暫存檔名不以 `.conf` 結尾，ssh 的
/// `Include *.conf` 不會讀到它。
/// Write a file readable by its owner only (ssh refuses a group-writable config). The text goes to a temp file in the
/// same directory first and then replaces the file, so a write cut short leaves the old file; a link (dotfiles often
/// link ~/.ssh/config elsewhere) has its target written and stays a link. The temp name never ends in `.conf`, so an
/// `Include *.conf` never reads it.
pub(crate) fn write_owner_only(path: &std::path::Path, text: &str) -> Result<()> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) && std::fs::canonicalize(path).is_err() {
        bail!(tr!("{} is a link to a file that isn't there; nothing was written\n  Put the file it points to in place, or remove the link.", tilde(path)));
    }
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    // Windows：OpenSSH 看檔案的存取權限（ACL），新的暫存檔會換成資料夾的那一套，所以原地寫、保留原本的權限。
    // Windows: OpenSSH checks the file's access list, and a fresh temp file would take the folder's instead, so the
    // file is written in place and keeps its own.
    if cfg!(windows) {
        return std::fs::write(&real, text).map_err(|e| cannot_write(path, &e));
    }
    let dir = real.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let tmp = dir.join(format!(".{name}.telepy-{}.tmp", std::process::id()));
    let done = (|| -> std::io::Result<()> {
        std::fs::write(&tmp, text)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, &real)
    })();
    if let Err(e) = done {
        let _ = std::fs::remove_file(&tmp);
        return Err(cannot_write(path, &e));
    }
    Ok(())
}

/// 留一份 `<檔名>.bak`。已經有的 `.bak` 先拿掉再寫：它若是連結，照著寫會蓋到連結指向的別的檔。
/// Keep `<name>.bak`. An existing `.bak` is removed before writing: were it a link, writing through it would overwrite
/// whatever it points at.
pub(crate) fn write_backup(path: &std::path::Path, text: &str) -> Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    backup_to(&path.with_file_name(format!("{name}.bak")), text)
}

/// 寫一份備份到這個路徑（已經有的先拿掉，見 [`write_backup`]）。/ Write a backup to this path (an existing one removed first, see [`write_backup`]).
pub(crate) fn backup_to(bak: &std::path::Path, text: &str) -> Result<()> {
    // 暫存檔寫好、設成只有自己能讀，再換上：換的是目錄裡的那一項，`.bak` 若是連結，換掉的是連結本身，不會寫到它指的檔。
    // Written to a temp file readable by its owner only, then renamed over: rename replaces the directory entry, so a
    // `.bak` that is a link is replaced itself, never written through.
    let dir = bak.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let name = bak.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "backup".into());
    let tmp = dir.join(format!(".{name}.telepy-{}.tmp", std::process::id()));
    let done = (|| -> std::io::Result<()> {
        std::fs::write(&tmp, text)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, bak)
    })();
    if let Err(e) = done {
        let _ = std::fs::remove_file(&tmp);
        return Err(cannot_write(bak, &e));
    }
    Ok(())
}

/// 家目錄底下的路徑寫成 `~/…`（給人看的訊息）。/ A path under the home directory as `~/…`, for messages.
pub(crate) fn tilde(path: &std::path::Path) -> String {
    let home = creds::home_dir();
    // 家目錄可能經過連結（macOS 的 /var → /private/var）：兩種寫法都試。/ The home may sit behind a link: try both forms.
    let real = std::fs::canonicalize(&home).ok();
    match path.strip_prefix(&home).ok().or_else(|| real.as_deref().and_then(|r| path.strip_prefix(r).ok())) {
        Some(rest) => format!("~/{}", rest.display().to_string().replace('\\', "/")),
        None => path.display().to_string(),
    }
}
