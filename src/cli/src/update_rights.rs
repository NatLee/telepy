//! `telepy update` 在只有管理員能改的資料夾裡（官網的安裝指令用 sudo 裝進 `/usr/local/bin`）：下載之前就看寫不寫得進去，
//! 需要密碼就先說；下載與檢查照舊用你的帳號做，只有換檔那一步經 sudo（`telepy _update`）。
//! 那一半不信任交給它的東西：發行版從標準輸入進來，它自己再驗一次簽章與雜湊，而且只換它自己這個檔。
//! 整個 `sudo telepy update` 不是同一回事：那樣設定目錄可能是 root 的，VPN 服務就跟不上，留下的檔也是 root 的。
//!
//! `telepy update` in a folder only an admin can change (the site's install command uses sudo for `/usr/local/bin`):
//! whether it can write there is found out before the download, and a password that will be needed is announced; the
//! download and the checks stay with your account, only the swap goes through sudo (`telepy _update`).
//! That half does not trust what it is handed: the release comes in on stdin, it checks the signature and the hash again
//! itself, and it only ever replaces its own file.
//! A whole `sudo telepy update` is not the same: the config folder may then be root's, so the VPN service is not brought
//! along, and files left behind belong to root.

use std::io::{BufRead, Read, Write};
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::lang;
use crate::update::{self, Release};
use crate::vpn_service::UpdateParts;

/// 怎麼換檔。/ How the swap is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// 這個帳號自己就寫得進去。/ This account can write there itself.
    Direct,
    /// 換檔那一步經 sudo。/ The swap goes through sudo.
    Sudo,
}

/// 這次在什麼情況下跑。/ The circumstances of this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Here {
    pub windows: bool,
    pub root: bool,
    /// 有 sudo 這個指令。/ There is a sudo command.
    pub sudo: bool,
    /// 有終端機可以問密碼。/ There is a terminal to ask for the password in.
    pub can_ask: bool,
}

impl Here {
    pub fn now() -> Here {
        Here {
            windows: cfg!(windows),
            #[cfg(unix)]
            // SAFETY: geteuid 沒有參數、不會失敗。/ geteuid takes nothing and cannot fail.
            root: unsafe { libc::geteuid() } == 0,
            #[cfg(not(unix))]
            root: false,
            sudo: std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("sudo").is_file())),
            can_ask: crate::keycheck::interactive(),
        }
    }
}

/// 怎麼換（純函式）：`tried` = 剛剛在那個資料夾試著放一個檔的結果。換不了的在這裡（下載之前）就說清楚該怎麼做。
/// How to swap (pure): `tried` = what came of putting a file in that folder just now. When it can't be done, this (before
/// the download) says what to do instead.
pub fn way(dir: &str, tried: &std::io::Result<()>, here: Here) -> Result<Way> {
    let Err(e) = tried else { return Ok(Way::Direct) };
    // 不是權限的問題（唯讀的磁碟、磁碟滿了），或已經是 root：換個身分也沒用。/ Not a matter of rights (a read-only or full
    // disk), or root already: another account would not help.
    if e.kind() != std::io::ErrorKind::PermissionDenied || here.root {
        bail!(tr!("telepy can't be replaced in {dir} ({e}). Nothing was downloaded."));
    }
    if here.windows {
        bail!(tr!("{dir} is a folder only an admin can change. Nothing was downloaded.\n  Run telepy update in a PowerShell opened as administrator."));
    }
    if !here.sudo {
        bail!(tr!("{dir} is a folder only an admin can change, and there is no sudo here. Nothing was downloaded.\n  Run telepy update as root."));
    }
    if !here.can_ask {
        bail!(tr!("{dir} is a folder only an admin can change, and there is no terminal here to ask for the password in. Nothing was downloaded.\n  Run telepy update in a terminal, or with the rights already there: sudo telepy update"));
    }
    Ok(Way::Sudo)
}

/// 交給 root 那一半：一行 JSON（各段多長），後面接著那三段。/ What the root half is handed: one line of JSON (how long
/// each part is), then the three parts.
pub fn hand_over(r: &Release, to: &mut impl Write) -> std::io::Result<()> {
    to.write_all(format!("{}\n", serde_json::to_string(&UpdateParts::of(r))?).as_bytes())?;
    UpdateParts::send(r, to)?;
    to.flush()
}

