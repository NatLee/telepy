//! `telepy uninstall`：把 telepy 放在這台電腦上的東西列出來、問過再拿掉，最後是 telepy 自己。
//! ssh 設定有兩種收法：留著但不再需要 telepy（預設：伺服器區塊拿掉 `telepy _carrier` 那一跳，改回直接連 SSH 的
//! port），或整個拿掉 Telepy 的主機（`telepy.conf`、`~/.ssh/config` 最上面的 Include、以前寫進 config 的區塊、
//! `telepy_known_hosts`）。這裡是純函式（測試用）；動手的部分在 `cmd/uninstall_cmd.rs` 的 `uninstall_cmd`。
//! `telepy uninstall`: lists what telepy put on this computer, asks, removes it, and telepy itself last. The ssh
//! config goes one of two ways: kept but no longer needing telepy (the default: the server blocks drop the
//! `telepy _carrier` hop and reach Telepy's SSH port directly), or Telepy's hosts removed entirely (`telepy.conf`,
//! the Include at the top of `~/.ssh/config`, blocks written into the config before, `telepy_known_hosts`). Pure
//! functions here (tested); the doing is `uninstall_cmd` in `cmd/uninstall_cmd.rs`.

/// 完整的標記區塊（任何名字：一個字的裝置 / 伺服器、`shared <伺服器>`、`include telepy.conf`）。沒有結尾標記的不算。
/// Complete marked blocks of any name (one-word devices / servers, `shared <server>`, `include telepy.conf`);
/// unterminated ones don't count.
fn blocks(text: &str) -> Vec<(usize, usize, String)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(line) = lines.get(i) {
        let bare = line.trim_end_matches('\r');
        if let Some(name) = bare.strip_prefix("# >>> telepy ").and_then(|r| r.strip_suffix(" >>>")) {
            let close = format!("# <<< telepy {name} <<<");
            let mut j = i.saturating_add(1);
            let mut closed = false;
            while let Some(inner) = lines.get(j) {
                let b = inner.trim_end_matches('\r');
                if b == close {
                    out.push((i, j, name.to_string()));
                    closed = true;
                    break;
                }
                if b.starts_with("# >>> telepy ") {
                    break;
                }
                j = j.saturating_add(1);
            }
            if closed {
                i = j.saturating_add(1);
                continue;
            }
        }
        i = i.saturating_add(1);
    }
    out
}

fn key(line: &str) -> String {
    line.split_whitespace().next().unwrap_or("").to_ascii_lowercase()
}

/// 經 `telepy _carrier` 連 Telepy 的那一行？/ Whether a line is a ProxyCommand through `telepy _carrier`.
fn carrier_line(line: &str) -> bool {
    key(line) == "proxycommand" && line.split_whitespace().any(|w| w == "_carrier")
}

/// 筆電的 ssh 設定與這台電腦上的通道共用的 known_hosts。/ The known_hosts that a laptop's ssh config and a tunnel on this computer share.
pub const KNOWN_HOSTS: &str = "telepy_known_hosts";

/// 這個檔名看起來是不是這台電腦上某條通道的（讀內容之前先看，那些資料夾裡也有好幾 MB 的執行檔與記錄檔）：`~/.ssh` 裡是
/// 通道自己的啟動腳本與紀錄（`telepy-…`；使用者自己的檔提到它不算），服務的資料夾裡是任何服務檔（名稱可以自己取）。
/// Whether a file's name looks like a tunnel's on this computer (asked before reading it: those folders also hold
/// binaries and logs of several MB): in `~/.ssh` a tunnel's own launcher or record (`telepy-…`; a file of the user's
/// that names it does not count), in a folder of services any service file (its name can be chosen).
pub fn may_run_a_tunnel(name: &str, in_ssh_folder: bool) -> bool {
    let name = name.to_ascii_lowercase();
    let ends = |with: &[&str]| with.iter().any(|end| name.ends_with(end));
    if in_ssh_folder { name.starts_with("telepy-") && ends(&[".ps1", ".sh", ".install", ".cmd"]) } else { ends(&[".service", ".plist"]) || name.contains("telepy") }
}

/// 這個檔的內容是不是用 [`KNOWN_HOSTS`] 確認 Telepy 的身分（刪了它，下次重連就驗證失敗、通道一直離線）：Windows 的加入
/// 用的是這個共用檔；Unix 的從 2026-10-29 起各用各的，更早裝的還是用它。
/// Whether the file checks Telepy's identity with [`KNOWN_HOSTS`] (without it the next reconnect fails the check and the
/// tunnel stays offline): a join on Windows uses the shared file; on Unix each has had its own since 2026-10-29, but
/// older installs still use it.
pub fn reads_known_hosts(text: &str) -> bool {
    text.contains(KNOWN_HOSTS)
}

