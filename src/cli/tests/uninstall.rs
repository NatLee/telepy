//! `telepy uninstall` 在暫存的 HOME 裡跑一份複製出來的 telepy（它最後會刪掉自己）：ssh 設定留著但不再需要 telepy、
//! 或整個拿掉；設定、工作檔、補全那一行、telepy 自己。VPN 服務一律跳過（`TELEPY_UNINSTALL_SKIP_SERVICE`），絕不碰真的。
//! `telepy uninstall` run by a copy of telepy (it deletes itself at the end) in a scratch HOME: the ssh config kept
//! without needing telepy, or removed; settings, working files, the completion line, telepy itself. The VPN service
//! is always skipped (`TELEPY_UNINSTALL_SKIP_SERVICE`), never the real one.

use std::path::{Path, PathBuf};
use std::process::Output;

const SERVER: &str = "telepy-t.example-24242";

fn conf() -> String {
    let mut text = format!(
        "# >>> telepy {SERVER} >>>\nHost {SERVER}\n    HostName t.example\n    Port 24242\n    ProxyCommand telepy _carrier --url wss://t.example/ws/gateway/ --tcp t.example:24242 --prefer ssh --server https://t.example\n    ServerAliveInterval 30\n# <<< telepy {SERVER} <<<\n"
    );
    for h in ["box", "nas"] {
        text.push_str(&format!("# >>> telepy {h} >>>\nHost {h}\n    HostName {h}\n    ProxyCommand ssh -W %h:%p {SERVER}\n# <<< telepy {h} <<<\n"));
    }
    text
}

const OWN: &str = "Host mac-mini\n    HostName 192.168.0.205\n\nHost *\n    StrictHostKeyChecking accept-new\n";

/// 暫存的家：ssh 設定（Include + 自己的 Host）、telepy.conf、known_hosts、補全那一行、設定與工作檔、一份 telepy。
/// A scratch home: ssh config (Include + own Hosts), telepy.conf, known_hosts, the completion line, settings and
/// working files, and a copy of telepy.
fn home() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let h = t.path();
    for d in [".ssh/telepy", ".config/telepy", "bin"] {
        std::fs::create_dir_all(h.join(d)).unwrap();
    }
    std::fs::write(h.join(".ssh/config"), format!("{}\n{OWN}", telepy_cli::sshcfg::INCLUDE_BLOCK)).unwrap();
    std::fs::write(h.join(".ssh/telepy.conf"), conf()).unwrap();
    std::fs::write(h.join(".ssh/telepy_known_hosts"), format!("{SERVER} ssh-ed25519 AAAA\n")).unwrap();
    std::fs::write(h.join(".ssh/telepy/box.conf"), "Host box\n").unwrap();
    std::fs::write(h.join(".config/telepy/prefs.json"), "{}").unwrap();
    std::fs::write(h.join(".zshrc"), "export A=1\neval \"$(telepy completions zsh)\"\nalias ll='ls -l'\n").unwrap();
    let exe = h.join("bin/telepy");
    std::fs::copy(env!("CARGO_BIN_EXE_telepy"), &exe).unwrap();
    (t, exe)
}

fn run(home: &Path, exe: &Path, args: &[&str]) -> Output {
    std::process::Command::new(exe)
        .args(args)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("TELEPY_LANG", "en").env("TELEPY_NO_KEYRING", "1")
        .env("TELEPY_UNINSTALL_SKIP_SERVICE", "1")
        .env("TELEPY_NO_UPDATE_CHECK", "1")
        .env_remove("TELEPY_CONFIG_DIR")
        .env_remove("TELEPY_SSH_DIR")
        .env_remove("TELEPY_URL")
        .env_remove("TELEPY_TOKEN")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run telepy")
}

fn read(p: PathBuf) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

