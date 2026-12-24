//! `telepy update` 這個指令（下載、驗簽、換檔在 `update.rs`）。
//! The `telepy update` command (download, signature check and the swap are in `update.rs`).

use super::*;
use crate::update_rights::{self, Outcome, Way};

// ---------------------------------------------------------------- update

/// `telepy update [--check] [--to <version>]`：下載這個平台的發行檔、對雜湊、換掉自己（`update::replace`）。
/// `telepy update [--check] [--to <version>]`: download this platform's release, check its hash, replace ourselves.
pub(crate) fn update_cmd(a: UpdateArgs) -> Result<i32> {
    // 一開始就由 telepy 決定 Ctrl+C 怎麼收：換檔前停下（什麼都沒動）、換檔中先換完。/ From the start telepy decides
    // what Ctrl+C does: stop before the swap (nothing changed), finish the swap first while swapping.
    update::interrupt::watch();
    let target = update::target().ok_or_else(|| anyhow!(tr!("there is no prebuilt telepy for {}-{}; build it from src/cli", std::env::consts::OS, std::env::consts::ARCH)))?;
    let tag = match &a.to {
        Some(v) => {
            let v = v.trim();
            if update::parse_version(v).is_none() {
                bail!(tr!("{v} is not a version (e.g. v2.9.0)"));
            }
            if v.starts_with('v') { v.to_string() } else { format!("v{v}") }
        }
        None => {
            let tag = update::latest_tag(Duration::from_secs(15)).context(ts!("find the latest release"))?;
            update::write_cache(&update::Cache { checked_at: now(), latest: tag.clone() });
            tag
        }
    };
    let version = update::plain(&tag).to_string();
    let is_newer = update::newer(&tag, VERSION);
    if a.check {
        if is_newer {
            ui::say_out(ui::Mark::Warn, &tr!("telepy {version} is out (you have {VERSION}): run `telepy update`."));
        } else {
            ui::say_out(ui::Mark::Ok, &tr!("telepy {VERSION} is up to date (the latest release is {version})."));
        }
        return Ok(0);
    }
    if version == VERSION || (a.to.is_none() && !is_newer) {
        ui::say_out(ui::Mark::Ok, &tr!("telepy {VERSION} is up to date."));
        return Ok(0);
    }
    let exe = std::env::current_exe().and_then(|p| p.canonicalize()).context(ts!("find this telepy"))?;
    if let Some(how) = update::managed_by(&exe) {
        bail!(tr!("this telepy ({}) was installed with {how}", exe.display()));
    }
    // 寫不寫得進去現在就知道，不等下載完；要密碼的話先說。/ Whether it can write there is known now, not after the download;
    // a password that will be needed is announced.
    let dir = exe.parent().map(|d| d.display().to_string()).unwrap_or_default();
    let way = update_rights::way(&dir, &update::try_folder(&exe), update_rights::Here::now())?;
    update::clean_leftovers(&exe);
    // 給人看時一步一行：下載並檢查 → 換上去；給腳本的那一行不變。/ For people a line a step: downloaded and checked → swapped in; the script line is unchanged.
    let human = ui::human_err();
    if human {
        // 一眼看到從哪一版到哪一版。/ From which version to which, at a glance.
        let c = color::enabled(color::Stream::Err);
        eoutln!("{} {} → {}  {}", color::paint(c, color::BOLD, "telepy"), color::paint(c, color::DIM, VERSION), color::paint(c, color::BOLD, &version), color::paint(c, color::DIM, &format!("({target})")));
    } else {
        eoutln!("{}", tr!("Downloading telepy {version} for {target}…"));
    }
    if way == Way::Sudo {
        ui::say(ui::Mark::Warn, &tr!("{dir} is a folder only an admin can change: once the download is checked, sudo may ask for your password."));
    }
    let (release, took) = ui::with_progress("", ts!("Downloading"), |p| update::fetch_release_with(&tag, target, &|done, total| p.report(done, total)));
    let release = release?;
    let (archive, name) = (&release.archive, &release.name);
    if human {
        ui::say(ui::Mark::Ok, &tr!("Downloaded {name} ({} in {})", ui::size(archive.len() as u64), ui::secs(took)));
        ui::say(ui::Mark::Ok, ts!("Signed by a Telepy release key, and the checksum matches"));
    }
    let swapped = match way {
        Way::Direct => {
            let bytes = update::extract_binary(archive, name)?;
            update::interrupt::phase(update::interrupt::SWAP);
            ui::wait(ts!("Swapping it in and starting it once"), || update::replace(&exe, &bytes)).map(Outcome::Done)
        }
        // 不轉圈：sudo 要在這裡問密碼。/ No spinner: this is where sudo asks for the password.
        Way::Sudo => {
            update::interrupt::phase(update::interrupt::SUDO);
            update_rights::through_sudo(&exe, &release)
        }
    };
    let reported = match swapped {
        Ok(Outcome::Done(r)) => r,
        Ok(Outcome::Stopped) => {
            ui::say(ui::Mark::Off, update::interrupt::message(update::interrupt::DOWNLOAD).unwrap_or(ts!("Stopped.")));
            std::process::exit(130);
        }
        Ok(Outcome::Refused) => bail!(tr!("sudo did not let telepy change {dir}. Nothing was changed: you still have telepy {VERSION}.")),
        Err(e) => {
            update::interrupt::phase(update::interrupt::DOWNLOAD);
            if update::interrupt::pending() {
                ui::say(ui::Mark::Off, &format!("{e:#}"));
                std::process::exit(130);
            }
            return Err(e);
        }
    };
    // Windows：`telepy vpn` 用的網卡驅動跟著發行檔一起來，放在 telepy.exe 旁邊。/ Windows: the adapter driver `telepy vpn`
    // uses comes in the release archive and lives beside telepy.exe.
    if let Some(dll) = update::extract_named(archive, name, wintun::DLL) {
        if let Err(e) = wintun::install(&exe, &dll) {
            let why = format!("{e:#}");
            ui::say(ui::Mark::Warn, &tr!("telepy was updated, but {dll} beside it was not ({why}). If another program's {dll} sits there, keep telepy.exe in a folder of its own.", dll = wintun::DLL));
        }
    }
    ui::say_out(ui::Mark::Ok, &tr!("Updated {} from {VERSION} to {version} ({reported}).", exe.display()));
    update::interrupt::phase(update::interrupt::AFTER);
    if update::interrupt::pending() {
        ui::say(ui::Mark::Off, update::interrupt::message(update::interrupt::AFTER).unwrap_or(ts!("Stopped.")));
        std::process::exit(130);
    }
    if human {
        ui::hint(&tr!("What's new: {}/tag/{tag}", update::releases_url()));
    }
    // 裝了 VPN 服務的話，讓它跟著換成同一版（它自己驗簽章；換不成不算更新失敗，下次 telepy vpn 會再試）。
    // With the VPN service installed, it moves to the same version (it checks the signature itself; a failure is not a
    // failed update: the next telepy vpn tries again).
    if vpn_service::user_key_path().exists() {
        match ui::wait(ts!("Bringing the Telepy VPN service to the same version"), || admin::sync_service(Some((&release, &version)))) {
            Ok(()) => ui::say_out(ui::Mark::Ok, &tr!("The Telepy VPN service is telepy {version} too.")),
            Err(e) => {
                let why = format!("{e:#}");
                ui::say(ui::Mark::Warn, &tr!("The Telepy VPN service was not updated ({why})."));
                ui::hint(ts!("The next telepy vpn tries again; or replace it by hand: telepy vpn-service install"));
            }
        }
    }
    Ok(0)
}
