//! 別人的字印到終端機之前。Telepy 回的每一段文字都可能是別人取的（通道、標籤、區網主機、OAuth app 的名稱、裝置的
//! 主機名、網頁的內文、錯誤訊息），而終端機會照著控制字元做事：跳脫序列能清畫面、改寫已經印出的字、設視窗標題，
//! 有的終端機還能被叫去回報內容（回報的字會變成「你打的字」）；`\r` 能蓋掉同一行；雙向文字的控制碼能把一段字倒過來
//! 顯示。所以分兩層：
//! 1. **進來時**（[`value`]，`api::read`）：API 回應裡每個字串都拿掉這些字元，只留換行與 tab。例外見 [`raw_path`]。
//! 2. **出去時**（[`line`]，表格的格子與狀態列）：一格就是一行，換行與 tab 也變成空白，假的「下一行」做不出來。
//!
//! Other people's text before it reaches the terminal. Any text Telepy returns may have been chosen by someone else (a
//! tunnel, label, LAN host or OAuth app name, a device's hostname, a web page's text, an error message), and a
//! terminal acts on control characters: an escape sequence can clear the screen, rewrite what was already printed or
//! set the window title, and some terminals can be asked to report content back (which arrives as if typed); `\r`
//! overwrites the line; bidirectional controls show a run of text reversed. Two layers:
//! 1. **On the way in** ([`value`], `api::read`): every string of an API answer loses those characters; only newline
//!    and tab stay. Exceptions: [`raw_path`].
//! 2. **On the way out** ([`line`], table cells and status rows): a cell is one line, so newline and tab become a
//!    space too and no fake "next line" can be made.

use std::borrow::Cow;

use serde_json::Value;

/// 看不見、但會改變一段字怎麼顯示的字元：雙向文字的控制碼（把顯示順序倒過來）、行與段落分隔符、零寬空白、
/// 不可見的運算符號、BOM、行間註解的記號。零寬連接 / 不連接符（U+200C / U+200D）留著：表情符號與波斯文、印度
/// 系文字要靠它，而且它們只能改字形，不能藏字。
/// Invisible characters that change how a run of text is shown: the bidirectional controls (reordering), the line
/// and paragraph separators, the zero-width space, the invisible operators, the BOM, the interlinear annotation
/// marks. The zero-width joiner / non-joiner (U+200C / U+200D) stay: emoji, Persian and Indic text need them, and
/// they only change shapes, they cannot hide text.
fn bidi(c: char) -> bool {
    matches!(c as u32, 0x061C | 0x200B | 0x200E | 0x200F | 0x2028..=0x202E | 0x2060..=0x2069 | 0xFEFF | 0xFFF9..=0xFFFB)
}

/// 不該到終端機的字元：C0 / C1 控制字元（ESC、BEL、BS、CR、CSI…）、DEL、雙向控制碼。換行與 tab 不算。
/// What must not reach a terminal: C0 / C1 controls (ESC, BEL, BS, CR, CSI…), DEL and the bidirectional controls.
/// Newline and tab are not among them.
pub fn dangerous(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t') || bidi(c)
}

/// 拿掉 [`dangerous`] 的字元；沒有就原樣借回去。/ Without the [`dangerous`] characters; borrowed back when there are none.
pub fn text(s: &str) -> Cow<'_, str> {
    if s.chars().any(dangerous) {
        Cow::Owned(s.chars().filter(|c| !dangerous(*c)).collect())
    } else {
        Cow::Borrowed(s)
    }
}

/// 一行：同 [`text`]，換行與 tab 也換成空白。/ One line: like [`text`], with newline and tab turned into a space.
pub fn line(s: &str) -> Cow<'_, str> {
    if s.chars().any(|c| c.is_control() || bidi(c)) {
        Cow::Owned(s.chars().filter(|c| !dangerous(*c)).map(|c| if c == '\n' || c == '\t' { ' ' } else { c }).collect())
    } else {
        Cow::Borrowed(s)
    }
}

