//! 這次執行的記錄檔（`Ledger`），以及收回被硬砍的執行留下的路由與名稱設定（`sweep_leftovers`）。
//! This run's record file (`Ledger`), and undoing the routes and name settings killed runs left (`sweep_leftovers`).

use super::*;

/// 這次執行的記錄檔與內容（[`vpn::Leftovers`]）。/ This run's record file and what it holds ([`vpn::Leftovers`]).
static LEDGER: Mutex<Option<(std::path::PathBuf, vpn::Leftovers)>> = Mutex::new(None);

/// 改記錄並寫回檔案（沒開記錄就什麼都不做）。先寫暫存檔再換名，寫到一半被砍也不會留下半個記錄；寫不了說一次。
/// Change the record and write it out (nothing when no record is open). It goes to a temporary file that is then
/// renamed over the record, so a kill halfway through never leaves half a record; a failed write is said once.
pub(super) fn ledger_update(f: impl FnOnce(&mut vpn::Leftovers)) {
    let Ok(mut g) = LEDGER.lock() else { return };
    if let Some((path, l)) = g.as_mut() {
        f(l);
        let tmp = path.with_extension("state.tmp");
        if let Err(e) = std::fs::write(&tmp, l.to_text()).and_then(|()| std::fs::rename(&tmp, &*path)) {
            let _ = std::fs::remove_file(&tmp);
            if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                say!("  Could not write {}: {e}; if telepy is killed, the next start cannot undo what this run added.", path.display());
            }
        }
    }
}

/// 這份記錄寫不了已經說過了（每開一份記錄重來，常駐服務每次連線都會說）。/ The failed write was said for this record
/// (reset with each record, so each session of the resident service says it).
static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 這個程序現在開著的記錄檔。/ The record file this process has open now.
fn open_ledger_path() -> Option<std::path::PathBuf> {
    LEDGER.lock().ok().and_then(|g| g.as_ref().map(|(p, _)| p.clone()))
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
                // 同一個程序（常駐服務一個程序跑很多次連線）上一次收不掉的留在檔案裡：接著記，不蓋掉。
                // What an earlier session of this same process (the service runs many in one) could not undo stays in
                // the file: carry it on instead of writing over it.
                let path = dir.join(format!("{}.state", std::process::id()));
                let before = std::fs::read_to_string(&path).map(|t| vpn::Leftovers::parse(&t)).unwrap_or_default();
                *g = Some((path, before));
                SAID.store(false, std::sync::atomic::Ordering::Relaxed);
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
    let open_here = open_ledger_path();
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let file = entry.file_name().to_string_lossy().to_string();
        let Some(pid) = vpn::leftovers_pid(&file) else { continue };
        let l = vpn::Leftovers::parse(&std::fs::read_to_string(entry.path()).unwrap_or_default());
        // 自己的 PID 但沒開著的記錄＝常駐服務上一次連線留下的，跟死掉的程序一樣處理。/ This process id with no record
        // open is an earlier session of the resident service: treated like a dead process's.
        let in_use = if pid == std::process::id() { open_here.as_deref() == Some(entry.path().as_path()) } else { pid_alive(pid) };
        if in_use {
            kept_files.extend(l.files);
            continue;
        }
        if let Some(via) = &l.via {
            for ip in &l.ips {
                routes = routes.saturating_add(usize::from(run_cmd(&vpn::bypass_del(os(), via, *ip)).is_ok()));
            }
        }
        let mut all_gone = true;
        for f in &l.files {
            if std::fs::read_to_string(f).is_ok_and(|t| t.contains("telepy vpn")) {
                if std::fs::remove_file(f).is_ok() {
                    names = names.saturating_add(1);
                } else {
                    all_gone = false;
                }
            }
        }
        if !l.nrpt.is_empty() {
            if run_cmd(&vpn::windows_nrpt_remove(&l.nrpt)).is_ok() {
                names = names.saturating_add(l.nrpt.len());
            } else {
                all_gone = false;
            }
        }
        // 清不掉的留著記錄，下次啟動再試（以前記錄先丟了，規則就永遠留著）。/ What could not be removed keeps its record
        // for the next start (the record used to go first, and the rules stayed for good).
        if all_gone {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    if os() == Os::Macos {
        for entry in std::fs::read_dir("/etc/resolver").into_iter().flatten().flatten() {
            let path = entry.path().display().to_string();
            if !kept_files.contains(&path) && std::fs::read_to_string(&path).is_ok_and(|t| t.starts_with("# telepy vpn")) && std::fs::remove_file(&path).is_ok() {
                names = names.saturating_add(1);
            }
        }
    }
    let routes = match routes {
        0 => None,
        1 => Some(wire_str!("1 route").to_string()),
        n => Some(wire!("{n} routes")),
    };
    let names = match names {
        0 => None,
        1 => Some(wire_str!("1 name setting").to_string()),
        n => Some(wire!("{n} name settings")),
    };
    let what: Vec<String> = routes.into_iter().chain(names).collect();
    if !what.is_empty() {
        say!("  An earlier telepy vpn was stopped without cleaning up; removed what it left: {}.", what.join(" and "));
    }
}
