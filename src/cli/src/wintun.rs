//! Windows 上 `telepy vpn` 的虛擬網卡驅動：Wintun（WireGuard 專案）的 `wintun.dll`，放在 `telepy.exe` 旁邊。
//! 它不是 Telepy 的一部分，也不編進 telepy：發行檔把官方預編好的檔原封不動附在旁邊（它的授權只允許這樣散布：
//! 跟著只透過 `wintun.h` 的介面使用它的軟體一起，見發行檔裡的 `wintun-LICENSE.txt`）。載入前核對 SHA-256——
//! 載入它的是系統管理員權限的程序，旁邊被放了別的 DLL 不能照載。
//!
//! The adapter driver `telepy vpn` uses on Windows: Wintun's `wintun.dll` (from the WireGuard project), kept beside
//! `telepy.exe`. It is not part of Telepy and is not compiled in: the release archive carries the official prebuilt
//! file untouched next to telepy (its licence allows exactly that: alongside software that uses it only through the
//! `wintun.h` interface; see `wintun-LICENSE.txt` in the archive). Its SHA-256 is checked before loading — the
//! process loading it runs as an administrator, so a different DLL put in its place must not be loaded.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

pub const DLL: &str = "wintun.dll";
/// 附的是哪一版。/ The version that is shipped.
pub const VERSION: &str = "0.14.1";
/// 官方 `wintun-0.14.1.zip` 裡 `bin/amd64/wintun.dll` 的 SHA-256（發版的 workflow 會拿打包的檔對這個值）。
/// The SHA-256 of `bin/amd64/wintun.dll` in the official `wintun-0.14.1.zip` (the release workflow checks the packed
/// file against this value).
pub const SHA256: &str = "e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce";

/// `telepy.exe` 旁邊的那個位置。/ Its place beside `telepy.exe`.
pub fn beside(exe: &Path) -> PathBuf {
    exe.with_file_name(DLL)
}

/// telepy 自己寫下 `wintun.dll` 時留在旁邊的標記：一模一樣的檔也可能是別的程式放的，這個檔說是 telepy 寫的。發行的
/// zip 不附它——解壓縮時選了「略過」，旁邊那份就是別人的，標記卻會在。
/// The marker telepy leaves when it writes `wintun.dll` itself: identical bytes may still be another program's file;
/// this says telepy wrote it. The release zip doesn't carry it: when an extraction skips an existing DLL, that DLL is
/// someone else's while the marker would still be written.
pub const MARKER: &str = "wintun.dll.telepy";

/// 標記檔的位置。/ The marker's place.
pub fn marker_beside(exe: &Path) -> PathBuf {
    exe.with_file_name(MARKER)
}

/// 標記檔的內容。/ What the marker says.
const MARKER_TEXT: &str = "Telepy put wintun.dll here; `telepy uninstall` deletes it together with this file.\r\n";

/// 這份 `wintun.dll` 算不算 Telepy 的（移除時只刪這種）：要是我們附的那份，而且旁邊有標記，或在 Telepy 自己的資料夾
/// （安裝指令的 `%LOCALAPPDATA%\telepy`：標記出現以前裝的就靠這個）。
/// Whether this `wintun.dll` counts as Telepy's (the only kind an uninstall deletes): the shipped bytes, and either the
/// marker beside it or Telepy's own folder (the install command's `%LOCALAPPDATA%\telepy`, for installs from before the
/// marker).
pub fn owned(genuine_bytes: bool, marker: bool, own_folder: bool) -> bool {
    genuine_bytes && (marker || own_folder)
}

/// 是不是我們附的那個檔（一個位元組都不差）。/ Whether these are exactly the bytes that are shipped.
pub fn genuine(bytes: &[u8]) -> bool {
    crate::update::sha256_hex(bytes) == SHA256
}

/// 核對過再寫到 `telepy.exe` 旁邊。那裡已經有一份不是 Telepy 附的（別的程式放的，也許是另一版 Wintun）：不蓋掉它，
/// 說出來——一個可攜的 `telepy.exe` 不能拿別人的檔當自己的。/ Check, then write it beside `telepy.exe`. When a
/// `wintun.dll` that is not the one Telepy ships is already there (another program's, maybe another Wintun version),
/// it is not overwritten but reported: a portable `telepy.exe` must not take another program's file for its own.
pub fn install(exe: &Path, bytes: &[u8]) -> Result<PathBuf> {
    if !genuine(bytes) {
        bail!(tr!("that {DLL} is not Wintun {VERSION}'s (its SHA-256 is {}, expected {SHA256})", crate::update::sha256_hex(bytes)));
    }
    let path = beside(exe);
    match std::fs::read(&path) {
        Ok(have) if genuine(&have) => return Ok(path),
        Ok(_) => bail!(tr!("{} is another program's {DLL} (not the one Telepy ships), so it was left as it is", path.display())),
        // 只有「不在」才寫，而且只建新檔：讀不了的檔（也許是別人的）不會被蓋掉。/ Written only when it is not there, and
        // only as a new file: a file that can't be read (another program's, maybe) is never overwritten.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| tr!("reading {}", path.display())),
    }
    use std::io::Write;
    std::fs::OpenOptions::new().write(true).create_new(true).open(&path).and_then(|mut f| f.write_all(bytes)).with_context(|| tr!("writing {}", path.display()))?;
    // 標記寫不了不算失敗：檔案本身能用，只是移除時要在 Telepy 自己的資料夾才會被刪。/ A marker that can't be written
    // is no failure: the file works; an uninstall then deletes it only in Telepy's own folder.
    let _ = std::fs::write(marker_beside(exe), MARKER_TEXT);
    Ok(path)
}