/// 整份 JSON：每個字串（物件的鍵也是）都過 [`text`]。/ A whole JSON value: every string (object keys too) through [`text`].
pub fn value(v: &mut Value) {
    match v {
        Value::String(s) => {
            if let Cow::Owned(clean) = text(s) {
                *s = clean;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(value),
        Value::Object(o) => {
            if o.keys().any(|k| k.chars().any(dangerous)) {
                let old = std::mem::take(o);
                for (k, mut item) in old {
                    value(&mut item);
                    o.insert(text(&k).into_owned(), item);
                }
            } else {
                o.values_mut().for_each(value);
            }
        }
        _ => {}
    }
}

/// 回應要原樣的路徑（成功的回應才是；錯誤訊息一律過濾）：
/// - `…/exec`：裝置上那個指令自己的輸出，是你叫它跑的，跟 `ssh` 一樣原樣給你（顏色也是）。
/// - `/api/sftp/…`：裝置上的路徑會再拿去當下一個請求的路徑，改了一個字就不是那個檔案了。
///
/// Paths whose answer stays as it is (a successful answer only; an error message is always cleaned):
/// - `…/exec`: the output of the command you ran on the device, given to you as `ssh` would (colours included).
/// - `/api/sftp/…`: a path on the device goes into the next request, and one changed character names another file.
pub fn raw_path(path: &str) -> bool {
    let path = path.split('?').next().unwrap_or(path);
    path.starts_with("/api/sftp/") || (path.starts_with("/api/ai/sessions/") && path.ends_with("/exec"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn control_characters_never_reach_the_terminal() {
        // 清畫面、設標題、蓋掉同一行、退格、C1 的 CSI、DEL、把字倒過來：都拿掉；換行與 tab 留著。
        // Clear the screen, set the title, overwrite the line, backspace, the C1 CSI, DEL, reversed text: all gone; newline and tab stay.
        assert_eq!(text("box\u{1b}[2J\u{1b}]0;pwned\u{7}"), "box[2J]0;pwned");
        assert_eq!(text("online\rOFFLINE"), "onlineOFFLINE");
        assert_eq!(text("a\u{8}\u{9b}31m\u{7f}b"), "a31mb");
        assert_eq!(text("safe\u{202e}txt.exe\u{2066}"), "safetxt.exe");
        assert_eq!(text("ad\u{200b}min\u{2028}x\u{2029}y\u{feff}\u{61c}\u{2060}"), "adminxy");
        assert_eq!(text("👨\u{200d}👩\u{200d}👧 می\u{200c}خواهم"), "👨\u{200d}👩\u{200d}👧 می\u{200c}خواهم", "joiners that emoji and Persian need stay");
        assert_eq!(text("two\nlines\tand a tab"), "two\nlines\tand a tab");
        // 一般的字（中文、表情、組合字）不動，也不重新配置。/ Ordinary text (CJK, emoji, combining marks) is untouched and not reallocated.
        for plain in ["樹莓派 🍊 café", "", "ssh-ed25519 AAAA… user@host"] {
            assert!(matches!(text(plain), Cow::Borrowed(_)), "{plain}");
            assert!(matches!(line(plain), Cow::Borrowed(_)), "{plain}");
        }
    }

    #[test]
    fn a_cell_is_one_line() {
        // 名字裡塞一個換行，就能在表格裡做出假的一列。/ A newline in a name would make a fake row in a table.
        assert_eq!(line("box\nadmin-box  online"), "box admin-box  online");
        assert_eq!(line("a\tb\r\nc\u{1b}[1A"), "a b c[1A");
    }

    #[test]
    fn a_whole_answer_is_cleaned() {
        let mut v = json!({
            "name": "box\u{1b}[31m",
            "labels": ["a\u{7}", "b"],
            "nested": { "host\u{1b}name": "x\ry", "n": 3, "ok": true, "none": null },
            "text": "line one\nline two",
        });
        value(&mut v);
        assert_eq!(v, json!({ "name": "box[31m", "labels": ["a", "b"], "nested": { "hostname": "xy", "n": 3, "ok": true, "none": null }, "text": "line one\nline two" }));
        assert!(!serde_json::to_string(&v).unwrap().contains("\\u001b"));
    }

    #[test]
    fn only_device_output_and_device_paths_stay_raw() {
        assert!(raw_path("/api/ai/sessions/ab12/exec"));
        assert!(raw_path("/api/sftp/stat/3/root?path=%2Ftmp"));
        for cleaned in ["/api/ai/sessions", "/api/ai/sessions/ab12", "/api/reverse/server/keys", "/api/sessions/ended", "/api/browser/sessions/x/text?selector=/exec", "/api/reverse/server/3/lan/hosts", "/tunnels/server/config/3"] {
            assert!(!raw_path(cleaned), "{cleaned}");
        }
    }
}