/// 那一行最長多少。/ The most that line may be.
const MAX_LINE: u64 = 64 * 1024;

fn take_over(from: &mut impl BufRead) -> Result<Release> {
    let mut line = Vec::new();
    from.by_ref().take(MAX_LINE).read_until(b'\n', &mut line)?;
    let parts: UpdateParts = serde_json::from_slice(&line).context(ts!("this is not a release handed over by telepy update"))?;
    if !parts.fits() {
        bail!(ts!("this is larger than a Telepy release"));
    }
    parts.read(from).context(ts!("the release did not arrive whole"))
}

/// root 那一半的回答（標準輸出的一行）。/ The root half's answer (one line on stdout).
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Answer {
    /// 換好了；新的 telepy 自己報的版本。/ Swapped; what the new telepy reports.
    Done(String),
    /// 沒換成，原因。/ Not swapped, and why.
    Failed(String),
}

/// `telepy _update`：經 sudo 跑的那一半。`trust` = 用自己的金鑰重簽的鏡像（`TELEPY_RELEASE_KEYS`；sudo 會清掉環境變數，
/// 所以寫在參數上，看得到），沒有就只認內建的發行金鑰。
/// `telepy _update`: the half run through sudo. `trust` = a mirror that signs with its own keys (`TELEPY_RELEASE_KEYS`; sudo
/// clears the environment, so it is an argument, in plain sight); without it only the built-in release keys count.
///
/// `speak` = 前面那個 telepy 說的語言，理由跟 `trust` 一樣：這裡的錯誤由它原樣印出來。
/// `speak` = the language of the telepy in front, an argument for the same reason: it prints this half's errors as they come.
pub fn helper(trust: Option<&str>, speak: Option<&str>) -> Result<i32> {
    if let Some(chosen) = speak.and_then(lang::Lang::of_tag) {
        lang::set(chosen);
    }
    // 換到一半的 Ctrl+C 不理會：一下子就換完，前面那個 telepy 會說停在哪。/ Ctrl+C during the swap is ignored: it takes a
    // moment, and the telepy in front says where things stand.
    crate::signals::watch(|_| {});
    let keys = trust.map_or_else(crate::release_key::keys, crate::release_key::parse_keys);
    let done = take_over(&mut std::io::stdin().lock()).and_then(|r| put_in(&keys, &r));
    let answer = match done {
        Ok(reported) => Answer::Done(reported),
        Err(e) => Answer::Failed(format!("{e:#}")),
    };
    outln!("{}", serde_json::to_string(&answer)?);
    Ok(0)
}

fn put_in(keys: &[crate::ssh_key::PublicKey], r: &Release) -> Result<String> {
    let target = update::target().context(ts!("there is no release for this platform"))?;
    if r.name != update::archive_name(target) {
        bail!(tr!("{} is not this platform's archive", r.name));
    }
    update::check_release(keys, r)?;
    let exe = std::env::current_exe().and_then(|p| p.canonicalize()).context(ts!("find this telepy"))?;
    update::clean_leftovers(&exe);
    update::replace(&exe, &update::extract_binary(&r.archive, &r.name)?)
}

/// 經 sudo 的那一步怎麼了；換到一半失敗的是錯誤。/ What became of the step through sudo; a swap that failed is an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// 換好了；新的 telepy 自己報的版本。/ Swapped; what the new telepy reports.
    Done(String),
    /// sudo 沒讓它跑（密碼不對、這個帳號不准），什麼都沒動。/ sudo did not let it run (a wrong password, an account that may not); nothing was changed.
    Refused,
    /// 問密碼時按了 Ctrl+C，什麼都沒動。/ Ctrl+C at the password; nothing was changed.
    Stopped,
}