/// 這段文字裡的 Telepy 主機：(要經 telepy 才連得到的伺服器區塊, 裝置區塊)。/ Telepy's hosts in this text: (server
/// blocks that need telepy to reach Telepy, device blocks).
pub fn hosts(text: &str) -> (Vec<String>, Vec<String>) {
    let lines: Vec<&str> = text.split('\n').collect();
    let (mut carrier, mut devices) = (Vec::new(), Vec::new());
    for (a, b, name) in blocks(text) {
        if name.contains(' ') {
            continue;
        }
        let body = lines.get(a.saturating_add(1)..b).unwrap_or_default();
        if body.iter().any(|l| carrier_line(l)) {
            carrier.push(name);
        } else if body.iter().any(|l| key(l) == "proxycommand" && l.split_whitespace().nth(1) == Some("ssh")) || body.iter().any(|l| key(l) == "proxyjump") {
            devices.push(name);
        }
    }
    (carrier, devices)
}

/// 留著、但不再需要 telepy：標記區塊裡經 `telepy _carrier` 的 ProxyCommand 拿掉（連帶那個區塊的
/// ServerAliveInterval：它是給網頁 port 的代理用的），ssh 就直接連 Telepy 的 SSH port。其他一字不動。
/// Kept, but no longer needing telepy: inside marked blocks, a ProxyCommand through `telepy _carrier` goes (with
/// that block's ServerAliveInterval, which was there for proxies on the web port), so ssh reaches Telepy's SSH port
/// directly. Nothing else changes.
pub fn keep_without_telepy(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut drop = vec![false; lines.len()];
    for (a, b, _) in blocks(text) {
        if lines.get(a.saturating_add(1)..b).unwrap_or_default().iter().any(|l| carrier_line(l)) {
            for (k, l) in lines.iter().enumerate().take(b).skip(a.saturating_add(1)) {
                if carrier_line(l) || key(l) == "serveraliveinterval" {
                    if let Some(gone) = drop.get_mut(k) {
                        *gone = true;
                    }
                }
            }
        }
    }
    lines.iter().zip(drop).filter(|(_, d)| !d).map(|(l, _)| *l).collect::<Vec<_>>().join("\n")
}

/// 整個拿掉：每個完整的 Telepy 標記區塊（裝置、伺服器、共用、Include）。沒有結尾標記的、自己手寫的都留著。
/// 拿掉之後最上面多出來的空行也收掉（Include 後面那一行空白是安裝時加的）。
/// Removed entirely: every complete Telepy marked block (devices, servers, shared, the Include). Unterminated blocks
/// and hand-written lines stay. A blank line left at the very top goes too (the install added it after the Include).
pub fn remove_telepy_blocks(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut drop = vec![false; lines.len()];
    for (a, b, _) in blocks(text) {
        for d in drop.iter_mut().take(b.saturating_add(1)).skip(a) {
            *d = true;
        }
    }
    let kept: Vec<&str> = lines.iter().zip(drop).filter(|(_, d)| !d).map(|(l, _)| *l).collect();
    let start = kept.iter().take_while(|l| l.trim().is_empty()).count().min(kept.len().saturating_sub(1));
    kept.get(start..).unwrap_or_default().join("\n")
}

/// shell 設定檔裡 telepy 教人加的補全那一行（`telepy completions` 印的那幾種，前後空白不算）：回 (行號從 1 起, 原文)。
/// The completion lines telepy told people to add (exactly what `telepy completions` prints, surrounding blanks
/// ignored) in a shell startup file: (line number from 1, the text).
pub fn completion_lines(text: &str, known: &[&str]) -> Vec<(usize, String)> {
    text.split('\n').enumerate().filter(|(_, l)| known.contains(&l.trim())).map(|(i, l)| (i.saturating_add(1), l.trim_end_matches('\r').to_string())).collect()
}

/// 拿掉那幾行。/ Drop those lines.
pub fn without_completion_lines(text: &str, known: &[&str]) -> String {
    text.split('\n').filter(|l| !known.contains(&l.trim())).collect::<Vec<_>>().join("\n")
}

