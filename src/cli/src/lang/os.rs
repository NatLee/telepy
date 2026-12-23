//! 這台電腦的語言：環境變數先說，沒說才問系統（macOS、Windows 的偏好語言；Linux 只有環境變數）。
//! This computer's language: the environment first, then the system (the preferred languages of macOS and Windows; Linux
//! has only the environment).

use super::{choose, Lang};

pub fn language(env: impl Fn(&str) -> Option<String>) -> Lang {
    choose::from_env(env).or_else(preferred).unwrap_or_default()
}

/// 系統的偏好語言裡第一個。不會說的語言（法文…）= 英文，不往下找第二個：跟網頁不同，但終端機的人看得懂英文的機會大。
/// The first of the system's preferred languages. One the CLI does not speak (French…) = English.
fn preferred() -> Option<Lang> {
    Some(Lang::of_tag(&first_preferred()?).unwrap_or_default())
}

#[cfg(target_os = "macos")]
fn first_preferred() -> Option<String> {
    use core_foundation::array::CFArray;
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    // SAFETY: CFLocaleCopyPreferredLanguages takes nothing and returns an array of strings that is ours to release (or null).
    let all = unsafe { core_foundation_sys::locale::CFLocaleCopyPreferredLanguages() };
    if all.is_null() {
        return None;
    }
    // SAFETY: non-null, and "Copy" in its name = we own it (create rule).
    let all: CFArray<CFString> = unsafe { CFArray::wrap_under_create_rule(all) };
    let first = all.get(0).map(|s| s.to_string());
    first
}

#[cfg(windows)]
fn first_preferred() -> Option<String> {
    use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let (mut count, mut len) = (0u32, 0u32);
    // SAFETY: a null buffer with a zero length asks for the length needed.
    let ok = unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, std::ptr::null_mut(), &mut len) };
    if ok == 0 || len == 0 {
        return None;
    }
    let mut names = vec![0u16; len as usize];
    // SAFETY: the buffer holds `len` UTF-16 units, as asked for.
    let ok = unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, names.as_mut_ptr(), &mut len) };
    // 一串以 0 結尾的名字，只要第一個。/ Names ending in 0, one after the other: only the first.
    let first: Vec<u16> = names.into_iter().take_while(|c| *c != 0).collect();
    (ok != 0 && !first.is_empty()).then(|| String::from_utf16_lossy(&first))
}

#[cfg(not(any(target_os = "macos", windows)))]
fn first_preferred() -> Option<String> {
    None
}

/// 系統的編碼頁（只有 Windows 有意義）。/ The system's code page (means something on Windows only).
pub fn code_page() -> u32 {
    #[cfg(windows)]
    // SAFETY: takes nothing, returns a number.
    unsafe {
        windows_sys::Win32::Globalization::GetACP()
    }
    #[cfg(not(windows))]
    0
}
