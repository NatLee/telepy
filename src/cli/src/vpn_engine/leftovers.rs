//! 這次執行的記錄檔（`Ledger`），以及收回被硬砍的執行留下的路由與名稱設定（`sweep_leftovers`）。
//! This run's record file (`Ledger`), and undoing the routes and name settings killed runs left (`sweep_leftovers`).

use super::*;

/// 這次執行的記錄檔與內容（[`vpn::Leftovers`]）。/ This run's record file and what it holds ([`vpn::Leftovers`]).
static LEDGER: Mutex<Option<(std::path::PathBuf, vpn::Leftovers)>> = Mutex::new(None);

/// 改記錄並寫回檔案（沒開記錄就什麼都不做）。/ Change the record and write it out (nothing when no record is open).
pub(super) fn ledger_update(f: impl FnOnce(&mut vpn::Leftovers)) {
    let Ok(mut g) = LEDGER.lock() else { return };
    if let Some((path, l)) = g.as_mut() {
        f(l);
        let _ = std::fs::write(path, l.to_text());
    }
}

/// 開著的記錄；離開時（收工或啟動到一半出錯）全部收回了就刪掉檔案，還有沒收回的就留給下一次。
/// The open record; when dropped (a stop, or an error halfway through the start) the file goes once everything was
/// undone, and stays for the next start otherwise.
pub(super) struct Ledger;

impl Ledger {
    pub(super) fn open() -> Ledger {
        let dir = vpn::leftovers_dir(os());
        if std::fs::create_dir_all(&dir).is_ok() {
            if let Ok(mut g) = LEDGER.lock() {
                *g = Some((dir.join(format!("{}.state", std::process::id())), vpn::Leftovers::default()));
            }
        }
        Ledger
    }
}

impl Drop for Ledger {
    fn drop(&mut self) {
        let Ok(mut g) = LEDGER.lock() else { return };
        if let Some((path, l)) = g.take() {
            if l.is_empty() {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// 收回之前被硬砍的執行留下的（記錄檔裡程序已經不在的那些），macOS 上還有舊版留下、沒有記錄的 `/etc/resolver` 檔。
/// Undo what killed earlier runs left (records whose process is gone), and on macOS `/etc/resolver` files an older
/// version left with no record.
pub(super) fn sweep_leftovers() {
    let dir = vpn::leftovers_dir(os());
    let mut kept_files: HashSet<String> = HashSet::new();
    let (mut routes, mut names) = (0usize, 0usize);
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let file = entry.file_name().to_string_lossy().to_string();
        let Some(pid) = vpn::leftovers_pid(&file) else { continue };
        let l = vpn::Leftovers::parse(&std::fs::read_to_string(entry.path()).unwrap_or_default());
        if pid == std::process::id() || pid_alive(pid) {
            kept_files.extend(l.files);
            continue;
        }
        if let Some(via) = &l.via {
            for ip in &l.ips {
                routes = routes.saturating_add(usize::from(run_cmd(&vpn::bypass_del(os(), via, *ip)).is_ok()));
            }
        }
        for f in &l.files {
            if std::fs::read_to_string(f).is_ok_and(|t| t.contains("telepy vpn")) && std::fs::remove_file(f).is_ok() {
                names = names.saturating_add(1);
            }
        }
        if !l.nrpt.is_empty() && run_cmd(&vpn::windows_nrpt_remove(&l.nrpt)).is_ok() {
            names = names.saturating_add(l.nrpt.len());
        }
        let _ = std::fs::remove_file(entry.path());
    }
    if os() == Os::Macos {
        for entry in std::fs::read_dir("/etc/resolver").into_iter().flatten().flatten() {
            let path = entry.path().display().to_string();
            if !kept_files.contains(&path) && std::fs::read_to_string(&path).is_ok_and(|t| t.starts_with("# telepy vpn")) && std::fs::remove_file(&path).is_ok() {
                names = names.saturating_add(1);
            }
        }
    }
    let what = [(routes, "route"), (names, "name setting")].iter().filter(|(n, _)| *n > 0).map(|(n, w)| format!("{n} {w}{}", if *n == 1 { "" } else { "s" })).collect::<Vec<_>>();
    if !what.is_empty() {
        say!("  An earlier telepy vpn was stopped without cleaning up; removed what it left: {}.", what.join(" and "));
    }
}
