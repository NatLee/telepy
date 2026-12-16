//! macOS 的 sudo 用 Touch ID：`sudo_local` 那一行、讀設定、登記了幾枚指紋。
//! Touch ID for sudo on macOS: the `sudo_local` line, reading the files, how many fingerprints are enrolled.

/// macOS：sudo 自己的設定檔（系統更新不會動它）。/ macOS: sudo's own local file (system updates leave it alone).
pub const PAM_SUDO_LOCAL: &str = "/etc/pam.d/sudo_local";
/// 我們加的那一行認這個。/ What marks the line we added.
pub const PAM_MARK: &str = "added by telepy vpn";

/// 讓 sudo 接受 Touch ID 的那一行。/ The line that lets sudo take Touch ID.
pub fn pam_tid_line() -> String {
    format!("auth       sufficient     pam_tid.so  # {PAM_MARK}")
}

/// 這份設定有沒有（沒被註解掉的）Touch ID。/ Whether this file has Touch ID on (not commented out).
pub fn pam_tid_on(text: &str) -> bool {
    text.lines().any(|l| {
        let l = l.split('#').next().unwrap_or("").trim();
        l.starts_with("auth") && l.contains("pam_tid.so")
    })
}

/// `bioutil -c` 說這個帳號登記了幾枚指紋（`User 501:\t2 biometric template(s)`）；沒有感應器的 Mac（Mac mini）是 0。
/// How many fingerprints `bioutil -c` says this account has enrolled; a Mac without a sensor (a Mac mini) has 0.
pub fn enrolled_fingerprints(bioutil: &str) -> u32 {
    bioutil
        .lines()
        .filter_map(|l| {
            let before = l.split("biometric template").next().filter(|_| l.contains("biometric template"))?;
            before.split_whitespace().last()?.parse::<u32>().ok()
        })
        .sum()
}

/// `/etc/pam.d/sudo` 會不會讀 `sudo_local`（macOS 14 起）。/ Whether `/etc/pam.d/sudo` reads `sudo_local` (macOS 14 on).
pub fn pam_reads_local(sudo: &str) -> bool {
    sudo.lines().any(|l| {
        let l = l.split('#').next().unwrap_or("");
        l.contains("include") && l.contains("sudo_local")
    })
}