/// 這個 HOME 裡的每個檔與內容（比對「什麼都沒動」）。/ Every file and its text under this home (for "nothing changed").
fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((p.clone(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn dry_run_lists_every_host_and_changes_nothing() {
    let (t, exe) = home();
    let h = t.path();
    let before = snapshot(h);
    let o = run(h, &exe, &["uninstall", "--dry-run"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    for want in [SERVER, "box", "nas", "kept, works without the CLI", "~/.config/telepy", "~/.ssh/telepy", "~/.zshrc line 2", "~/bin/telepy", "--purge"] {
        assert!(err.contains(want), "{want}: {err}");
    }
    // 先說清楚移除的是哪一個：CLI，不是通道（裝置上那支腳本的 `uninstall` 才是通道）。
    // Which of the two goes is said first: the CLI, not a tunnel (that is the `uninstall` of the script on a device).
    assert!(err.starts_with("This removes the telepy CLI from this computer. Your tunnels stay") && err.contains("telepy rm <tunnel>"), "{err}");
    assert_eq!(snapshot(h), before, "nothing changed");
    let o = run(h, &exe, &["uninstall", "--dry-run", "--purge"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("removed") && err.contains("~/.ssh/telepy_known_hosts"), "{err}");
    assert_eq!(snapshot(h), before);
}

/// 同一台電腦上還有通道在用共用的 known_hosts（Windows 的加入都是；Unix 較早的安裝）：--purge 也留著它，清單說明原因。
/// 刪掉的話那條通道下次重連就認不得 Telepy，從此離線。別人的檔、使用者自己的 ssh 設定提到它都不算。
/// A tunnel on the same computer still reads the shared known_hosts (every join on Windows does, and older installs on
/// Unix): --purge keeps it too, and the list says why. Without it that tunnel would no longer know Telepy at its next
/// reconnect and stay offline. Somebody else's file, or the user's own ssh config naming it, does not count.
#[test]
fn a_tunnel_on_this_computer_keeps_the_host_keys_it_reads() {
    let reads = "ssh -o StrictHostKeyChecking=yes -o UserKnownHostsFile=C:/Users/me/.ssh/telepy_known_hosts";
    for (file, text, kept) in [
        (".ssh/telepy-ab12cd34.ps1", reads, true),
        (".config/systemd/user/telepy-tunnel-3.service", reads, true),
        ("Library/LaunchAgents/com.telepy.tunnel.plist", reads, true),
        // 服務的名稱可以自己取。/ A service's name can be chosen.
        (".config/systemd/user/office-link.service", reads, true),
        (".ssh/telepy-ab12cd34.sh", "ssh -o UserKnownHostsFile=/home/me/.ssh/telepy-ab12cd34.known_hosts", false),
        (".ssh/backup.sh", reads, false),
        (".ssh/my-telepy-setup.sh", reads, false),
        (".ssh/telepy-notes.txt", reads, false),
    ] {
        let (t, exe) = home();
        let h = t.path();
        std::fs::create_dir_all(h.join(file).parent().unwrap()).unwrap();
        std::fs::write(h.join(file), text).unwrap();
        let o = run(h, &exe, &["uninstall", "--yes", "--purge"]);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{file}: {err}");
        assert_eq!(h.join(".ssh/telepy_known_hosts").exists(), kept, "{file}: {err}");
        assert_eq!(err.contains("is kept: a tunnel on this computer checks Telepy with it"), kept, "{file}: {err}");
        assert_eq!(read(h.join(file)), text, "{file}: the tunnel's own file is never touched");
        assert!(!h.join(".ssh/telepy.conf").exists(), "{file}: the rest of --purge happens all the same");
    }
}

#[test]
fn without_a_terminal_it_asks_for_yes_and_changes_nothing() {
    let (t, exe) = home();
    let h = t.path();
    let before = snapshot(h);
    let o = run(h, &exe, &["uninstall"]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("--yes"), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(snapshot(h), before);
}

/// 預設：ssh 設定留著、不再需要 telepy；其他都拿掉，最後是 telepy 自己。/ The default: the ssh config stays without
/// needing telepy; everything else goes, telepy itself last.
#[test]
fn keeping_the_ssh_config_working_without_telepy() {
    let (t, exe) = home();
    let h = t.path();
    let config = read(h.join(".ssh/config"));
    let o = run(h, &exe, &["uninstall", "--yes"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stdout).contains("Removed the telepy CLI (~/bin/telepy). Your tunnels stay as they are."), "{}", String::from_utf8_lossy(&o.stdout));
    let kept = read(h.join(".ssh/telepy.conf"));
    assert!(!kept.contains("_carrier") && !kept.contains("ServerAliveInterval") && kept.contains("Host box") && kept.contains("Host nas") && kept.contains("Port 24242"), "{kept}");
    assert_eq!(read(h.join(".ssh/telepy.conf.bak")), conf());
    assert_eq!(read(h.join(".ssh/config")), config, "the Include stays: the hosts still need it");
    assert!(h.join(".ssh/telepy_known_hosts").exists(), "the pinned keys stay with the hosts");
    assert_eq!(read(h.join(".zshrc")), "export A=1\nalias ll='ls -l'\n");
    assert!(read(h.join(".zshrc.telepy.bak")).contains("telepy completions zsh"));
    for gone in [".config/telepy", ".ssh/telepy", "bin/telepy"] {
        assert!(!h.join(gone).exists(), "{gone} should be gone");
    }
    // ssh 讀得到、不需要 telepy：裝置還是經伺服器區塊，伺服器區塊沒有 ProxyCommand 了。
    // ssh reads it without telepy: devices still jump through the server block, which has no ProxyCommand any more.
    let probe = h.join(".ssh/config.probe");
    std::fs::write(&probe, read(h.join(".ssh/config")).replace("Include telepy.conf", &format!("Include {}", h.join(".ssh/telepy.conf").display()))).unwrap();
    let g = |name: &str| String::from_utf8_lossy(&std::process::Command::new("ssh").arg("-G").arg("-F").arg(&probe).arg(name).output().unwrap().stdout).to_lowercase();
    assert!(g("box").lines().any(|l| l == format!("proxycommand ssh -w %h:%p {SERVER}")), "{}", g("box"));
    assert!(!g(SERVER).lines().any(|l| l.starts_with("proxycommand")), "{}", g(SERVER));
}

/// --purge：Telepy 的主機整個離開 ssh 設定；自己寫的留著。/ --purge: Telepy's hosts leave the ssh config; own lines stay.
#[test]
fn purging_removes_telepys_hosts_and_keeps_your_own() {
    let (t, exe) = home();
    let h = t.path();
    let config = read(h.join(".ssh/config"));
    let o = run(h, &exe, &["uninstall", "--yes", "--purge"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(read(h.join(".ssh/config")), OWN);
    assert_eq!(read(h.join(".ssh/config.bak")), config);
    for gone in [".ssh/telepy.conf", ".ssh/telepy_known_hosts", ".config/telepy", ".ssh/telepy", "bin/telepy"] {
        assert!(!h.join(gone).exists(), "{gone} should be gone");
    }
}
