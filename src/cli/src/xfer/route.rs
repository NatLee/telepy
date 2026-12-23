//! 這一次由誰來傳：telepy 自己（終端機上、單純的上傳或下載），還是照舊換成系統的 `scp`。純函式。
//! Who copies this time: telepy itself (on a terminal, a plain upload or download), or the system's `scp` as before. Pure.

/// 往哪個方向。/ Which way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Up,
    Down,
}

/// `remote[i]` = 第 i 個路徑在裝置上；最後一個是目的地。裝置對裝置、來源混在一起的、兩邊都在這裡的都不是我們的。
/// `remote[i]` = the i-th path is on the device; the last is the target. Device to device, mixed sources and nothing remote are not ours.
pub fn way(remote: &[bool]) -> Option<Way> {
    let (to, from) = remote.split_last()?;
    match (from.iter().any(|r| *r), from.iter().all(|r| *r), *to) {
        (false, _, true) => Some(Way::Up),
        (true, true, false) => Some(Way::Down),
        _ => None,
    }
}

/// 這些 `-o` 會讓登入之後不是一條通到 SFTP 的管子；`scp` 自己知道怎麼避開。/ `-o` settings that make a sign-in something else than a pipe to SFTP; `scp` has its own way around them.
const NOT_A_PIPE: [&str; 4] = ["remotecommand", "sessiontype", "stdinnull", "forkafterauthentication"];

/// `--ssh-opt` 裡的字，`ssh` 跟 `scp` 讀起來是不是同一個意思。`scp` 才有的（`-O`、`-l`、`-p`、`-P`…）或意思不同的，就讓 `scp` 去做。
/// Whether the words of `--ssh-opt` mean the same to `ssh` and `scp`. What only `scp` has (`-O`, `-l`, `-p`, `-P`…) or
/// means something else there is left to `scp`.
pub fn same_for_both(words: &[String]) -> bool {
    let mut words = words.iter().map(String::as_str);
    while let Some(word) = words.next() {
        let setting = match word {
            "-4" | "-6" | "-C" | "-v" | "-vv" | "-vvv" => None,
            "-o" => match words.next() {
                Some(setting) => Some(setting),
                None => return false,
            },
            "-i" | "-J" | "-c" => match words.next() {
                Some(_) => None,
                None => return false,
            },
            w if ["-i", "-J", "-c"].iter().any(|p| w.starts_with(p)) => None,
            w => match w.strip_prefix("-o") {
                Some(setting) => Some(setting),
                None => return false,
            },
        };
        let name = setting.unwrap_or_default().trim_start().split(|c: char| c == '=' || c.is_whitespace()).next().unwrap_or_default();
        if NOT_A_PIPE.iter().any(|n| name.eq_ignore_ascii_case(n)) {
            return false;
        }
    }
    true
}

/// 裝置沒有 SFTP 時能不能改用 `scp -O`：那樣遠端的路徑由裝置的 shell 讀，只有每個字都沒有別的意思才安全。
/// Whether `scp -O` may take over on a device without SFTP: there the device's shell reads the remote path, which is only
/// safe when no character in it means anything else.
pub fn plain_for_a_shell(path: &str) -> bool {
    path.chars().all(|c| c.is_ascii_alphanumeric() || "_-./~+,:@%=".contains(c)) && !path.starts_with('-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_upload_or_download_is_ours() {
        for (remote, want) in [
            (&[false, true][..], Some(Way::Up)),
            (&[false, false, true], Some(Way::Up)),
            (&[true, false], Some(Way::Down)),
            (&[true, true, false], Some(Way::Down)),
            (&[true, true], None),
            (&[true, false, false], None),
            (&[false, true, true], None),
            (&[false, false], None),
            (&[], None),
        ] {
            assert_eq!(way(remote), want, "{remote:?}");
        }
    }

    #[test]
    fn an_option_only_scp_knows_leaves_it_to_scp() {
        let words = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        for (opts, ours) in [
            ("", true),
            ("-o BatchMode=yes", true),
            ("-oBatchMode=yes -4 -C -v", true),
            ("-i /k -J jump -c aes128-ctr", true),
            ("-i /k -oremotecommand=none", false),
            ("-o RemoteCommand=tmux", false),
            ("-o StdinNull=yes", false),
            ("-O", false),
            ("-l 800", false),
            ("-p", false),
            ("-P 22", false),
            ("-q", false),
            ("-r", false),
            ("-o BatchMode=yes -p", false),
            ("-o", false),
            ("extra", false),
        ] {
            assert_eq!(same_for_both(&words(opts)), ours, "{opts}");
        }
    }

    #[test]
    fn the_old_protocol_only_gets_paths_a_shell_reads_as_they_are() {
        for path in ["/tmp/x", "~/a-b_c.tar.gz", "", "a=b@c,d+e%20"] {
            assert!(plain_for_a_shell(path), "{path}");
        }
        for path in ["a b", "$HOME/x", "x;y", "*.log", "a'b", "資料", "-rf", "a\\b", "x&y"] {
            assert!(!plain_for_a_shell(path), "{path}");
        }
    }
}