/// `telepy.exe` 旁邊的 `wintun.dll` 算不算 Telepy 的（[`owned`]）。`own_folder` = telepy 在安裝指令的資料夾裡。
/// Whether the `wintun.dll` beside `telepy.exe` counts as Telepy's ([`owned`]). `own_folder` = telepy is in the install
/// command's folder.
pub fn ours_beside(exe: &Path, own_folder: bool) -> bool {
    owned(std::fs::read(beside(exe)).is_ok_and(|have| genuine(&have)), marker_beside(exe).exists(), own_folder)
}

/// 這個程序有沒有系統管理員權限（UAC 提升過）。/ Whether this process runs with administrator rights (elevated).
#[cfg(windows)]
pub fn elevated() -> bool {
    // SAFETY: 沒有參數、沒有指標，只回一個 BOOL。/ No arguments, no pointers; it returns a BOOL.
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

/// 核對過的 `wintun.dll` 的路徑；旁邊沒有就從這一版的 Telepy 發行檔拿（簽章與雜湊照 `telepy update` 的規矩檢查）。
/// The path of a checked `wintun.dll`; when it isn't beside telepy it is taken from this version's Telepy release
/// archive (signature and checksum verified the way `telepy update` does).
#[cfg(windows)]
pub fn ensure() -> Result<PathBuf> {
    use crate::update;
    let exe = std::env::current_exe().context(ts!("find this telepy"))?;
    let path = beside(&exe);
    if let Ok(have) = std::fs::read(&path) {
        if genuine(&have) {
            return Ok(path);
        }
        bail!(tr!("{} is not the {DLL} Telepy ships (Wintun {VERSION}), so it will not be loaded. Delete it and run this again: telepy gets the right one.", path.display()));
    }
    let manual = tr!("Or put bin\\amd64\\{DLL} from Wintun {VERSION} (https://www.wintun.net) beside {}.", exe.display());
    let Some(target) = update::target() else { bail!(tr!("telepy has no release for this kind of Windows, so it can't get {DLL} by itself. {manual}")) };
    let tag = if update::release_build() { format!("v{}", crate::VERSION) } else { update::latest_tag(std::time::Duration::from_secs(10)).with_context(|| tr!("looking for a Telepy release to take {DLL} from"))? };
    eoutln!("{}", tr!("Getting {DLL} (Wintun {VERSION}, the network adapter driver telepy vpn uses on Windows) from Telepy release {tag}…"));
    let (archive, name) = update::fetch_archive(&tag, target).with_context(|| tr!("{DLL} is missing beside telepy.exe and could not be downloaded. {manual}"))?;
    let Some(dll) = update::extract_named(&archive, &name, DLL) else { bail!(tr!("Telepy release {tag} has no {DLL} in it (it is older than telepy vpn on Windows). Run `telepy update` first. {manual}")) };
    install(&exe, &dll)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_shipped_file_is_accepted() {
        assert!(!genuine(b"MZ something else"));
        assert_eq!(SHA256.len(), 64);
        let dir = std::env::temp_dir().join(format!("telepy-wintun-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("telepy.exe");
        assert_eq!(beside(&exe), dir.join("wintun.dll"));
        // 不是那個檔就不寫。/ Anything else is not written.
        assert!(install(&exe, b"MZ something else").is_err());
        assert!(!beside(&exe).exists());
        // 別的程式放的 wintun.dll 不是我們的（移除時不刪）。/ Another program's wintun.dll is not ours (an uninstall
        // leaves it).
        std::fs::write(beside(&exe), b"MZ another program's driver").unwrap();
        assert!(!ours_beside(&exe, true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_marked_or_own_folder_copies_are_ours() {
        for (genuine_bytes, marker, own_folder, want) in [
            (true, true, false, true),
            (true, false, true, true),
            (true, false, false, false),
            (false, true, true, false),
        ] {
            assert_eq!(owned(genuine_bytes, marker, own_folder), want, "{genuine_bytes} {marker} {own_folder}");
        }
    }
}