/// 列表裡一個主機名單：前 `max` 個，其餘說還有幾個。/ A host list: the first `max`, then how many more.
pub fn name_list(names: &[String], max: usize) -> String {
    if names.len() <= max {
        names.join(", ")
    } else {
        format!("{}, … ({} more)", names.get(..max).unwrap_or_default().join(", "), names.len().saturating_sub(max))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONF: &str = "# >>> telepy telepy-t.example-24242 >>>\nHost telepy-t.example-24242\n    HostName t.example\n    Port 24242\n    ProxyCommand telepy _carrier --url wss://t.example/ws/gateway/ --tcp t.example:24242 --prefer ssh --server https://t.example\n    ServerAliveInterval 30\n# <<< telepy telepy-t.example-24242 <<<\n# >>> telepy box >>>\nHost box\n    HostName box\n    ProxyCommand ssh -W %h:%p telepy-t.example-24242\n# <<< telepy box <<<\n";

    /// 哪些檔算是通道的：`~/.ssh` 裡只有它自己的腳本與紀錄（執行檔、記錄檔、金鑰、別人的腳本都不是）；服務的資料夾裡任何服務檔都看。
    /// Which files count as a tunnel's: in `~/.ssh` only its own scripts and record (no binary, log, key or script of somebody's); in a folder of services every service file is looked at.
    #[test]
    fn a_tunnels_files_are_told_by_name() {
        for (name, in_ssh, yes) in [
            ("telepy-ab12cd34.ps1", true, true),
            ("Telepy-AB12.PS1", true, true),
            ("telepy-tunnel-3.sh", true, true),
            ("telepy-ab12cd34.install", true, true),
            ("telepy-ab12cd34-ws.exe", true, false),
            ("telepy-ab12cd34-ws.bin", true, false),
            ("telepy-ab12cd34.log", true, false),
            ("telepy_tunnel_ed25519", true, false),
            ("telepy.conf", true, false),
            ("my-telepy-setup.sh", true, false),
            ("telepy-tunnel-3.service", false, true),
            ("office-link.service", false, true),
            ("info.example.link.plist", false, true),
            ("telepy-ab12cd34", false, true),
            ("cron", false, false),
        ] {
            assert_eq!(may_run_a_tunnel(name, in_ssh), yes, "{name}");
        }
        assert!(reads_known_hosts("-o UserKnownHostsFile=C:/Users/me/.ssh/telepy_known_hosts") && !reads_known_hosts("-o UserKnownHostsFile=/home/me/.ssh/telepy-ab12cd34.known_hosts"));
    }

    #[test]
    fn hosts_tell_servers_that_need_telepy_from_devices() {
        assert_eq!(hosts(CONF), (vec!["telepy-t.example-24242".to_string()], vec!["box".to_string()]));
        let plain = CONF.replace("    ProxyCommand telepy _carrier --url wss://t.example/ws/gateway/ --tcp t.example:24242 --prefer ssh --server https://t.example\n", "");
        assert_eq!(hosts(&plain), (vec![], vec!["box".to_string()]));
        assert_eq!(hosts("Host mine\n    ProxyCommand telepy _carrier x\n"), (vec![], vec![]), "hand-written lines are not ours");
    }

    /// 留著：只拿掉 `_carrier` 那一行和同一區塊的 ServerAliveInterval；裝置區塊、自己寫的、別的區塊一字不動。
    /// Kept: only the `_carrier` line and that block's ServerAliveInterval go; devices, own lines and other blocks stay.
    #[test]
    fn keeping_drops_only_the_carrier_hop() {
        let own = "Host work\n    ServerAliveInterval 60\n    ProxyCommand telepy _carrier mine\n";
        let out = keep_without_telepy(&format!("{own}{CONF}"));
        assert!(out.starts_with(own), "{out}");
        assert!(!out.contains("--prefer ssh") && out.contains("ProxyCommand ssh -W %h:%p telepy-t.example-24242") && out.contains("    Port 24242\n"), "{out}");
        assert_eq!(out.matches("ServerAliveInterval").count(), 1, "only the hand-written one is left: {out}");
        assert_eq!(keep_without_telepy(&out), out, "nothing more to do the second time");
        assert_eq!(hosts(&out).0, Vec::<String>::new());
    }

    /// 整個拿掉：每個完整的標記區塊（含 Include 與共用區塊），留下自己寫的與沒有結尾的。
    /// Removed: every complete marked block (the Include and shared blocks too); own lines and unterminated blocks stay.
    #[test]
    fn removing_takes_every_complete_telepy_block_and_nothing_else() {
        let include = crate::sshcfg::INCLUDE_BLOCK;
        let shared = "# >>> telepy shared telepy-t.example-24242 >>>\nHost box nas\n    Port 22\n# <<< telepy shared telepy-t.example-24242 <<<\n";
        let open = "# >>> telepy old >>>\nHost old\n";
        let text = format!("{include}\nHost work\n    User me\n{CONF}{shared}{open}Host *\n    Compression yes\n");
        assert_eq!(remove_telepy_blocks(&text), format!("Host work\n    User me\n{open}Host *\n    Compression yes\n"));
        assert_eq!(remove_telepy_blocks("Host only\n"), "Host only\n");
        assert_eq!(remove_telepy_blocks(include), "");
    }

    #[test]
    fn completion_lines_are_exactly_the_ones_telepy_suggested() {
        let known = ["eval \"$(telepy completions zsh)\"", "telepy completions fish | source"];
        let rc = "export A=1\n  eval \"$(telepy completions zsh)\"  \n# eval \"$(telepy completions zsh)\"\neval \"$(telepy completions zsh) --x\"\n";
        assert_eq!(completion_lines(rc, &known), vec![(2, "  eval \"$(telepy completions zsh)\"  ".to_string())]);
        assert_eq!(without_completion_lines(rc, &known), "export A=1\n# eval \"$(telepy completions zsh)\"\neval \"$(telepy completions zsh) --x\"\n");
    }

    #[test]
    fn long_host_lists_are_cut_short() {
        let names: Vec<String> = (1..=12).map(|i| format!("h{i}")).collect();
        assert_eq!(name_list(&names[..3], 8), "h1, h2, h3");
        assert_eq!(name_list(&names, 8), "h1, h2, h3, h4, h5, h6, h7, h8, … (4 more)");
    }
}