/// 經 sudo 換檔。/ Swap through sudo.
pub fn through_sudo(exe: &Path, r: &Release) -> Result<Outcome> {
    let mut cmd = std::process::Command::new("sudo");
    cmd.arg("--").arg(exe).args(["_update", "--speak", lang::current().code()]);
    if let Some(keys) = std::env::var(crate::release_key::ENV).ok().filter(|k| !k.trim().is_empty()) {
        cmd.arg("--trust").arg(keys);
    }
    // sudo 自己在終端機上問密碼，標準輸入留給發行版。/ sudo asks on the terminal itself, so stdin is free for the release.
    let mut child = cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().context(ts!("cannot run sudo"))?;
    if let Some(mut to) = child.stdin.take() {
        // 寫不進去 = 那一頭沒跑起來或先走了；它怎麼回答才算數。/ Can't be written = the other end did not start or left early;
        // its answer is what counts.
        let _ = hand_over(r, &mut to);
    }
    let out = child.wait_with_output().context(ts!("waiting for sudo"))?;
    match serde_json::from_slice(&out.stdout) {
        Ok(Answer::Done(reported)) => Ok(Outcome::Done(reported)),
        Ok(Answer::Failed(why)) => bail!("{why}"),
        Err(_) if ended_by_ctrl_c(out.status) || update::interrupt::noted_soon() => Ok(Outcome::Stopped),
        Err(_) => Ok(Outcome::Refused),
    }
}

fn ended_by_ctrl_c(status: std::process::ExitStatus) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::process::ExitStatusExt::signal(&status) == Some(libc::SIGINT)
    }
    #[cfg(not(unix))]
    {
        let _ = status;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};

    #[test]
    fn what_a_folder_takes_is_known_before_the_download() {
        let here = Here { windows: false, root: false, sudo: true, can_ask: true };
        let denied = || Err(Error::from(ErrorKind::PermissionDenied));
        for (tried, here, want) in [
            (Ok(()), here, Ok(Way::Direct)),
            // 寫得進去就不管其他的。/ When it can write, nothing else matters.
            (Ok(()), Here { sudo: false, can_ask: false, ..here }, Ok(Way::Direct)),
            (denied(), here, Ok(Way::Sudo)),
            (denied(), Here { can_ask: false, ..here }, Err("sudo telepy update")),
            (denied(), Here { sudo: false, ..here }, Err("as root")),
            (denied(), Here { windows: true, sudo: false, ..here }, Err("as administrator")),
            // 換個身分也沒用的：不叫人用 sudo。/ Where another account would not help, sudo isn't suggested.
            (denied(), Here { root: true, ..here }, Err("can't be replaced")),
            (Err(Error::from(ErrorKind::ReadOnlyFilesystem)), here, Err("can't be replaced")),
        ] {
            match (way("/usr/local/bin", &tried, here), want) {
                (Ok(got), Ok(want)) => assert_eq!(got, want, "{tried:?} {here:?}"),
                (Err(e), Err(says)) => {
                    let e = format!("{e:#}");
                    assert!(e.contains(says) && e.contains("/usr/local/bin") && e.contains("Nothing was downloaded"), "{tried:?} {here:?}: {e}");
                }
                (got, want) => panic!("{tried:?} {here:?}: {got:?}, not {want:?}"),
            }
        }
    }

    #[test]
    fn a_release_is_handed_over_whole_or_not_at_all() {
        let sent = Release { name: "telepy-x.tar.gz".into(), sums: b"abc  telepy-x.tar.gz\n".to_vec(), sig: b"sig".to_vec(), archive: (0..200_000u32).map(|i| i as u8).collect() };
        let mut wire = Vec::new();
        hand_over(&sent, &mut wire).unwrap();
        let got = take_over(&mut wire.as_slice()).unwrap();
        assert_eq!((got.name, got.sums, got.sig, got.archive), (sent.name, sent.sums, sent.sig, sent.archive));
        for (bad, says) in [(wire.get(..wire.len() - 1).unwrap(), "did not arrive whole"), (b"".as_slice(), "not a release"), (br#"{"name":"x","sums":1,"sig":1,"archive":99999999999}"#.as_slice(), "larger than")] {
            assert!(format!("{:#}", take_over(&mut &*bad).err().unwrap()).contains(says), "{says}");
        }
    }
}
